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
    let id = vm.declare_function(decl).unwrap();
    vm.declare_method(owner, name, None, id).unwrap();
    id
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
        let deferred_data_s = reg_struct(
            &mut space,
            DEFERRED_ACTIVATION_STRUCT,
            vec![
                ("SkillInstigator", obj.clone()),
                ("Definition", obj.clone()),
                ("AdditionalSkillTarget", obj.clone()),
                ("SkillGrade", PropKind::Int),
                ("StateChangeDelegate", PropKind::Delegate),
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
            vec![("TimeSeconds", PropKind::Float), ("Game", obj.clone())],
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

        // Skill (with stack float Duration, FloatAttribute Range, IntAttribute Grade matching cooked WillowGame.upk)
        let skill_c = {
            let mut props = stack_triple(&mut space, "Duration", mod_c);
            for (name, kind) in [
                ("Definition", obj.clone()),
                ("SkillInstigator", obj.clone()),
                ("AdditionalSkillTarget", obj.clone()),
                ("Grade", PropKind::IntAttribute),
                ("Range", PropKind::FloatAttribute),
                ("SkillState", PropKind::Byte { enum_: None }),
                ("ActivatedTime", PropKind::Float),
                ("StartTime", PropKind::Float),
                ("NextContextUpdateTime", PropKind::Float),
                ("bForceRefreshModifiersNextTick", PropKind::Bool),
                ("CachedActionSkill", obj.clone()),
                ("bWantsToDeactivate", PropKind::Bool),
                ("SkillEffects", PropKind::Array(Box::new(PropKind::Struct(applied_effect_s)))),
                ("__OnSkillStateChanged__Delegate", PropKind::Delegate),
            ] {
                props.push(PropertyDecl::new(space.names.intern(name), kind));
            }
            let c = space.classes.define("WillowGame.Skill", Some(object_c), props).unwrap();
            link_attr(&mut space, c, "Duration");
            c
        };

        // SkillDefinition (declared after Skill so SkillClass carries PropKind::Class { meta: Some(skill_c) })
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
                ("SkillClass", PropKind::Class { meta: skill_c }),
            ],
        );

        // SkillEffectManager
        let manager_c = reg_class(
            &mut space,
            "WillowGame.SkillEffectManager",
            Some(actor_c),
            vec![
                ("ActiveSkills", objs),
                ("DeferredSkillActivationList", PropKind::Array(Box::new(PropKind::Struct(deferred_data_s)))),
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
                ("StateChangeDelegate", PropKind::Delegate, 0),
            ],
            Some(PropKind::Int),
        );

        if parity == ParityMode::Off {
            ow_combat::hit::Pack.register(&mut vm).unwrap();
        }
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

    // DeferActivateSkill native appends directly to reflected DeferredSkillActivationList.
    let defer_ret = h
        .vm
        .call(
            h.f_mgr_defer,
            Some(h.manager),
            vec![
                Value::Object(Some(h.controller)),
                Value::Object(Some(def3)),
                Value::Object(None),
                Value::Int(2),
                Value::Delegate(None),
            ],
        )
        .unwrap()
        .ret;
    assert_eq!(defer_ret, Value::Int(0));
    assert_eq!(h.get(h.manager, "DeferredSkillActivationList").elements().unwrap().len(), 1);

    // 4. Deactivate with SkillDeactivationActions when HeadlessPresentation is OFF refuses BEFORE mutating state/modifiers!
    h.set(def3, "SkillDeactivationActions", Value::array(vec![Value::Str("fov 90".into())]));
    h.set(s3, "SkillState", Value::Byte(SkillState::Active.byte()));
    assert!(matches!(
        skill_deactivate(&mut h.vm, s3),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotPorted
    ));
    assert_eq!(h.get(s3, "SkillState"), Value::Byte(SkillState::Active.byte()));
    assert_eq!(h.get(h.pawn, "MoveSpeed"), Value::Float(112.0));

    // 5. True re-entry guard test: a custom skill class whose ForceRefresh calls RefreshSkillsForInstigator recursively!
    let obj_prop = PropKind::Object { class: h.object_c };
    let reentrant_skill_c = reg_class(
        &mut h.vm.space,
        "Test.ReentrantSkill",
        Some(h.object_c),
        vec![
            ("SkillInstigator", obj_prop),
            ("SkillState", PropKind::Byte { enum_: None }),
        ],
    );
    let re_skill = h.vm.instantiate(reentrant_skill_c, "ReSkill_0").unwrap();
    h.set(re_skill, "SkillInstigator", Value::Object(Some(h.controller)));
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
    //    (Using a proper BehaviorProviderDefinition class; wrong-class ancestry is checked before residency/layer.)
    let bpd_c = reg_class(&mut h.vm.space, "GearboxFramework.BehaviorProviderDefinition", Some(h.object_c), vec![]);
    let bpd = h.vm.instantiate(bpd_c, "BPD_0").unwrap();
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

    // 1. bAllowSkillActivation == false defers into reflected DeferredSkillActivationList instead of activating.
    h.set(h.manager, "bAllowSkillActivation", Value::Bool(false));
    assert!(!manager_activate_skill(&mut h.vm, h.manager, Some(h.controller), Some(passive_def), None, 1).unwrap());
    assert_eq!(h.get(h.manager, "DeferredSkillActivationList").elements().unwrap().len(), 1);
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

    // 2a. Missing IsDeactivateBlocked is caught in write-free preflight BEFORE writing bWantsToDeactivate = true!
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

    let w_pre = h.vm.space.heap.committed_writes();
    let err_pre = skill_refresh(&mut h.vm, skill).unwrap_err();
    assert!(
        matches!(err_pre, VmError::NotYet(ref n) if n.missing == Missing::NotRead && !n.what.starts_with(PARTIAL_WRITES_PREFIX)),
        "missing IsDeactivateBlocked must refuse in write-free preflight, got: {err_pre:?}"
    );
    assert_eq!(h.get(skill, "bWantsToDeactivate"), Value::Bool(false), "preflight must not write bWantsToDeactivate");
    assert_eq!(h.vm.space.heap.committed_writes(), w_pre);

    // 2b. Once IsDeactivateBlocked AND ActionSkillEnded ARE declared so preflight passes, a genuine post-write
    // NotYet escaping from OnActionSkillWantsToDeactivate (after bWantsToDeactivate = true was committed) carries
    // PARTIAL_WRITES_PREFIX!
    let f_blocked = declare_native(
        &mut h.vm,
        "Test.FailingActionSkill.IsDeactivateBlocked",
        vec![],
        Some(PropKind::Bool),
    );
    h.vm.register_native_for(f_blocked, Rc::new(|_| Ok(Value::Bool(false)))).unwrap();
    let f_ended = declare_native(&mut h.vm, "Engine.Pawn.ActionSkillEnded", vec![], None);
    h.vm.register_native_for(f_ended, Rc::new(|_| Ok(Value::None))).unwrap();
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

// ---------------------------------------------------------------------------------------------------------------
// Review r1 regression tests (PR #859 findings 1–7)
// ---------------------------------------------------------------------------------------------------------------

/// Finding 1 [HIGH]: Refresh must stage expiry, state transitions, and all Step 5 effect rows in a write-free
/// preflight BEFORE writing StartTime/CachedActionSkill/bWantsToDeactivate or dispatching Pause/Resume.
#[test]
fn r1_refresh_stages_expiry_transition_and_effect_rows_before_first_write_or_dispatch() {
    use ow_core::notyet::PARTIAL_WRITES_PREFIX;

    let mut h = Harness::new(ParityMode::Off);
    let eval_map = Rc::new(RefCell::new(Vec::<(ObjRef, bool, usize)>::new()));
    h.register_custom_eval(eval_map.clone());
    let ev_pause = h.vm.instantiate(h.custom_eval_c, "EvPause").unwrap();
    eval_map.borrow_mut().push((ev_pause, true, 0));

    let speed_attr = h.make_pawn_attr("Attr_Speed", "MoveSpeed", false);
    let ok_eff = h.make_effect_data(Some(speed_attr), 2, 1, false, 1, 1, 20.0, 0.0);
    let unread_allies_eff = h.make_effect_data(Some(speed_attr), 2, 2, false, 1, 1, 5.0, 0.0); // TARGET_Allies

    let def = h.make_skill_def("Def_Staged");
    h.set(def, "DurationType", Value::Byte(1)); // SDT_Timed
    h.set(def, "bDoNotShiftPastCurrentTime", Value::Bool(true));
    h.set(def, "SkillEffectDefinitions", Value::array(vec![ok_eff]));
    // Constraint while active that will demand Active -> Paused once ev_pause flips false.
    let c_pause = h.make_constraint(Some(ev_pause), vec![], false, true, false, SkillState::Paused);
    h.set(def, "SkillConstraints", Value::array(vec![c_pause]));

    let skill = h.make_skill("Skill_Staged", def, 1);
    assert!(skill_activate(&mut h.vm, skill).unwrap());
    assert_eq!(h.get(skill, "SkillState"), Value::Byte(SkillState::Active.byte()));
    assert_eq!(h.get(h.pawn, "MoveSpeed"), Value::Float(120.0));

    // Inject an unsupported second row (TARGET_Allies) AND set StartTime > now so Step 3 wants to shift StartTime,
    // AND flip ev_pause = false so Step 4 wants to dispatch Pause (Active -> Paused)!
    let mut applied_bad = h
        .vm
        .space
        .classes
        .struct_layout(h.applied_effect_s)
        .unwrap()
        .zero()
        .as_struct()
        .unwrap()
        .clone();
    applied_bad.fields[0] = unread_allies_eff;
    let mut rows = h.get(skill, "SkillEffects").elements().unwrap().to_vec();
    rows.push(Value::Struct(Rc::new(applied_bad)));
    h.set(skill, "SkillEffects", Value::array(rows));
    h.set(skill, "StartTime", Value::Float(50.0)); // > now (10.0) with bDoNotShiftPastCurrentTime = true
    eval_map.borrow_mut()[0].1 = false; // triggers Active -> Paused

    let writes_before = h.vm.space.heap.committed_writes();
    let err = skill_refresh(&mut h.vm, skill).unwrap_err();
    match err {
        VmError::NotYet(ref n) => {
            assert_eq!(n.missing, Missing::NotRead);
            assert!(
                !n.what.starts_with(PARTIAL_WRITES_PREFIX),
                "preflight refusal must not carry PARTIAL_WRITES_PREFIX: {n}"
            );
        }
        other => panic!("expected NotRead, got {other:?}"),
    }
    assert_eq!(h.vm.space.heap.committed_writes(), writes_before, "Refresh must make 0 writes on preflight refusal");
    assert_eq!(h.get(skill, "SkillState"), Value::Byte(SkillState::Active.byte()), "SkillState must remain Active");
    assert_eq!(h.get(skill, "StartTime"), Value::Float(50.0), "StartTime must remain unshifted");
    assert_eq!(h.get(skill, "bWantsToDeactivate"), Value::Bool(false));
    assert_eq!(h.get(h.pawn, "MoveSpeed"), Value::Float(120.0), "attached modifier stack must stay intact");
}

/// Finding 2 [HIGH]: Refresh must evaluate initialization terms against the post-removal attribute state so an
/// effect reading an attribute modified by the skill itself does not see the stale modified value.
#[test]
fn r1_refresh_evaluates_initialization_terms_against_post_removal_attribute_state() {
    let mut h = Harness::new(ParityMode::Off);
    let speed_attr = h.make_pawn_attr("Attr_Speed", "MoveSpeed", false);

    // Build an effect whose BaseModifierValue reads Pawn.MoveSpeed * 0.5 (BaseValueAttribute = speed_attr).
    let init_layout = h.vm.space.classes.struct_layout(h.init_data_s).unwrap();
    let mut base_init = init_layout.zero().as_struct().unwrap().clone();
    base_init.fields[0] = Value::Float(0.0); // BaseValueConstant
    base_init.fields[1] = Value::Object(Some(speed_attr)); // BaseValueAttribute
    base_init.fields[3] = Value::Float(0.5); // BaseValueScaleConstant
    let mut per_init = init_layout.zero().as_struct().unwrap().clone();
    per_init.fields[3] = Value::Float(1.0);

    let none_name = h.vm.space.names.intern("None");
    let eff_layout = h.vm.space.classes.struct_layout(h.skill_effect_data_s).unwrap();
    let mut eff = eff_layout.zero().as_struct().unwrap().clone();
    eff.fields[0] = Value::Object(Some(speed_attr)); // AttributeToModify = MoveSpeed
    eff.fields[1] = Value::Byte(2); // PostAdd
    eff.fields[2] = Value::Byte(1); // TARGET_Self
    eff.fields[6] = Value::Int(1); // GradeToStartApplyingEffect
    eff.fields[7] = Value::Int(1); // PerGradeUpgradeInterval
    eff.fields[8] = Value::Struct(Rc::new(base_init));
    eff.fields[9] = Value::Struct(Rc::new(per_init));

    let def = h.make_skill_def("Def_SelfDep");
    h.set(def, "EffectSourceInstanceDataName", Value::Name(none_name));
    h.set(def, "SkillEffectDefinitions", Value::array(vec![Value::Struct(Rc::new(eff))]));

    let skill = h.make_skill("Skill_SelfDep", def, 1);
    assert!(skill_activate(&mut h.vm, skill).unwrap());
    // Initial activation: MoveSpeed was 100 -> modifier = 100 * 0.5 = 50 -> MoveSpeed = 150.
    let m0 = modifier_of_effect(&h, skill, 0);
    assert_eq!(h.get(m0, "Value"), Value::Float(50.0));
    assert_eq!(h.get(h.pawn, "MoveSpeed"), Value::Float(150.0));

    // ForceRefresh while Active: Step 5.1 removes the +50 modifier (MoveSpeed -> 100), so Step 5.2-5.3 sees 100
    // (NOT stale 150!), keeping modifier = 50 and MoveSpeed = 150 (NOT 75 / 175!).
    skill_force_refresh(&mut h.vm, skill).unwrap();
    assert_eq!(h.get(m0, "Value"), Value::Float(50.0), "must evaluate against post-removal MoveSpeed=100");
    assert_eq!(h.get(h.pawn, "MoveSpeed"), Value::Float(150.0));

    // Now raise MoveSpeedBaseValue to 200 (active MoveSpeed becomes 250 with the old +50 modifier).
    h.set(h.pawn, "MoveSpeedBaseValue", Value::Float(200.0));
    h.set(h.pawn, "MoveSpeed", Value::Float(250.0));
    skill_force_refresh(&mut h.vm, skill).unwrap();
    // Post-removal MoveSpeed is 200 -> 200 * 0.5 = 100 -> final MoveSpeed = 300 (NOT stale 250 * 0.5 = 125 -> 325!).
    assert_eq!(h.get(m0, "Value"), Value::Float(100.0));
    assert_eq!(h.get(h.pawn, "MoveSpeed"), Value::Float(300.0));
}

/// Finding 3 [HIGH] + Sol r2 Finding 3 [HIGH]: Real synthetic UPK UnrealScript `WillowGame.Skill.Activate` and
/// `WillowGame.Skill.Deactivate` using the real `ow_behavior::kernel::natives::Pack` and reflected
/// `GearboxFramework.BehaviorKernel.BehaviorConsumerHandle { int PID }`:
/// 1. Script constraint early return (`false`) remains authoritative before rejecting presentation or provider work.
/// 2. Disabled `HeadlessPresentation` refuses `NotPorted` BEFORE script writes or consumer registration.
/// 3. Unsupported `BehaviorProviderDefinition` refuses BEFORE `RegisterBehaviorConsumer` (zero leaked consumer handles),
///    so fixing the provider and retrying `Skill.Activate` succeeds without duplicate registration.
/// 4. Success registers a real `BehaviorConsumerHandle { PID: 0 }`, initializes the real provider on PID 0, invokes
///    `OnSkillStateChanged(self, true)`, and logs headless presentation lines.
/// 5. `Skill.Deactivate` invokes `OnSkillStateChanged(self, false)`, logs vision removal, and unregisters the consumer
///    via real `ForceUnregisterBehaviorConsumer(out ConsumerHandle)` (writing `PID = -1`).
/// 6. Strict `BehaviorProviderDefinition` refuses `LayerAbsent` when `BehaviorKernel` pack is absent.
#[test]
fn r1_script_activate_and_deactivate_entry_points_preflight_delegate_and_behavior_kernel() {
    use ow_defs::identity::IdentityPolicy;
    use ow_object::value::DelegateValue;
    use ow_package::testkit::Export;
    use ow_package::testkit::reflect::{toy_array_of, toy_struct};
    use ow_package::testkit::script::{Asm, CPF_OUT, FunctionSpec, Param, ScriptToy};

    const NATIVE: u32 = 0x400 | 0x20000;
    const STATIC: u32 = 0x2000;
    const SCRIPT: u32 = 0x1 | 0x2 | 0x20000;
    const DELEGATE: u32 = 0x0010_0000 | SCRIPT;

    let add_enum = |t: &mut ScriptToy, owner: i32, name: &str, values: &[&str]| -> i32 {
        let mut payload = Vec::new();
        payload.extend_from_slice(&0i32.to_le_bytes());
        payload.extend_from_slice(&t.none);
        payload.extend_from_slice(&0i32.to_le_bytes());
        payload.extend_from_slice(&(values.len() as i32).to_le_bytes());
        for v in values {
            payload.extend_from_slice(&t.p.fname(v, 0));
        }
        let mut e = Export::new(t.import("Enum"), name, payload);
        e.outer = owner;
        t.p.add_export_with(e)
    };

    // --- 1. Build GearboxFramework.upk (BehaviorKernel, BehaviorConsumerHandle, BehaviorProviderDefinition, enums) ---
    let mut gf = ScriptToy::with_imports(&[
        "Class",
        "Function",
        "ScriptStruct",
        "Enum",
        "ObjectProperty",
        "ByteProperty",
        "BoolProperty",
        "IntProperty",
        "NameProperty",
        "ArrayProperty",
        "StructProperty",
    ]);
    let gf_obj = gf.class("Object", 0);
    let gf_bk = gf.class("BehaviorKernel", gf_obj);
    let gf_handle_s = toy_struct(&mut gf, gf_bk, "BehaviorConsumerHandle", None);
    let _p_pid = gf.prop("Int", gf_handle_s, "PID", 0, 0);
    let gf_obj_param = |name: &str| Param {
        type_ref: gf_obj,
        ..Param::new("Object", name)
    };
    let gf_handle_param = |name: &str, out: bool| Param {
        type_ref: gf_handle_s,
        flags: if out { CPF_OUT } else { 0 },
        ..Param::new("Struct", name)
    };
    gf.function(
        gf_bk,
        "RegisterBehaviorConsumer",
        &[gf_obj_param("Consumer")],
        Some(("Struct", gf_handle_s)),
        &[],
        &FunctionSpec::new(NATIVE | STATIC, "RegisterBehaviorConsumer"),
        |_| None,
    );
    gf.function(
        gf_bk,
        "IntializeBehaviorProviderForConsumer",
        &[gf_handle_param("ConsumerHandle", false), gf_obj_param("ProviderDefinition")],
        None,
        &[],
        &FunctionSpec::new(NATIVE | STATIC, "IntializeBehaviorProviderForConsumer"),
        |_| None,
    );
    gf.function(
        gf_bk,
        "BeginNondeterministicProviderRegistration",
        &[gf_handle_param("ConsumerHandle", true)],
        None,
        &[],
        &FunctionSpec::new(NATIVE | STATIC, "BeginNondeterministicProviderRegistration"),
        |_| None,
    );
    gf.function(
        gf_bk,
        "ForceUnregisterBehaviorConsumer",
        &[gf_handle_param("ConsumerHandle", true)],
        None,
        &[],
        &FunctionSpec::new(NATIVE | STATIC, "ForceUnregisterBehaviorConsumer"),
        |_| None,
    );

    let gf_bpd = gf.class("BehaviorProviderDefinition", gf_obj);
    let _e_vtype = add_enum(
        &mut gf,
        gf_bpd,
        "EBehaviorVariableType",
        &["BVAR_None", "BVAR_Bool", "BVAR_Int", "BVAR_Float", "BVAR_Object"],
    );
    let _e_ltype = add_enum(
        &mut gf,
        gf_bpd,
        "EBehaviorVariableLinkType",
        &["BVARLINK_Input", "BVARLINK_Output"],
    );
    let seq_s = toy_struct(&mut gf, gf_bpd, "BehaviorSequenceData", None);
    let _ = gf.prop("Name", seq_s, "BehaviorSequenceName", 0, 0);
    let _ = gf.prop("Bool", seq_s, "bEnabledOnSpawn", 0, 0);
    let _ = gf.prop("Object", seq_s, "CustomEnableCondition", 0, gf_obj);
    let _ = toy_array_of(&mut gf, seq_s, "EventData2", "Struct", gf_handle_s);
    let _ = toy_array_of(&mut gf, seq_s, "BehaviorData2", "Struct", gf_handle_s);
    let _ = toy_array_of(&mut gf, seq_s, "ConsolidatedOutputLinkData", "Struct", gf_handle_s);
    let _ = toy_array_of(&mut gf, seq_s, "VariableData", "Struct", gf_handle_s);
    let _ = toy_array_of(&mut gf, seq_s, "ConsolidatedVariableLinkData", "Struct", gf_handle_s);
    let _ = toy_array_of(&mut gf, seq_s, "ConsolidatedLinkedVariables", "Int", 0);
    let _ = toy_array_of(&mut gf, gf_bpd, "BehaviorSequences", "Struct", seq_s);

    // Export a real package-backed BehaviorProviderDefinition (`GearboxFramework.Skill_BPD`) so `provider::decode`
    // accepts it as a genuine definition-store export (with empty untagged value block tail).
    let mut bpd_payload = Vec::new();
    bpd_payload.extend_from_slice(&0i32.to_le_bytes()); // NetIndex
    bpd_payload.extend_from_slice(&gf.none); // empty property tag list ("None")
    let _gf_bpd_export = gf.p.add_export_with(Export::new(gf_bpd, "Skill_BPD", bpd_payload));

    // Unsupported CustomEnableCondition class (not BehaviorSequenceEnableByMission -> pass2::plan refuses NotRead).
    let _gf_bad_cond = gf.class("ToyUnsupportedEnableCondition", gf_obj);

    // ExpressionEvaluator base class for constraint early-return test.
    let gf_eval = gf.class("ExpressionEvaluator", gf_obj);
    gf.function(
        gf_eval,
        "Evaluate",
        &[gf_obj_param("ContextSource")],
        Some(("Bool", 0)),
        &[],
        &FunctionSpec::new(NATIVE, "Evaluate"),
        |_| None,
    );
    let gf_bytes = gf.build();

    // --- 2. Build WillowGame.upk importing GearboxFramework.BehaviorKernel + BehaviorConsumerHandle ---
    let mut t = ScriptToy::with_imports(&[
        "Class",
        "Function",
        "ScriptStruct",
        "ObjectProperty",
        "ByteProperty",
        "BoolProperty",
        "IntProperty",
        "StrProperty",
        "ArrayProperty",
        "StructProperty",
        "DelegateProperty",
    ]);
    let gf_pkg = t.p.add_import("Core", "Package", 0, "GearboxFramework");
    let object = t.p.add_import("Core", "Class", gf_pkg, "Object");
    let imp_bk = t.p.add_import("Core", "Class", gf_pkg, "BehaviorKernel");
    let imp_handle_s = t.p.add_import("Core", "ScriptStruct", imp_bk, "BehaviorConsumerHandle");
    let imp_bk_reg = t.p.add_import("Core", "Function", imp_bk, "RegisterBehaviorConsumer");
    let imp_bk_init = t.p.add_import("Core", "Function", imp_bk, "IntializeBehaviorProviderForConsumer");
    let imp_bk_begin = t.p.add_import("Core", "Function", imp_bk, "BeginNondeterministicProviderRegistration");
    let imp_bk_unreg = t.p.add_import("Core", "Function", imp_bk, "ForceUnregisterBehaviorConsumer");

    let wpc = t.class("WillowPlayerController", object);
    let f_console = t
        .function(
            wpc,
            "ClientConsoleCommand",
            &[Param::new("Str", "Command")],
            None,
            &[],
            &FunctionSpec::new(NATIVE, "ClientConsoleCommand"),
            |_| None,
        )
        .function;

    let obj_param = |name: &str| Param {
        type_ref: object,
        ..Param::new("Object", name)
    };

    // Cooked SkillDefinition.SkillActionData & SkillConstraintData
    let skill_def = t.class("SkillDefinition", object);
    let action_data_s = toy_struct(&mut t, skill_def, "SkillActionData", None);
    let _p_cmd = t.prop("Str", action_data_s, "ClientConsoleCommand", 0, 0);
    let constraint_s = toy_struct(&mut t, skill_def, "SkillConstraintData", None);
    let _ = t.prop("Bool", constraint_s, "bApplyConstraintOnActivatation", 0, 0);
    let _ = t.prop("Bool", constraint_s, "bApplyConstraintWhileActive", 0, 0);
    let _ = t.prop("Bool", constraint_s, "bApplyConstraintWhilePaused", 0, 0);
    let _ = t.prop("Object", constraint_s, "Evaluator", 0, object);
    let _ = toy_array_of(&mut t, constraint_s, "EvaluatorDefinitions", "Object", object);
    let _ = t.prop("Byte", constraint_s, "OnFailure", 0, 0);

    let p_bpd = t.prop("Object", skill_def, "BehaviorProviderDefinition", 0, object);
    let _p_vision = t.prop("Object", skill_def, "SkillVisionModeCoordinatedEffect", 0, object);
    let _p_act_actions = toy_array_of(&mut t, skill_def, "SkillActivationActions", "Struct", action_data_s);
    let _p_deact_actions = toy_array_of(&mut t, skill_def, "SkillDeactivationActions", "Struct", action_data_s);
    let _p_constraints = toy_array_of(&mut t, skill_def, "SkillConstraints", "Struct", constraint_s);

    let skill = t.class("Skill", object);
    let p_def = t.prop("Object", skill, "Definition", 0, skill_def);
    let p_inst = t.prop("Object", skill, "SkillInstigator", 0, object);
    let p_state = t.prop("Byte", skill, "SkillState", 0, 0);
    let p_handle = t.prop("Struct", skill, "ConsumerHandle", 0, imp_handle_s);
    let _p_effects = toy_array_of(&mut t, skill, "SkillEffects", "Struct", action_data_s);
    let f_calc_state = t
        .function(
            skill,
            "CalculateStateBasedOnConstraints",
            &[Param::new("Bool", "bActivation")],
            Some(("Byte", 0)),
            &[],
            &FunctionSpec::new(NATIVE, "CalculateStateBasedOnConstraints"),
            |_| None,
        )
        .function;
    let f_on_changed = t
        .function(
            skill,
            "OnSkillStateChanged",
            &[obj_param("ChangedSkill"), Param::new("Bool", "bActivated")],
            None,
            &[],
            &FunctionSpec::new(DELEGATE, "OnSkillStateChanged"),
            |_| {
                let mut a = Asm::new();
                a.stmt().return_nothing();
                a.end();
                Some(a)
            },
        )
        .function;
    let _p_del = t.prop("Delegate", skill, "__OnSkillStateChanged__Delegate", 0, f_on_changed);
    let f_add_vision = t
        .function(skill, "AddVisionModeForPawns", &[], None, &[], &FunctionSpec::new(NATIVE, "AddVisionModeForPawns"), |_| None)
        .function;
    let f_rem_vision = t
        .function(
            skill,
            "RemoveVisionModeFromPawns",
            &[],
            None,
            &[],
            &FunctionSpec::new(NATIVE, "RemoveVisionModeFromPawns"),
            |_| None,
        )
        .function;

    let listener = t.class("SkillListener", object);
    let _f_cb = t
        .function(
            listener,
            "HandleStateChange",
            &[obj_param("ChangedSkill"), Param::new("Bool", "bActivated")],
            None,
            &[],
            &FunctionSpec::new(NATIVE, "HandleStateChange"),
            |_| None,
        )
        .function;

    let del_prop_fname = t.p.fname("__OnSkillStateChanged__Delegate", 0);

    // Synthetic UnrealScript `WillowGame.Skill.Activate` matching cooked WillowGame.upk:
    //   SkillState = CalculateStateBasedOnConstraints(true);
    //   if (SkillState != 0) {
    //     ConsumerHandle = BehaviorKernel.RegisterBehaviorConsumer(self);
    //     BehaviorKernel.IntializeBehaviorProviderForConsumer(ConsumerHandle, Definition.BehaviorProviderDefinition);
    //     BehaviorKernel.BeginNondeterministicProviderRegistration(ConsumerHandle);
    //     SkillInstigator.ClientConsoleCommand("fov 100");
    //     OnSkillStateChanged(self, true);
    //     AddVisionModeForPawns();
    //     return true;
    //   }
    //   return false;
    t.function(skill, "Activate", &[], Some(("Bool", 0)), &[], &FunctionSpec::new(SCRIPT, "Activate"), |_| {
        let mut a = Asm::new();
        a.stmt().raw(&[0x0F]).instance(p_state).final_function(f_calc_state, |a| {
            a.raw(&[0x27]); // True
        });
        let j_skip = a.stmt().jump_if_not(|a| {
            a.raw(&[0x38, 0x3B]).instance(p_state); // PrimitiveCast ByteToBool(SkillState != 0)
        });
        a.stmt().raw(&[0x0F]).instance(p_handle).class_context(imp_bk, |a| {
            a.final_function(imp_bk_reg, |a| {
                a.self_();
            });
        });
        a.stmt().class_context(imp_bk, |a| {
            a.final_function(imp_bk_init, |a| {
                a.instance(p_handle);
                a.context(|a| { a.instance(p_def); }, |a| { a.instance(p_bpd); });
            });
        });
        a.stmt().class_context(imp_bk, |a| {
            a.final_function(imp_bk_begin, |a| {
                a.instance(p_handle);
            });
        });
        a.stmt().context(
            |a| { a.instance(p_inst); },
            |a| {
                a.final_function(f_console, |a| {
                    a.raw(&[0x1F]).raw(b"fov 100\0");
                });
            },
        );
        a.stmt()
            .raw(&[0x42, 0])
            .reference(f_on_changed)
            .raw(&del_prop_fname)
            .self_()
            .raw(&[0x27, 0x16]);
        a.stmt().final_function(f_add_vision, |_| {});
        a.stmt().raw(&[0x04, 0x27]); // Return(True)
        a.patch(j_skip);
        a.stmt().raw(&[0x04, 0x28]); // Return(False)
        a.end();
        Some(a)
    });

    // Synthetic UnrealScript `WillowGame.Skill.Deactivate`:
    //   SkillState = 0;
    //   SkillInstigator.ClientConsoleCommand("fov 90");
    //   OnSkillStateChanged(self, false);
    //   RemoveVisionModeFromPawns();
    //   BehaviorKernel.ForceUnregisterBehaviorConsumer(ConsumerHandle);
    //   return;
    t.function(skill, "Deactivate", &[], None, &[], &FunctionSpec::new(SCRIPT, "Deactivate"), |_| {
        let mut a = Asm::new();
        a.stmt().raw(&[0x0F]).instance(p_state).byte_const(0);
        a.stmt().context(
            |a| { a.instance(p_inst); },
            |a| {
                a.final_function(f_console, |a| {
                    a.raw(&[0x1F]).raw(b"fov 90\0");
                });
            },
        );
        a.stmt()
            .raw(&[0x42, 0])
            .reference(f_on_changed)
            .raw(&del_prop_fname)
            .self_()
            .raw(&[0x28, 0x16]);
        a.stmt().final_function(f_rem_vision, |_| {});
        a.stmt().class_context(imp_bk, |a| {
            a.final_function(imp_bk_unreg, |a| {
                a.instance(p_handle);
            });
        });
        a.stmt().return_nothing();
        a.end();
        Some(a)
    });

    let wg_bytes = t.build();
    let dir = std::env::temp_dir().join(format!("ow_r2_skill_script_bk_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("GearboxFramework.upk"), &gf_bytes).unwrap();
    std::fs::write(dir.join("WillowGame.upk"), &wg_bytes).unwrap();

    // Helper: fresh VM backed by real GearboxFramework.upk + WillowGame.upk; optionally installs real ow-behavior Pack!
    let setup = |with_real_bk: bool, eval_result: Rc<std::cell::Cell<bool>>| {
        let defs = DefStore::open(dir.clone(), IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
        let mut vm = Vm::new(
            ObjectSpace::new(),
            defs,
            Rc::new(AttributeSystem::standard().unwrap()),
            ParityMode::Off,
        );
        ow_vm::natives_core::Pack.register(&mut vm).unwrap();
        let events = Rc::new(RefCell::new(Vec::<String>::new()));
        let _ = vm.find_class("GearboxFramework.BehaviorKernel").unwrap();
        let _ = vm.find_class("GearboxFramework.BehaviorProviderDefinition").unwrap();
        let _ = vm.find_class("GearboxFramework.ToyUnsupportedEnableCondition").unwrap();
        let _ = vm.find_class("GearboxFramework.ExpressionEvaluator").unwrap();
        let _ = vm.find_class("WillowGame.Skill").unwrap();
        let _ = vm.find_class("WillowGame.SkillDefinition").unwrap();
        let _ = vm.find_class("WillowGame.WillowPlayerController").unwrap();
        let _ = vm.find_class("WillowGame.SkillListener").unwrap();

        if with_real_bk {
            ow_behavior::kernel::natives::Pack.register(&mut vm).unwrap();
        }
        {
            let ev = events.clone();
            ow_combat::hit::bind_fn(&mut vm, "WillowGame.SkillListener.HandleStateChange", move |c| {
                let activated = matches!(c.arg(1)?, Value::Bool(true));
                ev.borrow_mut().push(format!("delegate:{activated}"));
                Ok(Value::None)
            })
            .unwrap();
        }
        {
            let flag = eval_result.clone();
            ow_combat::hit::bind_fn(&mut vm, "GearboxFramework.ExpressionEvaluator.Evaluate", move |_| {
                Ok(Value::Bool(flag.get()))
            })
            .unwrap();
        }
        if with_real_bk {
            Pack.register(&mut vm).unwrap();
        } else {
            ow_combat::hit::bind_fn(&mut vm, "WillowGame.Skill.CalculateStateBasedOnConstraints", |c| {
                calculate_state_off(c)
            })
            .unwrap();
            register(&mut vm).unwrap();
        }
        (vm, events)
    };

    let set = |vm: &mut Vm, o: ObjRef, name: &str, v: Value| {
        let c = vm.space.heap.get(o).unwrap().class;
        let p = vm.space.prop(c, name).unwrap();
        vm.space.write(o, PropAddr::scalar(p), v).unwrap();
    };
    let get = |vm: &Vm, o: ObjRef, name: &str| {
        let c = vm.space.heap.get(o).unwrap().class;
        let p = vm.space.prop(c, name).unwrap();
        vm.space.read(o, PropAddr::scalar(p)).unwrap().clone()
    };
    let make_invalid_handle = |vm: &Vm| -> Value {
        let sid = vm
            .space
            .classes
            .struct_by_path("GearboxFramework.BehaviorKernel.BehaviorConsumerHandle")
            .unwrap();
        let mut sv = vm.space.classes.struct_layout(sid).unwrap().zero().as_struct().unwrap().clone();
        sv.fields[0] = Value::Int(-1);
        Value::Struct(Rc::new(sv))
    };

    let eval_pass = Rc::new(std::cell::Cell::new(false));
    let (mut vm, events) = setup(true, eval_pass.clone());
    let skill_c = vm.find_class("WillowGame.Skill").unwrap();
    let def_c = vm.find_class("WillowGame.SkillDefinition").unwrap();
    let wpc_c = vm.find_class("WillowGame.WillowPlayerController").unwrap();
    let obj_c = vm.find_class("GearboxFramework.Object").unwrap();
    let listener_c = vm.find_class("WillowGame.SkillListener").unwrap();
    let _bpd_c = vm.find_class("GearboxFramework.BehaviorProviderDefinition").unwrap();
    let bad_cond_c = vm.find_class("GearboxFramework.ToyUnsupportedEnableCondition").unwrap();
    let eval_c = vm.find_class("GearboxFramework.ExpressionEvaluator").unwrap();

    let pc = vm.instantiate(wpc_c, "PC_0").unwrap();
    let vision = vm.instantiate(obj_c, "Vision_0").unwrap();
    let listener_obj = vm.instantiate(listener_c, "Listener_0").unwrap();
    let def = vm.instantiate(def_c, "Def_Script").unwrap();
    let sk = vm.instantiate(skill_c, "Skill_Script").unwrap();
    let bpd = vm
        .defs
        .find(&mut vm.space, &ObjectPath::parse("GearboxFramework.Skill_BPD").unwrap())
        .unwrap()
        .unwrap();
    let bad_cond = vm.instantiate(bad_cond_c, "BadCond_0").unwrap();
    let evaluator = vm.instantiate(eval_c, "Eval_0").unwrap();

    let set_field = |vm: &Vm, sv: &mut ow_object::value::StructValue, name: &str, v: Value| {
        let layout = vm.space.classes.struct_layout(sv.ty).unwrap();
        let nid = vm.space.names.find(name).unwrap();
        let (idx, _) = layout.field(nid).unwrap();
        sv.fields[idx as usize] = v;
    };

    // Build a BehaviorSequenceData entry with CustomEnableCondition = bad_cond (refuses NotRead in pass2::plan).
    let seq_sid = vm
        .space
        .classes
        .struct_by_path("GearboxFramework.BehaviorProviderDefinition.BehaviorSequenceData")
        .unwrap();
    let seq_name = vm.space.names.intern("MainSeq");
    let mut seq_bad = vm.space.classes.struct_layout(seq_sid).unwrap().zero().as_struct().unwrap().clone();
    set_field(&vm, &mut seq_bad, "BehaviorSequenceName", Value::Name(seq_name));
    set_field(&vm, &mut seq_bad, "bEnabledOnSpawn", Value::Bool(false));
    set_field(&vm, &mut seq_bad, "CustomEnableCondition", Value::Object(Some(bad_cond)));
    set(&mut vm, bpd, "BehaviorSequences", Value::array(vec![Value::Struct(Rc::new(seq_bad))]));

    // Build SkillConstraintData (OnActivatation = true, Evaluator = evaluator, OnFailure = Deactivated = 0).
    let con_sid = vm
        .space
        .classes
        .struct_by_path("WillowGame.SkillDefinition.SkillConstraintData")
        .unwrap();
    let mut con = vm.space.classes.struct_layout(con_sid).unwrap().zero().as_struct().unwrap().clone();
    set_field(&vm, &mut con, "bApplyConstraintOnActivatation", Value::Bool(true));
    set_field(&vm, &mut con, "Evaluator", Value::Object(Some(evaluator)));
    set_field(&vm, &mut con, "OnFailure", Value::Byte(0));

    // Build cooked SkillActionData struct elements.
    let action_sid = vm.space.classes.struct_by_path("WillowGame.SkillDefinition.SkillActionData").unwrap();
    let mut act_entry = vm.space.classes.struct_layout(action_sid).unwrap().zero().as_struct().unwrap().clone();
    set_field(&vm, &mut act_entry, "ClientConsoleCommand", Value::Str("fov 100".into()));
    let mut deact_entry = vm.space.classes.struct_layout(action_sid).unwrap().zero().as_struct().unwrap().clone();
    set_field(&vm, &mut deact_entry, "ClientConsoleCommand", Value::Str("fov 90".into()));

    set(&mut vm, def, "BehaviorProviderDefinition", Value::Object(Some(bpd)));
    set(&mut vm, def, "SkillVisionModeCoordinatedEffect", Value::Object(Some(vision)));
    set(&mut vm, def, "SkillActivationActions", Value::array(vec![Value::Struct(Rc::new(act_entry))]));
    set(&mut vm, def, "SkillDeactivationActions", Value::array(vec![Value::Struct(Rc::new(deact_entry))]));
    set(&mut vm, def, "SkillConstraints", Value::array(vec![Value::Struct(Rc::new(con))]));
    set(&mut vm, sk, "Definition", Value::Object(Some(def)));
    set(&mut vm, sk, "SkillInstigator", Value::Object(Some(pc)));
    let inv_handle = make_invalid_handle(&vm);
    set(&mut vm, sk, "ConsumerHandle", inv_handle);
    let cb_name = vm.space.names.intern("HandleStateChange");
    set(
        &mut vm,
        sk,
        "__OnSkillStateChanged__Delegate",
        Value::Delegate(Some(DelegateValue {
            object: Some(listener_obj),
            function: cb_name,
        })),
    );

    let f_activate = vm.find_function(SKILL_ACTIVATE).unwrap();
    let f_deactivate = vm.find_function(SKILL_DEACTIVATE).unwrap();

    // 1. Constraint fails (eval_pass == false): script's early `return false` is authoritative BEFORE rejecting
    //    presentation (HeadlessPresentation OFF) OR unsupported BehaviorProviderDefinition!
    assert_eq!(vm.call(f_activate, Some(sk), vec![]).unwrap().ret, Value::Bool(false));
    assert_eq!(get(&vm, sk, "SkillState"), Value::Byte(0));
    assert_eq!(ow_behavior::kernel::natives::consumer_pid(&vm, &get(&vm, sk, "ConsumerHandle")), Some(-1));
    assert_eq!(ow_behavior::kernel::natives::process_of(&vm, sk).unwrap(), None);
    assert!(events.borrow().is_empty());

    // 2. Constraint passes, provider invalid -> refuses provider BEFORE consumer registration (0 writes, no leaked handle!).
    eval_pass.set(true);
    let w0 = vm.space.heap.committed_writes();
    let prov_err = vm.call(f_activate, Some(sk), vec![]).unwrap_err();
    assert!(matches!(prov_err, VmError::NotYet(ref n) if n.missing == Missing::NotRead), "got {prov_err:?}");
    assert_eq!(vm.space.heap.committed_writes(), w0, "provider preflight refusal must make 0 writes");
    assert_eq!(
        ow_behavior::kernel::natives::process_of(&vm, sk).unwrap(),
        None,
        "must not leak consumer handle on provider refusal"
    );
    assert_eq!(ow_behavior::kernel::natives::consumer_pid(&vm, &get(&vm, sk, "ConsumerHandle")), Some(-1));

    // 3. Fix provider (clear CustomEnableCondition -> valid supported non-None BehaviorProviderDefinition with 1 sequence),
    //    still HeadlessPresentation OFF -> refuses NotPorted BEFORE mutation or consumer registration!
    let mut seq_ok = vm.space.classes.struct_layout(seq_sid).unwrap().zero().as_struct().unwrap().clone();
    set_field(&vm, &mut seq_ok, "BehaviorSequenceName", Value::Name(seq_name));
    set_field(&vm, &mut seq_ok, "bEnabledOnSpawn", Value::Bool(false));
    set_field(&vm, &mut seq_ok, "CustomEnableCondition", Value::Object(None));
    set(&mut vm, bpd, "BehaviorSequences", Value::array(vec![Value::Struct(Rc::new(seq_ok))]));

    let w1 = vm.space.heap.committed_writes();
    let pres_err = vm.call(f_activate, Some(sk), vec![]).unwrap_err();
    assert!(matches!(pres_err, VmError::NotYet(ref n) if n.missing == Missing::NotPorted), "got {pres_err:?}");
    assert_eq!(vm.space.heap.committed_writes(), w1, "disabled presentation must make 0 writes");
    assert_eq!(ow_behavior::kernel::natives::process_of(&vm, sk).unwrap(), None);
    assert!(events.borrow().is_empty());

    // 4. Enable HeadlessPresentation -> RETRY vm.call(Skill.Activate) succeeds cleanly (no duplicate registration!),
    //    registers real BehaviorConsumerHandle { PID: 0 } and initializes the real provider on PID 0!
    enable_headless_presentation(&mut vm).unwrap();
    assert_eq!(vm.call(f_activate, Some(sk), vec![]).unwrap().ret, Value::Bool(true));
    assert_eq!(get(&vm, sk, "SkillState"), Value::Byte(1));
    assert_eq!(
        ow_behavior::kernel::natives::consumer_pid(&vm, &get(&vm, sk, "ConsumerHandle")),
        Some(0),
        "ConsumerHandle must be a real reflected BehaviorConsumerHandle with PID 0"
    );
    assert_eq!(ow_behavior::kernel::natives::process_of(&vm, sk).unwrap(), Some(0));
    assert_eq!(
        ow_behavior::kernel::natives::provider_paths(&vm, 0).unwrap().unwrap().len(),
        1,
        "real BehaviorProviderDefinition must be initialized on PID 0"
    );
    assert_eq!(events.borrow().as_slice(), &["delegate:true"]);
    assert!(vm.log.iter().any(|l| l == CLIENT_CONSOLE_COMMAND_HEADLESS_LINE));
    assert!(vm.log.iter().any(|l| l == ADD_VISION_MODE_HEADLESS_LINE));

    // 5. Teardown via vm.call(Skill.Deactivate): real ForceUnregisterBehaviorConsumer releases PID 0 & writes PID = -1!
    events.borrow_mut().clear();
    vm.call(f_deactivate, Some(sk), vec![]).unwrap();
    assert_eq!(get(&vm, sk, "SkillState"), Value::Byte(0));
    assert_eq!(events.borrow().as_slice(), &["delegate:false"]);
    assert_eq!(ow_behavior::kernel::natives::process_of(&vm, sk).unwrap(), None);
    assert_eq!(
        ow_behavior::kernel::natives::consumer_pid(&vm, &get(&vm, sk, "ConsumerHandle")),
        Some(-1),
        "ForceUnregisterBehaviorConsumer out handle must reset PID to -1"
    );
    assert!(vm.log.iter().any(|l| l == REMOVE_VISION_MODE_HEADLESS_LINE));

    // 6. Without BehaviorKernel pack: constraint failure still returns false; passing constraint with BPD != None refuses LayerAbsent!
    let eval_flag_no_bk = Rc::new(std::cell::Cell::new(false));
    let (mut vm_nobk, _) = setup(false, eval_flag_no_bk.clone());
    enable_headless_presentation(&mut vm_nobk).unwrap();
    let sk_nb_c = vm_nobk.find_class("WillowGame.Skill").unwrap();
    let def_nb_c = vm_nobk.find_class("WillowGame.SkillDefinition").unwrap();
    let bpd_nb_c = vm_nobk.find_class("GearboxFramework.BehaviorProviderDefinition").unwrap();
    let eval_nb_c = vm_nobk.find_class("GearboxFramework.ExpressionEvaluator").unwrap();
    let sk_nb = vm_nobk.instantiate(sk_nb_c, "Sk_NoBK").unwrap();
    let def_nb = vm_nobk.instantiate(def_nb_c, "Def_NoBK").unwrap();
    let bpd_nb = vm_nobk.instantiate(bpd_nb_c, "BPD_NoBK").unwrap();
    let eval_nb = vm_nobk.instantiate(eval_nb_c, "Eval_NoBK").unwrap();
    let con_sid_nb = vm_nobk.space.classes.struct_by_path("WillowGame.SkillDefinition.SkillConstraintData").unwrap();
    let mut con_nb = vm_nobk.space.classes.struct_layout(con_sid_nb).unwrap().zero().as_struct().unwrap().clone();
    set_field(&vm_nobk, &mut con_nb, "bApplyConstraintOnActivatation", Value::Bool(true));
    set_field(&vm_nobk, &mut con_nb, "Evaluator", Value::Object(Some(eval_nb)));
    set_field(&vm_nobk, &mut con_nb, "OnFailure", Value::Byte(0));
    set(&mut vm_nobk, def_nb, "BehaviorProviderDefinition", Value::Object(Some(bpd_nb)));
    set(&mut vm_nobk, def_nb, "SkillConstraints", Value::array(vec![Value::Struct(Rc::new(con_nb))]));
    set(&mut vm_nobk, sk_nb, "Definition", Value::Object(Some(def_nb)));
    let f_act_nb = vm_nobk.find_function(SKILL_ACTIVATE).unwrap();
    assert_eq!(vm_nobk.call(f_act_nb, Some(sk_nb), vec![]).unwrap().ret, Value::Bool(false));
    eval_flag_no_bk.set(true);
    let w_nb = vm_nobk.space.heap.committed_writes();
    let nb_err = vm_nobk.call(f_act_nb, Some(sk_nb), vec![]).unwrap_err();
    assert!(matches!(nb_err, VmError::NotYet(ref n) if matches!(n.missing, Missing::LayerAbsent(_))), "got {nb_err:?}");
    assert_eq!(vm_nobk.space.heap.committed_writes(), w_nb);

    // 7. HeadlessPresentation OFF on an Active skill: vm.call(Skill.Deactivate) refuses NotPorted BEFORE mutating!
    let (mut vm2, events2) = setup(true, Rc::new(std::cell::Cell::new(true)));
    let pc2_c = vm2.find_class("WillowGame.WillowPlayerController").unwrap();
    let obj2_c = vm2.find_class("GearboxFramework.Object").unwrap();
    let def2_c = vm2.find_class("WillowGame.SkillDefinition").unwrap();
    let sk2_c = vm2.find_class("WillowGame.Skill").unwrap();
    let pc2 = vm2.instantiate(pc2_c, "PC_2").unwrap();
    let vision2 = vm2.instantiate(obj2_c, "Vision_2").unwrap();
    let def2 = vm2.instantiate(def2_c, "Def_2").unwrap();
    let sk2 = vm2.instantiate(sk2_c, "Sk_2").unwrap();
    set(&mut vm2, def2, "SkillVisionModeCoordinatedEffect", Value::Object(Some(vision2)));
    set(&mut vm2, sk2, "Definition", Value::Object(Some(def2)));
    set(&mut vm2, sk2, "SkillInstigator", Value::Object(Some(pc2)));
    set(&mut vm2, sk2, "SkillState", Value::Byte(1));
    let f_deact2 = vm2.find_function(SKILL_DEACTIVATE).unwrap();
    let w_before = vm2.space.heap.committed_writes();
    let err2 = vm2.call(f_deact2, Some(sk2), vec![]).unwrap_err();
    assert!(matches!(err2, VmError::NotYet(ref n) if n.missing == Missing::NotPorted), "got {err2:?}");
    assert_eq!(vm2.space.heap.committed_writes(), w_before, "Deactivate preflight must make 0 writes");
    assert_eq!(get(&vm2, sk2, "SkillState"), Value::Byte(1));
    assert!(events2.borrow().is_empty());

    let _ = std::fs::remove_dir_all(&dir);
}

/// Finding 4 [HIGH]: DeferActivateSkill validates and writes all 5 reflected fields (including delegate) to
/// `DeferredSkillActivationList` so `ow_combat::skill_event::notify_skill_event` observes it immediately.
#[test]
fn r1_defer_activate_skill_writes_reflected_list_with_delegate_and_integrates_with_skill_event() {
    use ow_object::value::DelegateValue;

    let mut h = Harness::new(ParityMode::Off);
    let def = h.make_skill_def("Def_Defer");
    let extra = h.vm.instantiate(h.wpc_c, "ExtraPC").unwrap();
    let cb_name = h.vm.space.names.intern("ActionSkillCallback");
    let del = Value::Delegate(Some(DelegateValue {
        object: Some(h.controller),
        function: cb_name,
    }));

    // Unsupported delegate argument kind -> Script error BEFORE enqueueing (list stays empty).
    let w0 = h.vm.space.heap.committed_writes();
    let bad_err = h
        .vm
        .call(
            h.f_mgr_defer,
            Some(h.manager),
            vec![
                Value::Object(Some(h.controller)),
                Value::Object(Some(def)),
                Value::Object(Some(extra)),
                Value::Int(4),
                Value::Int(999),
            ],
        )
        .unwrap_err();
    assert!(matches!(bad_err, VmError::Script { .. }), "got {bad_err:?}");
    assert_eq!(h.vm.space.heap.committed_writes(), w0);
    assert!(h.get(h.manager, "DeferredSkillActivationList").elements().unwrap().is_empty());

    // Valid call writes all 5 reflected fields into DeferredSkillActivationList and returns index 0.
    let idx = h
        .vm
        .call(
            h.f_mgr_defer,
            Some(h.manager),
            vec![
                Value::Object(Some(h.controller)),
                Value::Object(Some(def)),
                Value::Object(Some(extra)),
                Value::Int(4),
                del.clone(),
            ],
        )
        .unwrap()
        .ret;
    assert_eq!(idx, Value::Int(0));

    let list = h.get(h.manager, "DeferredSkillActivationList");
    let elems = list.elements().unwrap();
    assert_eq!(elems.len(), 1);
    let sv = elems[0].as_struct().unwrap();
    assert_eq!(sv.fields[0], Value::Object(Some(h.controller)));
    assert_eq!(sv.fields[1], Value::Object(Some(def)));
    assert_eq!(sv.fields[2], Value::Object(Some(extra)));
    assert_eq!(sv.fields[3], Value::Int(4));
    assert_eq!(sv.fields[4], del);

    // ow_combat::skill_event::notify_skill_event sees the non-empty reflected DeferredSkillActivationList!
    let ev_err = ow_combat::skill_event::notify_skill_event(&mut h.vm, h.manager, 0, Some(h.controller), false)
        .unwrap_err();
    assert!(
        matches!(
            ev_err,
            VmError::NotYet(ref n)
                if n.missing == Missing::NotPorted
                    && n.what.contains(ow_combat::skill_event::DEFERRED_ACTIVATIONS)
        ),
        "notify_skill_event must observe DeferredSkillActivationList written by DeferActivateSkill, got {ev_err:?}"
    );
}

/// Finding 5 [MED]: CompoundExpressionEvaluator.Evaluate is strictly load-free (cold evaluator or cold child refuses
/// NotRead with 0 loads), uses exact state-aware `find_loaded_method`, and has one single owner (`ow-combat::death`).
#[test]
fn r1_compound_evaluate_is_load_free_state_aware_and_singly_owned() {
    use ow_object::heap::Origin;

    // 1. action_skill::Pack alone does NOT bind CompoundExpressionEvaluator.Evaluate (single owner is ow-combat::death).
    {
        let mut space = ObjectSpace::new();
        let obj_c = reg_class(&mut space, "Core.Object", None, vec![]);
        let o = PropKind::Object { class: obj_c };
        let _comp_c = reg_class(
            &mut space,
            "GearboxFramework.CompoundExpressionEvaluator",
            Some(obj_c),
            vec![
                ("Expression1", o.clone()),
                ("Expression2", o.clone()),
                ("Operator", PropKind::Byte { enum_: None }),
            ],
        );
        let mut vm = Vm::new(
            space,
            DefStore::new_empty(),
            Rc::new(AttributeSystem::standard().unwrap()),
            ParityMode::Off,
        );
        let f_comp = declare_native(&mut vm, COMPOUND_EVALUATE, vec![("Context", o, 0)], Some(PropKind::Bool));
        Pack.register(&mut vm).unwrap();
        assert!(!vm.is_bound(f_comp), "action_skill::Pack must not own CompoundExpressionEvaluator.Evaluate");
        ow_combat::hit::Pack.register(&mut vm).unwrap();
        assert!(vm.is_bound(f_comp), "ow-combat::death is the single owner");
    }

    // 2. Cold/slotless compound evaluator or cold child refuses NotRead with 0 loads.
    let mut h = Harness::new(ParityMode::Off);
    let cold_comp = h
        .vm
        .space
        .alloc_stand_in(h.compound_c, "ColdComp", Origin::Default { class: h.compound_c })
        .unwrap();
    let loads0 = (h.vm.defs.load_transitions(), h.vm.class_code_loads());
    let err = h
        .vm
        .call(h.f_compound_eval, Some(cold_comp), vec![Value::Object(Some(h.controller))])
        .unwrap_err();
    assert!(matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotRead), "got {err:?}");
    assert_eq!((h.vm.defs.load_transitions(), h.vm.class_code_loads()), loads0);

    // 3. State-aware dispatch: child in state "Special" invokes the state's Evaluate via find_loaded_method!
    let stateful_c = reg_class(&mut h.vm.space, "Test.StatefulEval", Some(h.object_c), vec![]);
    let obj_prop = PropKind::Object { class: h.object_c };
    let decl_state = FunctionDecl::native(
        ObjectPath::parse("Test.StatefulEval.Special.Evaluate").unwrap(),
        "StatefulEval.Special.Evaluate(x)",
    )
    .with_owner(stateful_c)
    .with_params(vec![PropertyDecl::new(h.vm.space.names.intern("Context"), obj_prop)])
    .with_result(PropertyDecl::new(h.vm.space.names.intern("ReturnValue"), PropKind::Bool));
    let f_state_eval = h.vm.declare_function(decl_state).unwrap();
    h.vm.declare_method(stateful_c, "Evaluate", Some("Special"), f_state_eval).unwrap();
    h.vm.register_native_for(f_state_eval, Rc::new(|_| Ok(Value::Bool(false)))).unwrap();

    let child = h.vm.instantiate(stateful_c, "StatefulChild").unwrap();
    let state_name = h.vm.space.names.intern("Special");
    h.vm.space.heap.get_mut(child).unwrap().state = Some(state_name);
    let comp = h.vm.instantiate(h.compound_c, "CompStateful").unwrap();
    h.set(comp, "Operator", Value::Byte(1)); // And
    h.set(comp, "Expression1", Value::Object(Some(child)));
    h.set(comp, "Expression2", Value::Object(None));
    assert_eq!(
        h.vm.call(h.f_compound_eval, Some(comp), vec![Value::Object(Some(h.controller))])
            .unwrap()
            .ret,
        Value::Bool(false),
        "state-scoped Evaluate must be dispatched via find_loaded_method"
    );
}

/// Finding 6 [MED]: Constraints return Active on missing Definition or empty SkillConstraints BEFORE reading state or
/// instigator, skip non-applicable rows without parsing unreachable fields, check missing instigator BEFORE
/// dereferencing EvaluatorDefinitions, and short-circuit immediately on Deactivated without parsing later rows.
#[test]
fn r1_constraints_short_circuit_one_row_at_a_time_and_check_instigator_before_cold_eval_def() {
    use ow_object::heap::Origin;

    let mut h = Harness::new(ParityMode::Off);
    let eval_map = Rc::new(RefCell::new(Vec::<(ObjRef, bool, usize)>::new()));
    h.register_custom_eval(eval_map.clone());
    let ev_fail = h.vm.instantiate(h.custom_eval_c, "EvFail").unwrap();
    eval_map.borrow_mut().push((ev_fail, false, 0));

    // 1. Missing Definition or empty SkillConstraints returns Active even with an invalid SkillState byte!
    let def_empty = h.make_skill_def("Def_EmptyConstraints");
    let skill = h.make_skill("Skill_EarlyActive", def_empty, 1);
    h.set(skill, "SkillState", Value::Byte(99)); // invalid ESkillState byte
    assert_eq!(calculate_state_based_on_constraints(&mut h.vm, skill, false).unwrap(), SkillState::Active);
    h.set(skill, "Definition", Value::Object(None));
    assert_eq!(calculate_state_based_on_constraints(&mut h.vm, skill, false).unwrap(), SkillState::Active);

    // 2. Unreachable malformed row (OnFailure = 99) after a Deactivated row OR skipped by phase flags is NEVER parsed!
    let mut bad_row = h
        .vm
        .space
        .classes
        .struct_layout(h.constraint_s)
        .unwrap()
        .zero()
        .as_struct()
        .unwrap()
        .clone();
    bad_row.fields[2] = Value::Bool(false); // bApplyConstraintOnActivatation = false
    bad_row.fields[3] = Value::Bool(false); // bApplyConstraintWhileActive = false
    bad_row.fields[4] = Value::Bool(false); // bApplyConstraintWhilePaused = false
    bad_row.fields[5] = Value::Byte(99); // malformed OnFailure!
    let skipped_bad = Value::Struct(Rc::new(bad_row.clone()));

    let mut unreachable_bad = bad_row;
    unreachable_bad.fields[3] = Value::Bool(true); // would apply while Active, but row 1 already Deactivated!
    let row_deact = h.make_constraint(Some(ev_fail), vec![], false, true, false, SkillState::Deactivated);

    let def_sc = h.make_skill_def("Def_ShortCircuit");
    h.set(
        def_sc,
        "SkillConstraints",
        Value::array(vec![skipped_bad, row_deact, Value::Struct(Rc::new(unreachable_bad))]),
    );
    h.set(skill, "Definition", Value::Object(Some(def_sc)));
    h.set(skill, "SkillState", Value::Byte(SkillState::Active.byte()));
    assert_eq!(
        calculate_state_based_on_constraints(&mut h.vm, skill, false).unwrap(),
        SkillState::Deactivated
    );

    // 3. Missing SkillInstigator fails EvaluatorDefinitions BEFORE dereferencing a cold/slotless stand-in definition!
    let cold_ed = h
        .vm
        .space
        .alloc_stand_in(h.eval_def_c, "ColdEvalDef", Origin::Default { class: h.eval_def_c })
        .unwrap();
    let row_cold = h.make_constraint(None, vec![Some(cold_ed)], true, false, false, SkillState::Paused);
    let def_no_inst = h.make_skill_def("Def_NoInst");
    h.set(def_no_inst, "SkillConstraints", Value::array(vec![row_cold]));
    h.set(skill, "Definition", Value::Object(Some(def_no_inst)));
    h.set(skill, "SkillInstigator", Value::Object(None));
    assert_eq!(
        calculate_state_based_on_constraints(&mut h.vm, skill, true).unwrap(),
        SkillState::Paused
    );
}

/// Finding 7 [MED]: Field-specific reflected shapes (`Duration` = `FloatAttribute`, `StartTime` = `Float`),
/// typed `Value::Class` for `Definition.SkillClass` with load-free `WillowGame.Skill` ancestry check, and
/// load-free `Core.AttributeModifier` ancestry + skill ownership validation.
#[test]
fn r1_field_specific_shapes_typed_skill_class_and_foreign_modifier_ownership() {
    let mut h = Harness::new(ParityMode::Off);
    let speed_attr = h.make_pawn_attr("Attr_Speed", "MoveSpeed", false);
    let eff = h.make_effect_data(Some(speed_attr), 2, 1, false, 1, 1, 10.0, 0.0);

    // 1. Typed `Value::Class` Skill subclass succeeds; non-Skill class is refused load-free!
    let sub_skill_c = reg_class(&mut h.vm.space, "WillowGame.CustomSubSkill", Some(h.skill_c), vec![]);
    let def_sub = h.make_skill_def("Def_SubSkill");
    h.set(def_sub, "SkillClass", Value::Class(Some(sub_skill_c)));
    h.set(def_sub, "SkillEffectDefinitions", Value::array(vec![eff.clone()]));
    assert!(manager_activate_skill(&mut h.vm, h.manager, Some(h.controller), Some(def_sub), None, 1).unwrap());
    let active = h.get(h.manager, "ActiveSkills");
    let spawned = match active.elements().unwrap()[0] {
        Value::Object(Some(o)) => o,
        ref other => panic!("expected Object(Some), got {other:?}"),
    };
    assert_eq!(h.vm.space.heap.get(spawned).unwrap().class, sub_skill_c);

    // Non-Skill Value::Class (e.g. Pawn) held in a broader `Class<Object>` slot -> VmError::Script with 0 class code loads!
    let loose_def_c = reg_class(
        &mut h.vm.space,
        "Test.LooseSkillDef",
        Some(h.object_c),
        vec![
            ("bSubjectToGradeRules", PropKind::Bool),
            ("SkillType", PropKind::Byte { enum_: None }),
            ("SkillClass", PropKind::Class { meta: h.object_c }),
        ],
    );
    let def_bad_cls = h.vm.instantiate(loose_def_c, "Def_BadClass").unwrap();
    h.set(def_bad_cls, "SkillClass", Value::Class(Some(h.pawn_c)));
    let loads0 = h.vm.class_code_loads();
    let cls_err = manager_activate_skill(&mut h.vm, h.manager, Some(h.controller), Some(def_bad_cls), None, 1)
        .unwrap_err();
    assert!(matches!(cls_err, VmError::Script { .. }), "got {cls_err:?}");
    assert_eq!(h.vm.class_code_loads(), loads0);

    // 2. Foreign-owned modifier (outer == other_skill) is rejected on AdjustModifiers AND Refresh!
    let def_a = h.make_skill_def("Def_A");
    h.set(def_a, "SkillEffectDefinitions", Value::array(vec![eff]));
    let skill_a = h.make_skill("Skill_A", def_a, 1);
    let skill_b = h.make_skill("Skill_B", def_a, 1);
    assert!(skill_activate(&mut h.vm, skill_a).unwrap());
    assert!(skill_activate(&mut h.vm, skill_b).unwrap());
    let foreign_mod = h.get(skill_b, "SkillEffects").elements().unwrap()[0]
        .as_struct()
        .unwrap()
        .fields[1]
        .clone();
    let mut rows_a = h.get(skill_a, "SkillEffects").elements().unwrap().to_vec();
    rows_a[0].struct_mut().unwrap().fields[1] = foreign_mod;
    h.set(skill_a, "SkillEffects", Value::array(rows_a));
    assert!(matches!(
        adjust_modifiers(&mut h.vm, skill_a, AdjustModifierMode::RemoveModifier, false),
        Err(VmError::Script { .. })
    ));
    assert!(matches!(skill_force_refresh(&mut h.vm, skill_a), Err(VmError::Script { .. })));

    // 3. Field-specific reflected shapes: plain Float `Duration` and FloatAttribute `StartTime` are each rejected!
    let bad_dur_c = reg_class(
        &mut h.vm.space,
        "Test.BadDurationSkill",
        Some(h.object_c),
        vec![
            ("Definition", PropKind::Object { class: h.object_c }),
            ("SkillState", PropKind::Byte { enum_: None }),
            ("StartTime", PropKind::Float),
            ("Duration", PropKind::Float), // wrong: cooked Duration is FloatAttribute!
        ],
    );
    let bad_dur_s = h.vm.instantiate(bad_dur_c, "BadDurSkill").unwrap();
    let def_timed = h.make_skill_def("Def_TimedShape");
    h.set(def_timed, "DurationType", Value::Byte(1));
    h.set(bad_dur_s, "Definition", Value::Object(Some(def_timed)));
    h.set(bad_dur_s, "SkillState", Value::Byte(1));
    assert!(matches!(skill_refresh(&mut h.vm, bad_dur_s), Err(VmError::Script { .. })));

    let bad_start_c = reg_class(
        &mut h.vm.space,
        "Test.BadStartSkill",
        Some(h.object_c),
        vec![
            ("Definition", PropKind::Object { class: h.object_c }),
            ("SkillState", PropKind::Byte { enum_: None }),
            ("StartTime", PropKind::FloatAttribute), // wrong: cooked StartTime is plain Float!
            ("Duration", PropKind::FloatAttribute),
        ],
    );
    let bad_start_s = h.vm.instantiate(bad_start_c, "BadStartSkill").unwrap();
    h.set(bad_start_s, "Definition", Value::Object(Some(def_timed)));
    h.set(bad_start_s, "SkillState", Value::Byte(1));
    assert!(matches!(skill_refresh(&mut h.vm, bad_start_s), Err(VmError::Script { .. })));
}

/// Sol r2 Finding 1 [HIGH]: `Skill.Refresh` uses a structural, load-free, RNG-free preflight and evaluates
/// initialization terms ONCE against post-removal state (proving 0 RNG draws on refusal and exactly 1 RNG draw on
/// success).
#[test]
fn r2_refresh_draws_rng_once_on_success_and_zero_times_on_refusal() {
    let mut h = Harness::new(ParityMode::Off);
    let init_s = h.init_data_s;

    let formula_s = reg_struct(
        &mut h.vm.space,
        "Engine.AttributeInitializationDefinition.ValueFormulaData",
        vec![
            ("bEnabled", PropKind::Bool),
            ("Multiplier", PropKind::Struct(init_s)),
            ("Level", PropKind::Struct(init_s)),
            ("Power", PropKind::Struct(init_s)),
            ("Offset", PropKind::Struct(init_s)),
        ],
    );
    let cond_s = reg_struct(
        &mut h.vm.space,
        "Engine.AttributeInitializationDefinition.ConditionalInitializationData",
        vec![("bEnabled", PropKind::Bool)],
    );
    let var_s = reg_struct(
        &mut h.vm.space,
        "Engine.AttributeInitializationDefinition.RandomVarianceData",
        vec![
            ("bEnabled", PropKind::Bool),
            ("LowerBound", PropKind::Struct(init_s)),
            ("UpperBound", PropKind::Struct(init_s)),
            ("bUseIntegerRandomization", PropKind::Bool),
        ],
    );
    let range_s = reg_struct(
        &mut h.vm.space,
        "Engine.AttributeInitializationDefinition.RangeRestrictionData",
        vec![
            ("bEnableMinValueRestriction", PropKind::Bool),
            ("bEnableMaxValueRestriction", PropKind::Bool),
            ("MinValue", PropKind::Struct(init_s)),
            ("MaxValue", PropKind::Struct(init_s)),
        ],
    );
    let init_def_c = reg_class(
        &mut h.vm.space,
        "Engine.AttributeInitializationDefinition",
        Some(h.object_c),
        vec![
            ("ValueFormula", PropKind::Struct(formula_s)),
            ("ConditionalInitialization", PropKind::Struct(cond_s)),
            ("RandomVariance", PropKind::Struct(var_s)),
            ("RangeRestriction", PropKind::Struct(range_s)),
            ("BaseValueMode", PropKind::Byte { enum_: None }),
            ("RoundingMode", PropKind::Byte { enum_: None }),
        ],
    );
    let init_def = h.vm.instantiate(init_def_c, "InitDef_Variance").unwrap();
    let mut var_val = h
        .vm
        .space
        .classes
        .struct_layout(var_s)
        .unwrap()
        .zero()
        .as_struct()
        .unwrap()
        .clone();
    var_val.fields[0] = Value::Bool(true);
    var_val.fields[1] = h.init_const(1.0);
    var_val.fields[2] = h.init_const(10.0);
    var_val.fields[3] = Value::Bool(false);
    h.set(init_def, "RandomVariance", Value::Struct(Rc::new(var_val)));

    let speed_attr = h.make_pawn_attr("Attr_RngSpeed", "MoveSpeed", false);
    let mut eff_rng = h.make_effect_data(Some(speed_attr), 2, 1, false, 1, 1, 5.0, 0.0);
    {
        let sv = eff_rng.struct_mut().unwrap();
        let base_sv = sv.fields[8].struct_mut().unwrap(); // BaseModifierValue
        base_sv.fields[2] = Value::Object(Some(init_def));
    }
    let def = h.make_skill_def("Def_Rng");
    h.set(def, "SkillEffectDefinitions", Value::array(vec![eff_rng]));
    let skill = h.make_skill("Skill_Rng", def, 1);

    let draws_before_act = h.vm.rng.draws();
    assert!(skill_activate(&mut h.vm, skill).unwrap());
    assert_eq!(h.vm.rng.draws(), draws_before_act + 1, "Skill.Activate must draw RNG exactly once");

    // Append a second row with unsupported TARGET_Allies (2): Refresh preflight MUST refuse NotRead with 0 RNG draws!
    let bad_eff = h.make_effect_data(Some(speed_attr), 2, 2, false, 1, 1, 1.0, 0.0);
    let mut bad_applied = h
        .vm
        .space
        .classes
        .struct_layout(h.applied_effect_s)
        .unwrap()
        .zero()
        .as_struct()
        .unwrap()
        .clone();
    bad_applied.fields[0] = bad_eff;
    let orig_rows = h.get(skill, "SkillEffects").elements().unwrap().to_vec();
    let mut with_bad = orig_rows.clone();
    with_bad.push(Value::Struct(Rc::new(bad_applied)));
    h.set(skill, "SkillEffects", Value::array(with_bad));

    let draws_refusal = h.vm.rng.draws();
    let writes_refusal = h.vm.space.heap.committed_writes();
    let err = skill_force_refresh(&mut h.vm, skill).unwrap_err();
    assert!(matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotRead), "got {err:?}");
    assert_eq!(h.vm.rng.draws(), draws_refusal, "refused Refresh must consume 0 RNG draws");
    assert_eq!(h.vm.space.heap.committed_writes(), writes_refusal, "refused Refresh must make 0 writes");

    // Restore valid row only: Refresh MUST succeed and consume EXACTLY 1 RNG draw (never 2)!
    h.set(skill, "SkillEffects", Value::array(orig_rows));
    let draws_ok = h.vm.rng.draws();
    skill_force_refresh(&mut h.vm, skill).unwrap();
    assert_eq!(h.vm.rng.draws(), draws_ok + 1, "successful Refresh must consume exactly 1 RNG draw");
    let new_speed = match h.get(h.pawn, "MoveSpeed") {
        Value::Float(v) => v,
        other => panic!("expected Float, got {other:?}"),
    };
    assert!(
        (106.0..=115.0).contains(&new_speed),
        "MoveSpeed should reflect base 100 + (5 + rand[1..10]), got {new_speed}"
    );
}

/// Sol r2 Finding 2 [HIGH]:
/// 1. Blocked ActionSkill expiry does NOT preflight or reject on `Deactivate` teardown (even when `Deactivate` would
///    refuse `NotPorted` due to disabled `HeadlessPresentation`).
/// 2. `Pause`, `Resume`, and `Refresh` state transitions reuse `ow_combat::skill_event::preflight_notify_skill_event`
///    BEFORE any state or modifier write, so a non-empty `DeferredSkillActivationList` refuses `NotPorted` with 0 writes.
#[test]
fn r2_refresh_stages_selected_expiry_branch_and_preflights_notify_skill_event_deferred_queue() {
    let mut h = Harness::new(ParityMode::Off);
    let speed_attr = h.make_pawn_attr("Attr_SpeedBranch", "MoveSpeed", false);
    let eff = h.make_effect_data(Some(speed_attr), 2, 1, false, 1, 1, 15.0, 0.0);

    // 1. Blocked expiry: ActionSkillArchetype + SkillDeactivationActions + SkillVisionModeCoordinatedEffect with
    //    HeadlessPresentation OFF (so Deactivate WOULD refuse NotPorted if preflighted!).
    let as_obj = h.vm.instantiate(h.action_skill_c, "ActionSkill_Blocked").unwrap();
    let vision = h.vm.instantiate(h.object_c, "Vision_Blocked").unwrap();
    h.set(h.pawn, "MyActionSkill", Value::Object(Some(as_obj)));

    let blocked_flag = Rc::new(std::cell::Cell::new(true));
    let wants_calls = Rc::new(std::cell::Cell::new(0u32));
    declare_native(&mut h.vm, "WillowGame.ActionSkill.OnActionSkillWantsToDeactivate", vec![], None);
    declare_native(&mut h.vm, "WillowGame.ActionSkill.IsDeactivateBlocked", vec![], Some(PropKind::Bool));
    {
        let wc = wants_calls.clone();
        ow_combat::hit::bind_fn(&mut h.vm, "WillowGame.ActionSkill.OnActionSkillWantsToDeactivate", move |_| {
            wc.set(wc.get() + 1);
            Ok(Value::None)
        })
        .unwrap();
    }
    {
        let bf = blocked_flag.clone();
        ow_combat::hit::bind_fn(&mut h.vm, "WillowGame.ActionSkill.IsDeactivateBlocked", move |_| {
            Ok(Value::Bool(bf.get()))
        })
        .unwrap();
    }

    let def = h.make_skill_def("Def_BlockedExpiry");
    h.set(def, "DurationType", Value::Byte(1)); // Timed
    h.set(def, "InitialDuration", Value::Float(5.0));
    h.set(def, "ActionSkillArchetype", Value::Object(Some(as_obj)));
    h.set(def, "SkillDeactivationActions", Value::array(vec![Value::Str("fov 90".into())]));
    h.set(def, "SkillVisionModeCoordinatedEffect", Value::Object(Some(vision)));
    h.set(def, "SkillEffectDefinitions", Value::array(vec![eff.clone()]));

    let skill = h.make_skill("Skill_BlockedExpiry", def, 1);
    h.set(skill, "SkillState", Value::Byte(1));
    h.set(skill, "StartTime", Value::Float(10.0));
    h.set(skill, "Duration", Value::Float(5.0));
    h.set(skill, "DurationBaseValue", Value::Float(5.0));
    h.set(skill, "bForceRefreshModifiersNextTick", Value::Bool(false));
    h.set(h.world_info, "TimeSeconds", Value::Float(20.0));

    // Blocked expiry MUST SUCCEED (never rejecting on Deactivate teardown while blocked!).
    skill_refresh(&mut h.vm, skill).unwrap();
    assert_eq!(wants_calls.get(), 1);
    assert_eq!(h.get(skill, "bWantsToDeactivate"), Value::Bool(true));
    assert_eq!(h.get(skill, "SkillState"), Value::Byte(1), "blocked expiry must remain Active");
    assert_eq!(h.get(skill, "CachedActionSkill"), Value::Object(Some(as_obj)));

    // Unblock expiry while HeadlessPresentation is still OFF -> NOW Deactivate IS selected and refuses NotPorted,
    // without clearing CachedActionSkill!
    blocked_flag.set(false);
    let w_unblock = h.vm.space.heap.committed_writes();
    let err = skill_refresh(&mut h.vm, skill).unwrap_err();
    assert!(matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotPorted), "got {err:?}");
    assert_eq!(h.vm.space.heap.committed_writes(), w_unblock, "already-wants unblocked refusal must make 0 writes");
    assert_eq!(h.get(skill, "CachedActionSkill"), Value::Object(Some(as_obj)));
    assert_eq!(h.get(skill, "SkillState"), Value::Byte(1));

    // 2. Live skill registered in manager.ActiveSkills with a SkillEffectManager present on WorldInfo.Game:
    //    `Skill.NotifySkillEvent` is a direct call on the transitioning skill (NOT a manager broadcast), so
    //    Pause, Resume, Refresh, and Deactivate succeed cleanly even while the skill itself is in ActiveSkills
    //    and DeferredSkillActivationList is non-empty (Sol r1 finding 1). Direct `SkillEffectManager.NotifySkillEvent`
    //    still enforces manager-broadcast refusals (`SKILL_HANDLER` / `DEFERRED_ACTIVATIONS`).
    let game_c = reg_class(
        &mut h.vm.space,
        "WillowGame.WillowGameInfo",
        Some(h.object_c),
        vec![("GlobalSkillManager", PropKind::Object { class: h.object_c })],
    );
    let game = h.vm.instantiate(game_c, "GameInfo_0").unwrap();
    h.set(game, "GlobalSkillManager", Value::Object(Some(h.manager)));
    h.set(h.world_info, "TimeSeconds", Value::Float(25.0));
    h.set(h.world_info, "Game", Value::Object(Some(game)));

    let ev_pass = h.vm.instantiate(h.custom_eval_c, "Ev_LiveManager").unwrap();
    let allow_active = Rc::new(std::cell::Cell::new(true));
    declare_native(
        &mut h.vm,
        "Test.CustomEvaluator.Evaluate",
        vec![("ContextSource", PropKind::Object { class: h.object_c }, 0)],
        Some(PropKind::Bool),
    );
    {
        let flag = allow_active.clone();
        ow_combat::hit::bind_fn(&mut h.vm, "Test.CustomEvaluator.Evaluate", move |_| {
            Ok(Value::Bool(flag.get()))
        })
        .unwrap();
    }
    let con_pause = h.make_constraint(Some(ev_pass), vec![], false, true, true, SkillState::Paused);
    let def_t = h.make_skill_def("Def_LiveManagerTransition");
    h.set(def_t, "SkillEffectDefinitions", Value::array(vec![eff]));
    h.set(def_t, "SkillConstraints", Value::array(vec![con_pause]));
    let sk_t = h.make_skill("Skill_LiveManagerTransition", def_t, 1);
    h.set(h.manager, "ActiveSkills", Value::array(vec![Value::Object(Some(sk_t))]));
    assert!(skill_activate(&mut h.vm, sk_t).unwrap());
    assert_eq!(h.get(h.pawn, "MoveSpeed"), Value::Float(115.0));

    defer_activate_skill(
        &mut h.vm,
        h.manager,
        Some(h.controller),
        Some(def_t),
        None,
        1,
        Value::Delegate(None),
    )
    .unwrap();

    // Direct skill transitions succeed cleanly with manager present & sk_t in ActiveSkills!
    skill_pause(&mut h.vm, sk_t).unwrap();
    assert_eq!(h.get(sk_t, "SkillState"), Value::Byte(2));
    assert_eq!(h.get(h.pawn, "MoveSpeed"), Value::Float(100.0));

    skill_resume(&mut h.vm, sk_t).unwrap();
    assert_eq!(h.get(sk_t, "SkillState"), Value::Byte(1));
    assert_eq!(h.get(h.pawn, "MoveSpeed"), Value::Float(115.0));

    allow_active.set(false);
    skill_refresh(&mut h.vm, sk_t).unwrap();
    assert_eq!(h.get(sk_t, "SkillState"), Value::Byte(2));
    assert_eq!(h.get(h.pawn, "MoveSpeed"), Value::Float(100.0));

    allow_active.set(true);
    skill_refresh(&mut h.vm, sk_t).unwrap();
    assert_eq!(h.get(sk_t, "SkillState"), Value::Byte(1));
    assert_eq!(h.get(h.pawn, "MoveSpeed"), Value::Float(115.0));

    skill_deactivate(&mut h.vm, sk_t).unwrap();
    assert_eq!(h.get(sk_t, "SkillState"), Value::Byte(0));
    assert_eq!(h.get(h.pawn, "MoveSpeed"), Value::Float(100.0));

    // Meanwhile, calling `SkillEffectManager.NotifySkillEvent` directly still enforces manager broadcast preflight.
    let mgr_err = ow_combat::skill_event::notify_skill_event(
        &mut h.vm,
        h.manager,
        SKILL_EVENT_PAUSED,
        Some(h.controller),
        false,
    )
    .unwrap_err();
    assert!(
        matches!(mgr_err, VmError::NotYet(ref n) if n.missing == Missing::NotPorted && n.what.contains(ow_combat::skill_event::SKILL_HANDLER)),
        "direct SkillEffectManager.NotifySkillEvent must still refuse matched skill handler, got {mgr_err:?}"
    );
}

/// Sol r2 Finding 4 [MED]: Off child evaluators under `CompoundExpressionEvaluator` (e.g.
/// `HealthStateExpressionEvaluator`) check residency on cold contexts / pawns and dispatch methods load-free without
/// loading cold class code.
#[test]
fn r2_compound_child_evaluators_are_load_free_for_cold_context_and_cold_methods() {
    use ow_defs::identity::IdentityPolicy;
    use ow_object::heap::Origin;
    use ow_package::testkit::script::{Asm, FunctionSpec, ScriptToy};

    const SCRIPT: u32 = 0x1 | 0x2 | 0x20000;

    let mut eng_toy = ScriptToy::with_imports(&["Class"]);
    let eng_obj = eng_toy.class("Object", 0);
    let _eng_pawn = eng_toy.class("Pawn", eng_obj);

    let mut t2 = ScriptToy::with_imports(&["Class", "Function", "BoolProperty"]);
    let eng_pkg = t2.p.add_import("Core", "Package", 0, "Engine");
    let imp_pawn = t2.p.add_import("Core", "Class", eng_pkg, "Pawn");
    let sub_pkg_pawn = t2.class("ColdSubPawn", imp_pawn);
    t2.function(
        sub_pkg_pawn,
        "IsAliveAndWell",
        &[],
        Some(("Bool", 0)),
        &[],
        &FunctionSpec::new(SCRIPT, "IsAliveAndWell"),
        |_| {
            let mut a = Asm::new();
            a.stmt().raw(&[0x04, 0x27]);
            a.end();
            Some(a)
        },
    );
    let dir = std::env::temp_dir().join(format!("ow_r2_cold_child_eval_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("Engine.upk"), &eng_toy.build()).unwrap();
    std::fs::write(dir.join("ColdSubPawnPkg.upk"), &t2.build()).unwrap();

    let defs = DefStore::open(dir.clone(), IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
    let mut vm = Vm::new(
        ObjectSpace::new(),
        defs,
        Rc::new(AttributeSystem::standard().unwrap()),
        ParityMode::Off,
    );
    // Reflect Engine.Object and Engine.Pawn from Engine.upk so ColdSubPawnPkg.ColdSubPawn shares the same Engine.Pawn!
    let object_c = vm.defs.class_id(&mut vm.space, "Engine.Object").unwrap();
    let pawn_c = vm.defs.class_id(&mut vm.space, "Engine.Pawn").unwrap();
    let obj_k = PropKind::Object { class: object_c };
    let wpawn_c = reg_class(&mut vm.space, "WillowGame.WillowPawn", Some(pawn_c), vec![("Health", PropKind::Float)]);
    let ctrl_c = reg_class(&mut vm.space, "Engine.Controller", Some(object_c), vec![("Pawn", obj_k.clone())]);
    let wpc_c = reg_class(&mut vm.space, "WillowGame.WillowPlayerController", Some(ctrl_c), vec![]);
    let eval_c = reg_class(&mut vm.space, "GearboxFramework.ExpressionEvaluator", Some(object_c), vec![]);
    let compound_c = reg_class(
        &mut vm.space,
        "GearboxFramework.CompoundExpressionEvaluator",
        Some(eval_c),
        vec![
            ("Expression1", obj_k.clone()),
            ("Expression2", obj_k.clone()),
            ("Operator", PropKind::Byte { enum_: None }),
        ],
    );
    let health_c = reg_class(
        &mut vm.space,
        "WillowGame.HealthStateExpressionEvaluator",
        Some(eval_c),
        vec![
            ("bHealthy", PropKind::Bool),
            ("bInjured", PropKind::Bool),
            ("bDead", PropKind::Bool),
        ],
    );
    let f_compound = declare_native(
        &mut vm,
        COMPOUND_EVALUATE,
        vec![("ContextSource", obj_k.clone(), 0)],
        Some(PropKind::Bool),
    );
    let _f_health = declare_native(
        &mut vm,
        "WillowGame.HealthStateExpressionEvaluator.Evaluate",
        vec![("ContextSource", obj_k, 0)],
        Some(PropKind::Bool),
    );
    ow_combat::hit::Pack.register(&mut vm).unwrap();
    Pack.register(&mut vm).unwrap();

    let health_ev = vm.instantiate(health_c, "HealthEval_0").unwrap();
    let compound = vm.instantiate(compound_c, "Compound_Health").unwrap();
    let set = |vm: &mut Vm, o: ObjRef, name: &str, v: Value| {
        let c = vm.space.heap.get(o).unwrap().class;
        let p = vm.space.prop(c, name).unwrap();
        vm.space.write(o, PropAddr::scalar(p), v).unwrap();
    };
    set(&mut vm, health_ev, "bHealthy", Value::Bool(true));
    set(&mut vm, compound, "Operator", Value::Byte(1)); // And
    set(&mut vm, compound, "Expression1", Value::Object(Some(health_ev)));
    set(&mut vm, compound, "Expression2", Value::Object(None));

    // 1. Cold (short-slot) WillowPlayerController passed through Compound -> HealthStateExpressionEvaluator refuses NotRead!
    let cold_ctrl = vm
        .space
        .alloc_stand_in(wpc_c, "ColdController", Origin::Default { class: wpc_c })
        .unwrap();
    let loads0 = vm.defs.load_transitions();
    let code_loads0 = vm.class_code_loads();
    let err1 = vm
        .call(f_compound, Some(compound), vec![Value::Object(Some(cold_ctrl))])
        .unwrap_err();
    assert!(matches!(err1, VmError::NotYet(ref n) if n.missing == Missing::NotRead), "got {err1:?}");
    assert_eq!(vm.defs.load_transitions(), loads0);
    assert_eq!(vm.class_code_loads(), code_loads0);

    // 2. Resident WillowPlayerController whose Pawn is a cold (short-slot) WillowPawn -> refuses NotRead with 0 loads!
    let res_ctrl = vm.instantiate(wpc_c, "ResidentController").unwrap();
    let cold_wpawn = vm
        .space
        .alloc_stand_in(wpawn_c, "ColdWillowPawn", Origin::Default { class: wpawn_c })
        .unwrap();
    set(&mut vm, res_ctrl, "Pawn", Value::Object(Some(cold_wpawn)));
    let err2 = vm
        .call(f_compound, Some(compound), vec![Value::Object(Some(res_ctrl))])
        .unwrap_err();
    assert!(matches!(err2, VmError::NotYet(ref n) if n.missing == Missing::NotRead), "got {err2:?}");
    assert_eq!(vm.defs.load_transitions(), loads0);
    assert_eq!(vm.class_code_loads(), code_loads0);

    // 3. Package-backed Pawn subclass whose IsAliveAndWell code is NOT loaded yet -> refuses NotRead with 0 class code loads!
    let cold_sub_c = vm.defs.class_id(&mut vm.space, "ColdSubPawnPkg.ColdSubPawn").unwrap();
    let cold_sub_inst = vm.instantiate(cold_sub_c, "ColdSubInst").unwrap();
    set(&mut vm, res_ctrl, "Pawn", Value::Object(Some(cold_sub_inst)));
    let cl_before = vm.class_code_loads();
    let err3 = vm
        .call(f_compound, Some(compound), vec![Value::Object(Some(res_ctrl))])
        .unwrap_err();
    assert!(matches!(err3, VmError::NotYet(ref n) if n.missing == Missing::NotRead), "got {err3:?}");
    assert_eq!(vm.class_code_loads(), cl_before, "cold child method must not load class code");

    // Once ColdSubPawn code IS loaded, the exact same Compound -> HealthStateExpressionEvaluator call returns true!
    let _ = vm.find_class("ColdSubPawnPkg.ColdSubPawn").unwrap();
    let _ = vm.find_method(cold_sub_c, "IsAliveAndWell", None).unwrap();
    assert_eq!(
        vm.call(f_compound, Some(compound), vec![Value::Object(Some(res_ctrl))])
            .unwrap()
            .ret,
        Value::Bool(true)
    );

    let _ = std::fs::remove_dir_all(&dir);
}

/// Sol r2 Finding 5 [MED]: `EvaluatorDefinitions` elements are decoded and evaluated in ONE loop, short-circuiting
/// immediately on the first failing entry so a malformed later element cannot mask an earlier failure.
#[test]
fn r2_constraints_short_circuit_evaluator_definitions_one_element_at_a_time() {
    let mut h = Harness::new(ParityMode::Off);
    let ev_obj = h.vm.instantiate(h.custom_eval_c, "Ev_ShortElem").unwrap();
    let ev_pass = Rc::new(std::cell::Cell::new(false));
    declare_native(
        &mut h.vm,
        "Test.CustomEvaluator.Evaluate",
        vec![("ContextSource", PropKind::Object { class: h.object_c }, 0)],
        Some(PropKind::Bool),
    );
    {
        let flag = ev_pass.clone();
        ow_combat::hit::bind_fn(&mut h.vm, "Test.CustomEvaluator.Evaluate", move |_| {
            Ok(Value::Bool(flag.get()))
        })
        .unwrap();
    }
    let eval_def0 = h.vm.instantiate(h.eval_def_c, "EvalDef_0").unwrap();
    h.set(eval_def0, "Evaluator", Value::Object(Some(ev_obj)));

    let mut con = h.make_constraint(None, vec![], true, false, false, SkillState::Paused);
    con.struct_mut().unwrap().fields[1] = Value::array(vec![Value::Object(Some(eval_def0)), Value::Int(999)]);

    let def = h.make_skill_def("Def_ShortElem");
    // Bypass check_write_in to inject malformed element 1 (Value::Int(999)) into the EvaluatorDefinitions array slot.
    let c_name = h.vm.space.names.find("SkillConstraints").unwrap();
    let c_slot = h
        .vm
        .space
        .classes
        .layout(h.skill_def_c)
        .own_decls()
        .find(|(_, d)| d.name == c_name)
        .unwrap()
        .0 as usize;
    h.vm.space.heap.get_mut(def).unwrap().slots[c_slot] = Value::array(vec![con]);
    let skill = h.make_skill("Skill_ShortElem", def, 1);

    // 1. Missing instigator fails on element 0 BEFORE decoding malformed element 1!
    h.set(skill, "SkillInstigator", Value::Object(None));
    assert_eq!(
        calculate_state_based_on_constraints(&mut h.vm, skill, true).unwrap(),
        SkillState::Paused
    );

    // 2. Present instigator with element 0 evaluating false fails on element 0 BEFORE decoding malformed element 1!
    h.set(skill, "SkillInstigator", Value::Object(Some(h.controller)));
    ev_pass.set(false);
    assert_eq!(
        calculate_state_based_on_constraints(&mut h.vm, skill, true).unwrap(),
        SkillState::Paused
    );

    // 3. When element 0 passes, loop reaches malformed element 1 -> VmError::Script!
    ev_pass.set(true);
    let err = calculate_state_based_on_constraints(&mut h.vm, skill, true).unwrap_err();
    assert!(matches!(err, VmError::Script { .. }), "got {err:?}");
}

/// Sol r2 Finding 6 [MED]: `Definition.SkillClass` strictly requires `PropKind::Class` and `Value::Class`, rejecting
/// object-declared `SkillClass` slots (even holding `None`) and `Value::Object` values.
#[test]
fn r2_skill_class_rejects_object_declared_and_object_valued_slots() {
    let mut h = Harness::new(ParityMode::Off);
    let obj_def_c = reg_class(
        &mut h.vm.space,
        "Test.ObjectSkillClassDef",
        Some(h.object_c),
        vec![
            ("bSubjectToGradeRules", PropKind::Bool),
            ("SkillType", PropKind::Byte { enum_: None }),
            ("SkillClass", PropKind::Object { class: h.object_c }),
        ],
    );
    let def_obj_none = h.vm.instantiate(obj_def_c, "Def_ObjSkillClassNone").unwrap();
    let w0 = h.vm.space.heap.committed_writes();
    let err_none = manager_activate_skill(&mut h.vm, h.manager, Some(h.controller), Some(def_obj_none), None, 1)
        .unwrap_err();
    assert!(matches!(err_none, VmError::Script { .. }), "object-declared SkillClass(None) must fail, got {err_none:?}");
    assert_eq!(h.vm.space.heap.committed_writes(), w0);

    let some_obj = h.vm.instantiate(h.object_c, "FakeClassObj").unwrap();
    h.set(def_obj_none, "SkillClass", Value::Object(Some(some_obj)));
    let w1 = h.vm.space.heap.committed_writes();
    let err_some = manager_activate_skill(&mut h.vm, h.manager, Some(h.controller), Some(def_obj_none), None, 1)
        .unwrap_err();
    assert!(matches!(err_some, VmError::Script { .. }), "object-declared SkillClass(Some) must fail, got {err_some:?}");
    assert_eq!(h.vm.space.heap.committed_writes(), w1);

    // Also reject a `Value::Object` stored inside a `PropKind::Class`-declared `SkillClass` slot!
    let def_cls_slot = h.make_skill_def("Def_ClassSlotHoldingObj");
    let sc_name = h.vm.space.names.find("SkillClass").unwrap();
    let sc_slot = h
        .vm
        .space
        .classes
        .layout(h.skill_def_c)
        .own_decls()
        .find(|(_, d)| d.name == sc_name)
        .unwrap()
        .0 as usize;
    h.vm.space.heap.get_mut(def_cls_slot).unwrap().slots[sc_slot] = Value::Object(Some(some_obj));
    let w2 = h.vm.space.heap.committed_writes();
    let err_val = manager_activate_skill(&mut h.vm, h.manager, Some(h.controller), Some(def_cls_slot), None, 1)
        .unwrap_err();
    assert!(matches!(err_val, VmError::Script { .. }), "Value::Object in Class slot must fail, got {err_val:?}");
    assert_eq!(h.vm.space.heap.committed_writes(), w2);
}

#[test]
fn register_handles_missing_package_propagates_corrupt_package_and_is_idempotent() {
    use ow_defs::identity::IdentityPolicy;
    use std::sync::atomic::{AtomicU32, Ordering};
    static DIR_SEQ: AtomicU32 = AtomicU32::new(0);

    // 1. Minimal toy directory lacking WillowGame.upk: register succeeds, wraps in-memory script function,
    //    is idempotent on repeat calls, and introduces zero native shadows.
    let dir_missing = std::env::temp_dir().join(format!(
        "ow-skills-el-missing-{}-{}",
        std::process::id(),
        DIR_SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir_missing);
    let defs = DefStore::from_synthetic(&dir_missing, &[], IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
    let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), ParityMode::Off);
    let act_path = ow_core::ObjectPath::parse(SKILL_ACTIVATE).unwrap();
    vm.declare_function(ow_vm::api::FunctionDecl::script(act_path)).unwrap();
    register(&mut vm).unwrap();
    register(&mut vm).unwrap();
    assert!(vm.native_shadows().is_empty());
    drop(vm);
    let _ = std::fs::remove_dir_all(&dir_missing);

    // 2. Corrupt WillowGame.upk on disk: register must propagate the error rather than swallowing it.
    let dir_corrupt = std::env::temp_dir().join(format!(
        "ow-skills-el-corrupt-{}-{}",
        std::process::id(),
        DIR_SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir_corrupt);
    let defs = DefStore::from_synthetic(
        &dir_corrupt,
        &[("WillowGame.upk", b"not a valid upk payload" as &[u8])],
        IdentityPolicy::FirstInScanOrder,
        ParityMode::Off,
    )
    .unwrap();
    let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), ParityMode::Off);
    let err = register(&mut vm).unwrap_err();
    assert!(matches!(err, VmError::Script { .. }), "corrupt WillowGame.upk must propagate error, got {err:?}");
    drop(vm);
    let _ = std::fs::remove_dir_all(&dir_corrupt);
}

/// Regression: `Skill.NotifySkillEvent` with an undefined struct parameter kind must return `VmError::Script`
/// write-free instead of panicking in `ClassTable::zero_value`, and uncallable post-write script callbacks
/// (`ActionSkillStarted`, `Skill.Activate`) must fail in `Vm::check_call` preflight with zero heap writes.
#[test]
fn lifecycle_check_call_and_notify_skill_event_undefined_struct_param_are_write_free() {
    // 1. Undefined struct trailing parameter on `Skill.NotifySkillEvent` -> VmError::Script, zero writes.
    let mut h = Harness::new(ParityMode::Off);
    let undef_sid = h.vm.space.classes.declare_struct("Test.UndefinedEventParam").unwrap();
    let p0 = PropertyDecl::new(h.vm.space.names.intern("EventId"), PropKind::Byte { enum_: None });
    let p1 = PropertyDecl::new(h.vm.space.names.intern("Extra"), PropKind::Struct(undef_sid));
    let nse_decl = ow_vm::api::FunctionDecl::script(
        ow_core::ObjectPath::parse("WillowGame.Skill.NotifySkillEvent").unwrap(),
    )
    .with_owner(h.skill_c)
    .with_params(vec![p0, p1]);
    let nse_fn = h.vm.declare_function(nse_decl).unwrap();
    h.vm.declare_method(h.skill_c, "NotifySkillEvent", None, nse_fn).unwrap();

    let def = h.make_skill_def("Def_BadNotifyParam");
    let skill = h.make_skill("Skill_BadNotifyParam", def, 1);
    let writes = h.vm.space.heap.committed_writes();
    let err = skill_activate(&mut h.vm, skill).unwrap_err();
    assert!(matches!(err, VmError::Script { .. }), "expected Script error for undefined struct param, got {err:?}");
    assert_eq!(h.vm.space.heap.committed_writes(), writes, "zero heap writes on undefined struct param");

    // 2. Uncallable (unbound native) `Skill.Activate` in `manager_activate_skill` refuses via `check_call`
    //    BEFORE instantiating a skill or mutating `ActiveSkills`.
    let mut h2 = Harness::new(ParityMode::Off);
    let act_decl = ow_vm::api::FunctionDecl::native(
        ow_core::ObjectPath::parse("WillowGame.Skill.Activate").unwrap(),
        "Skill.Activate()",
    )
    .with_owner(h2.skill_c);
    let act_fn = h2.vm.declare_function(act_decl).unwrap();
    h2.vm.declare_method(h2.skill_c, "Activate", None, act_fn).unwrap();

    let def2 = h2.make_skill_def("Def_UncallableActivate");
    let writes = h2.vm.space.heap.committed_writes();
    let err = manager_activate_skill(&mut h2.vm, h2.manager, Some(h2.controller), Some(def2), None, 1).unwrap_err();
    assert!(matches!(err, VmError::NotYet(_)), "expected check_call refusal for unbound Activate, got {err:?}");
    assert_eq!(h2.vm.space.heap.committed_writes(), writes, "zero heap writes before Activate check_call");
    let mgr_cls = h2.vm.space.heap.get(h2.manager).unwrap().class;
    let p_active = h2.vm.space.prop(mgr_cls, "ActiveSkills").unwrap();
    assert_eq!(
        h2.vm.space.read(h2.manager, PropAddr::scalar(p_active)).unwrap(),
        &Value::array(Vec::new())
    );
}

/// Regression: `Skill.Refresh` must preflight `ActionSkill.OnActionSkillWantsToDeactivate`,
/// `ActionSkill.IsDeactivateBlocked`, and `Skill.Deactivate` / `Pause` / `Resume` via `Vm::check_call`
/// BEFORE writing `StartTime`, `CachedActionSkill`, or `bWantsToDeactivate`.
#[test]
fn skill_refresh_preflights_action_skill_expiry_and_transition_callbacks_write_free() {
    // 1. Uncallable `ActionSkill.IsDeactivateBlocked` refuses write-free before `StartTime` / `CachedActionSkill` /
    //    `bWantsToDeactivate` writes or calling `OnActionSkillWantsToDeactivate`.
    let mut h = Harness::new(ParityMode::Off);
    let arch = h.vm.instantiate(h.action_skill_c, "Arch_CheckCall").unwrap();
    let def = h.make_skill_def("Def_RefreshASCheck");
    h.set(def, "DurationType", Value::Byte(1)); // SDT_Timed
    h.set(def, "ActionSkillArchetype", Value::Object(Some(arch)));
    let skill = h.make_skill("Skill_RefreshASCheck", def, 1);
    h.set(skill, "SkillState", Value::Byte(SkillState::Active.byte()));
    h.set(skill, "Duration", Value::Float(5.0));
    h.set(skill, "StartTime", Value::Float(0.0));
    h.set(h.world_info, "TimeSeconds", Value::Float(10.0));
    let as_obj = h.vm.instantiate(h.action_skill_c, "LiveAS_CheckCall").unwrap();
    h.set(h.pawn, "MyActionSkill", Value::Object(Some(as_obj)));

    let wants_calls = Rc::new(RefCell::new(0usize));
    declare_native(&mut h.vm, "WillowGame.ActionSkill.OnActionSkillWantsToDeactivate", vec![], None);
    {
        let wc = wants_calls.clone();
        ow_combat::hit::bind_fn(&mut h.vm, "WillowGame.ActionSkill.OnActionSkillWantsToDeactivate", move |_| {
            *wc.borrow_mut() += 1;
            Ok(Value::None)
        })
        .unwrap();
    }
    // Declared unbound native `IsDeactivateBlocked` (uncallable at call entry).
    declare_native(
        &mut h.vm,
        "WillowGame.ActionSkill.IsDeactivateBlocked",
        vec![],
        Some(PropKind::Bool),
    );

    let writes = h.vm.space.heap.committed_writes();
    let err = skill_refresh(&mut h.vm, skill).unwrap_err();
    assert!(matches!(err, VmError::NotYet(_)), "expected check_call refusal for IsDeactivateBlocked, got {err:?}");
    assert_eq!(h.vm.space.heap.committed_writes(), writes, "zero heap writes on uncallable IsDeactivateBlocked");
    assert_eq!(*wants_calls.borrow(), 0, "OnActionSkillWantsToDeactivate must not run when IsDeactivateBlocked is uncallable");
    assert_eq!(h.get(skill, "CachedActionSkill"), Value::Object(None));
    assert_eq!(h.get(skill, "bWantsToDeactivate"), Value::Bool(false));

    // 2. Uncallable `Skill.Deactivate` refuses in `preflight_refresh_transition` BEFORE shifting `StartTime`.
    let mut h2 = Harness::new(ParityMode::Off);
    let def2 = h2.make_skill_def("Def_RefreshDeactCheck");
    h2.set(def2, "DurationType", Value::Byte(1)); // SDT_Timed
    h2.set(def2, "bDoNotShiftPastCurrentTime", Value::Bool(true));
    let skill2 = h2.make_skill("Skill_RefreshDeactCheck", def2, 1);
    h2.set(skill2, "SkillState", Value::Byte(SkillState::Active.byte()));
    h2.set(skill2, "Duration", Value::Float(0.0)); // shifted start_time (10.0) + 0.0 <= 10.0 -> Deactivated
    h2.set(skill2, "StartTime", Value::Float(100.0)); // > now (10.0) -> would shift StartTime if not preflighted
    h2.set(h2.world_info, "TimeSeconds", Value::Float(10.0));
    let deact_decl = ow_vm::api::FunctionDecl::native(
        ow_core::ObjectPath::parse("WillowGame.Skill.Deactivate").unwrap(),
        "Skill.Deactivate()",
    )
    .with_owner(h2.skill_c);
    let deact_fn = h2.vm.declare_function(deact_decl).unwrap();
    h2.vm.declare_method(h2.skill_c, "Deactivate", None, deact_fn).unwrap();

    let writes = h2.vm.space.heap.committed_writes();
    let err = skill_refresh(&mut h2.vm, skill2).unwrap_err();
    assert!(matches!(err, VmError::NotYet(_)), "expected check_call refusal for unbound Deactivate, got {err:?}");
    assert_eq!(h2.vm.space.heap.committed_writes(), writes, "zero heap writes before Deactivate check_call");
    assert_eq!(h2.get(skill2, "StartTime"), Value::Float(100.0));
}

/// Wave 4 Class H hardening (#859): `find_skill_manager_load_free` propagates `VmError::ServiceBorrowed("Actors")`
/// and non-`LayerAbsent` `AttrWorld::game_info()` errors write-free instead of swallowing them into `Ok(None)`.
#[test]
fn find_skill_manager_propagates_borrowed_actors_and_game_info_errors_write_free() {
    // 1. Mutably borrowed `Actors` service propagates `VmError::ServiceBorrowed("Actors")` write-free.
    let mut h = Harness::new(ParityMode::Off);
    let def = h.make_skill_def("Def_BorrowedActors");
    let skill = h.make_skill("Skill_BorrowedActors", def, 1);
    let actors = ow_world::actors::actors_of(&h.vm).unwrap();
    let _guard = actors.borrow_mut();
    let writes = h.vm.space.heap.committed_writes();
    let err = super::effects_lifecycle::find_skill_manager_load_free(&mut h.vm, skill, "Test").unwrap_err();
    assert_eq!(err, VmError::ServiceBorrowed("Actors"));
    assert_eq!(h.vm.space.heap.committed_writes(), writes, "borrowed Actors refusal must be write-free");
    drop(_guard);

    // 2. Non-`LayerAbsent` error from `WorldHooks::game_info` propagates `VmError::Attr` write-free.
    struct FailingGameInfoHooks;
    impl ow_vm::api::WorldHooks for FailingGameInfoHooks {
        fn globals(&mut self, _w: ow_attr::api::WorldParts<'_>) -> Result<ObjRef, ow_attr::api::AttrError> {
            Err(ow_attr::api::AttrError::World("unused".into()))
        }
        fn game_info(&mut self, _w: ow_attr::api::WorldParts<'_>) -> Result<ObjRef, ow_attr::api::AttrError> {
            Err(ow_attr::api::AttrError::World("simulated game_info borrow error".into()))
        }
        fn engine_query(
            &mut self,
            _q: ow_attr::api::EngineQuery,
            _source: ObjRef,
            _w: ow_attr::api::WorldParts<'_>,
        ) -> Result<Option<ObjRef>, ow_attr::api::AttrError> {
            Ok(None)
        }
    }
    h.vm.set_world_hooks(Rc::new(RefCell::new(FailingGameInfoHooks))).unwrap();
    let writes = h.vm.space.heap.committed_writes();
    let err = super::effects_lifecycle::find_skill_manager_load_free(&mut h.vm, skill, "Test").unwrap_err();
    assert!(
        matches!(err, VmError::Attr(ow_attr::api::AttrError::World(ref m)) if m.contains("simulated game_info")),
        "expected VmError::Attr(World), got {err:?}"
    );
    assert_eq!(h.vm.space.heap.committed_writes(), writes, "failing game_info refusal must be write-free");
}

/// Regression: declared-only `Definition.SkillClass` must fail as `VmError::Script` with zero writes instead of
/// panicking in `ClassTable::layout`, `add_skill_effect` must not draw RNG before context/write preflight passes, and
/// a slotless non-`WillowPlayerController` `SkillInstigator` must not falsely refuse as `NotRead` when no property on
/// it is read.
#[test]
fn declared_only_skill_class_no_panic_and_add_skill_effect_zero_rng_on_preflight_error() {
    // 1. Declared-only SkillClass -> VmError::Script, no panic, zero writes.
    let mut h = Harness::new(ParityMode::Off);
    let declared_only = h.vm.space.classes.declare("Test.DeclaredOnlySkill").unwrap();
    let def = h.make_skill_def("Def_DeclaredOnlySkillClass");
    let sc_name = h.vm.space.names.find("SkillClass").unwrap();
    let sc_slot = h
        .vm
        .space
        .classes
        .layout(h.skill_def_c)
        .own_decls()
        .find(|(_, d)| d.name == sc_name)
        .unwrap()
        .0 as usize;
    h.vm.space.heap.get_mut(def).unwrap().slots[sc_slot] = Value::Class(Some(declared_only));
    let writes = h.vm.space.heap.committed_writes();
    let err = manager_activate_skill(&mut h.vm, h.manager, Some(h.controller), Some(def), None, 1).unwrap_err();
    assert!(matches!(err, VmError::Script { .. }), "declared-only SkillClass must return Script, got {err:?}");
    assert_eq!(h.vm.space.heap.committed_writes(), writes, "zero writes on declared-only SkillClass");

    // 2. `add_skill_effect` preflights `TargetCriteria != 0` / unsupported targets BEFORE drawing RNG for a
    //    RandomVariance `AttributeInitializationDefinition`.
    let init_s = h.init_data_s;
    let formula_s = reg_struct(
        &mut h.vm.space,
        "Engine.AttributeInitializationDefinition.ValueFormulaData",
        vec![
            ("bEnabled", PropKind::Bool),
            ("Multiplier", PropKind::Struct(init_s)),
            ("Level", PropKind::Struct(init_s)),
            ("Power", PropKind::Struct(init_s)),
            ("Offset", PropKind::Struct(init_s)),
        ],
    );
    let cond_s = reg_struct(
        &mut h.vm.space,
        "Engine.AttributeInitializationDefinition.ConditionalInitializationData",
        vec![("bEnabled", PropKind::Bool)],
    );
    let var_s = reg_struct(
        &mut h.vm.space,
        "Engine.AttributeInitializationDefinition.RandomVarianceData",
        vec![
            ("bEnabled", PropKind::Bool),
            ("LowerBound", PropKind::Struct(init_s)),
            ("UpperBound", PropKind::Struct(init_s)),
            ("bUseIntegerRandomization", PropKind::Bool),
        ],
    );
    let range_s = reg_struct(
        &mut h.vm.space,
        "Engine.AttributeInitializationDefinition.RangeRestrictionData",
        vec![
            ("bEnableMinValueRestriction", PropKind::Bool),
            ("bEnableMaxValueRestriction", PropKind::Bool),
        ],
    );
    let init_def_c = reg_class(
        &mut h.vm.space,
        "Engine.AttributeInitializationDefinition",
        Some(h.object_c),
        vec![
            ("ValueFormula", PropKind::Struct(formula_s)),
            ("ConditionalInitialization", PropKind::Struct(cond_s)),
            ("RandomVariance", PropKind::Struct(var_s)),
            ("RangeRestriction", PropKind::Struct(range_s)),
            ("BaseValueMode", PropKind::Byte { enum_: None }),
            ("RoundingMode", PropKind::Byte { enum_: None }),
        ],
    );
    let init_def = h.vm.instantiate(init_def_c, "InitDef_AddEffectRng").unwrap();
    let mut var_val = h
        .vm
        .space
        .classes
        .struct_layout(var_s)
        .unwrap()
        .zero()
        .as_struct()
        .unwrap()
        .clone();
    var_val.fields[0] = Value::Bool(true);
    var_val.fields[1] = h.init_const(1.0);
    var_val.fields[2] = h.init_const(10.0);
    var_val.fields[3] = Value::Bool(false);
    h.set(init_def, "RandomVariance", Value::Struct(Rc::new(var_val)));

    let speed_attr = h.make_pawn_attr("Attr_AddEffRng", "MoveSpeed", false);
    // EffectTarget = TARGET_Allies (2) refuses in gather_and_resolve_contexts.
    let mut eff = h.make_effect_data(Some(speed_attr), 2, 2, false, 1, 1, 5.0, 0.0);
    {
        let sv = eff.struct_mut().unwrap();
        let base_sv = sv.fields[8].struct_mut().unwrap(); // BaseModifierValue
        base_sv.fields[2] = Value::Object(Some(init_def));
    }
    let def_rng = h.make_skill_def("Def_AddEffZeroRng");
    let skill = h.make_skill("Skill_AddEffZeroRng", def_rng, 1);
    let draws_before = h.vm.rng.draws();
    let writes = h.vm.space.heap.committed_writes();
    let err = add_skill_effect(&mut h.vm, skill, Some(h.controller), eff).unwrap_err();
    assert!(matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotRead), "got {err:?}");
    assert_eq!(h.vm.rng.draws(), draws_before, "add_skill_effect refusal must consume 0 RNG draws");
    assert_eq!(h.vm.space.heap.committed_writes(), writes, "add_skill_effect refusal must make 0 writes");

    // 3. Slotless non-WillowPlayerController SkillInstigator does not falsely refuse `skill_deactivate` as NotRead
    //    when no property on SkillInstigator is read (no ActionSkillArchetype, no deactivation actions).
    let slotless_obj = h
        .vm
        .space
        .alloc_stand_in(h.object_c, "SlotlessInst", ow_object::heap::Origin::Default { class: h.object_c })
        .unwrap();
    let def_deact = h.make_skill_def("Def_SlotlessInstDeact");
    let skill_deact = h.make_skill("Skill_SlotlessInstDeact", def_deact, 1);
    h.set(skill_deact, "SkillInstigator", Value::Object(Some(slotless_obj)));
    h.set(skill_deact, "SkillState", Value::Byte(SkillState::Active.byte()));
    skill_deactivate(&mut h.vm, skill_deact).unwrap();
    let state_p = h.vm.space.prop(h.skill_c, "SkillState").unwrap();
    assert_eq!(
        h.vm.space.read(skill_deact, PropAddr::scalar(state_p)).unwrap(),
        &Value::Byte(SkillState::Deactivated.byte())
    );
}

#[test]
fn pre_sol_skipped_decode_direct_and_inherited_refuse_not_read_in_effects_and_compound() {
    use ow_defs::identity::IdentityPolicy;
    use ow_object::heap::ObjectSpace;
    use ow_package::testkit::{Export, ints, reflect::toy_array_of, script::ScriptToy};

    let dir = std::env::temp_dir().join(format!(
        "ow-skills-859-skipped-{}",
        std::process::id(),
    ));
    let _ = std::fs::remove_dir_all(&dir);

    let gbx_pkg = {
        let mut t = ScriptToy::new(&["Object", "Byte"]);
        let obj = t.class("Object", 0);
        let comp = t.class("CompoundExpressionEvaluator", obj);
        t.prop("Object", comp, "Expression1", 0, obj);
        t.prop("Object", comp, "Expression2", 0, obj);
        t.prop("Byte", comp, "Operator", 0, 0);
        t.build()
    };
    let willow_pkg = {
        let mut t = ScriptToy::new(&["Object", "Byte", "Array", "Bool"]);
        let gbx = t.p.add_import("Core", "Package", 0, "GearboxFramework");
        let obj = t.p.add_import("Core", "Class", gbx, "Object");
        let sdef = t.class("SkillDefinition", obj);
        toy_array_of(&mut t, sdef, "SkillConstraints", "Object", obj);
        let skill = t.class("Skill", obj);
        t.prop("Object", skill, "Definition", 0, obj);
        t.prop("Byte", skill, "SkillState", 0, 0);
        t.prop("Object", skill, "SkillInstigator", 0, obj);
        let veh = t.class("VehiclePassengerExpressionEvaluator", obj);
        t.prop("Bool", veh, "bNotInVehicle", 0, 0);
        t.build()
    };
    let data_pkg = {
        let mut t = ScriptToy::with_imports(&["Class"]);
        let gbx = t.p.add_import("Core", "Package", 0, "GearboxFramework");
        let wp = t.p.add_import("Core", "Package", 0, "WillowGame");
        let comp_imp = t.p.add_import("Core", "Class", gbx, "CompoundExpressionEvaluator");
        let skill_imp = t.p.add_import("Core", "Class", wp, "Skill");
        let veh_imp = t.p.add_import("Core", "Class", wp, "VehiclePassengerExpressionEvaluator");

        // 1. Direct skip on Skill.Definition (malformed 1-byte ObjectProperty payload).
        let mut s_arch_body = ints(&[0]);
        s_arch_body.extend(t.p.tag("Definition", "ObjectProperty", &[0x01]));
        s_arch_body.extend_from_slice(&t.none);
        let s_arch = t.p.add_export(skill_imp, "Skill_ArchSkippedDef", s_arch_body);

        // 2. Child Skill inherits skipped Definition from archetype.
        let mut s_child_body = ints(&[0]);
        s_child_body.extend_from_slice(&t.none);
        let mut s_child = Export::new(skill_imp, "Skill_ChildInheritsSkippedDef", s_child_body);
        s_child.archetype = s_arch;
        t.p.add_export_with(s_child);

        // 3. Direct skip on CompoundExpressionEvaluator.Operator + inherited skip on Expression1.
        let mut c_op_body = ints(&[0]);
        c_op_body.extend(t.p.tag("Operator", "IntProperty", &[0x01]));
        c_op_body.extend_from_slice(&t.none);
        t.p.add_export(comp_imp, "Comp_SkippedOp", c_op_body);

        let mut c_arch_body = ints(&[0]);
        c_arch_body.extend(t.p.tag("Expression1", "ObjectProperty", &[0x01]));
        c_arch_body.extend_from_slice(&t.none);
        let c_arch = t.p.add_export(comp_imp, "Comp_ArchSkippedExpr1", c_arch_body);

        let mut c_child_body = ints(&[0]);
        c_child_body.extend_from_slice(&t.none);
        let mut c_child = Export::new(comp_imp, "Comp_ChildInheritsSkippedExpr1", c_child_body);
        c_child.archetype = c_arch;
        t.p.add_export_with(c_child);

        // 4. Direct skip on VehiclePassengerExpressionEvaluator.bNotInVehicle (action_skill::resident_prop_off).
        let mut v_body = ints(&[0]);
        v_body.extend(t.p.tag("bNotInVehicle", "IntProperty", &[0x01]));
        v_body.extend_from_slice(&t.none);
        t.p.add_export(veh_imp, "Veh_SkippedFlag", v_body);

        t.build()
    };

    let defs = DefStore::from_synthetic(
        &dir,
        &[
            ("GearboxFramework.upk", gbx_pkg.as_slice()),
            ("WillowGame.upk", willow_pkg.as_slice()),
            ("GD_859Skip.upk", data_pkg.as_slice()),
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

    let skill_direct = vm
        .defs
        .find(&mut vm.space, &ObjectPath::parse("GD_859Skip.Skill_ArchSkippedDef").unwrap())
        .unwrap()
        .unwrap();
    let skill_inh = vm
        .defs
        .find(&mut vm.space, &ObjectPath::parse("GD_859Skip.Skill_ChildInheritsSkippedDef").unwrap())
        .unwrap()
        .unwrap();
    let comp_op = vm
        .defs
        .find(&mut vm.space, &ObjectPath::parse("GD_859Skip.Comp_SkippedOp").unwrap())
        .unwrap()
        .unwrap();
    let comp_inh = vm
        .defs
        .find(
            &mut vm.space,
            &ObjectPath::parse("GD_859Skip.Comp_ChildInheritsSkippedExpr1").unwrap(),
        )
        .unwrap()
        .unwrap();
    let veh_skip = vm
        .defs
        .find(&mut vm.space, &ObjectPath::parse("GD_859Skip.Veh_SkippedFlag").unwrap())
        .unwrap()
        .unwrap();

    // Direct & inherited skipped Skill.Definition must refuse NotRead instead of returning Active!
    for (label, s) in [
        ("direct Skill.Definition skip", skill_direct),
        ("inherited Skill.Definition skip", skill_inh),
    ] {
        let before = vm.space.heap.committed_writes();
        let err = calculate_state_based_on_constraints(&mut vm, s, true).unwrap_err();
        assert!(
            matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotRead && n.what.contains("skipped")),
            "{label}: expected NotRead, got {err:?}"
        );
        assert_eq!(vm.space.heap.committed_writes(), before, "{label}: 0 writes");
    }

    // Direct & inherited skipped CompoundExpressionEvaluator properties must refuse NotRead!
    for (label, c) in [
        ("direct Compound.Operator skip", comp_op),
        ("inherited Compound.Expression1 skip", comp_inh),
    ] {
        let before = vm.space.heap.committed_writes();
        let err = ow_combat::death::evaluate_compound_expression_off(&mut vm, c, None).unwrap_err();
        assert!(
            matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotRead && n.what.contains("skipped")),
            "{label}: expected NotRead, got {err:?}"
        );
        assert_eq!(vm.space.heap.committed_writes(), before, "{label}: 0 writes");
    }

    // Skipped VehiclePassengerExpressionEvaluator.bNotInVehicle via action_skill::Pack refuses NotRead!
    let obj_c = vm.find_class("GearboxFramework.Object").unwrap();
    let veh_c = vm.find_class("WillowGame.VehiclePassengerExpressionEvaluator").unwrap();
    let n_ctx = vm.space.names.intern("Context");
    let n_ret = vm.space.names.intern("ReturnValue");
    let f_veh = vm
        .declare_function(
            FunctionDecl::native(
                ObjectPath::parse(crate::action_skill::NATIVE_PATHS[6]).unwrap(),
                crate::action_skill::NATIVE_PATHS[6],
            )
            .with_owner(veh_c)
            .with_params(vec![PropertyDecl::new(n_ctx, PropKind::Object { class: obj_c })])
            .with_result(
                PropertyDecl::new(n_ret, PropKind::Bool)
                    .with_flags(PropertyDecl::PARAM | PropertyDecl::RETURN),
            ),
        )
        .unwrap();
    crate::action_skill::Pack.register(&mut vm).unwrap();
    let before = vm.space.heap.committed_writes();
    let err = vm.call(f_veh, Some(veh_skip), vec![Value::Object(None)]).unwrap_err();
    assert!(
        matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotRead && n.what.contains("skipped")),
        "skipped bNotInVehicle must refuse NotRead, got {err:?}"
    );
    assert_eq!(vm.space.heap.committed_writes(), before);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn pre_sol_compound_and_constraints_mark_after_partial_writes_and_ancestry_precedes_residency() {
    let mut h = Harness::new(ParityMode::Off);
    let obj_kind = PropKind::Object { class: h.object_c };

    // 1. CompoundExpressionEvaluator: Expression1 writes a slot and returns true (And), then Expression2 is slotless
    //    (unloaded -> NotRead) -> must carry PARTIAL_WRITES_PREFIX!
    let flag_decl = PropertyDecl::new(h.vm.space.names.intern("Flag"), PropKind::Bool);
    let mutating_c = h
        .vm
        .space
        .classes
        .define("Test.MutatingEval", Some(h.object_c), vec![flag_decl])
        .unwrap();
    let n_ctx = h.vm.space.names.intern("Context");
    let n_ret = h.vm.space.names.intern("ReturnValue");
    let f_mut_eval = h
        .vm
        .declare_function(
            FunctionDecl::native(
                ObjectPath::parse("Test.MutatingEval.Evaluate").unwrap(),
                "Test.MutatingEval.Evaluate",
            )
            .with_owner(mutating_c)
            .with_params(vec![PropertyDecl::new(n_ctx, obj_kind.clone())])
            .with_result(
                PropertyDecl::new(n_ret, PropKind::Bool)
                    .with_flags(PropertyDecl::PARAM | PropertyDecl::RETURN),
            ),
        )
        .unwrap();
    h.vm.declare_method(mutating_c, "Evaluate", None, f_mut_eval).unwrap();
    let p_flag = h.vm.space.prop(mutating_c, "Flag").unwrap();
    h.vm.register_native_for(
        f_mut_eval,
        Rc::new(move |c| {
            let me = c.this.unwrap();
            c.vm.space.write(me, PropAddr::scalar(p_flag), Value::Bool(true))?;
            Ok(Value::Bool(true))
        }),
    )
    .unwrap();

    let ev1 = h.vm.instantiate(mutating_c, "MutEval1").unwrap();
    let ev2_slotless = h
        .vm
        .space
        .alloc_stand_in(
            mutating_c,
            "SlotlessEval2",
            ow_object::heap::Origin::Default { class: mutating_c },
        )
        .unwrap();
    let comp = h.vm.instantiate(h.compound_c, "CompPartial").unwrap();
    h.set(comp, "Operator", Value::Byte(1)); // And
    h.set(comp, "Expression1", Value::Object(Some(ev1)));
    h.set(comp, "Expression2", Value::Object(Some(ev2_slotless)));

    let err = ow_combat::death::evaluate_compound_expression_off(&mut h.vm, comp, None).unwrap_err();
    assert!(
        matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotRead && n.what.starts_with(ow_core::notyet::PARTIAL_WRITES_PREFIX)),
        "post-write refusal in CompoundExpressionEvaluator must carry PARTIAL_WRITES_PREFIX, got {err:?}"
    );

    // 2. Ancestry before residency on WeaponActionAvailableExpressionEvaluator:
    //    slotless non-WillowPlayerController refuses with non-controller NotRead (not unloaded-handle NotRead).
    let weapon_c = h
        .vm
        .space
        .classes
        .define("WillowGame.WeaponActionAvailableExpressionEvaluator", Some(h.object_c), vec![])
        .unwrap();
    let f_weap = h
        .vm
        .declare_function(
            FunctionDecl::native(
                ObjectPath::parse(crate::action_skill::NATIVE_PATHS[8]).unwrap(),
                crate::action_skill::NATIVE_PATHS[8],
            )
            .with_owner(weapon_c)
            .with_params(vec![PropertyDecl::new(n_ctx, obj_kind)])
            .with_result(
                PropertyDecl::new(n_ret, PropKind::Bool)
                    .with_flags(PropertyDecl::PARAM | PropertyDecl::RETURN),
            ),
        )
        .unwrap();
    crate::action_skill::Pack.register(&mut h.vm).unwrap();
    let weap_eval = h.vm.instantiate(weapon_c, "WeapEval").unwrap();
    let non_wpc_slotless = h
        .vm
        .space
        .alloc_stand_in(
            mutating_c,
            "SlotlessNonWpc",
            ow_object::heap::Origin::Default { class: mutating_c },
        )
        .unwrap();
    let loads_before = h.vm.defs.load_transitions();
    let ret = h
        .vm
        .call(f_weap, Some(weap_eval), vec![Value::Object(Some(non_wpc_slotless))])
        .expect("ancestry check must precede residency on WeaponActionAvailableExpressionEvaluator and return false for non-WPC")
        .ret;
    assert_eq!(ret, Value::Bool(false));
    assert_eq!(h.vm.defs.load_transitions(), loads_before);
}

/// Sol r1 findings 2, 3, and 9 (#859):
/// - Finding 2: UnrealScript `Skill.Activate` evaluates constraints ONCE (not twice!) via cached preflight state,
///   and a stateful constraint evaluator that writes before a later preflight refusal causes that refusal to carry
///   `PARTIAL_WRITES_PREFIX`.
/// - Finding 3: UnrealScript `Skill.Activate` (with `BuildSkillEffects`) preflights `SkillEffectDefinitions` BEFORE
///   `RegisterBehaviorConsumer` runs, so an unsupported target (`TARGET_Enemies`) refuses without stranding a
///   registered consumer handle, and fixing the target lets retry succeed without duplicate registration.
/// - Finding 9: Cold wrong-class `BehaviorProviderDefinition` refuses with a class-ancestry `VmError::Script` BEFORE
///   `ensure_resident` on BOTH `skill_activate` and UnrealScript `Skill.Activate`.
#[test]
fn sol_r1_findings_2_3_and_9_script_activate_single_constraint_eval_effects_preflight_and_provider_ancestry() {
    use ow_defs::identity::IdentityPolicy;
    use ow_object::heap::Origin;
    use ow_package::testkit::reflect::{toy_array_of, toy_struct};
    use ow_package::testkit::script::{Asm, FunctionSpec, Param, ScriptToy};
    use std::cell::Cell;

    const SCRIPT: u32 = 0x1 | 0x2 | 0x20000;
    const NATIVE: u32 = 0x400 | 0x20000;
    const STATIC_NATIVE: u32 = 0x400 | 0x2000 | 0x20000;
    const OUT_PARAM: u64 = 0x100;

    // 1. Build GearboxFramework.upk with BehaviorKernel + BehaviorProviderDefinition + ExpressionEvaluator.
    let mut gf = ScriptToy::with_imports(&[
        "Class",
        "Function",
        "ScriptStruct",
        "ObjectProperty",
        "IntProperty",
        "BoolProperty",
        "NameProperty",
        "ByteProperty",
        "ArrayProperty",
        "StructProperty",
    ]);
    let gf_obj = gf.class("Object", 0);
    let bk = gf.class("BehaviorKernel", gf_obj);
    let handle_s = toy_struct(&mut gf, bk, "BehaviorConsumerHandle", None);
    let _ = gf.prop("Int", handle_s, "PID", 0, 0);
    let gf_obj_param = |name: &str| Param {
        type_ref: gf_obj,
        ..Param::new("Object", name)
    };
    let _ = gf.function(
        bk,
        "RegisterBehaviorConsumer",
        &[gf_obj_param("Consumer")],
        Some(("Struct", handle_s)),
        &[],
        &FunctionSpec::new(STATIC_NATIVE, "RegisterBehaviorConsumer"),
        |_| None,
    );
    let _ = gf.function(
        bk,
        "IntializeBehaviorProviderForConsumer",
        &[
            Param { type_ref: handle_s, ..Param::new("Struct", "ConsumerHandle") },
            gf_obj_param("ProviderDefinition"),
        ],
        None,
        &[],
        &FunctionSpec::new(STATIC_NATIVE, "IntializeBehaviorProviderForConsumer"),
        |_| None,
    );
    let _ = gf.function(
        bk,
        "BeginNondeterministicProviderRegistration",
        &[Param { type_ref: handle_s, ..Param::new("Struct", "ConsumerHandle") }],
        None,
        &[],
        &FunctionSpec::new(STATIC_NATIVE, "BeginNondeterministicProviderRegistration"),
        |_| None,
    );
    let _ = gf.function(
        bk,
        "ForceUnregisterBehaviorConsumer",
        &[Param { type_ref: handle_s, flags: OUT_PARAM, ..Param::new("Struct", "ConsumerHandle") }],
        None,
        &[],
        &FunctionSpec::new(STATIC_NATIVE, "ForceUnregisterBehaviorConsumer"),
        |_| None,
    );
    let bpd_c = gf.class("BehaviorProviderDefinition", gf_obj);
    let seq_s = toy_struct(&mut gf, bpd_c, "BehaviorSequenceData", None);
    let _ = gf.prop("Name", seq_s, "BehaviorSequenceName", 0, 0);
    let _ = gf.prop("Bool", seq_s, "bEnabledOnSpawn", 0, 0);
    let _ = gf.prop("Object", seq_s, "CustomEnableCondition", 0, gf_obj);
    let _ = toy_array_of(&mut gf, bpd_c, "BehaviorSequences", "Struct", seq_s);
    let eval_c = gf.class("ExpressionEvaluator", gf_obj);
    let _ = gf.function(
        eval_c,
        "Evaluate",
        &[gf_obj_param("Context")],
        Some(("Bool", 0)),
        &[],
        &FunctionSpec::new(NATIVE, "Evaluate"),
        |_| None,
    );
    let gf_bytes = gf.build();

    // 2. Build WillowGame.upk with SkillDefinition (SkillEffectDefinitions + SkillConstraints + BPD),
    //    Skill (Grade, SkillEffects, BuildSkillEffects, AddSkillEffect, Activate).
    let mut t = ScriptToy::with_imports(&[
        "Class",
        "Function",
        "ScriptStruct",
        "ObjectProperty",
        "BoolProperty",
        "ByteProperty",
        "IntProperty",
        "IntAttributeProperty",
        "FloatProperty",
        "StrProperty",
        "NameProperty",
        "ArrayProperty",
        "StructProperty",
    ]);
    let gf_pkg = t.p.add_import("Core", "Package", 0, "GearboxFramework");
    let object = t.p.add_import("Core", "Class", gf_pkg, "Object");
    let imp_bk = t.p.add_import("Core", "Class", gf_pkg, "BehaviorKernel");
    let imp_handle_s = t.p.add_import("Core", "ScriptStruct", imp_bk, "BehaviorConsumerHandle");
    let imp_bk_reg = t.p.add_import("Core", "Function", imp_bk, "RegisterBehaviorConsumer");
    let imp_bk_init = t.p.add_import("Core", "Function", imp_bk, "IntializeBehaviorProviderForConsumer");
    let imp_bk_begin = t.p.add_import("Core", "Function", imp_bk, "BeginNondeterministicProviderRegistration");

    let wpc = t.class("WillowPlayerController", object);
    let _p_scratch = t.prop("Int", wpc, "ScratchCounter", 0, 0);

    let init_s = toy_struct(&mut t, 0, "AttributeInitializationData", None);
    let _ = t.prop("Float", init_s, "BaseValueConstant", 0, 0);
    let _ = t.prop("Object", init_s, "BaseValueAttribute", 0, object);
    let _ = t.prop("Object", init_s, "InitializationDefinition", 0, object);
    let _ = t.prop("Float", init_s, "BaseValueScaleConstant", 0, 0);

    let bonus_s = toy_struct(&mut t, 0, "BonusUpgrade", None);
    let _ = t.prop("Int", bonus_s, "GradeToApplyAt", 0, 0);
    let _ = t.prop("Float", bonus_s, "Modifier", 0, 0);

    let skill_def = t.class("SkillDefinition", object);
    let effect_s = toy_struct(&mut t, skill_def, "SkillEffectData", None);
    let _ = t.prop("Object", effect_s, "AttributeToModify", 0, object);
    let _ = t.prop("Byte", effect_s, "ModifierType", 0, 0);
    let _ = t.prop("Byte", effect_s, "EffectTarget", 0, 0);
    let _ = t.prop("Bool", effect_s, "bIncludeSelfAsTarget", 0, 0);
    let _ = t.prop("Byte", effect_s, "TargetCriteria", 0, 0);
    let _ = t.prop("Name", effect_s, "TargetInstanceDataName", 0, 0);
    let _ = t.prop("Int", effect_s, "GradeToStartApplyingEffect", 0, 0);
    let _ = t.prop("Int", effect_s, "PerGradeUpgradeInterval", 0, 0);
    let _ = t.prop("Struct", effect_s, "BaseModifierValue", 0, init_s);
    let _ = t.prop("Struct", effect_s, "PerGradeUpgrade", 0, init_s);
    let _ = toy_array_of(&mut t, effect_s, "BonusUpgradeList", "Struct", bonus_s);

    let constraint_s = toy_struct(&mut t, skill_def, "SkillConstraintData", None);
    let _ = t.prop("Bool", constraint_s, "bApplyConstraintOnActivatation", 0, 0);
    let _ = t.prop("Bool", constraint_s, "bApplyConstraintWhileActive", 0, 0);
    let _ = t.prop("Bool", constraint_s, "bApplyConstraintWhilePaused", 0, 0);
    let _ = t.prop("Object", constraint_s, "Evaluator", 0, object);
    let _ = toy_array_of(&mut t, constraint_s, "EvaluatorDefinitions", "Object", object);
    let _ = t.prop("Byte", constraint_s, "OnFailure", 0, 0);

    let p_bpd = t.prop("Object", skill_def, "BehaviorProviderDefinition", 0, object);
    let _ = t.prop("Object", skill_def, "SkillVisionModeCoordinatedEffect", 0, object);
    let _ = toy_array_of(&mut t, skill_def, "SkillConstraints", "Struct", constraint_s);
    let _ = toy_array_of(&mut t, skill_def, "SkillEffectDefinitions", "Struct", effect_s);
    let _ = t.prop("Float", skill_def, "SkillEffectUpdateIterval", 0, 0);

    let skill = t.class("Skill", object);
    let applied_s = toy_struct(&mut t, skill, "AppliedSkillEffect", None);
    let _ = t.prop("Struct", applied_s, "EffectData", 0, effect_s);
    let _ = t.prop("Object", applied_s, "Modifier", 0, object);
    let _ = toy_array_of(&mut t, applied_s, "Contexts", "Object", object);

    let p_def = t.prop("Object", skill, "Definition", 0, skill_def);
    let _p_inst = t.prop("Object", skill, "SkillInstigator", 0, object);
    let p_state = t.prop("Byte", skill, "SkillState", 0, 0);
    let p_handle = t.prop("Struct", skill, "ConsumerHandle", 0, imp_handle_s);
    let _p_grade = t.prop("IntAttribute", skill, "Grade", 0, 0);
    let _p_next = t.prop("Float", skill, "NextContextUpdateTime", 0, 0);
    let _p_effects = toy_array_of(&mut t, skill, "SkillEffects", "Struct", applied_s);

    let f_calc_state = t
        .function(
            skill,
            "CalculateStateBasedOnConstraints",
            &[Param::new("Bool", "bActivation")],
            Some(("Byte", 0)),
            &[],
            &FunctionSpec::new(NATIVE, "CalculateStateBasedOnConstraints"),
            |_| None,
        )
        .function;
    let f_build_effects = t
        .function(
            skill,
            "BuildSkillEffects",
            &[],
            None,
            &[],
            &FunctionSpec::new(NATIVE, "BuildSkillEffects"),
            |_| None,
        )
        .function;

    // UnrealScript `Skill.Activate`:
    //   SkillState = CalculateStateBasedOnConstraints(true);
    //   if (SkillState != 0) {
    //     ConsumerHandle = BehaviorKernel.RegisterBehaviorConsumer(self);
    //     BehaviorKernel.IntializeBehaviorProviderForConsumer(ConsumerHandle, Definition.BehaviorProviderDefinition);
    //     BehaviorKernel.BeginNondeterministicProviderRegistration(ConsumerHandle);
    //     BuildSkillEffects();
    //     return true;
    //   }
    //   return false;
    t.function(skill, "Activate", &[], Some(("Bool", 0)), &[], &FunctionSpec::new(SCRIPT, "Activate"), |_| {
        let mut a = Asm::new();
        a.stmt().raw(&[0x0F]).instance(p_state).final_function(f_calc_state, |a| {
            a.raw(&[0x27]); // True
        });
        let j_skip = a.stmt().jump_if_not(|a| {
            a.raw(&[0x38, 0x3B]).instance(p_state);
        });
        a.stmt().raw(&[0x0F]).instance(p_handle).class_context(imp_bk, |a| {
            a.final_function(imp_bk_reg, |a| {
                a.self_();
            });
        });
        a.stmt().class_context(imp_bk, |a| {
            a.final_function(imp_bk_init, |a| {
                a.instance(p_handle);
                a.context(|a| { a.instance(p_def); }, |a| { a.instance(p_bpd); });
            });
        });
        a.stmt().class_context(imp_bk, |a| {
            a.final_function(imp_bk_begin, |a| {
                a.instance(p_handle);
            });
        });
        a.stmt().final_function(f_build_effects, |_| {});
        a.stmt().raw(&[0x04, 0x27]);
        a.patch(j_skip);
        a.stmt().raw(&[0x04, 0x28]);
        a.end();
        Some(a)
    });

    let wg_bytes = t.build();
    let dir = std::env::temp_dir().join(format!("ow_sol_r1_239_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("GearboxFramework.upk"), &gf_bytes).unwrap();
    std::fs::write(dir.join("WillowGame.upk"), &wg_bytes).unwrap();

    let defs = DefStore::open(dir.clone(), IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
    let mut vm = Vm::new(
        ObjectSpace::new(),
        defs,
        Rc::new(AttributeSystem::standard().unwrap()),
        ParityMode::Off,
    );
    let eval_calls = Rc::new(Cell::new(0u32));
    let eval_mutates = Rc::new(Cell::new(false));
    let eval_ret = Rc::new(Cell::new(true));
    let build_calls = Rc::new(Cell::new(0u32));

    ow_vm::natives_core::Pack.register(&mut vm).unwrap();
    let _ = vm.find_class("GearboxFramework.BehaviorKernel").unwrap();
    let _ = vm.find_class("GearboxFramework.BehaviorProviderDefinition").unwrap();
    let _ = vm.find_class("GearboxFramework.ExpressionEvaluator").unwrap();
    let _ = vm.find_class("WillowGame.Skill").unwrap();
    let _ = vm.find_class("WillowGame.SkillDefinition").unwrap();
    let _ = vm.find_class("WillowGame.WillowPlayerController").unwrap();
    ow_behavior::kernel::natives::Pack.register(&mut vm).unwrap();
    crate::action_skill::Pack.register(&mut vm).unwrap();

    // Register stateful constraint evaluator & BuildSkillEffects native.
    {
        let calls = eval_calls.clone();
        let mutates = eval_mutates.clone();
        let ret = eval_ret.clone();
        ow_combat::hit::bind_fn(&mut vm, "GearboxFramework.ExpressionEvaluator.Evaluate", move |c| {
            calls.set(calls.get() + 1);
            if mutates.get()
                && let Ok(Value::Object(Some(ctx))) = c.arg(0)
            {
                let cls = c.vm.space.heap.get(*ctx)?.class;
                if let Some(p) = c.vm.space.prop(cls, "ScratchCounter") {
                    c.vm.space.write(*ctx, PropAddr::scalar(p), Value::Int(calls.get() as i32))?;
                }
            }
            Ok(Value::Bool(ret.get()))
        })
        .unwrap();
    }
    {
        let bcalls = build_calls.clone();
        ow_combat::hit::bind_fn(&mut vm, "WillowGame.Skill.BuildSkillEffects", move |c| {
            bcalls.set(bcalls.get() + 1);
            let skill = c.this.unwrap();
            let sk_c = c.vm.space.heap.get(skill)?.class;
            let p_def = c.vm.space.prop(sk_c, "Definition").unwrap();
            let Value::Object(Some(def)) = *c.vm.space.read(skill, PropAddr::scalar(p_def))? else {
                return Ok(Value::None);
            };
            let inst = get_effect_instigator(c.vm, skill)?;
            let def_c = c.vm.space.heap.get(def)?.class;
            let p_defs = c.vm.space.prop(def_c, "SkillEffectDefinitions").unwrap();
            let defs = c.vm.space.read(def, PropAddr::scalar(p_defs))?.elements().unwrap().to_vec();
            for ed in defs {
                add_skill_effect(c.vm, skill, inst, ed)?;
            }
            Ok(Value::None)
        })
        .unwrap();
    }

    // Define Core.AttributeModifier and Engine.AttributeDefinition so AddSkillEffect & preflight run.
    let gf_obj_c = vm.find_class("GearboxFramework.Object").unwrap();
    let _mod_c = reg_class(
        &mut vm.space,
        "Core.AttributeModifier",
        Some(gf_obj_c),
        vec![
            ("Type", PropKind::Byte { enum_: None }),
            ("Value", PropKind::Float),
        ],
    );
    let attr_def_c = reg_class(
        &mut vm.space,
        "Engine.AttributeDefinition",
        Some(gf_obj_c),
        vec![
            ("ContextResolverChain", PropKind::Array(Box::new(PropKind::Object { class: gf_obj_c }))),
            ("ValueResolverChain", PropKind::Array(Box::new(PropKind::Object { class: gf_obj_c }))),
        ],
    );
    let attr_def = vm.instantiate(attr_def_c, "AttrDef_Enemies").unwrap();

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
    let set_field = |vm: &Vm, sv: &mut ow_object::value::StructValue, name: &str, v: Value| {
        let layout = vm.space.classes.struct_layout(sv.ty).unwrap();
        let nid = vm.space.names.find(name).unwrap();
        let (idx, _) = layout.field(nid).unwrap();
        sv.fields[idx as usize] = v;
    };

    let pc_c = vm.find_class("WillowGame.WillowPlayerController").unwrap();
    let def_c = vm.find_class("WillowGame.SkillDefinition").unwrap();
    let sk_c = vm.find_class("WillowGame.Skill").unwrap();
    let ev_c = vm.find_class("GearboxFramework.ExpressionEvaluator").unwrap();
    let pc = vm.instantiate(pc_c, "PC").unwrap();
    let def = vm.instantiate(def_c, "Def").unwrap();
    let sk = vm.instantiate(sk_c, "Sk").unwrap();
    let ev = vm.instantiate(ev_c, "Ev").unwrap();
    let vision = vm.instantiate(gf_obj_c, "Vis").unwrap();

    // Populate constraint row & invalid handle.
    let con_sid = vm.space.classes.struct_by_path("WillowGame.SkillDefinition.SkillConstraintData").unwrap();
    let mut con = vm.space.classes.struct_layout(con_sid).unwrap().zero().as_struct().unwrap().clone();
    set_field(&vm, &mut con, "bApplyConstraintOnActivatation", Value::Bool(true));
    set_field(&vm, &mut con, "Evaluator", Value::Object(Some(ev)));
    set_field(&vm, &mut con, "OnFailure", Value::Byte(0));
    set(&mut vm, def, "SkillConstraints", Value::array(vec![Value::Struct(Rc::new(con))]));
    set(&mut vm, sk, "Definition", Value::Object(Some(def)));
    set(&mut vm, sk, "SkillInstigator", Value::Object(Some(pc)));
    set(&mut vm, sk, "Grade", Value::Int(1));
    let handle_sid = vm.space.classes.struct_by_path("GearboxFramework.BehaviorKernel.BehaviorConsumerHandle").unwrap();
    let mut inv = vm.space.classes.struct_layout(handle_sid).unwrap().zero().as_struct().unwrap().clone();
    set_field(&vm, &mut inv, "PID", Value::Int(-1));
    set(&mut vm, sk, "ConsumerHandle", Value::Struct(Rc::new(inv)));

    let f_activate = vm.find_function(SKILL_ACTIVATE).unwrap();

    // --- Finding 9: Cold wrong-class BehaviorProviderDefinition refuses ancestry BEFORE ensure_resident ---
    let cold_wrong_bpd = vm
        .space
        .alloc_stand_in(pc_c, "ColdWrongBpd", Origin::Default { class: pc_c })
        .unwrap();
    set(&mut vm, def, "BehaviorProviderDefinition", Value::Object(Some(cold_wrong_bpd)));
    let err_script_bpd = vm.call(f_activate, Some(sk), vec![]).unwrap_err();
    assert!(
        matches!(err_script_bpd, VmError::Script { ref message, .. } if message.contains("not a behavior provider")),
        "script Activate must reject cold wrong-class provider on ancestry BEFORE residency, got {err_script_bpd:?}"
    );
    set(&mut vm, def, "BehaviorProviderDefinition", Value::Object(None));
    {
        let mut h = Harness::new(ParityMode::Off);
        let cold_wrong = h
            .vm
            .space
            .alloc_stand_in(h.pawn_c, "ColdWrongBpdDirect", Origin::Default { class: h.pawn_c })
            .unwrap();
        let d = h.make_skill_def("SkillDef_ColdWrongBpd");
        h.set(d, "BehaviorProviderDefinition", Value::Object(Some(cold_wrong)));
        let s = h.make_skill("Skill_ColdWrongBpd", d, 1);
        let err_direct_bpd = skill_activate(&mut h.vm, s).unwrap_err();
        assert!(
            matches!(err_direct_bpd, VmError::Script { ref message, .. } if message.contains("not a behavior provider")),
            "direct skill_activate must reject cold wrong-class provider on ancestry BEFORE residency, got {err_direct_bpd:?}"
        );
    }

    // --- Finding 2: Stateful constraint evaluator writes before a later preflight refusal -> single eval + PARTIAL_WRITES_PREFIX ---
    eval_calls.set(0);
    eval_mutates.set(true);
    eval_ret.set(true);
    set(&mut vm, def, "SkillVisionModeCoordinatedEffect", Value::Object(Some(vision)));
    let err_partial = vm.call(f_activate, Some(sk), vec![]).unwrap_err();
    assert_eq!(eval_calls.get(), 1, "constraint evaluator must run exactly once on refusal");
    assert!(
        matches!(err_partial, VmError::NotYet(ref n) if n.missing == Missing::NotPorted && n.what.starts_with(ow_core::notyet::PARTIAL_WRITES_PREFIX)),
        "refusal after stateful constraint evaluator write must carry PARTIAL_WRITES_PREFIX, got {err_partial:?}"
    );
    set(&mut vm, def, "SkillVisionModeCoordinatedEffect", Value::Object(None));
    eval_mutates.set(false);

    // --- Finding 3: Unsupported SkillEffectDefinitions refuses BEFORE RegisterBehaviorConsumer (no stranded consumer!) ---
    let eff_sid = vm.space.classes.struct_by_path("WillowGame.SkillDefinition.SkillEffectData").unwrap();
    let init_sid = vm.space.classes.struct_by_path("WillowGame.AttributeInitializationData").unwrap();
    let mut base_init = vm.space.classes.struct_layout(init_sid).unwrap().zero().as_struct().unwrap().clone();
    set_field(&vm, &mut base_init, "BaseValueConstant", Value::Float(10.0));
    set_field(&vm, &mut base_init, "BaseValueScaleConstant", Value::Float(1.0));
    let mut bad_eff = vm.space.classes.struct_layout(eff_sid).unwrap().zero().as_struct().unwrap().clone();
    set_field(&vm, &mut bad_eff, "AttributeToModify", Value::Object(Some(attr_def)));
    set_field(&vm, &mut bad_eff, "EffectTarget", Value::Byte(3)); // TARGET_Enemies (unsupported)
    set_field(&vm, &mut bad_eff, "BaseModifierValue", Value::Struct(Rc::new(base_init.clone())));
    set_field(&vm, &mut bad_eff, "PerGradeUpgrade", Value::Struct(Rc::new(base_init.clone())));
    set(&mut vm, def, "SkillEffectDefinitions", Value::array(vec![Value::Struct(Rc::new(bad_eff))]));

    eval_calls.set(0);
    let w_before_eff = vm.space.heap.committed_writes();
    let err_eff = vm.call(f_activate, Some(sk), vec![]).unwrap_err();
    assert_eq!(eval_calls.get(), 1, "constraint evaluator must run once before effects preflight refusal");
    assert!(
        matches!(err_eff, VmError::NotYet(ref n) if n.missing == Missing::NotRead && n.what.contains("TARGET_Enemies")),
        "expected NotRead for TARGET_Enemies in SkillEffectDefinitions preflight, got {err_eff:?}"
    );
    assert_eq!(vm.space.heap.committed_writes(), w_before_eff, "effects preflight refusal must make 0 writes");
    assert_eq!(
        ow_behavior::kernel::natives::process_of(&vm, sk).unwrap(),
        None,
        "unsupported SkillEffectDefinitions must NOT strand a registered behavior consumer"
    );
    assert_eq!(build_calls.get(), 0, "BuildSkillEffects must not run when preflight refuses");

    // --- Fix SkillEffectDefinitions to clean no-attr effect & retry -> succeeds cleanly with single constraint eval! ---
    let mut ok_eff = vm.space.classes.struct_layout(eff_sid).unwrap().zero().as_struct().unwrap().clone();
    set_field(&vm, &mut ok_eff, "AttributeToModify", Value::Object(None));
    set_field(&vm, &mut ok_eff, "EffectTarget", Value::Byte(1)); // TARGET_Self
    set_field(&vm, &mut ok_eff, "BaseModifierValue", Value::Struct(Rc::new(base_init.clone())));
    set_field(&vm, &mut ok_eff, "PerGradeUpgrade", Value::Struct(Rc::new(base_init)));
    set(&mut vm, def, "SkillEffectDefinitions", Value::array(vec![Value::Struct(Rc::new(ok_eff))]));

    eval_calls.set(0);
    assert_eq!(vm.call(f_activate, Some(sk), vec![]).unwrap().ret, Value::Bool(true));
    assert_eq!(eval_calls.get(), 1, "Skill.Activate must evaluate constraints exactly ONCE (never twice)");
    assert_eq!(ow_behavior::kernel::natives::process_of(&vm, sk).unwrap(), Some(0));
    assert_eq!(build_calls.get(), 1);
    assert_eq!(get(&vm, sk, "SkillEffects").elements().unwrap().len(), 1);

    let _ = std::fs::remove_dir_all(&dir);
}

/// Sol r1 finding 4 (#859): `Skill.Refresh` / `Skill.ForceRefresh` validates `ObjectPropertyAttributeValueResolver`
/// target properties on resolved contexts BEFORE detaching old modifiers, so a missing `PropertyName` refuses
/// write-free and leaves existing modifiers attached!
#[test]
fn sol_r1_finding4_refresh_missing_property_name_leaves_old_modifiers_attached() {
    let mut h = Harness::new(ParityMode::Off);
    let speed_attr = h.make_pawn_attr("Attr_Speed", "MoveSpeed", false);
    let missing_prop_attr = h.make_pawn_attr("Attr_MissingProp", "NoSuchPawnProperty", false);

    // Activate cleanly with a constant modifier (PreAdd +15 -> MoveSpeed == 115.0).
    let eff = h.make_effect_data(Some(speed_attr), 1, 1, true, 1, 1, 15.0, 0.0);
    let def = h.make_skill_def("SkillDef_MissingPropRefresh");
    h.set(def, "SkillEffectDefinitions", Value::array(vec![eff]));
    let skill = h.make_skill("Skill_MissingPropRefresh", def, 1);
    assert!(skill_activate(&mut h.vm, skill).unwrap());
    assert_eq!(h.get(h.pawn, "MoveSpeed"), Value::Float(115.0));

    // Mutate the live AppliedSkillEffect's BaseModifierValue.BaseValueAttribute to `missing_prop_attr`.
    let mut rows = h.get(skill, "SkillEffects").elements().unwrap().to_vec();
    let mut app_sv = rows[0].as_struct().unwrap().clone();
    let mut ed_sv = app_sv.fields[0].as_struct().unwrap().clone();
    ed_sv.fields[8] = Value::structure(
        h.init_data_s,
        vec![
            Value::Float(0.0),
            Value::Object(Some(missing_prop_attr)),
            Value::Object(None),
            Value::Float(1.0),
        ],
    );
    app_sv.fields[0] = Value::Struct(Rc::new(ed_sv));
    rows[0] = Value::Struct(Rc::new(app_sv));
    h.set(skill, "SkillEffects", Value::array(rows));

    // ForceRefresh must refuse NotRead for NoSuchPawnProperty with ZERO writes and MoveSpeed STILL 115.0!
    let w_before = h.vm.space.heap.committed_writes();
    let err = skill_force_refresh(&mut h.vm, skill).unwrap_err();
    assert!(
        matches!(
            err,
            VmError::NotYet(ref n)
                if n.missing == Missing::NotRead
                    && n.what.contains("NoSuchPawnProperty")
                    && !n.what.starts_with(ow_core::notyet::PARTIAL_WRITES_PREFIX)
        ),
        "missing PropertyName must refuse write-free in Refresh preflight, got {err:?}"
    );
    assert_eq!(h.vm.space.heap.committed_writes(), w_before, "Refresh must make 0 writes on missing PropertyName");
    assert_eq!(
        h.get(h.pawn, "MoveSpeed"),
        Value::Float(115.0),
        "old modifier must remain attached on Refresh refusal"
    );
}

/// Sol r1 finding 5 (#859): Context preflight in `UpdateSkillEffectContexts` / `AddSkillEffect` does NOT load cold
/// interface packages (e.g. `BalancedActorAttributeContextResolver` -> `Engine.IBalancedActor`) and does NOT
/// spuriously prefix write-free `NotYet` refusals with `"stopped after partial writes: "`.
#[test]
fn sol_r1_finding5_context_preflight_is_load_free_for_interfaces_and_unmarked_when_write_free() {
    use ow_defs::identity::IdentityPolicy;
    use ow_package::testkit::script::ScriptToy;

    let dir = std::env::temp_dir().join(format!("ow_sol_r1_f5_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);

    // Cold Engine.upk exporting Engine.IBalancedActor (not loaded into ClassTable yet!).
    let eng_bytes = {
        let mut eng = ScriptToy::with_imports(&["Class"]);
        let obj = eng.class("Object", 0);
        let iface = eng.class("Interface", obj);
        eng.class("IBalancedActor", iface);
        eng.build()
    };

    let defs = DefStore::from_synthetic(
        &dir,
        &[("Engine.upk", eng_bytes.as_slice())],
        IdentityPolicy::FirstInScanOrder,
        ParityMode::Off,
    )
    .unwrap();
    let mut h = Harness::new(ParityMode::Off);
    h.vm.defs = defs;

    let bal_ctx_c = reg_class(
        &mut h.vm.space,
        "Engine.BalancedActorAttributeContextResolver",
        Some(h.object_c),
        vec![],
    );
    let bal_ctx = h.vm.instantiate(bal_ctx_c, "BalCtx").unwrap();
    let bal_attr = h.vm.instantiate(h.attr_def_c, "Attr_Balanced").unwrap();
    h.set(bal_attr, "ContextResolverChain", Value::array(vec![Value::Object(Some(bal_ctx))]));
    h.set(bal_attr, "ValueResolverChain", Value::array(vec![]));

    let eff = h.make_effect_data(Some(bal_attr), 0, 1, true, 1, 1, 10.0, 0.0);
    let def = h.make_skill_def("SkillDef_BalancedCtx");
    h.set(def, "SkillEffectDefinitions", Value::array(vec![eff]));
    let skill = h.make_skill("Skill_BalancedCtx", def, 1);

    let before_writes = h.vm.space.heap.committed_writes();
    let before_loads = h.vm.defs.load_transitions();
    let before_code = h.vm.class_code_loads();
    let err = skill_activate(&mut h.vm, skill).unwrap_err();
    assert!(
        matches!(
            err,
            VmError::NotYet(ref n)
                if n.missing == Missing::NotRead
                    && !n.what.starts_with(ow_core::notyet::PARTIAL_WRITES_PREFIX)
        ),
        "cold interface context preflight must refuse NotRead without partial-writes prefix, got {err:?}"
    );
    assert_eq!(h.vm.space.heap.committed_writes(), before_writes);
    assert_eq!(h.vm.defs.load_transitions(), before_loads);
    assert_eq!(h.vm.class_code_loads(), before_code);
    assert!(
        h.vm.space.classes.by_path("Engine.IBalancedActor").is_none(),
        "context preflight must not load cold Engine.IBalancedActor package"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

/// Sol r1 finding 6 (#859): When re-adding staged modifiers with notifications enabled during `Skill.Refresh`, if
/// the first row's attribute-change notification deactivates the skill (clearing `SkillEffects`), the outer loop must
/// stop and NOT attach remaining rows to the deactivated skill.
#[test]
fn sol_r1_finding6_reentrant_notification_deactivating_skill_does_not_attach_remaining_modifiers() {
    let mut h = Harness::new(ParityMode::Off);
    // Add a second notified attribute `MaxHealth` on `h.pawn_c`? Better: define a pawn subclass with two stack
    // attributes (`MoveSpeed` notified + `HealthMax`)!
    let speed_attr = h.make_pawn_attr("Attr_Speed", "MoveSpeed", false);
    let health_attr = h.make_pawn_attr("Attr_MaxHealth", "MaxHealth", false);
    // Define `WillowGame.TwoAttrPawn` with two stack attributes (`NotifiedSpeed` notified + `MaxHealth`).
    let mod_c = h.vm.space.classes.by_path("Core.AttributeModifier").unwrap();
    let mut props = stack_triple(&mut h.vm.space, "NotifiedSpeed", mod_c);
    props[0].flags |= PropertyDecl::NOTIFY;
    props.extend(stack_triple(&mut h.vm.space, "MaxHealth", mod_c));
    let pawn2_c = h
        .vm
        .space
        .classes
        .define("WillowGame.TwoAttrPawn", Some(h.pawn_c), props)
        .unwrap();
    link_attr(&mut h.vm.space, pawn2_c, "NotifiedSpeed");
    link_attr(&mut h.vm.space, pawn2_c, "MaxHealth");
    let pawn2 = h.vm.instantiate(pawn2_c, "Pawn_TwoAttr").unwrap();
    h.set(pawn2, "NotifiedSpeed", Value::Float(100.0));
    h.set(pawn2, "NotifiedSpeedBaseValue", Value::Float(100.0));
    h.set(pawn2, "MaxHealth", Value::Float(200.0));
    h.set(pawn2, "MaxHealthBaseValue", Value::Float(200.0));
    h.set(h.controller, "Pawn", Value::Object(Some(pawn2)));
    let _ = speed_attr;

    let notified_speed_attr = h.make_pawn_attr("Attr_NotifiedSpeed", "NotifiedSpeed", false);
    let eff0 = h.make_effect_data(Some(notified_speed_attr), 1, 1, true, 1, 1, 10.0, 0.0);
    let eff1 = h.make_effect_data(Some(health_attr), 1, 1, true, 1, 1, 50.0, 0.0);
    let def = h.make_skill_def("SkillDef_ReentrantDeact");
    h.set(def, "SkillEffectDefinitions", Value::array(vec![eff0, eff1]));
    let skill = h.make_skill("Skill_ReentrantDeact", def, 1);

    assert!(skill_activate(&mut h.vm, skill).unwrap());
    assert_eq!(h.get(pawn2, "NotifiedSpeed"), Value::Float(110.0));
    assert_eq!(h.get(pawn2, "MaxHealth"), Value::Float(250.0));

    // Register a change notification on `WillowGame.TwoAttrPawn` that deactivates `skill` when `NotifiedSpeed`
    // is re-added during `skill_force_refresh`.
    let armed = Rc::new(std::cell::Cell::new(true));
    let armed_cb = armed.clone();
    h.vm.register_attribute_notify(
        "WillowGame.TwoAttrPawn",
        Rc::new(move |vm, _owner, _prop, _forms| {
            if armed_cb.replace(false) {
                skill_deactivate(vm, skill)?;
            }
            Ok(())
        }),
    )
    .unwrap();

    skill_force_refresh(&mut h.vm, skill).unwrap();
    assert_eq!(h.get(skill, "SkillState"), Value::Byte(SkillState::Deactivated.byte()));
    assert!(h.get(skill, "SkillEffects").elements().unwrap().is_empty());
    assert_eq!(h.get(pawn2, "NotifiedSpeed"), Value::Float(100.0), "row 0 modifier must be removed on deactivate");
    assert_eq!(
        h.get(pawn2, "MaxHealth"),
        Value::Float(200.0),
        "row 1 modifier must NOT be attached after row 0 notification deactivated the skill"
    );
    assert!(
        h.get(pawn2, "MaxHealthModifierStack").elements().unwrap().is_empty(),
        "MaxHealthModifierStack must stay empty on deactivated skill"
    );
}

/// Sol r1 finding 7 (#859): `Skill.ForceRefresh` sets the reflected `bForceRefreshModifiersNextTick = true` BEFORE
/// invoking constraint or expiry callbacks, and preserves it as `true` when an expiry deactivates the skill.
#[test]
fn sol_r1_finding7_force_refresh_sets_reflected_flag_before_callbacks_and_preserves_on_expiry() {
    let mut h = Harness::new(ParityMode::Off);
    let speed_attr = h.make_pawn_attr("Attr_Speed", "MoveSpeed", false);
    let eff = h.make_effect_data(Some(speed_attr), 0, 1, true, 1, 1, 15.0, 0.0);

    // 1. Constraint callback observes `bForceRefreshModifiersNextTick == true` during ForceRefresh.
    let ev = h.vm.instantiate(h.custom_eval_c, "Ev_FlagObserver").unwrap();
    let seen_in_constraint = Rc::new(std::cell::Cell::new(None::<bool>));
    declare_native(
        &mut h.vm,
        "Test.CustomEvaluator.Evaluate",
        vec![("ContextSource", PropKind::Object { class: h.object_c }, 0)],
        Some(PropKind::Bool),
    );
    let def1 = h.make_skill_def("SkillDef_ForceFlagConstraint");
    let con = h.make_constraint(Some(ev), vec![], false, true, false, SkillState::Paused);
    h.set(def1, "SkillEffectDefinitions", Value::array(vec![eff.clone()]));
    h.set(def1, "SkillConstraints", Value::array(vec![con]));
    let sk1 = h.make_skill("Skill_ForceFlagConstraint", def1, 1);
    assert!(skill_activate(&mut h.vm, sk1).unwrap());
    h.set(sk1, "bForceRefreshModifiersNextTick", Value::Bool(false));
    {
        let obs = seen_in_constraint.clone();
        ow_combat::hit::bind_fn(&mut h.vm, "Test.CustomEvaluator.Evaluate", move |c| {
            let cls = c.vm.space.heap.get(sk1)?.class;
            let p = c.vm.space.prop(cls, "bForceRefreshModifiersNextTick").unwrap();
            let flag = matches!(c.vm.space.read(sk1, PropAddr::scalar(p))?, Value::Bool(true));
            obs.set(Some(flag));
            Ok(Value::Bool(true))
        })
        .unwrap();
    }
    skill_force_refresh(&mut h.vm, sk1).unwrap();
    assert_eq!(
        seen_in_constraint.get(),
        Some(true),
        "constraint evaluator must observe bForceRefreshModifiersNextTick == true during ForceRefresh"
    );
    assert_eq!(
        h.get(sk1, "bForceRefreshModifiersNextTick"),
        Value::Bool(false),
        "Step 5.5 clears bForceRefreshModifiersNextTick after refreshing active skill"
    );

    // 2. ActionSkill expiry callbacks (`OnActionSkillWantsToDeactivate` & `IsDeactivateBlocked`) observe
    //    `bForceRefreshModifiersNextTick == true`, and unblocked expiry returns with it STILL `true`!
    let as_obj = h.vm.instantiate(h.action_skill_c, "AS_FlagObserver").unwrap();
    let seen_wants = Rc::new(std::cell::Cell::new(None::<bool>));
    let seen_blocked = Rc::new(std::cell::Cell::new(None::<bool>));
    declare_native(
        &mut h.vm,
        "Engine.Pawn.ActionSkillStarted",
        vec![("Def", PropKind::Object { class: h.object_c }, 0)],
        None,
    );
    declare_native(&mut h.vm, "Engine.Pawn.ActionSkillEnded", vec![], None);
    ow_combat::hit::bind_fn(&mut h.vm, "Engine.Pawn.ActionSkillStarted", |_| Ok(Value::None)).unwrap();
    ow_combat::hit::bind_fn(&mut h.vm, "Engine.Pawn.ActionSkillEnded", |_| Ok(Value::None)).unwrap();
    declare_native(&mut h.vm, "WillowGame.ActionSkill.OnActionSkillWantsToDeactivate", vec![], None);
    declare_native(
        &mut h.vm,
        "WillowGame.ActionSkill.IsDeactivateBlocked",
        vec![],
        Some(PropKind::Bool),
    );
    let def2 = h.make_skill_def("SkillDef_ForceFlagExpiry");
    h.set(def2, "DurationType", Value::Byte(1)); // Timed
    h.set(def2, "ActionSkillArchetype", Value::Object(Some(as_obj)));
    h.set(def2, "SkillEffectDefinitions", Value::array(vec![eff]));
    let sk2 = h.make_skill("Skill_ForceFlagExpiry", def2, 1);
    h.set(h.pawn, "MyActionSkill", Value::Object(Some(as_obj)));
    assert!(skill_activate(&mut h.vm, sk2).unwrap());
    h.set(sk2, "StartTime", Value::Float(10.0));
    h.set(sk2, "Duration", Value::Float(5.0));
    h.set(h.world_info, "TimeSeconds", Value::Float(20.0));
    h.set(sk2, "bForceRefreshModifiersNextTick", Value::Bool(false));
    {
        let obs = seen_wants.clone();
        ow_combat::hit::bind_fn(&mut h.vm, "WillowGame.ActionSkill.OnActionSkillWantsToDeactivate", move |c| {
            let cls = c.vm.space.heap.get(sk2)?.class;
            let p = c.vm.space.prop(cls, "bForceRefreshModifiersNextTick").unwrap();
            let flag = matches!(c.vm.space.read(sk2, PropAddr::scalar(p))?, Value::Bool(true));
            obs.set(Some(flag));
            Ok(Value::None)
        })
        .unwrap();
    }
    {
        let obs = seen_blocked.clone();
        ow_combat::hit::bind_fn(&mut h.vm, "WillowGame.ActionSkill.IsDeactivateBlocked", move |c| {
            let cls = c.vm.space.heap.get(sk2)?.class;
            let p = c.vm.space.prop(cls, "bForceRefreshModifiersNextTick").unwrap();
            let flag = matches!(c.vm.space.read(sk2, PropAddr::scalar(p))?, Value::Bool(true));
            obs.set(Some(flag));
            Ok(Value::Bool(false))
        })
        .unwrap();
    }
    skill_force_refresh(&mut h.vm, sk2).unwrap();
    assert_eq!(seen_wants.get(), Some(true), "OnActionSkillWantsToDeactivate must observe force flag == true");
    assert_eq!(seen_blocked.get(), Some(true), "IsDeactivateBlocked must observe force flag == true");
    assert_eq!(h.get(sk2, "SkillState"), Value::Byte(SkillState::Deactivated.byte()));
    assert_eq!(
        h.get(sk2, "bForceRefreshModifiersNextTick"),
        Value::Bool(true),
        "ForceRefresh expiring a skill must return with bForceRefreshModifiersNextTick still true"
    );
}

/// Sol r2 finding 1 (#859): `DesignerAttributeContextResolver` and `InventoryAttributeContextResolver` (plus
/// `SCRIPTED`) refuse `NotYet::not_ported` strictly load-free and script-free across BOTH chain walks in
/// `gather_and_resolve_contexts` (including `[SkillAttributeContextResolver, Designer...]`) AND
/// `preflight_init_resident_on`, without loading cold `GetAttributeContext` class code or executing script.
#[test]
fn sol_r2_finding1_scripted_context_resolvers_refuse_load_free_and_script_free_in_preflight() {
    use ow_defs::identity::IdentityPolicy;
    use ow_package::testkit::script::{Asm, FunctionSpec, Param, ScriptToy};

    const SCRIPT: u32 = 0x0000_0001;
    let dir = std::env::temp_dir().join(format!("ow_sol_r2_f1_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);

    // Cold Engine.upk exporting DesignerAttributeContextResolver & InventoryAttributeContextResolver with
    // UnrealScript `GetAttributeContext` bodies (must NEVER be loaded or run during preflight!).
    let eng_bytes = {
        let mut eng = ScriptToy::with_imports(&["Class", "Function", "ObjectProperty"]);
        let obj = eng.class("Object", 0);
        for cls_name in [
            "DesignerAttributeContextResolver",
            "InventoryAttributeContextResolver",
        ] {
            let cls = eng.class(cls_name, obj);
            eng.function(
                cls,
                "GetAttributeContext",
                &[
                    Param { type_ref: obj, ..Param::new("Object", "Attribute") },
                    Param { type_ref: obj, ..Param::new("Object", "AttributeContextSource") },
                ],
                Some(("Object", obj)),
                &[],
                &FunctionSpec::new(SCRIPT, "GetAttributeContext"),
                |_| {
                    let mut a = Asm::new();
                    a.stmt().raw(&[0x04, 0x2A]); // Return Nothing
                    a.end();
                    Some(a)
                },
            );
        }
        eng.build()
    };

    let defs = DefStore::from_synthetic(
        &dir,
        &[("WillowGame.upk", eng_bytes.as_slice())],
        IdentityPolicy::FirstInScanOrder,
        ParityMode::Off,
    )
    .unwrap();
    let mut h = Harness::new(ParityMode::Off);
    h.vm.defs = defs;

    let designer_c = reg_class(
        &mut h.vm.space,
        "WillowGame.DesignerAttributeContextResolver",
        Some(h.object_c),
        vec![],
    );
    let inv_c = reg_class(
        &mut h.vm.space,
        "WillowGame.InventoryAttributeContextResolver",
        Some(h.object_c),
        vec![],
    );
    let designer_r = h.vm.instantiate(designer_c, "DesignerCtx").unwrap();
    let inv_r = h.vm.instantiate(inv_c, "InvCtx").unwrap();
    let skill_r = h.vm.instantiate(h.skill_ctx_c, "SkillCtx").unwrap();

    // 1. Chain walk at effects_lifecycle.rs:1840 (`[SkillAttributeContextResolver, DesignerAttributeContextResolver]`)
    let attr_skill_designer = h.vm.instantiate(h.attr_def_c, "Attr_SkillThenDesigner").unwrap();
    h.set(
        attr_skill_designer,
        "ContextResolverChain",
        Value::array(vec![Value::Object(Some(skill_r)), Value::Object(Some(designer_r))]),
    );
    h.set(attr_skill_designer, "ValueResolverChain", Value::array(vec![]));

    // 2. Chain walk at effects_lifecycle.rs:1902 (`[InventoryAttributeContextResolver]` and `[Designer...]`)
    let attr_inv = h.vm.instantiate(h.attr_def_c, "Attr_Inv").unwrap();
    h.set(attr_inv, "ContextResolverChain", Value::array(vec![Value::Object(Some(inv_r))]));
    h.set(attr_inv, "ValueResolverChain", Value::array(vec![]));

    let attr_designer = h.vm.instantiate(h.attr_def_c, "Attr_Designer").unwrap();
    h.set(
        attr_designer,
        "ContextResolverChain",
        Value::array(vec![Value::Object(Some(designer_r))]),
    );
    h.set(attr_designer, "ValueResolverChain", Value::array(vec![]));

    for (label, attr) in [
        ("SkillThenDesigner (chain[1..])", attr_skill_designer),
        ("Inventory (general walk)", attr_inv),
        ("Designer (general walk)", attr_designer),
    ] {
        let eff = h.make_effect_data(Some(attr), 0, 1, true, 1, 1, 10.0, 0.0);
        let def = h.make_skill_def(&format!("Def_{label}"));
        h.set(def, "SkillEffectDefinitions", Value::array(vec![eff]));
        let sk = h.make_skill(&format!("Sk_{label}"), def, 1);

        let before_writes = h.vm.space.heap.committed_writes();
        let before_loads = h.vm.defs.load_transitions();
        let before_code = h.vm.class_code_loads();
        let err = skill_activate(&mut h.vm, sk).unwrap_err();
        assert!(
            matches!(
                err,
                VmError::NotYet(ref n)
                    if n.missing == Missing::NotPorted
                        && !n.what.starts_with(ow_core::notyet::PARTIAL_WRITES_PREFIX)
            ),
            "{label}: expected write-free NotPorted refusal, got {err:?}"
        );
        assert_eq!(h.vm.space.heap.committed_writes(), before_writes, "{label}: must make 0 writes");
        assert_eq!(h.vm.defs.load_transitions(), before_loads, "{label}: must make 0 def loads");
        assert_eq!(h.vm.class_code_loads(), before_code, "{label}: must load 0 class code");
    }

    // 3. `preflight_init_resident_on` with Designer & Inventory in BaseValueAttribute also refuses load/script-free.
    for (label, base_attr) in [("init Designer", attr_designer), ("init Inventory", attr_inv)] {
        let mut ed_sv = h.make_effect_data(None, 0, 1, true, 1, 1, 0.0, 0.0).as_struct().unwrap().clone();
        ed_sv.fields[8] = Value::structure(
            h.init_data_s,
            vec![
                Value::Float(0.0),
                Value::Object(Some(base_attr)),
                Value::Object(None),
                Value::Float(1.0),
            ],
        );
        let eff = Value::Struct(Rc::new(ed_sv));
        let def = h.make_skill_def(&format!("Def_{label}"));
        h.set(def, "SkillEffectDefinitions", Value::array(vec![eff]));
        let sk = h.make_skill(&format!("Sk_{label}"), def, 1);

        let before_writes = h.vm.space.heap.committed_writes();
        let before_loads = h.vm.defs.load_transitions();
        let before_code = h.vm.class_code_loads();
        let err = skill_activate(&mut h.vm, sk).unwrap_err();
        assert!(
            matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotPorted),
            "{label}: expected NotPorted in init preflight, got {err:?}"
        );
        assert_eq!(h.vm.space.heap.committed_writes(), before_writes);
        assert_eq!(h.vm.defs.load_transitions(), before_loads);
        assert_eq!(h.vm.class_code_loads(), before_code);
    }

    let _ = std::fs::remove_dir_all(&dir);
}

/// Sol r2 finding 2 (#859): `Skill.ForceRefresh` refuses BEFORE detaching old modifiers when an effect's
/// `BaseValueAttribute` uses a `SCRIPTED` context resolver (e.g. `ProjectileAttributeContextResolver`) that could
/// resolve to an object missing the `ObjectProperty` target.
#[test]
fn sol_r2_finding2_refresh_refuses_scripted_init_context_before_detaching_modifiers() {
    let mut h = Harness::new(ParityMode::Off);
    let speed_attr = h.make_pawn_attr("Attr_Speed", "MoveSpeed", false);

    // Activate cleanly with PreAdd +15 -> MoveSpeed == 115.0.
    let eff = h.make_effect_data(Some(speed_attr), 1, 1, true, 1, 1, 15.0, 0.0);
    let def = h.make_skill_def("SkillDef_ScriptedRefresh");
    h.set(def, "SkillEffectDefinitions", Value::array(vec![eff]));
    let skill = h.make_skill("Skill_ScriptedRefresh", def, 1);
    assert!(skill_activate(&mut h.vm, skill).unwrap());
    assert_eq!(h.get(h.pawn, "MoveSpeed"), Value::Float(115.0));

    // Build an attribute with `Engine.ProjectileAttributeContextResolver` (SCRIPTED) + missing property resolver.
    let proj_ctx_c = reg_class(
        &mut h.vm.space,
        "Engine.ProjectileAttributeContextResolver",
        Some(h.object_c),
        vec![],
    );
    let proj_ctx = h.vm.instantiate(proj_ctx_c, "ProjCtx").unwrap();
    let val_r = h.vm.instantiate(h.prop_val_c, "MissingPropVR").unwrap();
    let missing_name = h.vm.space.names.intern("NoSuchProjectileProp");
    h.set(val_r, "PropertyName", Value::Name(missing_name));
    let scripted_attr = h.vm.instantiate(h.attr_def_c, "Attr_ScriptedMissing").unwrap();
    h.set(
        scripted_attr,
        "ContextResolverChain",
        Value::array(vec![Value::Object(Some(proj_ctx))]),
    );
    h.set(
        scripted_attr,
        "ValueResolverChain",
        Value::array(vec![Value::Object(Some(val_r))]),
    );

    // Mutate the live AppliedSkillEffect's BaseModifierValue.BaseValueAttribute to `scripted_attr`.
    let mut rows = h.get(skill, "SkillEffects").elements().unwrap().to_vec();
    let mut app_sv = rows[0].as_struct().unwrap().clone();
    let mut ed_sv = app_sv.fields[0].as_struct().unwrap().clone();
    ed_sv.fields[8] = Value::structure(
        h.init_data_s,
        vec![
            Value::Float(0.0),
            Value::Object(Some(scripted_attr)),
            Value::Object(None),
            Value::Float(1.0),
        ],
    );
    app_sv.fields[0] = Value::Struct(Rc::new(ed_sv));
    rows[0] = Value::Struct(Rc::new(app_sv));
    h.set(skill, "SkillEffects", Value::array(rows));

    let before_writes = h.vm.space.heap.committed_writes();
    let before_code = h.vm.class_code_loads();
    let err = skill_force_refresh(&mut h.vm, skill).unwrap_err();
    assert!(
        matches!(
            err,
            VmError::NotYet(ref n)
                if n.missing == Missing::NotPorted
                    && !n.what.starts_with(ow_core::notyet::PARTIAL_WRITES_PREFIX)
        ),
        "SCRIPTED init context must refuse write-free NotPorted before detaching modifiers, got {err:?}"
    );
    assert_eq!(h.vm.space.heap.committed_writes(), before_writes, "must make 0 writes before refusal");
    assert_eq!(h.vm.class_code_loads(), before_code, "must load 0 class code");
    assert_eq!(
        h.get(h.pawn, "MoveSpeed"),
        Value::Float(115.0),
        "old modifier must remain attached on scripted-context Refresh refusal"
    );
}

/// Sol r2 finding 3 (#859): Activation preflight runs the full `AddSkillEffect` dry-run checks (including
/// `SkillEffectUpdateIterval` and `NextContextUpdateTime`) BEFORE `RegisterBehaviorConsumer`, so a decode-skipped
/// `SkillEffectUpdateIterval` refuses write-free without stranding a registered behavior consumer!
#[test]
fn sol_r2_finding3_activation_refuses_skipped_update_interval_before_behavior_consumer_registration() {
    use ow_defs::identity::IdentityPolicy;
    use ow_package::testkit::ints;
    use ow_package::testkit::reflect::{toy_array_of, toy_struct};
    use ow_package::testkit::script::{Asm, FunctionSpec, Param, ScriptToy};

    const NATIVE: u32 = 0x0000_0400;
    const SCRIPT: u32 = 0x0000_0001;
    let dir = std::env::temp_dir().join(format!("ow_sol_r2_f3_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);

    let gf_bytes = {
        let mut g = ScriptToy::with_imports(&[
            "Class",
            "Function",
            "ScriptStruct",
            "ObjectProperty",
            "IntProperty",
            "StructProperty",
        ]);
        let object = g.class("Object", 0);
        let bk = g.class("BehaviorKernel", object);
        let handle_s = toy_struct(&mut g, bk, "BehaviorConsumerHandle", None);
        g.prop("Int", handle_s, "PID", 0, 0);
        g.function(
            bk,
            "RegisterBehaviorConsumer",
            &[Param { type_ref: object, ..Param::new("Object", "Consumer") }],
            Some(("Struct", handle_s)),
            &[],
            &FunctionSpec::new(NATIVE, "RegisterBehaviorConsumer"),
            |_| None,
        );
        g.build()
    };

    let wg_bytes = {
        let mut t = ScriptToy::with_imports(&[
            "Class",
            "Function",
            "ScriptStruct",
            "ObjectProperty",
            "BoolProperty",
            "ByteProperty",
            "IntProperty",
            "IntAttributeProperty",
            "FloatProperty",
            "NameProperty",
            "ArrayProperty",
            "StructProperty",
        ]);
        let gf_pkg = t.p.add_import("Core", "Package", 0, "GearboxFramework");
        let object = t.p.add_import("Core", "Class", gf_pkg, "Object");
        let imp_bk = t.p.add_import("Core", "Class", gf_pkg, "BehaviorKernel");
        let imp_handle_s = t.p.add_import("Core", "ScriptStruct", imp_bk, "BehaviorConsumerHandle");
        let imp_bk_reg = t.p.add_import("Core", "Function", imp_bk, "RegisterBehaviorConsumer");

        let init_s = toy_struct(&mut t, 0, "AttributeInitializationData", None);
        t.prop("Float", init_s, "BaseValueConstant", 0, 0);
        t.prop("Object", init_s, "BaseValueAttribute", 0, object);
        t.prop("Object", init_s, "InitializationDefinition", 0, object);
        t.prop("Float", init_s, "BaseValueScaleConstant", 0, 0);

        let bonus_s = toy_struct(&mut t, 0, "BonusUpgrade", None);
        t.prop("Int", bonus_s, "GradeToApplyAt", 0, 0);
        t.prop("Float", bonus_s, "Modifier", 0, 0);

        let skill_def = t.class("SkillDefinition", object);
        let effect_s = toy_struct(&mut t, skill_def, "SkillEffectData", None);
        t.prop("Object", effect_s, "AttributeToModify", 0, object);
        t.prop("Byte", effect_s, "ModifierType", 0, 0);
        t.prop("Byte", effect_s, "EffectTarget", 0, 0);
        t.prop("Bool", effect_s, "bIncludeSelfAsTarget", 0, 0);
        t.prop("Byte", effect_s, "TargetCriteria", 0, 0);
        t.prop("Name", effect_s, "TargetInstanceDataName", 0, 0);
        t.prop("Int", effect_s, "GradeToStartApplyingEffect", 0, 0);
        t.prop("Int", effect_s, "PerGradeUpgradeInterval", 0, 0);
        t.prop("Struct", effect_s, "BaseModifierValue", 0, init_s);
        t.prop("Struct", effect_s, "PerGradeUpgrade", 0, init_s);
        toy_array_of(&mut t, effect_s, "BonusUpgradeList", "Struct", bonus_s);

        let constraint_s = toy_struct(&mut t, skill_def, "SkillConstraintData", None);
        t.prop("Bool", constraint_s, "bApplyConstraintOnActivatation", 0, 0);
        t.prop("Bool", constraint_s, "bApplyConstraintWhileActive", 0, 0);
        t.prop("Bool", constraint_s, "bApplyConstraintWhilePaused", 0, 0);
        t.prop("Object", constraint_s, "Evaluator", 0, object);
        toy_array_of(&mut t, constraint_s, "EvaluatorDefinitions", "Object", object);
        t.prop("Byte", constraint_s, "OnFailure", 0, 0);

        toy_array_of(&mut t, skill_def, "SkillConstraints", "Struct", constraint_s);
        toy_array_of(&mut t, skill_def, "SkillEffectDefinitions", "Struct", effect_s);
        t.prop("Float", skill_def, "SkillEffectUpdateIterval", 0, 0);
        t.prop("Byte", skill_def, "DurationType", 0, 0);

        let skill = t.class("Skill", object);
        let applied_s = toy_struct(&mut t, skill, "AppliedSkillEffect", None);
        t.prop("Struct", applied_s, "EffectData", 0, effect_s);
        t.prop("Object", applied_s, "Modifier", 0, object);
        toy_array_of(&mut t, applied_s, "Contexts", "Object", object);

        t.prop("Object", skill, "Definition", 0, skill_def);
        t.prop("Object", skill, "SkillInstigator", 0, object);
        let p_state = t.prop("Byte", skill, "SkillState", 0, 0);
        let p_handle = t.prop("Struct", skill, "ConsumerHandle", 0, imp_handle_s);
        t.prop("IntAttribute", skill, "Grade", 0, 0);
        t.prop("Float", skill, "NextContextUpdateTime", 0, 0);
        toy_array_of(&mut t, skill, "SkillEffects", "Struct", applied_s);

        let f_calc_state = t
            .function(
                skill,
                "CalculateStateBasedOnConstraints",
                &[Param::new("Bool", "bActivation")],
                Some(("Byte", 0)),
                &[],
                &FunctionSpec::new(NATIVE, "CalculateStateBasedOnConstraints"),
                |_| None,
            )
            .function;
        let f_build_effects = t
            .function(
                skill,
                "BuildSkillEffects",
                &[],
                None,
                &[],
                &FunctionSpec::new(NATIVE, "BuildSkillEffects"),
                |_| None,
            )
            .function;
        t.function(skill, "Activate", &[], Some(("Bool", 0)), &[], &FunctionSpec::new(SCRIPT, "Activate"), |_| {
            let mut a = Asm::new();
            a.stmt().raw(&[0x0F]).instance(p_state).final_function(f_calc_state, |a| {
                a.raw(&[0x27]);
            });
            a.stmt().raw(&[0x0F]).instance(p_handle).class_context(imp_bk, |a| {
                a.final_function(imp_bk_reg, |a| {
                    a.self_();
                });
            });
            a.stmt().final_function(f_build_effects, |_| {});
            a.stmt().raw(&[0x04, 0x27]);
            a.end();
            Some(a)
        });

        // Export a SkillDefinition whose `SkillEffectUpdateIterval` tag has the wrong type (Str instead of Float)
        // so `ow-defs` records it as decode-skipped!
        let mut bad_def = ints(&[0]);
        bad_def.extend_from_slice(&t.p.str_tag("SkillEffectUpdateIterval", "corrupt"));
        bad_def.extend_from_slice(&t.none);
        t.p.add_export(skill_def, "SkippedIntervalDef", bad_def);
        t.build()
    };

    let defs = DefStore::from_synthetic(
        &dir,
        &[("GearboxFramework.upk", gf_bytes.as_slice()), ("WillowGame.upk", wg_bytes.as_slice())],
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
    ow_vm::natives_core::Pack.register(&mut vm).unwrap();
    let gf_obj_c = vm.find_class("GearboxFramework.Object").unwrap();
    let _ = vm.find_class("GearboxFramework.BehaviorKernel").unwrap();
    let _ = vm.find_class("WillowGame.SkillDefinition").unwrap();
    let sk_c = vm.find_class("WillowGame.Skill").unwrap();
    ow_behavior::kernel::natives::Pack.register(&mut vm).unwrap();
    crate::action_skill::Pack.register(&mut vm).unwrap();

    // Register Core.AttributeModifier, Engine.WorldInfo + Actors, and Engine.AttributeDefinition (empty chains ->
    // resolves cleanly without modifiers so `maybe_contexts == Some([])` triggers the update-interval check!).
    let _mod_c = reg_class(
        &mut vm.space,
        "Core.AttributeModifier",
        Some(gf_obj_c),
        vec![("Type", PropKind::Byte { enum_: None }), ("Value", PropKind::Float)],
    );
    let wi_c = reg_class(&mut vm.space, "Engine.WorldInfo", Some(gf_obj_c), vec![("TimeSeconds", PropKind::Float)]);
    let wi = vm.instantiate(wi_c, "WI").unwrap();
    let actors = vm.add_service(ow_world::actors::Actors::new(gf_obj_c)).unwrap();
    actors.borrow_mut().place_world_info(wi).unwrap();
    let attr_def_c = reg_class(
        &mut vm.space,
        "Engine.AttributeDefinition",
        Some(gf_obj_c),
        vec![
            ("ContextResolverChain", PropKind::Array(Box::new(PropKind::Object { class: gf_obj_c }))),
            ("ValueResolverChain", PropKind::Array(Box::new(PropKind::Object { class: gf_obj_c }))),
        ],
    );
    let attr_def = vm.instantiate(attr_def_c, "Attr_EmptyChains").unwrap();
    let inst = vm.instantiate(gf_obj_c, "Inst").unwrap();
    let def = vm
        .defs
        .find(&mut vm.space, &ObjectPath::parse("WillowGame.SkippedIntervalDef").unwrap())
        .unwrap()
        .unwrap();
    let sk = vm.instantiate(sk_c, "Sk_SkippedInterval").unwrap();

    let set = |vm: &mut Vm, o: ObjRef, name: &str, v: Value| {
        let cls = vm.space.heap.get(o).unwrap().class;
        let p = vm.space.prop(cls, name).unwrap();
        vm.space.write(o, PropAddr::scalar(p), v).unwrap();
    };
    let set_field = |vm: &Vm, sv: &mut ow_object::value::StructValue, name: &str, v: Value| {
        let layout = vm.space.classes.struct_layout(sv.ty).unwrap();
        let nid = vm.space.names.find(name).unwrap();
        let (idx, _) = layout.field(nid).unwrap();
        sv.fields[idx as usize] = v;
    };

    let eff_sid = vm.space.classes.struct_by_path("WillowGame.SkillDefinition.SkillEffectData").unwrap();
    let init_sid = vm.space.classes.struct_by_path("WillowGame.AttributeInitializationData").unwrap();
    let mut init_sv = vm.space.classes.struct_layout(init_sid).unwrap().zero().as_struct().unwrap().clone();
    set_field(&vm, &mut init_sv, "BaseValueConstant", Value::Float(1.0));
    set_field(&vm, &mut init_sv, "BaseValueScaleConstant", Value::Float(1.0));
    let mut eff_sv = vm.space.classes.struct_layout(eff_sid).unwrap().zero().as_struct().unwrap().clone();
    set_field(&vm, &mut eff_sv, "AttributeToModify", Value::Object(Some(attr_def)));
    set_field(&vm, &mut eff_sv, "EffectTarget", Value::Byte(1)); // TARGET_Self
    set_field(&vm, &mut eff_sv, "BaseModifierValue", Value::Struct(Rc::new(init_sv.clone())));
    set_field(&vm, &mut eff_sv, "PerGradeUpgrade", Value::Struct(Rc::new(init_sv)));

    set(&mut vm, def, "SkillEffectDefinitions", Value::array(vec![Value::Struct(Rc::new(eff_sv))]));
    set(&mut vm, sk, "Definition", Value::Object(Some(def)));
    set(&mut vm, sk, "SkillInstigator", Value::Object(Some(inst)));
    set(&mut vm, sk, "Grade", Value::Int(1));

    let f_activate = vm.find_function(SKILL_ACTIVATE).unwrap();

    // 1. Wrapped UnrealScript `Skill.Activate`: must refuse write-free BEFORE RegisterBehaviorConsumer!
    let w_before = vm.space.heap.committed_writes();
    let err_script = vm.call(f_activate, Some(sk), vec![]).unwrap_err();
    assert!(
        matches!(
            err_script,
            VmError::NotYet(ref n)
                if n.missing == Missing::NotRead
                    && n.what.contains("SkillEffectUpdateIterval")
                    && !n.what.starts_with(ow_core::notyet::PARTIAL_WRITES_PREFIX)
        ),
        "script Activate must refuse skipped SkillEffectUpdateIterval write-free before consumer reg, got {err_script:?}"
    );
    assert_eq!(vm.space.heap.committed_writes(), w_before, "script Activate refusal must make 0 writes");
    assert_eq!(
        ow_behavior::kernel::natives::process_of(&vm, sk).unwrap(),
        None,
        "skipped SkillEffectUpdateIterval must NOT strand a registered behavior consumer"
    );

    // 2. Direct `skill_activate`: same write-free refusal before consumer registration!
    let w_before2 = vm.space.heap.committed_writes();
    let err_direct = skill_activate(&mut vm, sk).unwrap_err();
    assert!(
        matches!(
            err_direct,
            VmError::NotYet(ref n)
                if n.missing == Missing::NotRead
                    && n.what.contains("SkillEffectUpdateIterval")
                    && !n.what.starts_with(ow_core::notyet::PARTIAL_WRITES_PREFIX)
        ),
        "direct skill_activate must refuse skipped SkillEffectUpdateIterval write-free, got {err_direct:?}"
    );
    assert_eq!(vm.space.heap.committed_writes(), w_before2);
    assert_eq!(ow_behavior::kernel::natives::process_of(&vm, sk).unwrap(), None);

    let _ = std::fs::remove_dir_all(&dir);
}

/// Sol r2 finding 4 (#859): Plain `Skill.Refresh` does NOT read `bForceRefreshModifiersNextTick` before Step 1's
/// `Definition == None` and `SkillState == Deactivated` early exits (so a decode-skipped force flag still returns
/// `Ok(())` cleanly), whereas `Skill.ForceRefresh` still enforces and writes `bForceRefreshModifiersNextTick = true`.
#[test]
fn sol_r2_finding4_plain_refresh_early_exits_ignore_skipped_force_flag_while_force_refresh_enforces_it() {
    use ow_defs::identity::IdentityPolicy;
    use ow_package::testkit::ints;
    use ow_package::testkit::script::ScriptToy;

    let dir = std::env::temp_dir().join(format!("ow_sol_r2_f4_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);

    let wg_bytes = {
        let mut t = ScriptToy::with_imports(&["Class", "ObjectProperty", "BoolProperty", "ByteProperty"]);
        let obj = t.class("Object", 0);
        let def_c = t.class("SkillDefinition", obj);
        let sk_c = t.class("Skill", obj);
        t.prop("Object", sk_c, "Definition", 0, def_c);
        t.prop("Byte", sk_c, "SkillState", 0, 0);
        t.prop("Bool", sk_c, "bForceRefreshModifiersNextTick", 0, 0);

        let mut bad_sk = ints(&[0]);
        bad_sk.extend_from_slice(&t.p.str_tag("bForceRefreshModifiersNextTick", "corrupt"));
        bad_sk.extend_from_slice(&t.none);
        t.p.add_export(sk_c, "SkippedForceFlagSkill", bad_sk);
        t.build()
    };

    let defs = DefStore::from_synthetic(
        &dir,
        &[("WillowGame.upk", wg_bytes.as_slice())],
        IdentityPolicy::FirstInScanOrder,
        ParityMode::Off,
    )
    .unwrap();
    let mut vm = Vm::new(
        ObjectSpace::new(),
        defs,
        Rc::new(AttributeSystem::new_empty()),
        ParityMode::Off,
    );
    let def_c = vm.find_class("WillowGame.SkillDefinition").unwrap();
    let sk_c = vm.find_class("WillowGame.Skill").unwrap();
    let def = vm.instantiate(def_c, "Def").unwrap();
    let sk_skipped = vm
        .defs
        .find(&mut vm.space, &ObjectPath::parse("WillowGame.SkippedForceFlagSkill").unwrap())
        .unwrap()
        .unwrap();
    let sk_clean = vm.instantiate(sk_c, "CleanSkill").unwrap();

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

    // Case A: Deactivated skill with non-None Definition and decode-skipped bForceRefreshModifiersNextTick.
    set(&mut vm, sk_skipped, "Definition", Value::Object(Some(def)));
    set(&mut vm, sk_skipped, "SkillState", Value::Byte(SkillState::Deactivated.byte()));
    let w0 = vm.space.heap.committed_writes();
    skill_refresh(&mut vm, sk_skipped).expect("plain Refresh on Deactivated skill must exit early before reading force flag");
    assert_eq!(vm.space.heap.committed_writes(), w0);
    let err_deact = skill_force_refresh(&mut vm, sk_skipped).unwrap_err();
    assert!(
        matches!(err_deact, VmError::NotYet(ref n) if n.missing == Missing::NotRead && n.what.contains("bForceRefreshModifiersNextTick")),
        "ForceRefresh on Deactivated skill must still reject skipped force flag, got {err_deact:?}"
    );
    assert_eq!(vm.space.heap.committed_writes(), w0);

    // Case B: Active skill with Definition == None and decode-skipped bForceRefreshModifiersNextTick.
    set(&mut vm, sk_skipped, "Definition", Value::Object(None));
    set(&mut vm, sk_skipped, "SkillState", Value::Byte(SkillState::Active.byte()));
    let w1 = vm.space.heap.committed_writes();
    skill_refresh(&mut vm, sk_skipped).expect("plain Refresh on null-Definition skill must exit early before reading force flag");
    assert_eq!(vm.space.heap.committed_writes(), w1);
    let err_nulldef = skill_force_refresh(&mut vm, sk_skipped).unwrap_err();
    assert!(
        matches!(err_nulldef, VmError::NotYet(ref n) if n.missing == Missing::NotRead && n.what.contains("bForceRefreshModifiersNextTick")),
        "ForceRefresh on null-Definition skill must still reject skipped force flag, got {err_nulldef:?}"
    );
    assert_eq!(vm.space.heap.committed_writes(), w1);

    // Case C: Clean skill confirms ForceRefresh still writes bForceRefreshModifiersNextTick = true on both early exits.
    set(&mut vm, sk_clean, "Definition", Value::Object(Some(def)));
    set(&mut vm, sk_clean, "SkillState", Value::Byte(SkillState::Deactivated.byte()));
    set(&mut vm, sk_clean, "bForceRefreshModifiersNextTick", Value::Bool(false));
    skill_force_refresh(&mut vm, sk_clean).unwrap();
    assert_eq!(get(&vm, sk_clean, "bForceRefreshModifiersNextTick"), Value::Bool(true));

    set(&mut vm, sk_clean, "Definition", Value::Object(None));
    set(&mut vm, sk_clean, "SkillState", Value::Byte(SkillState::Active.byte()));
    set(&mut vm, sk_clean, "bForceRefreshModifiersNextTick", Value::Bool(false));
    skill_force_refresh(&mut vm, sk_clean).unwrap();
    assert_eq!(get(&vm, sk_clean, "bForceRefreshModifiersNextTick"), Value::Bool(true));

    let _ = std::fs::remove_dir_all(&dir);
}

/// Sol r3 High #1 (#859): `preflight_read_resident_on` recurses into `SimpleMathValueResolver.Argument` (and
/// `Arg1Attribute`), so a nested attribute with a `SCRIPTED` context resolver refuses BEFORE Step 5.1 detaches the
/// skill's existing modifiers (0 heap writes, 0 class-code loads, modifier stays attached).
#[test]
fn sol_r3_high1_refresh_refuses_nested_simple_math_scripted_context_before_detaching_modifiers() {
    let mut h = Harness::new(ParityMode::Off);
    let speed_attr = h.make_pawn_attr("Attr_Speed", "MoveSpeed", false);

    // Activate cleanly with PreAdd +15 -> MoveSpeed == 115.0.
    let eff = h.make_effect_data(Some(speed_attr), 1, 1, true, 1, 1, 15.0, 0.0);
    let def = h.make_skill_def("SkillDef_NestedMathRefresh");
    h.set(def, "SkillEffectDefinitions", Value::array(vec![eff]));
    let skill = h.make_skill("Skill_NestedMathRefresh", def, 1);
    assert!(skill_activate(&mut h.vm, skill).unwrap());
    assert_eq!(h.get(h.pawn, "MoveSpeed"), Value::Float(115.0));

    // Inner attribute: SCRIPTED context resolver (`Engine.ProjectileAttributeContextResolver`).
    let proj_ctx_c = reg_class(
        &mut h.vm.space,
        "Engine.ProjectileAttributeContextResolver",
        Some(h.object_c),
        vec![],
    );
    let proj_ctx = h.vm.instantiate(proj_ctx_c, "ProjCtx_Nested").unwrap();
    let val_r = h.vm.instantiate(h.prop_val_c, "MissingPropVR_Nested").unwrap();
    let missing_name = h.vm.space.names.intern("NoSuchNestedProp");
    h.set(val_r, "PropertyName", Value::Name(missing_name));
    let inner_scripted = h.vm.instantiate(h.attr_def_c, "Attr_InnerScripted").unwrap();
    h.set(inner_scripted, "ContextResolverChain", Value::array(vec![Value::Object(Some(proj_ctx))]));
    h.set(inner_scripted, "ValueResolverChain", Value::array(vec![Value::Object(Some(val_r))]));

    // Outer attribute: benign context resolver + `GearboxFramework.SimpleMathValueResolver`.
    let math_c = reg_class(
        &mut h.vm.space,
        "GearboxFramework.SimpleMathValueResolver",
        Some(h.object_c),
        vec![
            ("Arg1Option", PropKind::Byte { enum_: None }),
            ("Operand", PropKind::Byte { enum_: None }),
            ("Arg1Attribute", PropKind::Struct(h.init_data_s)),
            ("Argument", PropKind::Struct(h.init_data_s)),
        ],
    );
    let pawn_ctx = h.vm.instantiate(h.pawn_ctx_c, "PawnCtx_Outer").unwrap();
    let const_init = Value::structure(
        h.init_data_s,
        vec![Value::Float(2.0), Value::Object(None), Value::Object(None), Value::Float(1.0)],
    );
    let scripted_init = Value::structure(
        h.init_data_s,
        vec![
            Value::Float(0.0),
            Value::Object(Some(inner_scripted)),
            Value::Object(None),
            Value::Float(1.0),
        ],
    );

    for (label, arg1_opt, arg1_val, arg_val) in [
        ("Argument", 0u8, const_init.clone(), scripted_init.clone()),
        ("Arg1Attribute", 1u8, scripted_init, const_init),
    ] {
        let math_r = h.vm.instantiate(math_c, &format!("MathVR_{label}")).unwrap();
        h.set(math_r, "Arg1Option", Value::Byte(arg1_opt));
        h.set(math_r, "Operand", Value::Byte(0)); // Add
        h.set(math_r, "Arg1Attribute", arg1_val);
        h.set(math_r, "Argument", arg_val);
        let outer_attr = h.vm.instantiate(h.attr_def_c, &format!("Attr_OuterMath_{label}")).unwrap();
        h.set(outer_attr, "ContextResolverChain", Value::array(vec![Value::Object(Some(pawn_ctx))]));
        h.set(outer_attr, "ValueResolverChain", Value::array(vec![Value::Object(Some(math_r))]));

        let mut rows = h.get(skill, "SkillEffects").elements().unwrap().to_vec();
        let mut app_sv = rows[0].as_struct().unwrap().clone();
        let mut ed_sv = app_sv.fields[0].as_struct().unwrap().clone();
        ed_sv.fields[8] = Value::structure(
            h.init_data_s,
            vec![
                Value::Float(0.0),
                Value::Object(Some(outer_attr)),
                Value::Object(None),
                Value::Float(1.0),
            ],
        );
        app_sv.fields[0] = Value::Struct(Rc::new(ed_sv));
        rows[0] = Value::Struct(Rc::new(app_sv));
        h.set(skill, "SkillEffects", Value::array(rows));

        let before_writes = h.vm.space.heap.committed_writes();
        let before_loads = h.vm.defs.load_transitions();
        let before_code = h.vm.class_code_loads();
        let err = skill_force_refresh(&mut h.vm, skill).unwrap_err();
        assert!(
            matches!(
                err,
                VmError::NotYet(ref n)
                    if n.missing == Missing::NotPorted
                        && !n.what.starts_with(ow_core::notyet::PARTIAL_WRITES_PREFIX)
            ),
            "{label}: nested SimpleMath scripted context must refuse write-free NotPorted before detachment, got {err:?}"
        );
        assert_eq!(h.vm.space.heap.committed_writes(), before_writes, "{label}: 0 writes before refusal");
        assert_eq!(h.vm.defs.load_transitions(), before_loads, "{label}: 0 load transitions");
        assert_eq!(h.vm.class_code_loads(), before_code, "{label}: 0 class code loads");
        assert_eq!(
            h.get(h.pawn, "MoveSpeed"),
            Value::Float(115.0),
            "{label}: old modifier must remain attached on nested SimpleMath refusal"
        );
    }
}

/// Sol r3 High #3 (#859): Shared activation preflight validates `Core.AttributeModifier.{Type, Value}` property kinds
/// (not just existence), so a non-float `Value` (e.g. `Bool`) or non-byte/int `Type` refuses write-free BEFORE
/// `RegisterBehaviorConsumer` runs (0 writes, no stranded behavior consumer, `SkillState` unchanged).
#[test]
fn sol_r3_high3_activation_refuses_bad_attribute_modifier_prop_kinds_before_behavior_consumer_registration() {
    use ow_defs::identity::IdentityPolicy;
    use ow_package::testkit::reflect::{toy_array_of, toy_struct};
    use ow_package::testkit::script::{Asm, FunctionSpec, Param, ScriptToy};

    const NATIVE: u32 = 0x0000_0400;
    const SCRIPT: u32 = 0x0000_0001;

    for (label, type_kind, value_kind) in [
        ("bool_value", PropKind::Byte { enum_: None }, PropKind::Bool),
        ("bool_type", PropKind::Bool, PropKind::Float),
    ] {
        let dir = std::env::temp_dir().join(format!("ow_sol_r3_h3_{label}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);

        let gf_bytes = {
            let mut g = ScriptToy::with_imports(&[
                "Class",
                "Function",
                "ScriptStruct",
                "ObjectProperty",
                "IntProperty",
                "StructProperty",
            ]);
            let object = g.class("Object", 0);
            let bk = g.class("BehaviorKernel", object);
            let handle_s = toy_struct(&mut g, bk, "BehaviorConsumerHandle", None);
            g.prop("Int", handle_s, "PID", 0, 0);
            g.function(
                bk,
                "RegisterBehaviorConsumer",
                &[Param { type_ref: object, ..Param::new("Object", "Consumer") }],
                Some(("Struct", handle_s)),
                &[],
                &FunctionSpec::new(NATIVE, "RegisterBehaviorConsumer"),
                |_| None,
            );
            g.build()
        };

        let wg_bytes = {
            let mut t = ScriptToy::with_imports(&[
                "Class",
                "Function",
                "ScriptStruct",
                "ObjectProperty",
                "BoolProperty",
                "ByteProperty",
                "IntProperty",
                "IntAttributeProperty",
                "FloatProperty",
                "NameProperty",
                "ArrayProperty",
                "StructProperty",
            ]);
            let gf_pkg = t.p.add_import("Core", "Package", 0, "GearboxFramework");
            let object = t.p.add_import("Core", "Class", gf_pkg, "Object");
            let imp_bk = t.p.add_import("Core", "Class", gf_pkg, "BehaviorKernel");
            let imp_handle_s = t.p.add_import("Core", "ScriptStruct", imp_bk, "BehaviorConsumerHandle");
            let imp_bk_reg = t.p.add_import("Core", "Function", imp_bk, "RegisterBehaviorConsumer");

            let init_s = toy_struct(&mut t, 0, "AttributeInitializationData", None);
            t.prop("Float", init_s, "BaseValueConstant", 0, 0);
            t.prop("Object", init_s, "BaseValueAttribute", 0, object);
            t.prop("Object", init_s, "InitializationDefinition", 0, object);
            t.prop("Float", init_s, "BaseValueScaleConstant", 0, 0);

            let bonus_s = toy_struct(&mut t, 0, "BonusUpgrade", None);
            t.prop("Int", bonus_s, "GradeToApplyAt", 0, 0);
            t.prop("Float", bonus_s, "Modifier", 0, 0);

            let skill_def = t.class("SkillDefinition", object);
            let effect_s = toy_struct(&mut t, skill_def, "SkillEffectData", None);
            t.prop("Object", effect_s, "AttributeToModify", 0, object);
            t.prop("Byte", effect_s, "ModifierType", 0, 0);
            t.prop("Byte", effect_s, "EffectTarget", 0, 0);
            t.prop("Bool", effect_s, "bIncludeSelfAsTarget", 0, 0);
            t.prop("Byte", effect_s, "TargetCriteria", 0, 0);
            t.prop("Name", effect_s, "TargetInstanceDataName", 0, 0);
            t.prop("Int", effect_s, "GradeToStartApplyingEffect", 0, 0);
            t.prop("Int", effect_s, "PerGradeUpgradeInterval", 0, 0);
            t.prop("Struct", effect_s, "BaseModifierValue", 0, init_s);
            t.prop("Struct", effect_s, "PerGradeUpgrade", 0, init_s);
            toy_array_of(&mut t, effect_s, "BonusUpgradeList", "Struct", bonus_s);

            let constraint_s = toy_struct(&mut t, skill_def, "SkillConstraintData", None);
            t.prop("Bool", constraint_s, "bApplyConstraintOnActivatation", 0, 0);
            t.prop("Bool", constraint_s, "bApplyConstraintWhileActive", 0, 0);
            t.prop("Bool", constraint_s, "bApplyConstraintWhilePaused", 0, 0);
            t.prop("Object", constraint_s, "Evaluator", 0, object);
            toy_array_of(&mut t, constraint_s, "EvaluatorDefinitions", "Object", object);
            t.prop("Byte", constraint_s, "OnFailure", 0, 0);

            toy_array_of(&mut t, skill_def, "SkillConstraints", "Struct", constraint_s);
            toy_array_of(&mut t, skill_def, "SkillEffectDefinitions", "Struct", effect_s);
            t.prop("Float", skill_def, "SkillEffectUpdateIterval", 0, 0);
            t.prop("Byte", skill_def, "DurationType", 0, 0);

            let skill = t.class("Skill", object);
            let applied_s = toy_struct(&mut t, skill, "AppliedSkillEffect", None);
            t.prop("Struct", applied_s, "EffectData", 0, effect_s);
            t.prop("Object", applied_s, "Modifier", 0, object);
            toy_array_of(&mut t, applied_s, "Contexts", "Object", object);

            t.prop("Object", skill, "Definition", 0, skill_def);
            t.prop("Object", skill, "SkillInstigator", 0, object);
            let p_state = t.prop("Byte", skill, "SkillState", 0, 0);
            let p_handle = t.prop("Struct", skill, "ConsumerHandle", 0, imp_handle_s);
            t.prop("IntAttribute", skill, "Grade", 0, 0);
            t.prop("Float", skill, "NextContextUpdateTime", 0, 0);
            toy_array_of(&mut t, skill, "SkillEffects", "Struct", applied_s);

            let f_calc_state = t
                .function(
                    skill,
                    "CalculateStateBasedOnConstraints",
                    &[Param::new("Bool", "bActivation")],
                    Some(("Byte", 0)),
                    &[],
                    &FunctionSpec::new(NATIVE, "CalculateStateBasedOnConstraints"),
                    |_| None,
                )
                .function;
            let f_build_effects = t
                .function(
                    skill,
                    "BuildSkillEffects",
                    &[],
                    None,
                    &[],
                    &FunctionSpec::new(NATIVE, "BuildSkillEffects"),
                    |_| None,
                )
                .function;
            t.function(skill, "Activate", &[], Some(("Bool", 0)), &[], &FunctionSpec::new(SCRIPT, "Activate"), |_| {
                let mut a = Asm::new();
                a.stmt().raw(&[0x0F]).instance(p_state).final_function(f_calc_state, |a| {
                    a.raw(&[0x27]);
                });
                a.stmt().raw(&[0x0F]).instance(p_handle).class_context(imp_bk, |a| {
                    a.final_function(imp_bk_reg, |a| {
                        a.self_();
                    });
                });
                a.stmt().final_function(f_build_effects, |_| {});
                a.stmt().raw(&[0x04, 0x27]);
                a.end();
                Some(a)
            });
            t.build()
        };

        let defs = DefStore::from_synthetic(
            &dir,
            &[("GearboxFramework.upk", gf_bytes.as_slice()), ("WillowGame.upk", wg_bytes.as_slice())],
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
        ow_vm::natives_core::Pack.register(&mut vm).unwrap();
        let gf_obj_c = vm.find_class("GearboxFramework.Object").unwrap();
        let _ = vm.find_class("GearboxFramework.BehaviorKernel").unwrap();
        let def_c = vm.find_class("WillowGame.SkillDefinition").unwrap();
        let sk_c = vm.find_class("WillowGame.Skill").unwrap();
        ow_behavior::kernel::natives::Pack.register(&mut vm).unwrap();
        crate::action_skill::Pack.register(&mut vm).unwrap();

        // Register Core.AttributeModifier with the mismatched property kind!
        let _mod_c = reg_class(
            &mut vm.space,
            "Core.AttributeModifier",
            Some(gf_obj_c),
            vec![("Type", type_kind), ("Value", value_kind)],
        );
        let wi_c = reg_class(&mut vm.space, "Engine.WorldInfo", Some(gf_obj_c), vec![("TimeSeconds", PropKind::Float)]);
        let wi = vm.instantiate(wi_c, "WI").unwrap();
        let actors = vm.add_service(ow_world::actors::Actors::new(gf_obj_c)).unwrap();
        actors.borrow_mut().place_world_info(wi).unwrap();
        let attr_def_c = reg_class(
            &mut vm.space,
            "Engine.AttributeDefinition",
            Some(gf_obj_c),
            vec![
                ("ContextResolverChain", PropKind::Array(Box::new(PropKind::Object { class: gf_obj_c }))),
                ("ValueResolverChain", PropKind::Array(Box::new(PropKind::Object { class: gf_obj_c }))),
            ],
        );
        let attr_def = vm.instantiate(attr_def_c, "Attr_Empty").unwrap();
        let inst = vm.instantiate(gf_obj_c, "Inst").unwrap();
        let def = vm.instantiate(def_c, "Def").unwrap();
        let sk = vm.instantiate(sk_c, "Sk").unwrap();

        let set = |vm: &mut Vm, o: ObjRef, name: &str, v: Value| {
            let cls = vm.space.heap.get(o).unwrap().class;
            let p = vm.space.prop(cls, name).unwrap();
            vm.space.write(o, PropAddr::scalar(p), v).unwrap();
        };
        let set_field = |vm: &Vm, sv: &mut ow_object::value::StructValue, name: &str, v: Value| {
            let layout = vm.space.classes.struct_layout(sv.ty).unwrap();
            let nid = vm.space.names.find(name).unwrap();
            let (idx, _) = layout.field(nid).unwrap();
            sv.fields[idx as usize] = v;
        };

        let eff_sid = vm.space.classes.struct_by_path("WillowGame.SkillDefinition.SkillEffectData").unwrap();
        let init_sid = vm.space.classes.struct_by_path("WillowGame.AttributeInitializationData").unwrap();
        let mut init_sv = vm.space.classes.struct_layout(init_sid).unwrap().zero().as_struct().unwrap().clone();
        set_field(&vm, &mut init_sv, "BaseValueConstant", Value::Float(1.0));
        set_field(&vm, &mut init_sv, "BaseValueScaleConstant", Value::Float(1.0));
        let mut eff_sv = vm.space.classes.struct_layout(eff_sid).unwrap().zero().as_struct().unwrap().clone();
        set_field(&vm, &mut eff_sv, "AttributeToModify", Value::Object(Some(attr_def)));
        set_field(&vm, &mut eff_sv, "EffectTarget", Value::Byte(1)); // TARGET_Self
        set_field(&vm, &mut eff_sv, "BaseModifierValue", Value::Struct(Rc::new(init_sv.clone())));
        set_field(&vm, &mut eff_sv, "PerGradeUpgrade", Value::Struct(Rc::new(init_sv)));

        set(&mut vm, def, "SkillEffectDefinitions", Value::array(vec![Value::Struct(Rc::new(eff_sv))]));
        set(&mut vm, sk, "Definition", Value::Object(Some(def)));
        set(&mut vm, sk, "SkillInstigator", Value::Object(Some(inst)));
        set(&mut vm, sk, "Grade", Value::Int(1));

        let f_activate = vm.find_function(SKILL_ACTIVATE).unwrap();
        let w_before = vm.space.heap.committed_writes();
        let err_script = vm.call(f_activate, Some(sk), vec![]).unwrap_err();
        assert!(
            matches!(err_script, VmError::Script { .. }),
            "{label}: script Activate must fail with VmError::Script in preflight before RegisterBehaviorConsumer, got {err_script:?}"
        );
        assert_eq!(vm.space.heap.committed_writes(), w_before, "{label}: script Activate must make 0 writes");
        assert_eq!(
            ow_behavior::kernel::natives::process_of(&vm, sk).unwrap(),
            None,
            "{label}: must NOT register behavior consumer on bad AttributeModifier layout"
        );

        let w_before2 = vm.space.heap.committed_writes();
        let err_direct = skill_activate(&mut vm, sk).unwrap_err();
        assert!(
            matches!(err_direct, VmError::Script { .. }),
            "{label}: direct skill_activate must fail with VmError::Script in preflight, got {err_direct:?}"
        );
        assert_eq!(vm.space.heap.committed_writes(), w_before2, "{label}: direct skill_activate must make 0 writes");
        assert_eq!(ow_behavior::kernel::natives::process_of(&vm, sk).unwrap(), None);

        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// Sol r4 High #1 (#859): `preflight_read_on` recurses through `ManufacturerAttributeValueResolver`
/// (`ValueIfNotMatched` + `Manufacturers[i].ValueIfMatched`), `WeaponTypeAttributeValueResolver`, and
/// `ConditionalAttributeValueResolver`, so a transitive chain (`SimpleMath` -> `Manufacturer` / `WeaponType` /
/// `Conditional` -> scripted `ProjectileAttributeContextResolver`) refuses write-free BEFORE Step 5.1 detaches the
/// skill's existing modifiers (0 writes, 0 loads, 0 class-code loads, modifier stays attached).
#[test]
fn sol_r4_high1_refresh_refuses_transitive_simple_math_to_manufacturer_scripted_context_before_detaching_modifiers() {
    let mut h = Harness::new(ParityMode::Off);
    let speed_attr = h.make_pawn_attr("Attr_Speed", "MoveSpeed", false);

    // Activate cleanly with PreAdd +15 -> MoveSpeed == 115.0.
    let eff = h.make_effect_data(Some(speed_attr), 1, 1, true, 1, 1, 15.0, 0.0);
    let def = h.make_skill_def("SkillDef_TransitiveMfrRefresh");
    h.set(def, "SkillEffectDefinitions", Value::array(vec![eff]));
    let skill = h.make_skill("Skill_TransitiveMfrRefresh", def, 1);
    assert!(skill_activate(&mut h.vm, skill).unwrap());
    assert_eq!(h.get(h.pawn, "MoveSpeed"), Value::Float(115.0));

    // Leaf attribute: SCRIPTED context resolver (`Engine.ProjectileAttributeContextResolver`).
    let proj_ctx_c = reg_class(
        &mut h.vm.space,
        "Engine.ProjectileAttributeContextResolver",
        Some(h.object_c),
        vec![],
    );
    let proj_ctx = h.vm.instantiate(proj_ctx_c, "ProjCtx_Transitive").unwrap();
    let val_r = h.vm.instantiate(h.prop_val_c, "MissingPropVR_Transitive").unwrap();
    let missing_name = h.vm.space.names.intern("NoSuchTransitiveProp");
    h.set(val_r, "PropertyName", Value::Name(missing_name));
    let inner_scripted = h.vm.instantiate(h.attr_def_c, "Attr_TransitiveScripted").unwrap();
    h.set(inner_scripted, "ContextResolverChain", Value::array(vec![Value::Object(Some(proj_ctx))]));
    h.set(inner_scripted, "ValueResolverChain", Value::array(vec![Value::Object(Some(val_r))]));

    let const_init = Value::structure(
        h.init_data_s,
        vec![Value::Float(1.0), Value::Object(None), Value::Object(None), Value::Float(1.0)],
    );
    let scripted_init = Value::structure(
        h.init_data_s,
        vec![
            Value::Float(0.0),
            Value::Object(Some(inner_scripted)),
            Value::Object(None),
            Value::Float(1.0),
        ],
    );

    // Register selector & conditional & SimpleMath classes.
    let mfr_entry_s = h.vm.space.classes.define_struct(
        "WillowGame.ManufacturerAttributeValueResolver.ManufacturerValueData",
        None,
        vec![
            PropertyDecl::new(h.vm.space.names.intern("AssociatedManufacturerName"), PropKind::Name),
            PropertyDecl::new(h.vm.space.names.intern("ValueIfMatched"), PropKind::Struct(h.init_data_s)),
        ],
    ).unwrap();
    let mfr_c = reg_class(
        &mut h.vm.space,
        "WillowGame.ManufacturerAttributeValueResolver",
        Some(h.object_c),
        vec![
            ("Manufacturers", PropKind::Array(Box::new(PropKind::Struct(mfr_entry_s)))),
            ("ValueIfNotMatched", PropKind::Struct(h.init_data_s)),
        ],
    );
    let wt_entry_s = h.vm.space.classes.define_struct(
        "WillowGame.WeaponTypeAttributeValueResolver.WeaponTypeValueData",
        None,
        vec![
            PropertyDecl::new(h.vm.space.names.intern("WeaponType"), PropKind::Byte { enum_: None }),
            PropertyDecl::new(h.vm.space.names.intern("ValueIfMatched"), PropKind::Struct(h.init_data_s)),
        ],
    ).unwrap();
    let wt_c = reg_class(
        &mut h.vm.space,
        "WillowGame.WeaponTypeAttributeValueResolver",
        Some(h.object_c),
        vec![
            ("WeaponTypes", PropKind::Array(Box::new(PropKind::Struct(wt_entry_s)))),
            ("ValueIfNotMatched", PropKind::Struct(h.init_data_s)),
        ],
    );
    let cond_entry_s = h.vm.space.classes.define_struct(
        "GearboxFramework.ConditionalAttributeInitializationData.ConditionalExpressionListEntry",
        None,
        vec![
            PropertyDecl::new(h.vm.space.names.intern("Expressions"), PropKind::Array(Box::new(PropKind::Int))),
            PropertyDecl::new(h.vm.space.names.intern("BaseValueIfTrue"), PropKind::Struct(h.init_data_s)),
        ],
    ).unwrap();
    let cond_data_s = h.vm.space.classes.define_struct(
        "GearboxFramework.ConditionalAttributeInitializationData",
        None,
        vec![
            PropertyDecl::new(h.vm.space.names.intern("bEnabled"), PropKind::Bool),
            PropertyDecl::new(
                h.vm.space.names.intern("ConditionalExpressionList"),
                PropKind::Array(Box::new(PropKind::Struct(cond_entry_s))),
            ),
            PropertyDecl::new(h.vm.space.names.intern("DefaultBaseValue"), PropKind::Struct(h.init_data_s)),
        ],
    ).unwrap();
    let cond_c = reg_class(
        &mut h.vm.space,
        "GearboxFramework.ConditionalAttributeValueResolver",
        Some(h.object_c),
        vec![("ValueExpressions", PropKind::Struct(cond_data_s))],
    );
    let math_c = reg_class(
        &mut h.vm.space,
        "GearboxFramework.SimpleMathValueResolver",
        Some(h.object_c),
        vec![
            ("Arg1Option", PropKind::Byte { enum_: None }),
            ("Operand", PropKind::Byte { enum_: None }),
            ("Arg1Attribute", PropKind::Struct(h.init_data_s)),
            ("Argument", PropKind::Struct(h.init_data_s)),
        ],
    );

    let pawn_ctx = h.vm.instantiate(h.pawn_ctx_c, "PawnCtx_Transitive").unwrap();
    let maker_name = h.vm.space.names.intern("ToyMaker");

    // For testing a MATCHING `Manufacturers[0].ValueIfMatched` branch, define a resident WillowWeapon carrying
    // `DefinitionData.ManufacturerDefinition` named `ToyMaker`, reachable via `Engine.WeaponAttributeContextResolver`.
    let def_data_s = reg_struct(
        &mut h.vm.space,
        "WillowGame.WeaponDefinitionData",
        vec![("ManufacturerDefinition", PropKind::Object { class: h.object_c })],
    );
    let eng_weapon_c = reg_class(&mut h.vm.space, "Engine.Weapon", Some(h.object_c), vec![]);
    let willow_weapon_c = reg_class(
        &mut h.vm.space,
        "WillowGame.WillowWeapon",
        Some(eng_weapon_c),
        vec![("DefinitionData", PropKind::Struct(def_data_s))],
    );
    let weapon_ctx_c = reg_class(
        &mut h.vm.space,
        "Engine.WeaponAttributeContextResolver",
        Some(h.object_c),
        vec![],
    );
    let weapon_ctx = h.vm.instantiate(weapon_ctx_c, "WeaponCtx_Transitive").unwrap();
    let maker_def = h.vm.instantiate(h.object_c, "ToyMaker").unwrap();
    let weapon = h.vm.instantiate(willow_weapon_c, "TestGun_Transitive").unwrap();
    h.set(weapon, "DefinitionData", Value::structure(def_data_s, vec![Value::Object(Some(maker_def))]));
    let weapon_pawn_c = reg_class(
        &mut h.vm.space,
        "Test.WeaponHoldingPawn",
        Some(h.pawn_c),
        vec![("Weapon", PropKind::Object { class: eng_weapon_c })],
    );
    let weapon_pawn = h.vm.instantiate(weapon_pawn_c, "WeaponPawn_Transitive").unwrap();
    h.set(weapon_pawn, "MoveSpeed", Value::Float(100.0));
    h.set(weapon_pawn, "MoveSpeedBaseValue", Value::Float(100.0));
    h.set(weapon_pawn, "Weapon", Value::Object(Some(weapon)));

    // 1. Manufacturer.ValueIfNotMatched -> scripted
    let mfr_fallback_r = h.vm.instantiate(mfr_c, "MfrVR_Fallback").unwrap();
    h.set(mfr_fallback_r, "Manufacturers", Value::array(vec![]));
    h.set(mfr_fallback_r, "ValueIfNotMatched", scripted_init.clone());

    // 2. Manufacturer.Manufacturers[0].ValueIfMatched -> scripted (evaluated on matching WillowWeapon)
    let mfr_matched_r = h.vm.instantiate(mfr_c, "MfrVR_Matched").unwrap();
    let mfr_entry = Value::structure(mfr_entry_s, vec![Value::Name(maker_name), scripted_init.clone()]);
    h.set(mfr_matched_r, "Manufacturers", Value::array(vec![mfr_entry]));
    h.set(mfr_matched_r, "ValueIfNotMatched", const_init.clone());

    // 3. WeaponType.ValueIfNotMatched -> scripted
    let wt_fallback_r = h.vm.instantiate(wt_c, "WtVR_Fallback").unwrap();
    h.set(wt_fallback_r, "WeaponTypes", Value::array(vec![]));
    h.set(wt_fallback_r, "ValueIfNotMatched", scripted_init.clone());

    // 4. Conditional.ValueExpressions.DefaultBaseValue -> scripted
    let cond_r = h.vm.instantiate(cond_c, "CondVR_Default").unwrap();
    let cond_data = Value::structure(
        cond_data_s,
        vec![Value::Bool(true), Value::array(vec![]), scripted_init],
    );
    h.set(cond_r, "ValueExpressions", cond_data);

    for (label, mid_ctx, mid_vr, instigator) in [
        ("SimpleMath->Manufacturer(ValueIfNotMatched)", pawn_ctx, mfr_fallback_r, h.pawn),
        ("SimpleMath->Manufacturer(ValueIfMatched)", weapon_ctx, mfr_matched_r, weapon_pawn),
        ("SimpleMath->WeaponType(ValueIfNotMatched)", pawn_ctx, wt_fallback_r, h.pawn),
        ("SimpleMath->Conditional(DefaultBaseValue)", pawn_ctx, cond_r, h.pawn),
    ] {
        h.set(h.controller, "Pawn", Value::Object(Some(instigator)));
        h.set(skill, "SkillInstigator", Value::Object(Some(instigator)));
        let mid_attr = h.vm.instantiate(h.attr_def_c, &format!("Attr_Mid_{label}")).unwrap();
        h.set(mid_attr, "ContextResolverChain", Value::array(vec![Value::Object(Some(mid_ctx))]));
        h.set(mid_attr, "ValueResolverChain", Value::array(vec![Value::Object(Some(mid_vr))]));

        let math_r = h.vm.instantiate(math_c, &format!("MathVR_Trans_{label}")).unwrap();
        h.set(math_r, "Arg1Option", Value::Byte(0)); // UsePreviousValue
        h.set(math_r, "Operand", Value::Byte(0)); // Add
        h.set(math_r, "Arg1Attribute", const_init.clone());
        h.set(
            math_r,
            "Argument",
            Value::structure(
                h.init_data_s,
                vec![Value::Float(0.0), Value::Object(Some(mid_attr)), Value::Object(None), Value::Float(1.0)],
            ),
        );
        let outer_attr = h.vm.instantiate(h.attr_def_c, &format!("Attr_Outer_{label}")).unwrap();
        h.set(outer_attr, "ContextResolverChain", Value::array(vec![Value::Object(Some(pawn_ctx))]));
        h.set(outer_attr, "ValueResolverChain", Value::array(vec![Value::Object(Some(math_r))]));

        let mut rows = h.get(skill, "SkillEffects").elements().unwrap().to_vec();
        let mut app_sv = rows[0].as_struct().unwrap().clone();
        let mut ed_sv = app_sv.fields[0].as_struct().unwrap().clone();
        ed_sv.fields[8] = Value::structure(
            h.init_data_s,
            vec![Value::Float(0.0), Value::Object(Some(outer_attr)), Value::Object(None), Value::Float(1.0)],
        );
        app_sv.fields[0] = Value::Struct(Rc::new(ed_sv));
        rows[0] = Value::Struct(Rc::new(app_sv));
        h.set(skill, "SkillEffects", Value::array(rows));

        let before_writes = h.vm.space.heap.committed_writes();
        let before_loads = h.vm.defs.load_transitions();
        let before_code = h.vm.class_code_loads();
        let err = skill_force_refresh(&mut h.vm, skill).unwrap_err();
        assert!(
            matches!(
                err,
                VmError::NotYet(ref n)
                    if n.missing == Missing::NotPorted
                        && !n.what.starts_with(ow_core::notyet::PARTIAL_WRITES_PREFIX)
            ),
            "{label}: transitive scripted context must refuse write-free NotPorted before detachment, got {err:?}"
        );
        assert_eq!(h.vm.space.heap.committed_writes(), before_writes, "{label}: 0 writes before refusal");
        assert_eq!(h.vm.defs.load_transitions(), before_loads, "{label}: 0 load transitions");
        assert_eq!(h.vm.class_code_loads(), before_code, "{label}: 0 class code loads");
        assert_eq!(
            h.get(h.pawn, "MoveSpeed"),
            Value::Float(115.0),
            "{label}: old modifier must remain attached on transitive refusal"
        );
    }
}

/// Sol r5 High #1 (#859): `Manufacturer` and `WeaponType` selector preflight mirrors runtime branch-selection reads
/// under `read_only_load_free`:
/// 1. A resident `WillowWeapon` pointing to an unloaded `WeaponTypeDefinition` refuses write-free BEFORE Step 5.1
///    detaches active modifiers (0 writes, 0 loads, `WeaponTypeDefinition` stays unloaded).
/// 2. A non-weapon `Pawn` context with a scripted `ValueIfMatched` and valid constant `ValueIfNotMatched` is NOT
///    falsely rejected by preflight and refreshes cleanly using `ValueIfNotMatched`.
#[test]
fn sol_r5_high1_selector_preflight_checks_weapon_type_residency_and_allows_unmatched_scripted_branch() {
    use ow_defs::identity::IdentityPolicy;
    use ow_package::testkit::script::ScriptToy;

    let dir = std::env::temp_dir().join(format!("ow_sol_r5_h1_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);

    let wt_bytes = {
        let mut t = ScriptToy::with_imports(&["Class", "ObjectProperty", "ByteProperty"]);
        let object = t.class("Object", 0);
        let wt_def_cls = t.class("WeaponTypeDef", object);
        t.prop("Byte", wt_def_cls, "WeaponType", 0, 0);
        let holder_cls = t.class("Holder", object);
        t.prop("Object", holder_cls, "WT", 0, wt_def_cls);
        let mut wt_body = 0i32.to_le_bytes().to_vec();
        wt_body.extend_from_slice(&t.none);
        let toy_wt = t.p.add_export(wt_def_cls, "ToyWeaponType", wt_body);
        let mut holder_body = 0i32.to_le_bytes().to_vec();
        holder_body.extend(t.p.object_tag("WT", toy_wt));
        holder_body.extend_from_slice(&t.none);
        t.p.add_export(holder_cls, "ToyHolder", holder_body);
        t.build()
    };

    {
        let mut h = Harness::new(ParityMode::Off);
        h.vm.defs = DefStore::from_synthetic(
            &dir,
            &[("GD_Wt.upk", wt_bytes.as_slice())],
            IdentityPolicy::FirstInScanOrder,
            ParityMode::Off,
        )
        .unwrap();

        let holder_cls = h.vm.defs.class_id(&mut h.vm.space, "GD_Wt.Holder").unwrap();
        let wt_def_cls = h.vm.defs.class_id(&mut h.vm.space, "GD_Wt.WeaponTypeDef").unwrap();
        let holder_path = ObjectPath::parse("GD_Wt.ToyHolder").unwrap();
        let holder = h.vm.defs.find(&mut h.vm.space, &holder_path).unwrap().unwrap();
        let p_wt = h.vm.space.prop(holder_cls, "WT").unwrap();
        let unloaded_wt = match h.vm.space.read(holder, PropAddr::scalar(p_wt)).unwrap() {
            Value::Object(Some(o)) => *o,
            other => panic!("expected unloaded WeaponTypeDefinition handle, got {other:?}"),
        };
        assert!(h.vm.defs.is_unloaded(&h.vm.space, unloaded_wt), "ToyWeaponType must start unloaded");

        let speed_attr = h.make_pawn_attr("Attr_Speed", "MoveSpeed", false);
        let eff = h.make_effect_data(Some(speed_attr), 1, 1, true, 1, 1, 15.0, 0.0);
        let def = h.make_skill_def("SkillDef_SelectorBranch");
        h.set(def, "SkillEffectDefinitions", Value::array(vec![eff]));
        let skill = h.make_skill("Skill_SelectorBranch", def, 1);
        assert!(skill_activate(&mut h.vm, skill).unwrap());
        assert_eq!(h.get(h.pawn, "MoveSpeed"), Value::Float(115.0));

        // Build Weapon + WeaponHoldingPawn + WeaponAttributeContextResolver.
        let def_data_s = reg_struct(
            &mut h.vm.space,
            "WillowGame.WeaponDefinitionData",
            vec![
                ("ManufacturerDefinition", PropKind::Object { class: h.object_c }),
                ("WeaponTypeDefinition", PropKind::Object { class: wt_def_cls }),
            ],
        );
        let eng_weapon_c = reg_class(&mut h.vm.space, "Engine.Weapon", Some(h.object_c), vec![]);
        let willow_weapon_c = reg_class(
            &mut h.vm.space,
            "WillowGame.WillowWeapon",
            Some(eng_weapon_c),
            vec![("DefinitionData", PropKind::Struct(def_data_s))],
        );
        let weapon_ctx_c = reg_class(
            &mut h.vm.space,
            "Engine.WeaponAttributeContextResolver",
            Some(h.object_c),
            vec![],
        );
        let weapon_ctx = h.vm.instantiate(weapon_ctx_c, "WeaponCtx_R5").unwrap();
        let pawn_ctx = h.vm.instantiate(h.pawn_ctx_c, "PawnCtx_R5").unwrap();

        let weapon = h.vm.instantiate(willow_weapon_c, "ResidentGun_R5").unwrap();
        h.set(
            weapon,
            "DefinitionData",
            Value::structure(def_data_s, vec![Value::Object(None), Value::Object(Some(unloaded_wt))]),
        );
        let weapon_pawn_c = reg_class(
            &mut h.vm.space,
            "Test.WeaponPawnR5",
            Some(h.pawn_c),
            vec![("Weapon", PropKind::Object { class: eng_weapon_c })],
        );
        let weapon_pawn = h.vm.instantiate(weapon_pawn_c, "WeaponPawn_R5").unwrap();
        h.set(weapon_pawn, "MoveSpeed", Value::Float(100.0));
        h.set(weapon_pawn, "MoveSpeedBaseValue", Value::Float(100.0));
        h.set(weapon_pawn, "Weapon", Value::Object(Some(weapon)));

        let wt_entry_s = reg_struct(
            &mut h.vm.space,
            "WillowGame.WeaponTypeAttributeValueResolver.WeaponTypeValueData",
            vec![
                ("WeaponType", PropKind::Byte { enum_: None }),
                ("ValueIfMatched", PropKind::Struct(h.init_data_s)),
            ],
        );
        let wt_c = reg_class(
            &mut h.vm.space,
            "WillowGame.WeaponTypeAttributeValueResolver",
            Some(h.object_c),
            vec![
                ("WeaponTypes", PropKind::Array(Box::new(PropKind::Struct(wt_entry_s)))),
                ("ValueIfNotMatched", PropKind::Struct(h.init_data_s)),
            ],
        );
        let mfr_entry_s = reg_struct(
            &mut h.vm.space,
            "WillowGame.ManufacturerAttributeValueResolver.ManufacturerValueData",
            vec![
                ("AssociatedManufacturerName", PropKind::Name),
                ("ValueIfMatched", PropKind::Struct(h.init_data_s)),
            ],
        );
        let mfr_c = reg_class(
            &mut h.vm.space,
            "WillowGame.ManufacturerAttributeValueResolver",
            Some(h.object_c),
            vec![
                ("Manufacturers", PropKind::Array(Box::new(PropKind::Struct(mfr_entry_s)))),
                ("ValueIfNotMatched", PropKind::Struct(h.init_data_s)),
            ],
        );
        let const_init = Value::structure(
            h.init_data_s,
            vec![Value::Float(4.0), Value::Object(None), Value::Object(None), Value::Float(1.0)],
        );

        // Case 1: Resident weapon pointing to unloaded `WeaponTypeDefinition` must refuse BEFORE Step 5.1 detachment.
        let wt_unloaded_r = h.vm.instantiate(wt_c, "WtVR_Unloaded").unwrap();
        h.set(wt_unloaded_r, "WeaponTypes", Value::array(vec![]));
        h.set(wt_unloaded_r, "ValueIfNotMatched", const_init.clone());
        let wt_attr = h.vm.instantiate(h.attr_def_c, "Attr_WtUnloaded").unwrap();
        h.set(wt_attr, "ContextResolverChain", Value::array(vec![Value::Object(Some(weapon_ctx))]));
        h.set(wt_attr, "ValueResolverChain", Value::array(vec![Value::Object(Some(wt_unloaded_r))]));

        h.set(h.controller, "Pawn", Value::Object(Some(weapon_pawn)));
        h.set(skill, "SkillInstigator", Value::Object(Some(weapon_pawn)));
        let mut rows = h.get(skill, "SkillEffects").elements().unwrap().to_vec();
        let mut app_sv = rows[0].as_struct().unwrap().clone();
        let mut ed_sv = app_sv.fields[0].as_struct().unwrap().clone();
        ed_sv.fields[8] = Value::structure(
            h.init_data_s,
            vec![Value::Float(0.0), Value::Object(Some(wt_attr)), Value::Object(None), Value::Float(1.0)],
        );
        app_sv.fields[0] = Value::Struct(Rc::new(ed_sv));
        rows[0] = Value::Struct(Rc::new(app_sv));
        h.set(skill, "SkillEffects", Value::array(rows));

        let before_writes = h.vm.space.heap.committed_writes();
        let before_loads = h.vm.defs.load_transitions();
        let err = skill_force_refresh(&mut h.vm, skill).unwrap_err();
        assert!(
            matches!(
                err,
                VmError::NotYet(ref n)
                    if n.missing == Missing::NotPorted
                        && !n.what.starts_with(ow_core::notyet::PARTIAL_WRITES_PREFIX)
            ),
            "unloaded WeaponTypeDefinition must refuse write-free NotPorted before detachment, got {err:?}"
        );
        assert_eq!(h.vm.space.heap.committed_writes(), before_writes, "0 writes before refusal");
        assert_eq!(h.vm.defs.load_transitions(), before_loads, "0 loads before refusal");
        assert!(h.vm.defs.is_unloaded(&h.vm.space, unloaded_wt), "WeaponTypeDefinition must stay unloaded");
        assert_eq!(
            h.get(h.pawn, "MoveSpeed"),
            Value::Float(115.0),
            "existing modifier on pawn must remain attached"
        );

        // Case 2: Non-weapon pawn context with a SCRIPTED `ValueIfMatched` and valid constant `ValueIfNotMatched`
        // must NOT be falsely rejected by preflight — ForceRefresh succeeds using `ValueIfNotMatched` (+4 -> 104.0).
        let proj_ctx_c = reg_class(
            &mut h.vm.space,
            "Engine.ProjectileAttributeContextResolver",
            Some(h.object_c),
            vec![],
        );
        let proj_ctx = h.vm.instantiate(proj_ctx_c, "ProjCtx_Unmatched").unwrap();
        let val_r = h.vm.instantiate(h.prop_val_c, "PropVR_Unmatched").unwrap();
        let missing_name = h.vm.space.names.intern("NoSuchProp");
        h.set(val_r, "PropertyName", Value::Name(missing_name));
        let scripted_attr = h.vm.instantiate(h.attr_def_c, "Attr_ScriptedUnmatched").unwrap();
        h.set(scripted_attr, "ContextResolverChain", Value::array(vec![Value::Object(Some(proj_ctx))]));
        h.set(scripted_attr, "ValueResolverChain", Value::array(vec![Value::Object(Some(val_r))]));
        let scripted_init = Value::structure(
            h.init_data_s,
            vec![Value::Float(0.0), Value::Object(Some(scripted_attr)), Value::Object(None), Value::Float(1.0)],
        );

        let maker_name = h.vm.space.names.intern("ToyMaker");
        let mfr_unmatched_r = h.vm.instantiate(mfr_c, "MfrVR_UnmatchedScripted").unwrap();
        h.set(
            mfr_unmatched_r,
            "Manufacturers",
            Value::array(vec![Value::structure(mfr_entry_s, vec![Value::Name(maker_name), scripted_init.clone()])]),
        );
        h.set(mfr_unmatched_r, "ValueIfNotMatched", const_init.clone());

        let wt_unmatched_r = h.vm.instantiate(wt_c, "WtVR_UnmatchedScripted").unwrap();
        h.set(
            wt_unmatched_r,
            "WeaponTypes",
            Value::array(vec![Value::structure(wt_entry_s, vec![Value::Byte(1), scripted_init])]),
        );
        h.set(wt_unmatched_r, "ValueIfNotMatched", const_init);

        h.set(h.controller, "Pawn", Value::Object(Some(h.pawn)));
        h.set(skill, "SkillInstigator", Value::Object(Some(h.pawn)));

        for (label, vr) in [("Manufacturer", mfr_unmatched_r), ("WeaponType", wt_unmatched_r)] {
            let attr = h.vm.instantiate(h.attr_def_c, &format!("Attr_PawnFallback_{label}")).unwrap();
            h.set(attr, "ContextResolverChain", Value::array(vec![Value::Object(Some(pawn_ctx))]));
            h.set(attr, "ValueResolverChain", Value::array(vec![Value::Object(Some(vr))]));

            let mut rows = h.get(skill, "SkillEffects").elements().unwrap().to_vec();
            let mut app_sv = rows[0].as_struct().unwrap().clone();
            let mut ed_sv = app_sv.fields[0].as_struct().unwrap().clone();
            ed_sv.fields[8] = Value::structure(
                h.init_data_s,
                vec![Value::Float(0.0), Value::Object(Some(attr)), Value::Object(None), Value::Float(1.0)],
            );
            app_sv.fields[0] = Value::Struct(Rc::new(ed_sv));
            rows[0] = Value::Struct(Rc::new(app_sv));
            h.set(skill, "SkillEffects", Value::array(rows));

            skill_force_refresh(&mut h.vm, skill).unwrap_or_else(|e| {
                panic!("{label}: pawn context with unmatched scripted ValueIfMatched must succeed via ValueIfNotMatched, got {e:?}")
            });
            assert_eq!(
                h.get(h.pawn, "MoveSpeed"),
                Value::Float(104.0),
                "{label}: ValueIfNotMatched (+4.0) must apply cleanly on non-weapon pawn context"
            );
        }
    }

    let _ = std::fs::remove_dir_all(&dir);
}

/// Regression for Runner R JOB 166 (`L3/L4/L5/L13/L14`):
/// - Under `RequireResidentEvaluators` active (e.g. `GetParticleEffect` preflight), `CompoundExpressionEvaluator` and
///   `AttributeExpressionEvaluator` refuse cold unloaded `Origin::Resource` child evaluators load-free (0 def loads,
///   0 class code loads).
/// - Under normal evaluation (`RequireResidentEvaluators` inactive, e.g. `Behavior_Conditional` / `ExpressionTree`),
///   `CompoundExpressionEvaluator` and `AttributeExpressionEvaluator` lazy-load cold `Origin::Resource` child
///   evaluators (`PhysicsStateExpressionEvaluator`, `AttributeExpressionEvaluator`) and evaluate them cleanly.
#[test]
fn job166_compound_and_attribute_evaluators_lazy_load_normally_and_refuse_under_require_resident() {
    use ow_defs::identity::IdentityPolicy;
    use ow_package::testkit::ints;
    use ow_package::testkit::reflect::{toy_array_of, toy_struct};
    use ow_package::testkit::script::{FunctionSpec, Param, ScriptToy};

    const NATIVE: u32 = 0x0000_0400;
    let dir = std::env::temp_dir().join(format!("ow_job166_cold_eval_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);

    let eng_bytes = {
        let mut e = ScriptToy::with_imports(&["Class", "ByteProperty"]);
        let obj_c = e.class("Object", 0);
        let pawn_c = e.class("Pawn", obj_c);
        e.prop("Byte", pawn_c, "Physics", 0, 0);
        let ctx_c = e.class("PawnAttributeContextResolver", obj_c);
        let mut ctx_body = ints(&[0]);
        ctx_body.extend_from_slice(&e.none);
        e.p.add_export(ctx_c, "PawnCtx_0", ctx_body);
        e.build()
    };

    let gb_bytes = {
        let mut t = ScriptToy::with_imports(&[
            "Class",
            "Function",
            "ScriptStruct",
            "ObjectProperty",
            "ByteProperty",
            "BoolProperty",
            "FloatProperty",
            "ArrayProperty",
            "StructProperty",
        ]);
        let eng_pkg = t.p.add_import("Core", "Package", 0, "Engine");
        let obj_c = t.p.add_import("Core", "Class", eng_pkg, "Object");
        let pawn_ctx_imp = t.p.add_import("Engine", "PawnAttributeContextResolver", eng_pkg, "PawnCtx_0");

        let attr_def_c = t.class("AttributeDefinition", obj_c);
        toy_array_of(&mut t, attr_def_c, "ContextResolverChain", "Object", obj_c);
        toy_array_of(&mut t, attr_def_c, "ValueResolverChain", "Object", obj_c);

        let expr_s = toy_struct(&mut t, obj_c, "AttributeExpressionData", None);
        t.prop("Object", expr_s, "AttributeOperand1", 0, attr_def_c);
        t.prop("Byte", expr_s, "ComparisonOperator", 0, 0);
        t.prop("Byte", expr_s, "Operand2Usage", 0, 0);
        t.prop("Object", expr_s, "AttributeOperand2", 0, attr_def_c);
        t.prop("Float", expr_s, "ConstantOperand2", 0, 0);

        let eval_c = t.class("ExpressionEvaluator", obj_c);
        let ctx_param = || vec![Param { type_ref: obj_c, ..Param::new("Object", "Context") }];
        t.function(
            eval_c,
            "Evaluate",
            &ctx_param(),
            Some(("Bool", 0)),
            &[],
            &FunctionSpec::new(NATIVE, "Evaluate"),
            |_| None,
        );

        let comp_c = t.class("CompoundExpressionEvaluator", eval_c);
        t.prop("Object", comp_c, "Expression1", 0, eval_c);
        t.prop("Object", comp_c, "Expression2", 0, eval_c);
        t.prop("Byte", comp_c, "Operator", 0, 0);
        t.function(
            comp_c,
            "Evaluate",
            &ctx_param(),
            Some(("Bool", 0)),
            &[],
            &FunctionSpec::new(NATIVE, "Evaluate"),
            |_| None,
        );

        let phys_c = t.class("PhysicsStateExpressionEvaluator", eval_c);
        t.prop("Byte", phys_c, "PhysicsState", 0, 0);
        t.prop("Bool", phys_c, "bIsInState", 0, 0);
        t.function(
            phys_c,
            "Evaluate",
            &ctx_param(),
            Some(("Bool", 0)),
            &[],
            &FunctionSpec::new(NATIVE, "Evaluate"),
            |_| None,
        );

        let attr_eval_c = t.class("AttributeExpressionEvaluator", eval_c);
        t.prop("Struct", attr_eval_c, "Expression", 0, expr_s);
        t.function(
            attr_eval_c,
            "Evaluate",
            &ctx_param(),
            Some(("Bool", 0)),
            &[],
            &FunctionSpec::new(NATIVE, "Evaluate"),
            |_| None,
        );

        // Cold AttributeDefinition with PawnAttributeContextResolver (resolves Pawn -> 0.0).
        let mut attr_def_body = ints(&[0]);
        attr_def_body.extend(t.p.array_tag("ContextResolverChain", 1, &pawn_ctx_imp.to_le_bytes()));
        attr_def_body.extend_from_slice(&t.none);
        let attr_def_exp = t.p.add_export(attr_def_c, "AttrDef_Zero", attr_def_body);

        // Cold child 1: PhysicsStateExpressionEvaluator (PhysicsState = 1, bIsInState = true).
        let mut phys_body = ints(&[0]);
        phys_body.extend(t.p.byte_tag("PhysicsState", 1));
        phys_body.extend(t.p.bool_tag("bIsInState", true));
        phys_body.extend_from_slice(&t.none);
        let phys_exp = t.p.add_export(phys_c, "Phys_Walking", phys_body);

        // Cold child 2: AttributeExpressionEvaluator (AttrDef_Zero == 0.0 -> true).
        let mut expr_body = t.p.object_tag("AttributeOperand1", attr_def_exp);
        expr_body.extend(t.p.byte_tag("ComparisonOperator", 0)); // Equal
        expr_body.extend(t.p.byte_tag("Operand2Usage", 0)); // Constant
        expr_body.extend(t.p.float_tag("ConstantOperand2", 0.0));
        expr_body.extend_from_slice(&t.none);
        let mut attr_body = ints(&[0]);
        attr_body.extend(t.p.struct_tag("Expression", "AttributeExpressionData", &expr_body));
        attr_body.extend_from_slice(&t.none);
        let attr_exp = t.p.add_export(attr_eval_c, "Attr_ZeroEqZero", attr_body);

        // Compound: Operator = 1 (And), Expression1 = Phys_Walking, Expression2 = Attr_ZeroEqZero.
        let mut comp_body = ints(&[0]);
        comp_body.extend(t.p.byte_tag("Operator", 1));
        comp_body.extend(t.p.object_tag("Expression1", phys_exp));
        comp_body.extend(t.p.object_tag("Expression2", attr_exp));
        comp_body.extend_from_slice(&t.none);
        t.p.add_export(comp_c, "Comp_ColdChildren", comp_body);

        t.build()
    };

    let defs = DefStore::from_synthetic(
        &dir,
        &[("Engine.upk", eng_bytes.as_slice()), ("GearboxFramework.upk", gb_bytes.as_slice())],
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
    let _ = vm.find_class("GearboxFramework.CompoundExpressionEvaluator").unwrap();
    let _ = vm.find_class("GearboxFramework.PhysicsStateExpressionEvaluator").unwrap();
    let _ = vm.find_class("GearboxFramework.AttributeExpressionEvaluator").unwrap();
    let pawn_c = vm.find_class("Engine.Pawn").unwrap();
    ow_combat::hit::Pack.register(&mut vm).unwrap();
    crate::action_skill::Pack.register(&mut vm).unwrap();

    // Load ONLY Comp_ColdChildren so its Expression1 (Phys_Walking) and Expression2 (Attr_ZeroEqZero) remain cold!
    let comp = vm
        .defs
        .find(&mut vm.space, &ObjectPath::parse("GearboxFramework.Comp_ColdChildren").unwrap())
        .unwrap()
        .unwrap();
    let comp_cls = vm.space.heap.get(comp).unwrap().class;
    let p_e1 = vm.space.prop(comp_cls, "Expression1").unwrap();
    let p_e2 = vm.space.prop(comp_cls, "Expression2").unwrap();
    let cold_phys = match vm.space.read(comp, PropAddr::scalar(p_e1)).unwrap() {
        Value::Object(Some(o)) => *o,
        other => panic!("expected cold Phys_Walking handle, got {other:?}"),
    };
    let cold_attr = match vm.space.read(comp, PropAddr::scalar(p_e2)).unwrap() {
        Value::Object(Some(o)) => *o,
        other => panic!("expected cold Attr_ZeroEqZero handle, got {other:?}"),
    };
    assert!(vm.defs.is_unloaded(&vm.space, cold_phys), "Phys_Walking must start unloaded");
    assert!(vm.defs.is_unloaded(&vm.space, cold_attr), "Attr_ZeroEqZero must start unloaded");

    let pawn = vm.instantiate(pawn_c, "ToyPawn").unwrap();
    let p_phys = vm.space.prop(pawn_c, "Physics").unwrap();
    vm.space.write(pawn, PropAddr::scalar(p_phys), Value::Byte(1)).unwrap();

    let f_comp = vm.find_function(COMPOUND_EVALUATE).unwrap();
    let f_attr = vm
        .find_function("GearboxFramework.AttributeExpressionEvaluator.Evaluate")
        .unwrap();

    // 1. Under RequireResidentEvaluators ACTIVE: both CompoundExpressionEvaluator and AttributeExpressionEvaluator
    //    refuse load-free with 0 def loads and 0 class code loads!
    let guard = vm
        .add_service(ow_inventory::equip::particle_effect::RequireResidentEvaluators::default())
        .unwrap();
    guard.borrow().0.set(1);
    let loads0 = vm.defs.load_transitions();
    let code0 = vm.class_code_loads();
    let err_comp = vm.call(f_comp, Some(comp), vec![Value::Object(Some(pawn))]).unwrap_err();
    assert!(
        matches!(err_comp, VmError::NotYet(ref n) if matches!(n.missing, Missing::LayerAbsent(_) | Missing::NotRead)),
        "expected load-free refusal under RequireResidentEvaluators on Compound, got {err_comp:?}"
    );
    let err_attr = vm.call(f_attr, Some(cold_attr), vec![Value::Object(Some(pawn))]).unwrap_err();
    assert!(
        matches!(err_attr, VmError::NotYet(ref n) if n.missing == Missing::NotRead),
        "expected NotRead refusal under RequireResidentEvaluators on cold AttributeExpressionEvaluator, got {err_attr:?}"
    );
    assert_eq!(vm.defs.load_transitions(), loads0, "RequireResidentEvaluators must perform 0 def loads");
    assert_eq!(vm.class_code_loads(), code0, "RequireResidentEvaluators must perform 0 class code loads");
    assert!(vm.defs.is_unloaded(&vm.space, cold_phys));
    assert!(vm.defs.is_unloaded(&vm.space, cold_attr));

    // 2. With RequireResidentEvaluators INACTIVE: normal evaluation lazy-loads BOTH cold Origin::Resource child
    //    evaluators and succeeds cleanly!
    guard.borrow().0.set(0);
    let ok_true = vm.call(f_comp, Some(comp), vec![Value::Object(Some(pawn))]).unwrap().ret;
    assert_eq!(ok_true, Value::Bool(true), "normal Compound Evaluate must lazy-load cold children and return true");
    assert!(!vm.defs.is_unloaded(&vm.space, cold_phys), "Phys_Walking should now be loaded");
    assert!(!vm.defs.is_unloaded(&vm.space, cold_attr), "Attr_ZeroEqZero should now be loaded");

    vm.space.write(pawn, PropAddr::scalar(p_phys), Value::Byte(2)).unwrap();
    let ok_false = vm.call(f_comp, Some(comp), vec![Value::Object(Some(pawn))]).unwrap().ret;
    assert_eq!(ok_false, Value::Bool(false), "Physics == 2 must return false");

    let _ = std::fs::remove_dir_all(&dir);
}

/// Sol delta High regression: `Skill.Activate` constraint evaluation activates `RequireResidentEvaluators` +
/// `load_free` around `call_evaluator_resident` so resident `AttributeExpressionEvaluator` (both direct and nested
/// inside `CompoundExpressionEvaluator`) cannot mutate `CachedUpgradeIndex` or grow `BlackMarketUpgrades` on a
/// black-market upgrade resolver before `Skill.Activate` refuses an unsupported `BehaviorProviderDefinition`.
#[test]
fn sol_delta_high_skill_activate_constraint_guard_prevents_blackmarket_writes_on_provider_refusal() {
    let mut h = Harness::new(ParityMode::Off);
    let obj = PropKind::Object { class: h.object_c };
    let ints_kind = PropKind::Array(Box::new(PropKind::Int));

    let expr_data_s = reg_struct(
        &mut h.vm.space,
        "GearboxFramework.AttributeExpressionData",
        vec![
            ("AttributeOperand1", obj.clone()),
            ("ComparisonOperator", PropKind::Byte { enum_: None }),
            ("Operand2Usage", PropKind::Byte { enum_: None }),
            ("AttributeOperand2", obj.clone()),
            ("ConstantOperand2", PropKind::Float),
        ],
    );
    let eval_base_c = h.vm.find_class("GearboxFramework.ExpressionEvaluator").unwrap();
    let ctx_res_c = h.vm.find_class("Engine.AttributeContextResolver").unwrap();
    let val_res_c = h.vm.find_class("Engine.AttributeValueResolver").unwrap();
    let ctrl_ctx_c = reg_class(
        &mut h.vm.space,
        "Engine.ControllerAttributeContextResolver",
        Some(ctx_res_c),
        vec![],
    );
    let attr_eval_c = reg_class(
        &mut h.vm.space,
        "GearboxFramework.AttributeExpressionEvaluator",
        Some(eval_base_c),
        vec![("Expression", PropKind::Struct(expr_data_s))],
    );
    let f_attr_eval = declare_native(
        &mut h.vm,
        "GearboxFramework.AttributeExpressionEvaluator.Evaluate",
        vec![("ContextSource", obj.clone(), 0)],
        Some(PropKind::Bool),
    );
    Pack.register(&mut h.vm).unwrap();

    let bm_wpc_c = reg_class(
        &mut h.vm.space,
        "Test.BmWpc",
        Some(h.wpc_c),
        vec![("BlackMarketUpgrades", ints_kind)],
    );
    let bm_upgrade_c = reg_class(
        &mut h.vm.space,
        "WillowGame.BlackMarketUpgradeDefinition",
        Some(h.object_c),
        vec![("CachedUpgradeIndex", PropKind::Int)],
    );
    let bm_res_c = reg_class(
        &mut h.vm.space,
        "WillowGame.BlackMarketUpgradeAttributeValueResolver",
        Some(val_res_c),
        vec![("AssociatedBlackMarketUpgrade", obj.clone())],
    );
    let globals_obj_c = reg_class(
        &mut h.vm.space,
        "WillowGame.WillowGlobals",
        Some(h.object_c),
        vec![("DefaultGlobalsDefinitionName", PropKind::Str)],
    );
    let bpd_c = reg_class(
        &mut h.vm.space,
        "GearboxFramework.BehaviorProviderDefinition",
        Some(h.object_c),
        vec![],
    );

    let bm_wpc = h.vm.instantiate(bm_wpc_c, "BmWpc").unwrap();
    h.set(bm_wpc, "BlackMarketUpgrades", Value::array(vec![]));
    let bm_upgrade = h.vm.instantiate(bm_upgrade_c, "BmUpgrade").unwrap();
    h.set(bm_upgrade, "CachedUpgradeIndex", Value::Int(2));
    let globals_obj = h.vm.instantiate(globals_obj_c, "WillowGlobals").unwrap();
    h.set(
        globals_obj,
        "DefaultGlobalsDefinitionName",
        Value::Str("TestPkg.GlobalsDef".into()),
    );

    struct GlobalsHooks(ObjRef);
    impl ow_vm::api::WorldHooks for GlobalsHooks {
        fn globals(&mut self, _w: ow_attr::api::WorldParts<'_>) -> Result<ObjRef, ow_attr::api::AttrError> {
            Ok(self.0)
        }
        fn game_info(&mut self, _w: ow_attr::api::WorldParts<'_>) -> Result<ObjRef, ow_attr::api::AttrError> {
            Err(ow_attr::api::AttrError::World("unused".into()))
        }
        fn engine_query(
            &mut self,
            _q: ow_attr::api::EngineQuery,
            _source: ObjRef,
            _w: ow_attr::api::WorldParts<'_>,
        ) -> Result<Option<ObjRef>, ow_attr::api::AttrError> {
            Ok(None)
        }
    }
    h.vm.set_world_hooks(Rc::new(RefCell::new(GlobalsHooks(globals_obj)))).unwrap();

    let ctrl_ctx = h.vm.instantiate(ctrl_ctx_c, "CtrlCtx").unwrap();
    let bm_res = h.vm.instantiate(bm_res_c, "BmResolver").unwrap();
    h.set(bm_res, "AssociatedBlackMarketUpgrade", Value::Object(Some(bm_upgrade)));
    let attr_def = h.vm.instantiate(h.attr_def_c, "Attr_BM").unwrap();
    h.set(attr_def, "ContextResolverChain", Value::array(vec![Value::Object(Some(ctrl_ctx))]));
    h.set(attr_def, "ValueResolverChain", Value::array(vec![Value::Object(Some(bm_res))]));

    let expr_val = {
        let layout = h.vm.space.classes.struct_layout(expr_data_s).unwrap();
        let mut sv = layout.zero().as_struct().unwrap().clone();
        sv.fields[0] = Value::Object(Some(attr_def));
        sv.fields[1] = Value::Byte(0); // Equal
        sv.fields[2] = Value::Byte(1); // Constant
        sv.fields[3] = Value::Object(None);
        sv.fields[4] = Value::Float(0.0);
        Value::Struct(Rc::new(sv))
    };
    let attr_eval = h.vm.instantiate(attr_eval_c, "AttrEval_BM").unwrap();
    h.set(attr_eval, "Expression", expr_val);
    let comp_eval = h.vm.instantiate(h.compound_c, "CompEval_BM").unwrap();
    h.set(comp_eval, "Operator", Value::Byte(1)); // And
    h.set(comp_eval, "Expression1", Value::Object(Some(attr_eval)));
    h.set(comp_eval, "Expression2", Value::Object(None));

    let bpd = h.vm.instantiate(bpd_c, "UnsupportedBpd").unwrap();
    let def = h.vm.instantiate(h.skill_def_c, "Def_BM").unwrap();
    h.set(def, "BehaviorProviderDefinition", Value::Object(Some(bpd)));
    let skill = h.vm.instantiate(h.skill_c, "Skill_BM").unwrap();
    h.set(skill, "Definition", Value::Object(Some(def)));
    h.set(skill, "SkillInstigator", Value::Object(Some(bm_wpc)));

    let p_cached = h.vm.space.prop(bm_upgrade_c, "CachedUpgradeIndex").unwrap();
    let p_upgrades = h.vm.space.prop(bm_wpc_c, "BlackMarketUpgrades").unwrap();

    // 1. Warm CachedUpgradeIndex (2) with short BlackMarketUpgrades ([]) via nested Compound ->
    //    AttributeExpressionEvaluator: must refuse load-free without growing BlackMarketUpgrades.
    h.set(
        def,
        "SkillConstraints",
        Value::array(vec![h.make_constraint(
            Some(comp_eval),
            vec![],
            true,
            false,
            false,
            SkillState::Deactivated,
        )]),
    );
    let writes0 = h.vm.space.heap.committed_writes();
    let err1 = skill_activate(&mut h.vm, skill).unwrap_err();
    assert!(
        matches!(
            err1,
            VmError::NotYet(ref n)
                if n.missing == Missing::NotRead
                    && n.what.contains("BlackMarketUpgrades")
                    && !n.what.starts_with(ow_core::notyet::PARTIAL_WRITES_PREFIX)
        ),
        "BlackMarketUpgrades array growth during Skill.Activate constraint must refuse write-free NotRead, got {err1:?}"
    );
    assert_eq!(h.vm.space.heap.committed_writes(), writes0);
    assert_eq!(
        h.vm.space.read(bm_wpc, PropAddr::scalar(p_upgrades)).unwrap().elements().unwrap().len(),
        0
    );
    assert!(
        !ow_inventory::equip::particle_effect::RequireResidentEvaluators::is_active(&h.vm),
        "RequireResidentEvaluators guard must be restored after error"
    );

    // 2. Cold CachedUpgradeIndex (-1) via direct AttributeExpressionEvaluator: must refuse load-free
    //    with 0 mutations (neither CachedUpgradeIndex nor BlackMarketUpgrades touched).
    h.set(bm_upgrade, "CachedUpgradeIndex", Value::Int(-1));
    h.set(
        def,
        "SkillConstraints",
        Value::array(vec![h.make_constraint(
            Some(attr_eval),
            vec![],
            true,
            false,
            false,
            SkillState::Deactivated,
        )]),
    );
    let writes1 = h.vm.space.heap.committed_writes();
    let err2 = skill_activate(&mut h.vm, skill).unwrap_err();
    assert!(
        matches!(
            err2,
            VmError::NotYet(ref n)
                if n.missing == Missing::NotRead && !n.what.starts_with(ow_core::notyet::PARTIAL_WRITES_PREFIX)
        ),
        "cold CachedUpgradeIndex during Skill.Activate constraint must refuse write-free NotRead, got {err2:?}"
    );
    assert_eq!(h.vm.space.heap.committed_writes(), writes1);
    assert_eq!(h.vm.space.read(bm_upgrade, PropAddr::scalar(p_cached)).unwrap(), &Value::Int(-1));
    assert_eq!(
        h.vm.space.read(bm_wpc, PropAddr::scalar(p_upgrades)).unwrap().elements().unwrap().len(),
        0
    );
    assert!(!ow_inventory::equip::particle_effect::RequireResidentEvaluators::is_active(&h.vm));

    // 3. Warm CachedUpgradeIndex (0) with in-bounds BlackMarketUpgrades ([0]): constraint evaluates cleanly
    //    without mutating state, and Skill.Activate then refuses BehaviorProviderDefinition write-free.
    h.set(bm_upgrade, "CachedUpgradeIndex", Value::Int(0));
    h.set(bm_wpc, "BlackMarketUpgrades", Value::array(vec![Value::Int(0)]));
    let writes2 = h.vm.space.heap.committed_writes();
    let err3 = skill_activate(&mut h.vm, skill).unwrap_err();
    assert!(
        matches!(
            err3,
            VmError::NotYet(ref n)
                if matches!(n.missing, Missing::LayerAbsent("BehaviorKernel"))
                    && !n.what.starts_with(ow_core::notyet::PARTIAL_WRITES_PREFIX)
        ),
        "expected write-free BehaviorKernel refusal after clean constraint pass, got {err3:?}"
    );
    assert_eq!(h.vm.space.heap.committed_writes(), writes2);
    assert!(!ow_inventory::equip::particle_effect::RequireResidentEvaluators::is_active(&h.vm));

    // 4. Control check: outside Skill.Activate / RequireResidentEvaluators, direct AttributeExpressionEvaluator
    //    with CachedUpgradeIndex=2 and BlackMarketUpgrades=[] DOES grow BlackMarketUpgrades to len 3, proving the
    //    guard in cases 1-2 is what blocked the leak.
    h.set(bm_upgrade, "CachedUpgradeIndex", Value::Int(2));
    h.set(bm_wpc, "BlackMarketUpgrades", Value::array(vec![]));
    let ret = h.vm.call(f_attr_eval, Some(attr_eval), vec![Value::Object(Some(bm_wpc))]).unwrap().ret;
    assert_eq!(ret, Value::Bool(true));
    assert_eq!(
        h.vm.space.read(bm_wpc, PropAddr::scalar(p_upgrades)).unwrap().elements().unwrap().len(),
        3
    );
}

/// Sol delta Medium regression: in Off mode (`!RequireResidentEvaluators`), if `AttributeExpressionEvaluator.Evaluate`
/// lazy-loads a cold `me` handle and then refuses because `Expression` was decode-skipped, the returned `NotYet` must
/// be marked with `PARTIAL_WRITES_PREFIX` (while a second call on the now-resident handle is unmarked).
#[test]
fn sol_delta_medium_cold_attr_eval_skipped_expression_marks_partial_writes() {
    use ow_defs::identity::IdentityPolicy;
    use ow_package::testkit::ints;
    use ow_package::testkit::reflect::toy_struct;
    use ow_package::testkit::script::{FunctionSpec, Param, ScriptToy};

    const NATIVE: u32 = 0x0000_0400;
    let dir = std::env::temp_dir().join(format!("ow_sol_delta_skipped_attr_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);

    let gb_bytes = {
        let mut t = ScriptToy::with_imports(&[
            "Class",
            "Function",
            "ScriptStruct",
            "ObjectProperty",
            "ByteProperty",
            "BoolProperty",
            "FloatProperty",
            "StructProperty",
        ]);
        let obj_c = t.class("Object", 0);
        let expr_s = toy_struct(&mut t, obj_c, "AttributeExpressionData", None);
        t.prop("Object", expr_s, "AttributeOperand1", 0, obj_c);
        t.prop("Byte", expr_s, "ComparisonOperator", 0, 0);
        t.prop("Byte", expr_s, "Operand2Usage", 0, 0);
        t.prop("Object", expr_s, "AttributeOperand2", 0, obj_c);
        t.prop("Float", expr_s, "ConstantOperand2", 0, 0);

        let eval_c = t.class("ExpressionEvaluator", obj_c);
        let ctx_param = || vec![Param { type_ref: obj_c, ..Param::new("Object", "Context") }];
        t.function(
            eval_c,
            "Evaluate",
            &ctx_param(),
            Some(("Bool", 0)),
            &[],
            &FunctionSpec::new(NATIVE, "Evaluate"),
            |_| None,
        );

        let attr_eval_c = t.class("AttributeExpressionEvaluator", eval_c);
        t.prop("Struct", attr_eval_c, "Expression", 0, expr_s);
        t.function(
            attr_eval_c,
            "Evaluate",
            &ctx_param(),
            Some(("Bool", 0)),
            &[],
            &FunctionSpec::new(NATIVE, "Evaluate"),
            |_| None,
        );

        let holder_c = t.class("EvalHolder", obj_c);
        t.prop("Object", holder_c, "Ref", 0, eval_c);

        // Cold AttributeExpressionEvaluator whose Expression tag is malformed -> decode-skipped on load.
        let mut bad_body = ints(&[0]);
        bad_body.extend(t.p.tag("Expression", "IntProperty", &[0x01]));
        bad_body.extend_from_slice(&t.none);
        let bad_exp = t.p.add_export(attr_eval_c, "Attr_SkippedExpr", bad_body);

        let mut holder_body = ints(&[0]);
        holder_body.extend(t.p.object_tag("Ref", bad_exp));
        holder_body.extend_from_slice(&t.none);
        t.p.add_export(holder_c, "Holder_0", holder_body);

        t.build()
    };

    let defs = DefStore::from_synthetic(
        &dir,
        &[("GearboxFramework.upk", gb_bytes.as_slice())],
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
    let _ = vm.find_class("GearboxFramework.AttributeExpressionEvaluator").unwrap();
    crate::action_skill::Pack.register(&mut vm).unwrap();

    let holder = vm
        .defs
        .find(&mut vm.space, &ObjectPath::parse("GearboxFramework.Holder_0").unwrap())
        .unwrap()
        .unwrap();
    let holder_cls = vm.space.heap.get(holder).unwrap().class;
    let p_ref = vm.space.prop(holder_cls, "Ref").unwrap();
    let cold_attr = match vm.space.read(holder, PropAddr::scalar(p_ref)).unwrap() {
        Value::Object(Some(o)) => *o,
        other => panic!("expected cold Attr_SkippedExpr handle, got {other:?}"),
    };
    assert!(vm.defs.is_unloaded(&vm.space, cold_attr), "Attr_SkippedExpr must start unloaded");

    let f_attr = vm
        .find_function("GearboxFramework.AttributeExpressionEvaluator.Evaluate")
        .unwrap();
    let loads0 = vm.defs.load_transitions();

    // 1. Cold handle: ensure_loaded commits the load, then skipped Expression refuses -> MUST mark partial writes.
    let err1 = vm.call(f_attr, Some(cold_attr), vec![Value::Object(None)]).unwrap_err();
    assert!(!vm.defs.is_unloaded(&vm.space, cold_attr), "cold handle must have been loaded");
    assert!(vm.defs.load_transitions() > loads0, "load_transitions must have incremented");
    assert!(
        matches!(
            err1,
            VmError::NotYet(ref n)
                if n.missing == Missing::NotRead && n.what.starts_with(ow_core::notyet::PARTIAL_WRITES_PREFIX)
        ),
        "skipped Expression after cold load must mark PARTIAL_WRITES_PREFIX, got {err1:?}"
    );

    // 2. Now-resident handle: no load/write occurs before refusal -> MUST stay unmarked.
    let loads1 = vm.defs.load_transitions();
    let err2 = vm.call(f_attr, Some(cold_attr), vec![Value::Object(None)]).unwrap_err();
    assert_eq!(vm.defs.load_transitions(), loads1);
    assert!(
        matches!(
            err2,
            VmError::NotYet(ref n)
                if n.missing == Missing::NotRead && !n.what.starts_with(ow_core::notyet::PARTIAL_WRITES_PREFIX)
        ),
        "skipped Expression on already-resident handle must stay unmarked, got {err2:?}"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

/// Sol r8 High regression: under active `load_free` / `Skill.Activate` constraint evaluation,
/// `RandomAttributeValueResolver` must refuse before drawing RNG or writing `SavedRandomValues` (cache miss or
/// expired-entry cleanup), leaving zero RNG draws and zero heap writes before an unsupported
/// `BehaviorProviderDefinition` refusal; a live non-expired cached entry is read purely with 0 RNG draws and 0 writes.
#[test]
fn sol_r8_high_skill_activate_random_resolver_constraint_refuses_zero_rng_zero_writes_on_provider_refusal() {
    let mut h = Harness::new(ParityMode::Off);
    let obj = PropKind::Object { class: h.object_c };

    let expr_data_s = reg_struct(
        &mut h.vm.space,
        "GearboxFramework.AttributeExpressionData",
        vec![
            ("AttributeOperand1", obj.clone()),
            ("ComparisonOperator", PropKind::Byte { enum_: None }),
            ("Operand2Usage", PropKind::Byte { enum_: None }),
            ("AttributeOperand2", obj.clone()),
            ("ConstantOperand2", PropKind::Float),
        ],
    );
    let saved_rand_s = reg_struct(
        &mut h.vm.space,
        "GearboxFramework.RandomAttributeValueResolver.SavedRandomValue",
        vec![
            ("ContextName", PropKind::Name),
            ("SavedValue", PropKind::Float),
            ("ExpirationTime", PropKind::Float),
        ],
    );
    let eval_base_c = h.vm.find_class("GearboxFramework.ExpressionEvaluator").unwrap();
    let ctx_res_c = h.vm.find_class("Engine.AttributeContextResolver").unwrap();
    let val_res_c = h.vm.find_class("Engine.AttributeValueResolver").unwrap();
    let ctrl_ctx_c = reg_class(
        &mut h.vm.space,
        "Engine.ControllerAttributeContextResolver",
        Some(ctx_res_c),
        vec![],
    );
    let attr_eval_c = reg_class(
        &mut h.vm.space,
        "GearboxFramework.AttributeExpressionEvaluator",
        Some(eval_base_c),
        vec![("Expression", PropKind::Struct(expr_data_s))],
    );
    let _f_attr_eval = declare_native(
        &mut h.vm,
        "GearboxFramework.AttributeExpressionEvaluator.Evaluate",
        vec![("ContextSource", obj.clone(), 0)],
        Some(PropKind::Bool),
    );
    Pack.register(&mut h.vm).unwrap();

    let rand_res_c = reg_class(
        &mut h.vm.space,
        "GearboxFramework.RandomAttributeValueResolver",
        Some(val_res_c),
        vec![
            ("LowerBound", PropKind::Struct(h.init_data_s)),
            ("UpperBound", PropKind::Struct(h.init_data_s)),
            ("bUseIntegerRandomization", PropKind::Bool),
            ("ValueLifetime", PropKind::Struct(h.init_data_s)),
            ("SavedRandomValues", PropKind::Array(Box::new(PropKind::Struct(saved_rand_s)))),
        ],
    );
    let bpd_c = reg_class(
        &mut h.vm.space,
        "GearboxFramework.BehaviorProviderDefinition",
        Some(h.object_c),
        vec![],
    );

    let ctrl_ctx = h.vm.instantiate(ctrl_ctx_c, "CtrlCtx").unwrap();
    let rand_res = h.vm.instantiate(rand_res_c, "RandRes").unwrap();
    let low_v = h.init_const(1.0);
    let high_v = h.init_const(10.0);
    let life_zero = h.init_const(0.0);
    let life_long = h.init_const(60.0);
    h.set(rand_res, "LowerBound", low_v);
    h.set(rand_res, "UpperBound", high_v);
    h.set(rand_res, "bUseIntegerRandomization", Value::Bool(false));
    h.set(rand_res, "ValueLifetime", life_zero);
    h.set(rand_res, "SavedRandomValues", Value::array(vec![]));

    let attr_def = h.vm.instantiate(h.attr_def_c, "Attr_Rand").unwrap();
    h.set(attr_def, "ContextResolverChain", Value::array(vec![Value::Object(Some(ctrl_ctx))]));
    h.set(attr_def, "ValueResolverChain", Value::array(vec![Value::Object(Some(rand_res))]));

    let expr_val = {
        let layout = h.vm.space.classes.struct_layout(expr_data_s).unwrap();
        let mut sv = layout.zero().as_struct().unwrap().clone();
        sv.fields[0] = Value::Object(Some(attr_def));
        sv.fields[1] = Value::Byte(0); // Equal
        sv.fields[2] = Value::Byte(1); // Constant
        sv.fields[3] = Value::Object(None);
        sv.fields[4] = Value::Float(5.0);
        Value::Struct(Rc::new(sv))
    };
    let attr_eval = h.vm.instantiate(attr_eval_c, "AttrEval_Rand").unwrap();
    h.set(attr_eval, "Expression", expr_val);

    let bpd = h.vm.instantiate(bpd_c, "UnsupportedBpd").unwrap();
    let def = h.vm.instantiate(h.skill_def_c, "Def_Rand").unwrap();
    h.set(def, "BehaviorProviderDefinition", Value::Object(Some(bpd)));
    h.set(
        def,
        "SkillConstraints",
        Value::array(vec![h.make_constraint(
            Some(attr_eval),
            vec![],
            true,
            false,
            false,
            SkillState::Deactivated,
        )]),
    );
    let skill = h.vm.instantiate(h.skill_c, "Skill_Rand").unwrap();
    h.set(skill, "Definition", Value::Object(Some(def)));
    h.set(skill, "SkillInstigator", Value::Object(Some(h.controller)));

    let p_saved = h.vm.space.prop(rand_res_c, "SavedRandomValues").unwrap();
    let ctrl_name = h.vm.space.heap.get(h.controller).unwrap().name;
    let make_saved = |space: &ObjectSpace, ctx_name, val: f32, exp: f32| {
        let layout = space.classes.struct_layout(saved_rand_s).unwrap();
        let mut sv = layout.zero().as_struct().unwrap().clone();
        sv.fields[0] = Value::Name(ctx_name);
        sv.fields[1] = Value::Float(val);
        sv.fields[2] = Value::Float(exp);
        Value::Struct(Rc::new(sv))
    };

    // 1. ValueLifetime <= 0.0001 (direct RNG draw): refuses with 0 RNG draws, 0 heap writes, unmarked.
    let (w0, d0) = (h.vm.space.heap.committed_writes(), h.vm.rng.draws());
    let err1 = skill_activate(&mut h.vm, skill).unwrap_err();
    assert!(
        matches!(
            err1,
            VmError::NotYet(ref n)
                if n.missing == Missing::NotRead && !n.what.starts_with(ow_core::notyet::PARTIAL_WRITES_PREFIX)
        ),
        "RandomAttributeValueResolver RNG draw under Skill.Activate must refuse NotRead unmarked, got {err1:?}"
    );
    assert_eq!(h.vm.space.heap.committed_writes(), w0, "0 heap writes");
    assert_eq!(h.vm.rng.draws(), d0, "0 RNG draws");

    // 2. ValueLifetime > 0.0001 with empty SavedRandomValues (cache miss): refuses with 0 draws, 0 writes.
    h.set(rand_res, "ValueLifetime", life_long);
    let (w1, d1) = (h.vm.space.heap.committed_writes(), h.vm.rng.draws());
    let err2 = skill_activate(&mut h.vm, skill).unwrap_err();
    assert!(
        matches!(
            err2,
            VmError::NotYet(ref n)
                if n.missing == Missing::NotRead && !n.what.starts_with(ow_core::notyet::PARTIAL_WRITES_PREFIX)
        ),
        "RandomAttributeValueResolver cache miss under Skill.Activate must refuse NotRead unmarked, got {err2:?}"
    );
    assert_eq!(h.vm.space.heap.committed_writes(), w1, "0 heap writes");
    assert_eq!(h.vm.rng.draws(), d1, "0 RNG draws");
    assert_eq!(
        h.vm.space.read(rand_res, PropAddr::scalar(p_saved)).unwrap().elements().unwrap().len(),
        0,
        "SavedRandomValues must remain untouched"
    );

    // 3. ValueLifetime > 0.0001 with an expired entry before a live match: refuses before cleanup write.
    h.vm.clock.advance(10.0);
    let other_name = h.vm.space.names.intern("OtherCtx");
    let expired_entry = make_saved(&h.vm.space, other_name, 2.0, 5.0);
    let live_entry = make_saved(&h.vm.space, ctrl_name, 5.0, 100.0);
    h.set(rand_res, "SavedRandomValues", Value::array(vec![expired_entry, live_entry.clone()]));
    let (w2, d2) = (h.vm.space.heap.committed_writes(), h.vm.rng.draws());
    let err3 = skill_activate(&mut h.vm, skill).unwrap_err();
    assert!(
        matches!(
            err3,
            VmError::NotYet(ref n)
                if n.missing == Missing::NotRead && !n.what.starts_with(ow_core::notyet::PARTIAL_WRITES_PREFIX)
        ),
        "RandomAttributeValueResolver expired cleanup under Skill.Activate must refuse NotRead unmarked, got {err3:?}"
    );
    assert_eq!(h.vm.space.heap.committed_writes(), w2, "0 heap writes");
    assert_eq!(h.vm.rng.draws(), d2, "0 RNG draws");
    assert_eq!(
        h.vm.space.read(rand_res, PropAddr::scalar(p_saved)).unwrap().elements().unwrap().len(),
        2,
        "SavedRandomValues must not have removed expired entry"
    );

    // 4. ValueLifetime > 0.0001 with only a live matching entry (value == 5.0): read-only hit passes constraint
    //    with 0 RNG draws and 0 heap writes, then Skill.Activate refuses unsupported BehaviorProviderDefinition cleanly.
    h.set(rand_res, "SavedRandomValues", Value::array(vec![live_entry]));
    let (w3, d3) = (h.vm.space.heap.committed_writes(), h.vm.rng.draws());
    let err4 = skill_activate(&mut h.vm, skill).unwrap_err();
    assert!(
        matches!(
            err4,
            VmError::NotYet(ref n)
                if matches!(n.missing, Missing::LayerAbsent("BehaviorKernel"))
                    && !n.what.starts_with(ow_core::notyet::PARTIAL_WRITES_PREFIX)
        ),
        "live non-expired SavedRandomValues hit must pass cleanly to BehaviorKernel refusal, got {err4:?}"
    );
    assert_eq!(h.vm.space.heap.committed_writes(), w3, "0 heap writes on pure cached hit");
    assert_eq!(h.vm.rng.draws(), d3, "0 RNG draws on pure cached hit");
}

/// Sol r8 Medium regression: under `RequireResidentEvaluators`, `AttributeExpressionEvaluator.Evaluate` must preserve
/// `expr.rs`'s operand-1 short-circuit so an absent (`None`) or unresolved `AttributeOperand1` returns `Ok(false)`
/// without eagerly preflighting a cold or unsupported `AttributeOperand2`.
#[test]
fn sol_r8_medium_attr_eval_require_resident_short_circuits_operand2_when_operand1_absent_or_unresolved() {
    let mut h = Harness::new(ParityMode::Off);
    let obj = PropKind::Object { class: h.object_c };

    let expr_data_s = reg_struct(
        &mut h.vm.space,
        "GearboxFramework.AttributeExpressionData",
        vec![
            ("AttributeOperand1", obj.clone()),
            ("ComparisonOperator", PropKind::Byte { enum_: None }),
            ("Operand2Usage", PropKind::Byte { enum_: None }),
            ("AttributeOperand2", obj.clone()),
            ("ConstantOperand2", PropKind::Float),
        ],
    );
    let eval_base_c = h.vm.find_class("GearboxFramework.ExpressionEvaluator").unwrap();
    let val_res_c = h.vm.find_class("Engine.AttributeValueResolver").unwrap();
    let attr_eval_c = reg_class(
        &mut h.vm.space,
        "GearboxFramework.AttributeExpressionEvaluator",
        Some(eval_base_c),
        vec![("Expression", PropKind::Struct(expr_data_s))],
    );
    let f_attr_eval = declare_native(
        &mut h.vm,
        "GearboxFramework.AttributeExpressionEvaluator.Evaluate",
        vec![("ContextSource", obj.clone(), 0)],
        Some(PropKind::Bool),
    );
    Pack.register(&mut h.vm).unwrap();

    // Operand 1: resident, valid PawnAttributeContextResolver + ObjectPropertyAttributeValueResolver on MoveSpeed
    // (resolves to None when ContextSource is None, and resolves to a float when ContextSource is a Pawn).
    let op1 = h.make_pawn_attr("Attr_Op1", "MoveSpeed", false);

    // Operand 2: uses an unsupported value resolver class -> preflight_read_resident refuses NotYet!
    let unknown_val_c = reg_class(&mut h.vm.space, "Test.UnsupportedValueResolver", Some(val_res_c), vec![]);
    let unknown_val = h.vm.instantiate(unknown_val_c, "UnknownVal").unwrap();
    let op2_ctx = h.vm.instantiate(h.pawn_ctx_c, "Op2PawnCtx").unwrap();
    let op2_unsupported = h.vm.instantiate(h.attr_def_c, "Attr_Op2Unsupported").unwrap();
    h.set(op2_unsupported, "ContextResolverChain", Value::array(vec![Value::Object(Some(op2_ctx))]));
    h.set(op2_unsupported, "ValueResolverChain", Value::array(vec![Value::Object(Some(unknown_val))]));

    let make_expr = |space: &ObjectSpace, a1: Option<ObjRef>, a2: Option<ObjRef>| {
        let layout = space.classes.struct_layout(expr_data_s).unwrap();
        let mut sv = layout.zero().as_struct().unwrap().clone();
        sv.fields[0] = Value::Object(a1);
        sv.fields[1] = Value::Byte(0); // Equal
        sv.fields[2] = Value::Byte(0); // PreferAttribute
        sv.fields[3] = Value::Object(a2);
        sv.fields[4] = Value::Float(1.0);
        Value::Struct(Rc::new(sv))
    };

    let attr_eval = h.vm.instantiate(attr_eval_c, "AttrEval_ShortCircuit").unwrap();
    let guard = h
        .vm
        .add_service(ow_inventory::equip::particle_effect::RequireResidentEvaluators::default())
        .unwrap();
    guard.borrow().0.set(1);

    // 1. AttributeOperand1 == None, AttributeOperand2 == unsupported -> short-circuits to Ok(false).
    let e_none = make_expr(&h.vm.space, None, Some(op2_unsupported));
    h.set(attr_eval, "Expression", e_none);
    let r1 = h
        .vm
        .call(f_attr_eval, Some(attr_eval), vec![Value::Object(Some(h.pawn))])
        .unwrap()
        .ret;
    assert_eq!(r1, Value::Bool(false), "None operand1 must short-circuit before operand2 preflight");

    // 2. AttributeOperand1 resolves to no context (ContextSource = None), AttributeOperand2 == unsupported
    //    -> short-circuits to Ok(false).
    let e_both = make_expr(&h.vm.space, Some(op1), Some(op2_unsupported));
    h.set(attr_eval, "Expression", e_both);
    let r2 = h
        .vm
        .call(f_attr_eval, Some(attr_eval), vec![Value::Object(None)])
        .unwrap()
        .ret;
    assert_eq!(r2, Value::Bool(false), "unresolved operand1 must short-circuit before operand2 preflight");

    // 3. Control: when AttributeOperand1 DOES resolve (ContextSource = Pawn), operand2 preflight runs and refuses NotYet.
    let err3 = h
        .vm
        .call(f_attr_eval, Some(attr_eval), vec![Value::Object(Some(h.pawn))])
        .unwrap_err();
    assert!(
        matches!(err3, VmError::NotYet(_)),
        "resolved operand1 must still preflight operand2 and refuse unsupported resolver, got {err3:?}"
    );
    guard.borrow().0.set(0);
}

/// Sol r9 High #1 regression: nested `AttributeInitializationData` `RandomVariance` inside `ValueLifetime` or
/// `LowerBound` of a `RandomAttributeValueResolver` constraint must be refused by `no_rng_read_only_load_free`
/// with zero RNG draws and zero heap writes before `Skill.Activate` reaches an unsupported provider.
#[test]
fn sol_r9_high1_nested_random_variance_in_constraint_refuses_zero_rng_zero_writes() {
    let mut h = Harness::new(ParityMode::Off);
    let obj = PropKind::Object { class: h.object_c };
    let init_s = h.init_data_s;

    let formula_s = reg_struct(
        &mut h.vm.space,
        "Engine.AttributeValueFormula",
        vec![
            ("bEnabled", PropKind::Bool),
            ("Multiplier", PropKind::Struct(init_s)),
            ("Level", PropKind::Struct(init_s)),
            ("Power", PropKind::Struct(init_s)),
            ("Offset", PropKind::Struct(init_s)),
        ],
    );
    let cond_s = reg_struct(
        &mut h.vm.space,
        "Engine.AttributeConditionalInitialization",
        vec![
            ("bEnabled", PropKind::Bool),
            ("ConditionalExpressionList", PropKind::Array(Box::new(obj.clone()))),
            ("ConditionalValue", PropKind::Struct(init_s)),
        ],
    );
    let var_s = reg_struct(
        &mut h.vm.space,
        "Engine.AttributeRandomVariance",
        vec![
            ("bEnabled", PropKind::Bool),
            ("LowerBound", PropKind::Struct(init_s)),
            ("UpperBound", PropKind::Struct(init_s)),
            ("bUseIntegerRandomization", PropKind::Bool),
        ],
    );
    let range_s = reg_struct(
        &mut h.vm.space,
        "Engine.AttributeRangeRestriction",
        vec![
            ("bEnableMinValueRestriction", PropKind::Bool),
            ("bEnableMaxValueRestriction", PropKind::Bool),
            ("MinValue", PropKind::Struct(init_s)),
            ("MaxValue", PropKind::Struct(init_s)),
        ],
    );
    let init_def_c = reg_class(
        &mut h.vm.space,
        "Engine.AttributeInitializationDefinition",
        Some(h.object_c),
        vec![
            ("ValueFormula", PropKind::Struct(formula_s)),
            ("ConditionalInitialization", PropKind::Struct(cond_s)),
            ("RandomVariance", PropKind::Struct(var_s)),
            ("RangeRestriction", PropKind::Struct(range_s)),
            ("BaseValueMode", PropKind::Byte { enum_: None }),
            ("RoundingMode", PropKind::Byte { enum_: None }),
        ],
    );
    let init_def = h.vm.instantiate(init_def_c, "InitDef_NestedVar").unwrap();
    let mut var_val = h
        .vm
        .space
        .classes
        .struct_layout(var_s)
        .unwrap()
        .zero()
        .as_struct()
        .unwrap()
        .clone();
    var_val.fields[0] = Value::Bool(true);
    var_val.fields[1] = h.init_const(1.0);
    var_val.fields[2] = h.init_const(10.0);
    var_val.fields[3] = Value::Bool(false);
    h.set(init_def, "RandomVariance", Value::Struct(Rc::new(var_val)));

    let init_with_var = {
        let mut v = h.init_const(0.0);
        v.struct_mut().unwrap().fields[2] = Value::Object(Some(init_def));
        v
    };

    let expr_data_s = reg_struct(
        &mut h.vm.space,
        "GearboxFramework.AttributeExpressionData",
        vec![
            ("AttributeOperand1", obj.clone()),
            ("ComparisonOperator", PropKind::Byte { enum_: None }),
            ("Operand2Usage", PropKind::Byte { enum_: None }),
            ("AttributeOperand2", obj.clone()),
            ("ConstantOperand2", PropKind::Float),
        ],
    );
    let saved_rand_s = reg_struct(
        &mut h.vm.space,
        "GearboxFramework.RandomAttributeValueResolver.SavedRandomValue",
        vec![
            ("ContextName", PropKind::Name),
            ("SavedValue", PropKind::Float),
            ("ExpirationTime", PropKind::Float),
        ],
    );
    let eval_base_c = h.vm.find_class("GearboxFramework.ExpressionEvaluator").unwrap();
    let ctx_res_c = h.vm.find_class("Engine.AttributeContextResolver").unwrap();
    let val_res_c = h.vm.find_class("Engine.AttributeValueResolver").unwrap();
    let ctrl_ctx_c = reg_class(
        &mut h.vm.space,
        "Engine.ControllerAttributeContextResolver",
        Some(ctx_res_c),
        vec![],
    );
    let attr_eval_c = reg_class(
        &mut h.vm.space,
        "GearboxFramework.AttributeExpressionEvaluator",
        Some(eval_base_c),
        vec![("Expression", PropKind::Struct(expr_data_s))],
    );
    let f_attr_eval = declare_native(
        &mut h.vm,
        "GearboxFramework.AttributeExpressionEvaluator.Evaluate",
        vec![("ContextSource", obj.clone(), 0)],
        Some(PropKind::Bool),
    );
    Pack.register(&mut h.vm).unwrap();

    let rand_res_c = reg_class(
        &mut h.vm.space,
        "GearboxFramework.RandomAttributeValueResolver",
        Some(val_res_c),
        vec![
            ("LowerBound", PropKind::Struct(init_s)),
            ("UpperBound", PropKind::Struct(init_s)),
            ("bUseIntegerRandomization", PropKind::Bool),
            ("ValueLifetime", PropKind::Struct(init_s)),
            ("SavedRandomValues", PropKind::Array(Box::new(PropKind::Struct(saved_rand_s)))),
        ],
    );
    let bpd_c = reg_class(
        &mut h.vm.space,
        "GearboxFramework.BehaviorProviderDefinition",
        Some(h.object_c),
        vec![],
    );

    let ctrl_ctx = h.vm.instantiate(ctrl_ctx_c, "CtrlCtx").unwrap();
    let rand_res = h.vm.instantiate(rand_res_c, "RandRes_Nested").unwrap();
    let low_plain = h.init_const(1.0);
    let high_plain = h.init_const(10.0);
    let life_zero = h.init_const(0.0);
    h.set(rand_res, "LowerBound", low_plain);
    h.set(rand_res, "UpperBound", high_plain);
    h.set(rand_res, "bUseIntegerRandomization", Value::Bool(false));
    h.set(rand_res, "ValueLifetime", init_with_var.clone());
    h.set(rand_res, "SavedRandomValues", Value::array(vec![]));

    let attr_def = h.vm.instantiate(h.attr_def_c, "Attr_NestedVar").unwrap();
    h.set(attr_def, "ContextResolverChain", Value::array(vec![Value::Object(Some(ctrl_ctx))]));
    h.set(attr_def, "ValueResolverChain", Value::array(vec![Value::Object(Some(rand_res))]));

    let expr_val = {
        let layout = h.vm.space.classes.struct_layout(expr_data_s).unwrap();
        let mut sv = layout.zero().as_struct().unwrap().clone();
        sv.fields[0] = Value::Object(Some(attr_def));
        sv.fields[1] = Value::Byte(0); // Equal
        sv.fields[2] = Value::Byte(1); // Constant
        sv.fields[3] = Value::Object(None);
        sv.fields[4] = Value::Float(5.0);
        Value::Struct(Rc::new(sv))
    };
    let attr_eval = h.vm.instantiate(attr_eval_c, "AttrEval_NestedVar").unwrap();
    h.set(attr_eval, "Expression", expr_val);

    let bpd = h.vm.instantiate(bpd_c, "UnsupportedBpd").unwrap();
    let def = h.vm.instantiate(h.skill_def_c, "Def_NestedVar").unwrap();
    h.set(def, "BehaviorProviderDefinition", Value::Object(Some(bpd)));
    h.set(
        def,
        "SkillConstraints",
        Value::array(vec![h.make_constraint(
            Some(attr_eval),
            vec![],
            true,
            false,
            false,
            SkillState::Deactivated,
        )]),
    );
    let skill = h.vm.instantiate(h.skill_c, "Skill_NestedVar").unwrap();
    h.set(skill, "Definition", Value::Object(Some(def)));
    h.set(skill, "SkillInstigator", Value::Object(Some(h.controller)));

    // 1. Nested RandomVariance in ValueLifetime -> refuses NotRead unmarked with 0 RNG draws & 0 heap writes.
    let (w0, d0) = (h.vm.space.heap.committed_writes(), h.vm.rng.draws());
    let err1 = skill_activate(&mut h.vm, skill).unwrap_err();
    assert!(
        matches!(
            err1,
            VmError::NotYet(ref n)
                if n.missing == Missing::NotRead && !n.what.starts_with(ow_core::notyet::PARTIAL_WRITES_PREFIX)
        ),
        "nested RandomVariance in ValueLifetime must refuse NotRead unmarked, got {err1:?}"
    );
    assert_eq!(h.vm.space.heap.committed_writes(), w0, "0 heap writes");
    assert_eq!(h.vm.rng.draws(), d0, "0 RNG draws");

    // 2. Nested RandomVariance in LowerBound (with ValueLifetime = 0.0) -> refuses NotRead unmarked with 0 draws/writes.
    h.set(rand_res, "ValueLifetime", life_zero);
    h.set(rand_res, "LowerBound", init_with_var);
    let (w1, d1) = (h.vm.space.heap.committed_writes(), h.vm.rng.draws());
    let err2 = skill_activate(&mut h.vm, skill).unwrap_err();
    assert!(
        matches!(
            err2,
            VmError::NotYet(ref n)
                if n.missing == Missing::NotRead && !n.what.starts_with(ow_core::notyet::PARTIAL_WRITES_PREFIX)
        ),
        "nested RandomVariance in LowerBound must refuse NotRead unmarked, got {err2:?}"
    );
    assert_eq!(h.vm.space.heap.committed_writes(), w1, "0 heap writes");
    assert_eq!(h.vm.rng.draws(), d1, "0 RNG draws");

    // 3. Control: outside RequireResidentEvaluators / Skill.Activate, direct Evaluate draws RNG (proving live path).
    let d2 = h.vm.rng.draws();
    let _ = h
        .vm
        .call(f_attr_eval, Some(attr_eval), vec![Value::Object(Some(h.controller))])
        .unwrap();
    assert!(h.vm.rng.draws() > d2, "un-guarded Evaluate should draw RNG");
}

/// Sol r9 High #2 regression: guarded `AttributeExpressionEvaluator.Evaluate` (under `RequireResidentEvaluators`
/// and/or `Skill.Activate` constraints) must run under `no_rng_read_only_load_free` so an operand-1 scripted
/// `GetAttributeContext` resolver is refused BEFORE executing script or mutating heap state even when operand 2
/// is unsupported.
#[test]
fn sol_r9_high2_guarded_attr_eval_refuses_scripted_context_on_operand1_zero_writes() {
    let mut h = Harness::new(ParityMode::Off);
    let obj = PropKind::Object { class: h.object_c };

    let expr_data_s = reg_struct(
        &mut h.vm.space,
        "GearboxFramework.AttributeExpressionData",
        vec![
            ("AttributeOperand1", obj.clone()),
            ("ComparisonOperator", PropKind::Byte { enum_: None }),
            ("Operand2Usage", PropKind::Byte { enum_: None }),
            ("AttributeOperand2", obj.clone()),
            ("ConstantOperand2", PropKind::Float),
        ],
    );
    let eval_base_c = h.vm.find_class("GearboxFramework.ExpressionEvaluator").unwrap();
    let val_res_c = h.vm.find_class("Engine.AttributeValueResolver").unwrap();
    let attr_eval_c = reg_class(
        &mut h.vm.space,
        "GearboxFramework.AttributeExpressionEvaluator",
        Some(eval_base_c),
        vec![("Expression", PropKind::Struct(expr_data_s))],
    );
    let f_attr_eval = declare_native(
        &mut h.vm,
        "GearboxFramework.AttributeExpressionEvaluator.Evaluate",
        vec![("ContextSource", obj.clone(), 0)],
        Some(PropKind::Bool),
    );
    Pack.register(&mut h.vm).unwrap();

    // Scripted context resolver (WillowGame.DesignerAttributeContextResolver) whose script GetAttributeContext mutates Flag!
    let designer_c = reg_class(
        &mut h.vm.space,
        "WillowGame.DesignerAttributeContextResolver",
        Some(h.object_c),
        vec![("Flag", PropKind::Bool)],
    );
    let f_get_ctx_decl = ow_vm::api::FunctionDecl::script(
        ObjectPath::parse("WillowGame.DesignerAttributeContextResolver.GetAttributeContext").unwrap(),
    )
    .with_owner(designer_c)
    .with_params(vec![
        PropertyDecl::new(h.vm.space.names.intern("Attribute"), obj.clone()),
        PropertyDecl::new(h.vm.space.names.intern("AttributeContextSource"), obj.clone()),
    ])
    .with_result(PropertyDecl::new(h.vm.space.names.intern("ReturnValue"), obj.clone()));
    let f_get_ctx = h.vm.declare_function(f_get_ctx_decl).unwrap();
    h.vm.declare_method(designer_c, "GetAttributeContext", None, f_get_ctx).unwrap();
    let p_flag = h.vm.space.prop(designer_c, "Flag").unwrap();
    let target_pawn = h.pawn;
    h.vm.override_script(
        "WillowGame.DesignerAttributeContextResolver.GetAttributeContext",
        Rc::new(move |c| {
            let me = c.this.unwrap();
            c.vm.space.write(me, PropAddr::scalar(p_flag), Value::Bool(true))?;
            Ok(Value::Object(Some(target_pawn)))
        }),
    )
    .unwrap();

    let designer_r = h.vm.instantiate(designer_c, "DesignerCtx_Mut").unwrap();
    let prop_val = h.vm.instantiate(h.prop_val_c, "MoveSpeedVal").unwrap();
    let n_move = h.vm.space.names.intern("MoveSpeed");
    h.set(prop_val, "PropertyName", Value::Name(n_move));
    let op1 = h.vm.instantiate(h.attr_def_c, "Attr_ScriptedOp1").unwrap();
    h.set(op1, "ContextResolverChain", Value::array(vec![Value::Object(Some(designer_r))]));
    h.set(op1, "ValueResolverChain", Value::array(vec![Value::Object(Some(prop_val))]));

    let unknown_val_c = reg_class(&mut h.vm.space, "Test.UnsupportedValueResolver", Some(val_res_c), vec![]);
    let unknown_val = h.vm.instantiate(unknown_val_c, "UnknownVal").unwrap();
    let op2_ctx = h.vm.instantiate(h.pawn_ctx_c, "Op2PawnCtx").unwrap();
    let op2_unsupported = h.vm.instantiate(h.attr_def_c, "Attr_Op2Unsupported").unwrap();
    h.set(op2_unsupported, "ContextResolverChain", Value::array(vec![Value::Object(Some(op2_ctx))]));
    h.set(op2_unsupported, "ValueResolverChain", Value::array(vec![Value::Object(Some(unknown_val))]));

    let expr_val = {
        let layout = h.vm.space.classes.struct_layout(expr_data_s).unwrap();
        let mut sv = layout.zero().as_struct().unwrap().clone();
        sv.fields[0] = Value::Object(Some(op1));
        sv.fields[1] = Value::Byte(0); // Equal
        sv.fields[2] = Value::Byte(0); // PreferAttribute
        sv.fields[3] = Value::Object(Some(op2_unsupported));
        sv.fields[4] = Value::Float(1.0);
        Value::Struct(Rc::new(sv))
    };
    let attr_eval = h.vm.instantiate(attr_eval_c, "AttrEval_ScriptedOp1").unwrap();
    h.set(attr_eval, "Expression", expr_val);

    // 1. Direct Evaluate with RequireResidentEvaluators active: refuses NotPorted with 0 writes (Flag stays false).
    let guard = h
        .vm
        .add_service(ow_inventory::equip::particle_effect::RequireResidentEvaluators::default())
        .unwrap();
    guard.borrow().0.set(1);
    let w0 = h.vm.space.heap.committed_writes();
    let err1 = h
        .vm
        .call(f_attr_eval, Some(attr_eval), vec![Value::Object(Some(h.pawn))])
        .unwrap_err();
    assert!(
        matches!(
            err1,
            VmError::NotYet(ref n)
                if n.missing == Missing::NotPorted && !n.what.starts_with(ow_core::notyet::PARTIAL_WRITES_PREFIX)
        ),
        "guarded AttributeExpressionEvaluator must refuse scripted operand1 NotPorted unmarked, got {err1:?}"
    );
    assert_eq!(h.vm.space.heap.committed_writes(), w0, "0 heap writes");
    assert_eq!(h.vm.space.read(designer_r, PropAddr::scalar(p_flag)).unwrap(), &Value::Bool(false));
    guard.borrow().0.set(0);

    // 2. Skill.Activate constraint with unsupported BehaviorProviderDefinition: also refuses NotPorted with 0 writes.
    let bpd_c = reg_class(
        &mut h.vm.space,
        "GearboxFramework.BehaviorProviderDefinition",
        Some(h.object_c),
        vec![],
    );
    let bpd = h.vm.instantiate(bpd_c, "UnsupportedBpd").unwrap();
    let def = h.vm.instantiate(h.skill_def_c, "Def_ScriptedOp1").unwrap();
    h.set(def, "BehaviorProviderDefinition", Value::Object(Some(bpd)));
    h.set(
        def,
        "SkillConstraints",
        Value::array(vec![h.make_constraint(
            Some(attr_eval),
            vec![],
            true,
            false,
            false,
            SkillState::Deactivated,
        )]),
    );
    let skill = h.vm.instantiate(h.skill_c, "Skill_ScriptedOp1").unwrap();
    h.set(skill, "Definition", Value::Object(Some(def)));
    h.set(skill, "SkillInstigator", Value::Object(Some(h.controller)));
    let w1 = h.vm.space.heap.committed_writes();
    let err2 = skill_activate(&mut h.vm, skill).unwrap_err();
    assert!(
        matches!(
            err2,
            VmError::NotYet(ref n)
                if n.missing == Missing::NotPorted && !n.what.starts_with(ow_core::notyet::PARTIAL_WRITES_PREFIX)
        ),
        "Skill.Activate constraint must refuse scripted operand1 NotPorted unmarked, got {err2:?}"
    );
    assert_eq!(h.vm.space.heap.committed_writes(), w1, "0 heap writes");
    assert_eq!(h.vm.space.read(designer_r, PropAddr::scalar(p_flag)).unwrap(), &Value::Bool(false));

    // 3. Control: un-guarded direct Evaluate executes operand1's GetAttributeContext (sets Flag = true) before
    //    operand2 refuses with partial writes, proving the guard blocked the mutation in cases 1-2.
    let err3 = h
        .vm
        .call(f_attr_eval, Some(attr_eval), vec![Value::Object(Some(h.pawn))])
        .unwrap_err();
    assert!(
        matches!(err3, VmError::NotYet(ref n) if n.what.starts_with(ow_core::notyet::PARTIAL_WRITES_PREFIX)),
        "un-guarded Evaluate should mark partial writes after scripted operand1 ran, got {err3:?}"
    );
    assert_eq!(h.vm.space.read(designer_r, PropAddr::scalar(p_flag)).unwrap(), &Value::Bool(true));
}
