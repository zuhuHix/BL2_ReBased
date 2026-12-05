//! Synthetic tests for `Skill.Refresh` and `Skill.ForceRefresh` (`#835` section 4, UNVERIFIED in the running game).

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};

use ow_attr::AttributeSystem;
use ow_core::notyet::Missing;
use ow_core::{ObjectPath, ParityMode};
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{ClassId, EnumId, ObjRef, PropAddr, StructId};
use ow_object::layout::{PropKind, PropertyDecl};
use ow_object::value::{StructValue, Value};
use ow_package::testkit::script::{Asm, FunctionSpec, ScriptToy};
use ow_package::testkit::{Export, ints};
use ow_vm::api::{FunctionDecl, NativePack, Vm};
use ow_vm::error::VmError;
use ow_world::actors::Actors;

use super::{SKILL_FORCE_REFRESH, SKILL_REFRESH, force_refresh, refresh};
use crate::action_skill::Pack;
use crate::skills::SkillState;

static NEXT_DIR: AtomicU32 = AtomicU32::new(0);
const NATIVE_FLAGS: u32 = 0x400 | 0x20000;

#[derive(Default)]
struct Log {
    calls: Vec<String>,
    block_deactivate: bool,
    constraint_passes: bool,
    constraint_not_yet: bool,
    observed_force_flag_in_constraint: Option<bool>,
    wants_not_yet: bool,
}

struct Toy {
    vm: Vm,
    log: Rc<RefCell<Log>>,
    world_info: ObjRef,
    pawn: ObjRef,
    action_skill: ObjRef,
    archetype: ObjRef,
    def: ObjRef,
    skill: ObjRef,
    eval_obj: ObjRef,
    constraint_struct: StructId,
    skill_cls: ClassId,
    object_cls: ClassId,
}

impl Toy {
    fn new(mode: ParityMode) -> Self {
        let mut space = ObjectSpace::new();
        let object = space.classes.define("Core.Object", None, vec![]).unwrap();
        let obj_kind = PropKind::Object { class: object };
        let objs_kind = PropKind::Array(Box::new(obj_kind.clone()));
        let decl = |space: &mut ObjectSpace, name: &str, kind: PropKind| {
            PropertyDecl::new(space.names.intern(name), kind)
        };
        let enum_ = |space: &mut ObjectSpace, path: &str, names: &[&str]| -> EnumId {
            let entries = names.iter().map(|n| space.names.intern(n)).collect();
            space.classes.define_enum(path, entries).unwrap()
        };
        let st = |space: &mut ObjectSpace, path: &str, fields: Vec<(&str, PropKind)>| -> StructId {
            let decls = fields.into_iter().map(|(n, k)| decl(space, n, k)).collect();
            space.classes.define_struct(path, None, decls).unwrap()
        };
        let cls = |space: &mut ObjectSpace,
                   path: &str,
                   sup: Option<ClassId>,
                   fields: Vec<(&str, PropKind)>|
         -> ClassId {
            let decls = fields.into_iter().map(|(n, k)| decl(space, n, k)).collect();
            space.classes.define(path, Some(sup.unwrap_or(object)), decls).unwrap()
        };

        let skill_type = enum_(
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
        let duration_type = enum_(
            &mut space,
            "WillowGame.SkillDefinition.EEffectDurationType",
            &["DURATION_Infinite", "DURATION_Timed"],
        );
        let skill_state = enum_(
            &mut space,
            "WillowGame.Skill.ESkillState",
            &["SKILL_Deactivated", "SKILL_Active", "SKILL_Paused"],
        );

        let constraint_struct = st(
            &mut space,
            "WillowGame.SkillDefinition.SkillConstraintData",
            vec![
                ("Evaluator", obj_kind.clone()),
                ("EvaluatorDefinitions", objs_kind.clone()),
                ("bApplyConstraintOnActivatation", PropKind::Bool),
                ("bApplyConstraintWhileActive", PropKind::Bool),
                ("bApplyConstraintWhilePaused", PropKind::Bool),
                ("OnFailure", PropKind::Byte { enum_: Some(skill_state) }),
            ],
        );
        let effect_struct = st(&mut space, "WillowGame.SkillDefinition.SkillEffectData", vec![]);

        let actor_cls = cls(&mut space, "Engine.Actor", None, vec![]);
        let world_info_cls = cls(
            &mut space,
            "Engine.WorldInfo",
            Some(actor_cls),
            vec![("TimeSeconds", PropKind::Float)],
        );
        let controller_cls = cls(
            &mut space,
            "Engine.Controller",
            None,
            vec![("Pawn", obj_kind.clone())],
        );
        let wpc_cls = cls(&mut space, "WillowGame.WillowPlayerController", Some(controller_cls), vec![]);
        let pawn_cls = cls(&mut space, "Engine.Pawn", None, vec![]);
        let wpawn_cls = cls(
            &mut space,
            "WillowGame.WillowPawn",
            Some(pawn_cls),
            vec![("MyActionSkill", obj_kind.clone())],
        );
        let action_skill_cls = cls(
            &mut space,
            "WillowGame.WillowActionSkill",
            None,
            vec![
                ("bWantsDeactivate", PropKind::Bool),
                ("bBlockDeactivate", PropKind::Bool),
            ],
        );
        let eval_cls = cls(&mut space, "GearboxFramework.ToyEvaluator", None, vec![]);
        let def_cls = cls(
            &mut space,
            "WillowGame.SkillDefinition",
            None,
            vec![
                ("SkillName", PropKind::Str),
                ("SkillType", PropKind::Byte { enum_: Some(skill_type) }),
                ("MaxGrade", PropKind::Int),
                ("bSubjectToGradeRules", PropKind::Bool),
                ("DurationType", PropKind::Byte { enum_: Some(duration_type) }),
                ("InitialDuration", PropKind::Float),
                ("DefaultStartingGrade", PropKind::Int),
                ("bCanBeToggledOff", PropKind::Bool),
                ("bDoNotShiftPastCurrentTime", PropKind::Bool),
                ("bAutoUpdateContexts", PropKind::Bool),
                ("SkillEffectUpdateIterval", PropKind::Float),
                ("ActionSkillArchetype", obj_kind.clone()),
                (
                    "SkillEffectDefinitions",
                    PropKind::Array(Box::new(PropKind::Struct(effect_struct))),
                ),
                (
                    "SkillConstraints",
                    PropKind::Array(Box::new(PropKind::Struct(constraint_struct))),
                ),
                ("SkillEffectPresentations", objs_kind.clone()),
            ],
        );
        // Skill.Duration is a real FloatAttributeProperty (`PropKind::FloatAttribute` + base/stack companions).
        let skill_decls = vec![
            decl(&mut space, "SkillState", PropKind::Byte { enum_: Some(skill_state) }),
            decl(&mut space, "Definition", obj_kind.clone()),
            decl(&mut space, "StartTime", PropKind::Float),
            PropertyDecl::new(space.names.intern("Duration"), PropKind::FloatAttribute)
                .with_flags(PropertyDecl::STACK_ATTRIBUTE),
            PropertyDecl::new(space.names.intern("DurationBaseValue"), PropKind::FloatAttribute)
                .with_flags(PropertyDecl::PLAIN_ATTRIBUTE),
            decl(&mut space, "DurationModifierStack", objs_kind.clone()),
            decl(&mut space, "NextContextUpdateTime", PropKind::Float),
            decl(&mut space, "bForceRefreshModifiersNextTick", PropKind::Bool),
            decl(&mut space, "bWantsToDeactivate", PropKind::Bool),
            decl(&mut space, "SkillInstigator", obj_kind.clone()),
            decl(&mut space, "CachedActionSkill", obj_kind.clone()),
            decl(&mut space, "SkillEffects", PropKind::Array(Box::new(PropKind::Int))),
        ];
        let skill_cls = space.classes.define("WillowGame.Skill", Some(object), skill_decls).unwrap();

        let mut vm = Vm::new(space, DefStore::new_empty(), Rc::new(AttributeSystem::new_empty()), mode);
        let log = Rc::new(RefCell::new(Log {
            constraint_passes: true,
            ..Log::default()
        }));

        // Declare `Skill.Refresh`, `Skill.ForceRefresh`, and script transition hooks (registered in class method
        // tables so load-free `Vm::find_loaded_method` resolves them).
        for path in [SKILL_REFRESH, SKILL_FORCE_REFRESH] {
            let decl = FunctionDecl::native(ObjectPath::parse(path).unwrap(), path).with_owner(skill_cls);
            let f = vm.declare_function(decl).unwrap();
            let short = path.rsplit('.').next().unwrap();
            vm.declare_method(skill_cls, short, None, f).unwrap();
        }
        for (method, next_state) in [
            ("Deactivate", SkillState::Deactivated),
            ("Resume", SkillState::Active),
            ("Pause", SkillState::Paused),
        ] {
            let path = format!("WillowGame.Skill.{method}");
            let decl = FunctionDecl::native(ObjectPath::parse(&path).unwrap(), &path).with_owner(skill_cls);
            let f = vm.declare_function(decl).unwrap();
            vm.declare_method(skill_cls, method, None, f).unwrap();
            let log_ref = Rc::clone(&log);
            vm.register_native_for(
                f,
                Rc::new(move |c| {
                    let me = c.this.unwrap();
                    let cls_id = c.vm.space.heap.get(me)?.class;
                    let p = c.vm.space.prop(cls_id, "SkillState").unwrap();
                    c.vm.space.write(me, PropAddr::scalar(p), Value::Byte(next_state.byte()))?;
                    log_ref.borrow_mut().calls.push(format!("Skill.{method}"));
                    Ok(Value::None)
                }),
            )
            .unwrap();
        }

        // ActionSkill methods: OnActionSkillWantsToDeactivate & IsDeactivateBlocked.
        {
            let path = "WillowGame.WillowActionSkill.OnActionSkillWantsToDeactivate";
            let decl = FunctionDecl::native(ObjectPath::parse(path).unwrap(), path).with_owner(action_skill_cls);
            let f = vm.declare_function(decl).unwrap();
            vm.declare_method(action_skill_cls, "OnActionSkillWantsToDeactivate", None, f)
                .unwrap();
            let log_ref = Rc::clone(&log);
            vm.register_native_for(
                f,
                Rc::new(move |c| {
                    let me = c.this.unwrap();
                    if log_ref.borrow().wants_not_yet {
                        return Err(ow_core::NotYet::not_read("wants_not_yet", "test").into());
                    }
                    let cls_id = c.vm.space.heap.get(me)?.class;
                    let p = c.vm.space.prop(cls_id, "bWantsDeactivate").unwrap();
                    c.vm.space.write(me, PropAddr::scalar(p), Value::Bool(true))?;
                    log_ref
                        .borrow_mut()
                        .calls
                        .push("ActionSkill.OnActionSkillWantsToDeactivate".to_string());
                    Ok(Value::None)
                }),
            )
            .unwrap();
        }
        {
            let path = "WillowGame.WillowActionSkill.IsDeactivateBlocked";
            let decl = FunctionDecl::native(ObjectPath::parse(path).unwrap(), path)
                .with_owner(action_skill_cls)
                .with_result(PropertyDecl::new(vm.space.names.intern("ReturnValue"), PropKind::Bool));
            let f = vm.declare_function(decl).unwrap();
            vm.declare_method(action_skill_cls, "IsDeactivateBlocked", None, f)
                .unwrap();
            let log_ref = Rc::clone(&log);
            vm.register_native_for(
                f,
                Rc::new(move |c| {
                    let me = c.this.unwrap();
                    let cls_id = c.vm.space.heap.get(me)?.class;
                    let p = c.vm.space.prop(cls_id, "bBlockDeactivate").unwrap();
                    let blocked = match c.vm.space.read(me, PropAddr::scalar(p))? {
                        Value::Bool(b) => *b,
                        _ => false,
                    };
                    let mut lg = log_ref.borrow_mut();
                    lg.block_deactivate = blocked;
                    lg.calls.push(format!("ActionSkill.IsDeactivateBlocked->{blocked}"));
                    Ok(Value::Bool(blocked))
                }),
            )
            .unwrap();
        }

        // Toy constraint evaluator (`Evaluate(Object) -> bool`).
        {
            let path = "GearboxFramework.ToyEvaluator.Evaluate";
            let decl = FunctionDecl::native(ObjectPath::parse(path).unwrap(), path)
                .with_owner(eval_cls)
                .with_params(vec![PropertyDecl::new(
                    vm.space.names.intern("ContextSource"),
                    obj_kind.clone(),
                )])
                .with_result(PropertyDecl::new(vm.space.names.intern("ReturnValue"), PropKind::Bool));
            let f = vm.declare_function(decl).unwrap();
            vm.declare_method(eval_cls, "Evaluate", None, f).unwrap();
            let log_ref = Rc::clone(&log);
            vm.register_native_for(
                f,
                Rc::new(move |c| {
                    // Observe `bForceRefreshModifiersNextTick` on any live Skill in the heap to test ForceRefresh ordering.
                    if let Some(skill_ref) = c.vm.space.live(skill_cls).next()
                        && let Some(p) = c.vm.space.prop(skill_cls, "bForceRefreshModifiersNextTick")
                        && let Ok(Value::Bool(flag)) = c.vm.space.read(skill_ref, PropAddr::scalar(p))
                    {
                        log_ref.borrow_mut().observed_force_flag_in_constraint = Some(*flag);
                    }
                    if log_ref.borrow().constraint_not_yet {
                        return Err(ow_core::NotYet::not_read("constraint_not_yet", "test").into());
                    }
                    Ok(Value::Bool(log_ref.borrow().constraint_passes))
                }),
            )
            .unwrap();
        }

        Pack.register(&mut vm).unwrap();

        let world_info = vm.instantiate(world_info_cls, "WorldInfo_0").unwrap();
        let mut actors = Actors::new(actor_cls);
        actors.place_world_info(world_info).unwrap();
        vm.add_service(actors).unwrap();

        let controller = vm.instantiate(wpc_cls, "WPC_0").unwrap();
        let pawn = vm.instantiate(wpawn_cls, "WPawn_0").unwrap();
        let action_skill = vm.instantiate(action_skill_cls, "AS_0").unwrap();
        let archetype = vm.instantiate(action_skill_cls, "AS_Arch").unwrap();
        let def = vm.instantiate(def_cls, "SkillDef_0").unwrap();
        let skill = vm.instantiate(skill_cls, "Skill_0").unwrap();
        let eval_obj = vm.instantiate(eval_cls, "Eval_0").unwrap();

        let mut toy = Toy {
            vm,
            log,
            world_info,
            pawn,
            action_skill,
            archetype,
            def,
            skill,
            eval_obj,
            constraint_struct,
            skill_cls,
            object_cls: object,
        };
        toy.set(controller, "Pawn", Value::Object(Some(pawn)));
        toy.set(pawn, "MyActionSkill", Value::Object(Some(action_skill)));
        toy.set(def, "DurationType", Value::Byte(1)); // Timed
        toy.set(def, "SkillEffectUpdateIterval", Value::Float(0.5));
        toy.set(skill, "SkillState", Value::Byte(SkillState::Active.byte()));
        toy.set(skill, "Definition", Value::Object(Some(def)));
        toy.set(skill, "SkillInstigator", Value::Object(Some(controller)));
        toy.set(skill, "StartTime", Value::Float(10.0));
        toy.set(skill, "Duration", Value::Float(5.0));
        toy.set_time(12.0);
        toy
    }

    fn set(&mut self, obj: ObjRef, name: &str, value: Value) {
        let cls = self.vm.space.heap.get(obj).unwrap().class;
        let prop = self.vm.space.prop(cls, name).unwrap();
        self.vm.space.write(obj, PropAddr::scalar(prop), value).unwrap();
    }

    fn get(&self, obj: ObjRef, name: &str) -> Value {
        let cls = self.vm.space.heap.get(obj).unwrap().class;
        let prop = self.vm.space.prop(cls, name).unwrap();
        self.vm.space.read(obj, PropAddr::scalar(prop)).unwrap().clone()
    }

    fn set_time(&mut self, t: f32) {
        self.set(self.world_info, "TimeSeconds", Value::Float(t));
    }

    fn call_refresh(&mut self) -> Result<(), VmError> {
        let f = self.vm.find_function(SKILL_REFRESH).unwrap();
        self.vm.call(f, Some(self.skill), vec![])?;
        Ok(())
    }

    fn call_force_refresh(&mut self) -> Result<(), VmError> {
        let f = self.vm.find_function(SKILL_FORCE_REFRESH).unwrap();
        self.vm.call(f, Some(self.skill), vec![])?;
        Ok(())
    }

    fn calls(&self) -> Vec<String> {
        self.log.borrow().calls.clone()
    }
}

/// Timed skill without `ActionSkillArchetype`: stays active before expiry, then expires to `Deactivated` when
/// `StartTime + max(Duration, 0) <= now`, invoking `Skill.Deactivate`.
#[test]
fn timed_skill_without_archetype_expires_to_deactivated() {
    let mut t = Toy::new(ParityMode::Off);
    // StartTime 10.0 + Duration 5.0 = 15.0; at t=14.9 not expired.
    t.set_time(14.9);
    t.call_refresh().unwrap();
    assert_eq!(t.get(t.skill, "SkillState"), Value::Byte(SkillState::Active.byte()));
    assert!(t.calls().is_empty());

    // At t=15.0 expired -> Deactivate called.
    t.set_time(15.0);
    t.call_refresh().unwrap();
    assert_eq!(t.get(t.skill, "SkillState"), Value::Byte(SkillState::Deactivated.byte()));
    assert_eq!(t.calls(), ["Skill.Deactivate"]);

    // Negative Duration clamps via max(Duration, 0.0): expires at now >= StartTime.
    let mut t2 = Toy::new(ParityMode::Off);
    t2.set(t2.skill, "StartTime", Value::Float(10.0));
    t2.set(t2.skill, "Duration", Value::Float(-3.0));
    t2.set_time(9.5);
    t2.call_refresh().unwrap();
    assert_eq!(t2.get(t2.skill, "SkillState"), Value::Byte(SkillState::Active.byte()));
    t2.set_time(10.0);
    t2.call_refresh().unwrap();
    assert_eq!(t2.get(t2.skill, "SkillState"), Value::Byte(SkillState::Deactivated.byte()));
}

/// `#835` §4.1 correction to `NATIVE_ACTION_SKILL.md` §12a: a timed skill WITH `ActionSkillArchetype != None` whose
/// `CachedActionSkill` / `Pawn.MyActionSkill` is `None` does NOT expire to `Deactivated` on the timer alone.
#[test]
fn timed_skill_with_archetype_and_none_action_skill_skips_expiration() {
    let mut t = Toy::new(ParityMode::Off);
    t.set(t.def, "ActionSkillArchetype", Value::Object(Some(t.archetype)));
    t.set(t.pawn, "MyActionSkill", Value::Object(None));
    t.set(t.skill, "CachedActionSkill", Value::Object(None));
    t.set_time(200.0); // well past StartTime + Duration (15.0)

    t.call_refresh().unwrap();
    assert_eq!(
        t.get(t.skill, "SkillState"),
        Value::Byte(SkillState::Active.byte()),
        "must jump past expiration when CachedActionSkill remains None"
    );
    assert_eq!(t.get(t.skill, "bWantsToDeactivate"), Value::Bool(false));
    assert!(t.calls().is_empty());
}

/// Timed skill with `ActionSkillArchetype != None` and `MyActionSkill` with `bBlockDeactivate == true` -> `false`:
/// tick 1 caches `CachedActionSkill`, calls `OnActionSkillWantsToDeactivate` once, sets `bWantsToDeactivate := true`,
/// stays active; tick 2 does NOT re-call `OnActionSkillWantsToDeactivate` and remains active while blocked; once
/// unblocked, clears `CachedActionSkill := None` and calls `Skill.Deactivate`.
#[test]
fn timed_skill_with_archetype_honors_wants_once_and_block_handshake() {
    let mut t = Toy::new(ParityMode::Off);
    t.set(t.def, "ActionSkillArchetype", Value::Object(Some(t.archetype)));
    t.set(t.action_skill, "bBlockDeactivate", Value::Bool(true));
    t.set_time(15.0);

    // Tick 1: caches MyActionSkill, calls OnActionSkillWantsToDeactivate once, blocked -> stays Active.
    t.call_refresh().unwrap();
    assert_eq!(t.get(t.skill, "CachedActionSkill"), Value::Object(Some(t.action_skill)));
    assert_eq!(t.get(t.skill, "bWantsToDeactivate"), Value::Bool(true));
    assert_eq!(t.get(t.action_skill, "bWantsDeactivate"), Value::Bool(true));
    assert_eq!(t.get(t.skill, "SkillState"), Value::Byte(SkillState::Active.byte()));
    assert_eq!(
        t.calls(),
        [
            "ActionSkill.OnActionSkillWantsToDeactivate",
            "ActionSkill.IsDeactivateBlocked->true",
        ]
    );

    // Tick 2 while still blocked: does NOT re-call OnActionSkillWantsToDeactivate, remains Active.
    t.set_time(16.0);
    t.call_refresh().unwrap();
    assert_eq!(t.get(t.skill, "SkillState"), Value::Byte(SkillState::Active.byte()));
    assert_eq!(t.get(t.skill, "CachedActionSkill"), Value::Object(Some(t.action_skill)));
    assert_eq!(
        t.calls(),
        [
            "ActionSkill.OnActionSkillWantsToDeactivate",
            "ActionSkill.IsDeactivateBlocked->true",
            "ActionSkill.IsDeactivateBlocked->true",
        ]
    );

    // Tick 3 once unblocked: clears CachedActionSkill := None and calls Skill.Deactivate.
    t.set(t.action_skill, "bBlockDeactivate", Value::Bool(false));
    t.set_time(17.0);
    t.call_refresh().unwrap();
    assert_eq!(t.get(t.skill, "CachedActionSkill"), Value::Object(None));
    assert_eq!(t.get(t.skill, "SkillState"), Value::Byte(SkillState::Deactivated.byte()));
    assert_eq!(
        t.calls(),
        [
            "ActionSkill.OnActionSkillWantsToDeactivate",
            "ActionSkill.IsDeactivateBlocked->true",
            "ActionSkill.IsDeactivateBlocked->true",
            "ActionSkill.IsDeactivateBlocked->false",
            "Skill.Deactivate",
        ]
    );
}

/// `bDoNotShiftPastCurrentTime == true` pulls `StartTime` back to `now` when `now < StartTime`.
#[test]
fn do_not_shift_past_current_time_pulls_start_time_back() {
    let mut t = Toy::new(ParityMode::Off);
    t.set(t.def, "bDoNotShiftPastCurrentTime", Value::Bool(true));
    t.set(t.skill, "StartTime", Value::Float(25.0));
    t.set(t.skill, "Duration", Value::Float(5.0));
    t.set_time(10.0);

    t.call_refresh().unwrap();
    assert_eq!(t.get(t.skill, "StartTime"), Value::Float(10.0));
    assert_eq!(t.get(t.skill, "SkillState"), Value::Byte(SkillState::Active.byte()));

    // Without the flag, StartTime is untouched.
    let mut t2 = Toy::new(ParityMode::Off);
    t2.set(t2.def, "bDoNotShiftPastCurrentTime", Value::Bool(false));
    t2.set(t2.skill, "StartTime", Value::Float(25.0));
    t2.set_time(10.0);
    t2.call_refresh().unwrap();
    assert_eq!(t2.get(t2.skill, "StartTime"), Value::Float(25.0));
}

/// Review r1 (#844) Finding 8: real refresh-driven expiration with a heap `SkillCooldownPool` object verifies
/// `Skill.Refresh` drives the `ActionSkill` handshake and `Skill.Deactivate` without touching `SkillCooldownPool` on
/// the heap, and a follow-up `Skill.Refresh` on the now-deactivated skill is a zero-write no-op.
#[test]
fn refresh_driven_deactivation_preserves_cooldown_pool_and_subsequent_refresh_is_noop() {
    let mut t = Toy::new(ParityMode::Off);
    let pool_decls = vec![
        PropertyDecl::new(t.vm.space.names.intern("CurrentValue"), PropKind::Float),
        PropertyDecl::new(t.vm.space.names.intern("MaxValue"), PropKind::Float),
    ];
    let pool_cls = t
        .vm
        .space
        .classes
        .define("Engine.ResourcePool", Some(t.object_cls), pool_decls)
        .unwrap();
    let pool = t.vm.instantiate(pool_cls, "SkillCooldownPool_0").unwrap();
    t.set(pool, "MaxValue", Value::Float(13.0));
    t.set(pool, "CurrentValue", Value::Float(8.5));

    // Expire a real timed ActionSkill-backed Skill through Skill.Refresh.
    t.set(t.def, "ActionSkillArchetype", Value::Object(Some(t.archetype)));
    t.set(t.action_skill, "bBlockDeactivate", Value::Bool(false));
    t.set_time(20.0);
    t.call_refresh().unwrap();

    assert_eq!(t.get(t.skill, "SkillState"), Value::Byte(SkillState::Deactivated.byte()));
    assert_eq!(t.get(t.skill, "CachedActionSkill"), Value::Object(None));
    assert_eq!(t.get(t.skill, "bWantsToDeactivate"), Value::Bool(true));
    assert_eq!(
        t.calls(),
        [
            "ActionSkill.OnActionSkillWantsToDeactivate",
            "ActionSkill.IsDeactivateBlocked->false",
            "Skill.Deactivate",
        ]
    );
    // Cooldown pool on the heap was NOT mutated by Skill.Refresh.
    assert_eq!(t.get(pool, "CurrentValue"), Value::Float(8.5));
    assert_eq!(t.get(pool, "MaxValue"), Value::Float(13.0));

    // Subsequent Skill.Refresh on the now-deactivated skill is a zero-write no-op.
    t.set_time(30.0);
    let before = t.vm.space.heap.committed_writes();
    t.call_refresh().unwrap();
    assert_eq!(t.vm.space.heap.committed_writes(), before);
}

/// Constraint transitions (`Pause` / `Resume`) and `ForceRefresh` / `bAutoUpdateContexts` tail.
#[test]
fn constraint_pause_resume_and_force_refresh_context_tail() {
    let mut t = Toy::new(ParityMode::Off);
    // Add one constraint: fails to Paused while Active, checked while Active and Paused.
    let layout = t.vm.space.classes.struct_layout(t.constraint_struct).unwrap();
    let mut sv = match layout.zero() {
        Value::Struct(s) => StructValue::clone(s),
        _ => panic!("expected struct zero value"),
    };
    for (name, val) in [
        ("Evaluator", Value::Object(Some(t.eval_obj))),
        ("bApplyConstraintWhileActive", Value::Bool(true)),
        ("bApplyConstraintWhilePaused", Value::Bool(true)),
        ("OnFailure", Value::Byte(SkillState::Paused.byte())),
    ] {
        let id = t.vm.space.names.find(name).unwrap();
        let (entry, _) = layout.field(id).unwrap();
        sv.fields[usize::try_from(entry).unwrap()] = val;
    }
    let c = Value::Struct(Rc::new(sv));
    t.set(t.def, "SkillConstraints", Value::Array(Rc::new(vec![c])));
    t.set(t.def, "DurationType", Value::Byte(0)); // Infinite

    // Constraint fails -> Skill.Pause.
    t.log.borrow_mut().constraint_passes = false;
    t.call_refresh().unwrap();
    assert_eq!(t.get(t.skill, "SkillState"), Value::Byte(SkillState::Paused.byte()));
    assert_eq!(t.calls(), ["Skill.Pause"]);

    // Constraint passes -> Skill.Resume, and ForceRefresh sets bForceRefreshModifiersNextTick=true BEFORE evaluating
    // constraints (observed by the evaluator), then clears the flag and advances NextContextUpdateTime.
    t.log.borrow_mut().constraint_passes = true;
    t.log.borrow_mut().observed_force_flag_in_constraint = None;
    t.set_time(20.0);
    t.call_force_refresh().unwrap();
    assert_eq!(
        t.log.borrow().observed_force_flag_in_constraint,
        Some(true),
        "ForceRefresh must set bForceRefreshModifiersNextTick=true BEFORE evaluating constraints"
    );
    assert_eq!(t.get(t.skill, "SkillState"), Value::Byte(SkillState::Active.byte()));
    assert_eq!(t.get(t.skill, "bForceRefreshModifiersNextTick"), Value::Bool(false));
    assert_eq!(t.get(t.skill, "NextContextUpdateTime"), Value::Float(20.5));
    assert_eq!(t.calls(), ["Skill.Pause", "Skill.Resume"]);

    // Review r1 (#844) Finding 6: a constraint refusal during ForceRefresh runs AFTER bForceRefreshModifiersNextTick=true
    // is written, so it preserves Missing::NotRead and carries `after_partial_writes`.
    t.log.borrow_mut().constraint_not_yet = true;
    match t.call_force_refresh() {
        Err(VmError::NotYet(n)) => {
            assert_eq!(n.missing, Missing::NotRead);
            assert!(ow_core::notyet::is_partial_writes(&n.what), "{n}");
        }
        other => panic!("expected NotRead after partial writes on ForceRefresh constraint stop, got {other:?}"),
    }
    assert_eq!(t.get(t.skill, "bForceRefreshModifiersNextTick"), Value::Bool(true));
    t.log.borrow_mut().constraint_not_yet = false;
    t.set(t.skill, "bForceRefreshModifiersNextTick", Value::Bool(false));

    // Non-empty SkillEffects on ForceRefresh refuses NotYet(NotRead) with after_partial_writes (since force flag wrote).
    t.set(t.skill, "SkillEffects", Value::Array(Rc::new(vec![Value::Int(1)])));
    let err = force_refresh(&mut t.vm, t.skill).unwrap_err();
    match err {
        VmError::NotYet(n) => {
            assert_eq!(n.missing, Missing::NotRead);
            assert!(ow_core::notyet::is_partial_writes(&n.what), "{n}");
        }
        other => panic!("expected NotYet(NotRead) after partial writes, got {other:?}"),
    }
}

/// Early no-op exits (`Deactivated` / `Definition == None`), preflight refusals, and mid-commit `after_partial_writes`.
#[test]
fn early_noops_preflight_refusals_and_partial_write_marking() {
    // 1. Deactivated skill or Definition == None is an exact no-op (even with non-expired or expired times).
    let mut t = Toy::new(ParityMode::Off);
    t.set(t.skill, "SkillState", Value::Byte(SkillState::Deactivated.byte()));
    t.set_time(999.0);
    let before = t.vm.space.heap.committed_writes();
    t.call_refresh().unwrap();
    assert_eq!(t.vm.space.heap.committed_writes(), before);
    assert!(t.calls().is_empty());

    t.set(t.skill, "SkillState", Value::Byte(SkillState::Active.byte()));
    t.set(t.skill, "Definition", Value::Object(None));
    let before = t.vm.space.heap.committed_writes();
    t.call_refresh().unwrap();
    assert_eq!(t.vm.space.heap.committed_writes(), before);

    // 2. Non-finite StartTime fails preflight with VmError::Script and zero writes.
    let mut t = Toy::new(ParityMode::Off);
    t.set(t.skill, "StartTime", Value::Float(f32::NAN));
    let before = t.vm.space.heap.committed_writes();
    assert!(matches!(refresh(&mut t.vm, t.skill), Err(VmError::Script { .. })));
    assert_eq!(t.vm.space.heap.committed_writes(), before);

    // 3. Receiver that is not a Skill fails preflight with VmError::Script.
    let mut t = Toy::new(ParityMode::Off);
    assert!(matches!(refresh(&mut t.vm, t.pawn), Err(VmError::Script { .. })));

    // 4. Mid-commit NotYet after CachedActionSkill write carries `after_partial_writes`.
    let mut t = Toy::new(ParityMode::Off);
    t.set(t.def, "ActionSkillArchetype", Value::Object(Some(t.archetype)));
    t.set_time(20.0);
    t.log.borrow_mut().wants_not_yet = true;
    match t.call_refresh() {
        Err(VmError::NotYet(n)) => {
            assert_eq!(n.missing, Missing::NotRead);
            assert!(ow_core::notyet::is_partial_writes(&n.what), "{n}");
        }
        other => panic!("expected NotYet(NotRead) after partial writes, got {other:?}"),
    }
    assert_eq!(t.get(t.skill, "CachedActionSkill"), Value::Object(Some(t.action_skill)));
}

/// `ParityMode::Reference` leaves `Skill.Refresh` and `Skill.ForceRefresh` unbound.
#[test]
fn reference_mode_leaves_skill_refresh_unbound() {
    let t = Toy::new(ParityMode::Reference);
    assert!(!t.vm.has_native(SKILL_REFRESH));
    assert!(!t.vm.has_native(SKILL_FORCE_REFRESH));
}

/// Review r1 (#844) Findings 1 & 5:
/// - plain `PropKind::Float` `Duration` is rejected with `VmError::Script` (must be `PropKind::FloatAttribute`);
/// - short-slot receiver (`0 < slots.len() < slot_count`) returns `NotRead` (not `VmError::Heap`);
/// - unloaded package `WillowActionSkill` code refuses `NotRead` in preflight with ZERO class-code loads and ZERO writes.
#[test]
fn plain_float_duration_short_slots_and_unloaded_action_skill_code_refused_cleanly() {
    // 1. Plain PropKind::Float Duration on a Skill subclass -> VmError::Script, zero writes.
    let mut t = Toy::new(ParityMode::Off);
    let plain_dur_decl = PropertyDecl::new(t.vm.space.names.intern("Duration"), PropKind::Float);
    let bad_skill_cls = t
        .vm
        .space
        .classes
        .define("WillowGame.BadPlainFloatDurationSkill", Some(t.skill_cls), vec![plain_dur_decl])
        .unwrap();
    let bad_skill = t.vm.instantiate(bad_skill_cls, "BadDurSkill").unwrap();
    let before = t.vm.space.heap.committed_writes();
    assert!(matches!(refresh(&mut t.vm, bad_skill), Err(VmError::Script { .. })));
    assert_eq!(t.vm.space.heap.committed_writes(), before);

    // 2. Short-slot Skill (non-empty slots, fewer than class slot_count) -> NotRead (NOT VmError::Heap), zero writes.
    let short = t
        .vm
        .space
        .alloc_stand_in(t.skill_cls, "ShortSkill", Origin::Default { class: t.skill_cls })
        .unwrap();
    t.vm.space.heap.get_mut(short).unwrap().slots.push(Value::Byte(1));
    assert!(
        !t.vm.space.heap.get(short).unwrap().slots.is_empty()
            && t.vm.space.heap.get(short).unwrap().slots.len()
                < t.vm.space.classes.get_layout(t.skill_cls).unwrap().slot_count() as usize
    );
    let before = t.vm.space.heap.committed_writes();
    match refresh(&mut t.vm, short) {
        Err(VmError::NotYet(n)) => assert_eq!(n.missing, Missing::NotRead),
        other => panic!("expected NotRead for short-slot Skill, got {other:?}"),
    }
    assert_eq!(t.vm.space.heap.committed_writes(), before);

    // 3. Unloaded package WillowActionSkill code -> preflight refuses NotRead with ZERO class-code loads and ZERO writes.
    let dir = std::env::temp_dir().join(format!(
        "ow-skills-refresh-cold-{}-{}",
        std::process::id(),
        NEXT_DIR.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let core = {
        let mut s = ScriptToy::new(&[]);
        s.class("Object", 0);
        s.build()
    };
    let willow = {
        let mut s = ScriptToy::new(&["Bool"]);
        let c = s.p.add_import("Core", "Package", 0, "Core");
        let obj = s.p.add_import("Core", "Class", c, "Object");
        let was = s.class("WillowActionSkill", obj);
        s.function(
            was,
            "OnActionSkillWantsToDeactivate",
            &[],
            None,
            &[],
            &FunctionSpec::new(NATIVE_FLAGS, "OnActionSkillWantsToDeactivate"),
            |_| None,
        );
        s.function(
            was,
            "IsDeactivateBlocked",
            &[],
            Some(("Bool", 0)),
            &[],
            &FunctionSpec::new(NATIVE_FLAGS, "IsDeactivateBlocked"),
            |_| None,
        );
        s.build()
    };
    let defs = DefStore::from_synthetic(
        &dir,
        &[("Core.upk", core.as_slice()), ("WillowGame.upk", willow.as_slice())],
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
    let obj_cls = vm.find_class("Core.Object").unwrap();
    // Define WillowActionSkill layout WITHOUT loading its class code!
    let cold_as_cls = {
        let (code, store) = vm.defs.code_mut();
        let key = code.find_class(store, "WillowGame.WillowActionSkill").unwrap();
        code.define_layout(store, &mut vm.space.names, &mut vm.space.classes, key)
            .unwrap()
    };
    assert_eq!(vm.find_loaded_method(cold_as_cls, "IsDeactivateBlocked", None), None);

    let obj_kind = PropKind::Object { class: obj_cls };
    let actor_cls = vm.space.classes.define("Engine.Actor", Some(obj_cls), vec![]).unwrap();
    let wi_decls = vec![PropertyDecl::new(vm.space.names.intern("TimeSeconds"), PropKind::Float)];
    let wi_cls = vm
        .space
        .classes
        .define("Engine.WorldInfo", Some(actor_cls), wi_decls)
        .unwrap();
    let def_decls = vec![
        PropertyDecl::new(vm.space.names.intern("DurationType"), PropKind::Byte { enum_: None }),
        PropertyDecl::new(vm.space.names.intern("bDoNotShiftPastCurrentTime"), PropKind::Bool),
        PropertyDecl::new(vm.space.names.intern("bAutoUpdateContexts"), PropKind::Bool),
        PropertyDecl::new(vm.space.names.intern("SkillEffectUpdateIterval"), PropKind::Float),
        PropertyDecl::new(vm.space.names.intern("ActionSkillArchetype"), obj_kind.clone()),
    ];
    let def_cls = vm
        .space
        .classes
        .define("WillowGame.SkillDefinition", Some(obj_cls), def_decls)
        .unwrap();
    let sk_decls = vec![
        PropertyDecl::new(vm.space.names.intern("SkillState"), PropKind::Byte { enum_: None }),
        PropertyDecl::new(vm.space.names.intern("Definition"), obj_kind.clone()),
        PropertyDecl::new(vm.space.names.intern("StartTime"), PropKind::Float),
        PropertyDecl::new(vm.space.names.intern("Duration"), PropKind::FloatAttribute)
            .with_flags(PropertyDecl::STACK_ATTRIBUTE),
        PropertyDecl::new(vm.space.names.intern("NextContextUpdateTime"), PropKind::Float),
        PropertyDecl::new(vm.space.names.intern("bForceRefreshModifiersNextTick"), PropKind::Bool),
        PropertyDecl::new(vm.space.names.intern("bWantsToDeactivate"), PropKind::Bool),
        PropertyDecl::new(vm.space.names.intern("SkillInstigator"), obj_kind.clone()),
        PropertyDecl::new(vm.space.names.intern("CachedActionSkill"), obj_kind),
    ];
    let sk_cls = vm
        .space
        .classes
        .define("WillowGame.Skill", Some(obj_cls), sk_decls)
        .unwrap();
    for method in ["Deactivate", "Resume", "Pause"] {
        let path = format!("WillowGame.Skill.{method}");
        let decl = FunctionDecl::native(ObjectPath::parse(&path).unwrap(), &path).with_owner(sk_cls);
        let f = vm.declare_function(decl).unwrap();
        vm.declare_method(sk_cls, method, None, f).unwrap();
    }

    let wi = vm.instantiate(wi_cls, "WI").unwrap();
    let mut actors = Actors::new(actor_cls);
    actors.place_world_info(wi).unwrap();
    vm.add_service(actors).unwrap();
    let cold_as = vm.instantiate(cold_as_cls, "ColdAS").unwrap();
    let def = vm.instantiate(def_cls, "Def").unwrap();
    let sk = vm.instantiate(sk_cls, "Sk").unwrap();
    let set_p = |vm: &mut Vm, o: ObjRef, name: &str, v: Value| {
        let cls = vm.space.heap.get(o).unwrap().class;
        let p = vm.space.prop(cls, name).unwrap();
        vm.space.write(o, PropAddr::scalar(p), v).unwrap();
    };
    set_p(&mut vm, wi, "TimeSeconds", Value::Float(20.0));
    set_p(&mut vm, def, "DurationType", Value::Byte(1));
    set_p(&mut vm, def, "ActionSkillArchetype", Value::Object(Some(cold_as)));
    set_p(&mut vm, sk, "SkillState", Value::Byte(SkillState::Active.byte()));
    set_p(&mut vm, sk, "Definition", Value::Object(Some(def)));
    set_p(&mut vm, sk, "StartTime", Value::Float(10.0));
    set_p(&mut vm, sk, "Duration", Value::Float(5.0));
    set_p(&mut vm, sk, "CachedActionSkill", Value::Object(Some(cold_as)));

    let before_writes = vm.space.heap.committed_writes();
    let before_loads = vm.defs.load_transitions();
    let before_code_loads = vm.class_code_loads();
    match refresh(&mut vm, sk) {
        Err(VmError::NotYet(n)) => {
            assert_eq!(n.missing, Missing::NotRead);
            assert!(n.what.contains("WillowActionSkill"), "{n}");
        }
        other => panic!("expected NotRead for unloaded WillowActionSkill code, got {other:?}"),
    }
    assert_eq!(vm.class_code_loads(), before_code_loads, "preflight must not load class code");
    assert_eq!(vm.defs.load_transitions(), before_loads, "preflight must not load defs");
    assert_eq!(vm.space.heap.committed_writes(), before_writes, "preflight must not write");

    let _ = std::fs::remove_dir_all(&dir);
}

/// Review r2 (#844) MED & LOW-1:
/// - MED: if `OnActionSkillWantsToDeactivate` changes the action skill's state, `commit` looks up
///   `IsDeactivateBlocked` against the new state instead of calling a stale preflight `FuncId`;
/// - LOW-1: unloaded `Skill.Deactivate`/`Resume`/`Pause` class code refuses `NotRead` in preflight before any write
///   (including `ForceRefresh`'s `bForceRefreshModifiersNextTick = true`) and with zero class-code loads.
#[test]
fn state_change_re_resolves_is_deactivate_blocked_and_unloaded_transition_methods_refuse_in_preflight() {
    // 1. MED: synthetic package with both class-level `IsDeactivateBlocked` (returns false, would deactivate) and
    //    state `BlockingDeactivate:IsDeactivateBlocked` (returns true, blocks deactivation).
    //    `OnActionSkillWantsToDeactivate` transitions the action skill into `BlockingDeactivate`.
    {
        let dir = std::env::temp_dir().join(format!(
            "ow-skills-refresh-state-switch-{}-{}",
            std::process::id(),
            NEXT_DIR.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let core = {
            let mut s = ScriptToy::new(&[]);
            s.class("Object", 0);
            s.build()
        };
        let willow = {
            const SCRIPT_FLAGS: u32 = 0x1 | 0x2 | 0x20000;
            let mut s = ScriptToy::with_imports(&["Class", "Function", "State", "BoolProperty"]);
            let c = s.p.add_import("Core", "Package", 0, "Core");
            let obj = s.p.add_import("Core", "Class", c, "Object");
            let was = s.class("WillowActionSkill", obj);
            s.function(
                was,
                "OnActionSkillWantsToDeactivate",
                &[],
                None,
                &[],
                &FunctionSpec::new(NATIVE_FLAGS, "OnActionSkillWantsToDeactivate"),
                |_| None,
            );
            s.function(
                was,
                "IsDeactivateBlocked",
                &[],
                Some(("Bool", 0)),
                &[],
                &FunctionSpec::new(SCRIPT_FLAGS, "IsDeactivateBlocked"),
                |_| {
                    let mut a = Asm::new();
                    // Return(False)
                    a.stmt().raw(&[0x04]).false_();
                    a.end();
                    Some(a)
                },
            );
            let mut st = Export::new(s.import("State"), "BlockingDeactivate", ints(&[0, 0, 0, 0]));
            st.outer = was;
            let state_block = s.p.add_export_with(st);
            s.function(
                state_block,
                "IsDeactivateBlocked",
                &[],
                Some(("Bool", 0)),
                &[],
                &FunctionSpec::new(SCRIPT_FLAGS, "IsDeactivateBlocked"),
                |_| {
                    let mut a = Asm::new();
                    // Return(True)
                    a.stmt().raw(&[0x04, 0x27]);
                    a.end();
                    Some(a)
                },
            );
            s.build()
        };
        let defs = DefStore::from_synthetic(
            &dir,
            &[("Core.upk", core.as_slice()), ("WillowGame.upk", willow.as_slice())],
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
        let obj_cls = vm.find_class("Core.Object").unwrap();
        let was_cls = vm.find_class("WillowGame.WillowActionSkill").unwrap();
        let block_state = vm.space.names.intern("BlockingDeactivate");

        let f_wants = vm
            .find_method(was_cls, "OnActionSkillWantsToDeactivate", None)
            .unwrap()
            .unwrap();
        let f_base_blocked = vm
            .find_method(was_cls, "IsDeactivateBlocked", None)
            .unwrap()
            .unwrap();
        let f_state_blocked = vm
            .find_method(was_cls, "IsDeactivateBlocked", Some(block_state))
            .unwrap()
            .unwrap();
        assert_ne!(f_base_blocked, f_state_blocked);

        let calls: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(Vec::new()));
        let c1 = Rc::clone(&calls);
        vm.register_native_for(
            f_wants,
            Rc::new(move |c| {
                let me = c.this.unwrap();
                c.vm.space.heap.get_mut(me)?.state = Some(block_state);
                c1.borrow_mut().push("ActionSkill.OnActionSkillWantsToDeactivate".to_string());
                Ok(Value::None)
            }),
        )
        .unwrap();

        let obj_kind = PropKind::Object { class: obj_cls };
        let objs_kind = PropKind::Array(Box::new(obj_kind.clone()));
        let actor_cls = vm.space.classes.define("Engine.Actor", Some(obj_cls), vec![]).unwrap();
        let wi_decls = vec![PropertyDecl::new(vm.space.names.intern("TimeSeconds"), PropKind::Float)];
        let wi_cls = vm
            .space
            .classes
            .define("Engine.WorldInfo", Some(actor_cls), wi_decls)
            .unwrap();
        let effect_s = vm
            .space
            .classes
            .define_struct("WillowGame.SkillDefinition.SkillEffectData", None, vec![])
            .unwrap();
        let constraint_s = vm
            .space
            .classes
            .define_struct("WillowGame.SkillDefinition.SkillConstraintData", None, vec![])
            .unwrap();
        let enum_ = |space: &mut ObjectSpace, path: &str, names: &[&str]| -> EnumId {
            let entries = names.iter().map(|n| space.names.intern(n)).collect();
            space.classes.define_enum(path, entries).unwrap()
        };
        let skill_type = enum_(
            &mut vm.space,
            "WillowGame.SkillDefinition.ESkillType",
            &[
                "SKILL_TYPE_Passive",
                "SKILL_TYPE_Action",
                "SKILL_TYPE_ActionAugment",
                "SKILL_TYPE_Kill",
                "SKILL_TYPE_Proficiency",
            ],
        );
        let duration_type = enum_(
            &mut vm.space,
            "WillowGame.SkillDefinition.EEffectDurationType",
            &["DURATION_Infinite", "DURATION_Timed"],
        );
        let skill_state = enum_(
            &mut vm.space,
            "WillowGame.Skill.ESkillState",
            &["SKILL_Deactivated", "SKILL_Active", "SKILL_Paused"],
        );
        let def_decls = vec![
            PropertyDecl::new(vm.space.names.intern("SkillName"), PropKind::Str),
            PropertyDecl::new(vm.space.names.intern("SkillType"), PropKind::Byte { enum_: Some(skill_type) }),
            PropertyDecl::new(vm.space.names.intern("MaxGrade"), PropKind::Int),
            PropertyDecl::new(vm.space.names.intern("bSubjectToGradeRules"), PropKind::Bool),
            PropertyDecl::new(
                vm.space.names.intern("DurationType"),
                PropKind::Byte { enum_: Some(duration_type) },
            ),
            PropertyDecl::new(vm.space.names.intern("InitialDuration"), PropKind::Float),
            PropertyDecl::new(vm.space.names.intern("DefaultStartingGrade"), PropKind::Int),
            PropertyDecl::new(vm.space.names.intern("bCanBeToggledOff"), PropKind::Bool),
            PropertyDecl::new(vm.space.names.intern("bDoNotShiftPastCurrentTime"), PropKind::Bool),
            PropertyDecl::new(vm.space.names.intern("bAutoUpdateContexts"), PropKind::Bool),
            PropertyDecl::new(vm.space.names.intern("SkillEffectUpdateIterval"), PropKind::Float),
            PropertyDecl::new(vm.space.names.intern("ActionSkillArchetype"), obj_kind.clone()),
            PropertyDecl::new(
                vm.space.names.intern("SkillEffectDefinitions"),
                PropKind::Array(Box::new(PropKind::Struct(effect_s))),
            ),
            PropertyDecl::new(
                vm.space.names.intern("SkillConstraints"),
                PropKind::Array(Box::new(PropKind::Struct(constraint_s))),
            ),
            PropertyDecl::new(vm.space.names.intern("SkillEffectPresentations"), objs_kind),
        ];
        let def_cls = vm
            .space
            .classes
            .define("WillowGame.SkillDefinition", Some(obj_cls), def_decls)
            .unwrap();
        let sk_decls = vec![
            PropertyDecl::new(vm.space.names.intern("SkillState"), PropKind::Byte { enum_: Some(skill_state) }),
            PropertyDecl::new(vm.space.names.intern("Definition"), obj_kind.clone()),
            PropertyDecl::new(vm.space.names.intern("StartTime"), PropKind::Float),
            PropertyDecl::new(vm.space.names.intern("Duration"), PropKind::FloatAttribute)
                .with_flags(PropertyDecl::STACK_ATTRIBUTE),
            PropertyDecl::new(vm.space.names.intern("NextContextUpdateTime"), PropKind::Float),
            PropertyDecl::new(vm.space.names.intern("bForceRefreshModifiersNextTick"), PropKind::Bool),
            PropertyDecl::new(vm.space.names.intern("bWantsToDeactivate"), PropKind::Bool),
            PropertyDecl::new(vm.space.names.intern("SkillInstigator"), obj_kind.clone()),
            PropertyDecl::new(vm.space.names.intern("CachedActionSkill"), obj_kind),
        ];
        let sk_cls = vm
            .space
            .classes
            .define("WillowGame.Skill", Some(obj_cls), sk_decls)
            .unwrap();
        for method in ["Deactivate", "Resume", "Pause"] {
            let path = format!("WillowGame.Skill.{method}");
            let decl = FunctionDecl::native(ObjectPath::parse(&path).unwrap(), &path).with_owner(sk_cls);
            let f = vm.declare_function(decl).unwrap();
            vm.declare_method(sk_cls, method, None, f).unwrap();
            let cm = Rc::clone(&calls);
            let m_name = method.to_string();
            vm.register_native_for(
                f,
                Rc::new(move |_| {
                    cm.borrow_mut().push(format!("Skill.{m_name}"));
                    Ok(Value::None)
                }),
            )
            .unwrap();
        }

        let wi = vm.instantiate(wi_cls, "WI").unwrap();
        let mut actors = Actors::new(actor_cls);
        actors.place_world_info(wi).unwrap();
        vm.add_service(actors).unwrap();
        let act = vm.instantiate(was_cls, "AS").unwrap();
        let def = vm.instantiate(def_cls, "Def").unwrap();
        let sk = vm.instantiate(sk_cls, "Sk").unwrap();
        let set_p = |vm: &mut Vm, o: ObjRef, name: &str, v: Value| {
            let cls = vm.space.heap.get(o).unwrap().class;
            let p = vm.space.prop(cls, name).unwrap();
            vm.space.write(o, PropAddr::scalar(p), v).unwrap();
        };
        let get_p = |vm: &Vm, o: ObjRef, name: &str| -> Value {
            let cls = vm.space.heap.get(o).unwrap().class;
            let p = vm.space.prop(cls, name).unwrap();
            vm.space.read(o, PropAddr::scalar(p)).unwrap().clone()
        };
        set_p(&mut vm, wi, "TimeSeconds", Value::Float(20.0));
        set_p(&mut vm, def, "DurationType", Value::Byte(1));
        set_p(&mut vm, def, "ActionSkillArchetype", Value::Object(Some(act)));
        set_p(&mut vm, sk, "SkillState", Value::Byte(SkillState::Active.byte()));
        set_p(&mut vm, sk, "Definition", Value::Object(Some(def)));
        set_p(&mut vm, sk, "StartTime", Value::Float(10.0));
        set_p(&mut vm, sk, "Duration", Value::Float(5.0));
        set_p(&mut vm, sk, "CachedActionSkill", Value::Object(Some(act)));

        refresh(&mut vm, sk).unwrap();

        // Base IsDeactivateBlocked returns false (would deactivate), while state `BlockingDeactivate`'s override
        // returns true. With the state switch during `OnActionSkillWantsToDeactivate`, deactivation MUST be blocked
        // (Skill.Deactivate not called, SkillState stays Active, CachedActionSkill preserved).
        assert_eq!(
            *calls.borrow(),
            vec!["ActionSkill.OnActionSkillWantsToDeactivate"],
            "new state's IsDeactivateBlocked (true) must block Skill.Deactivate"
        );
        assert_eq!(vm.space.heap.get(act).unwrap().state, Some(block_state));
        assert_eq!(get_p(&vm, sk, "SkillState"), Value::Byte(SkillState::Active.byte()));
        assert_eq!(get_p(&vm, sk, "bWantsToDeactivate"), Value::Bool(true));
        assert_eq!(get_p(&vm, sk, "CachedActionSkill"), Value::Object(Some(act)));

        // Returning the action skill to base state (None) lets the next refresh invoke base IsDeactivateBlocked (false)
        // and deactivate cleanly.
        vm.space.heap.get_mut(act).unwrap().state = None;
        refresh(&mut vm, sk).unwrap();
        assert_eq!(
            *calls.borrow(),
            vec!["ActionSkill.OnActionSkillWantsToDeactivate", "Skill.Deactivate"],
            "base IsDeactivateBlocked (false) allows deactivation on next refresh"
        );
        assert_eq!(get_p(&vm, sk, "CachedActionSkill"), Value::Object(None));

        let _ = std::fs::remove_dir_all(&dir);
    }

    // 2. LOW-1: unloaded Skill transition methods (`Deactivate`/`Resume`/`Pause`) refuse NotRead in preflight
    //    before any write (even on ForceRefresh) and with zero class-code loads.
    let dir = std::env::temp_dir().join(format!(
        "ow-skills-refresh-cold-skill-{}-{}",
        std::process::id(),
        NEXT_DIR.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let core = {
        let mut s = ScriptToy::new(&[]);
        s.class("Object", 0);
        s.build()
    };
    let willow = {
        let mut s = ScriptToy::new(&["Byte", "Object", "Float", "Bool"]);
        let c = s.p.add_import("Core", "Package", 0, "Core");
        let obj = s.p.add_import("Core", "Class", c, "Object");
        let sk = s.class("Skill", obj);
        for method in ["Deactivate", "Resume", "Pause"] {
            s.function(sk, method, &[], None, &[], &FunctionSpec::new(NATIVE_FLAGS, method), |_| None);
        }
        s.build()
    };
    let defs = DefStore::from_synthetic(
        &dir,
        &[("Core.upk", core.as_slice()), ("WillowGame.upk", willow.as_slice())],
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
    let obj_cls = vm.find_class("Core.Object").unwrap();
    // Define WillowGame.Skill layout WITHOUT loading its class code, then add a subclass with the scalar fields
    // so `WillowGame.Skill` has unloaded method code in `vm.defs`.
    let cold_skill_base = {
        let (code, store) = vm.defs.code_mut();
        let key = code.find_class(store, "WillowGame.Skill").unwrap();
        code.define_layout(store, &mut vm.space.names, &mut vm.space.classes, key)
            .unwrap()
    };
    assert_eq!(vm.find_loaded_method(cold_skill_base, "Deactivate", None), None);

    let obj_kind = PropKind::Object { class: obj_cls };
    let actor_cls = vm.space.classes.define("Engine.Actor", Some(obj_cls), vec![]).unwrap();
    let wi_decls = vec![PropertyDecl::new(vm.space.names.intern("TimeSeconds"), PropKind::Float)];
    let wi_cls = vm
        .space
        .classes
        .define("Engine.WorldInfo", Some(actor_cls), wi_decls)
        .unwrap();
    let def_decls = vec![
        PropertyDecl::new(vm.space.names.intern("DurationType"), PropKind::Byte { enum_: None }),
        PropertyDecl::new(vm.space.names.intern("bDoNotShiftPastCurrentTime"), PropKind::Bool),
        PropertyDecl::new(vm.space.names.intern("bAutoUpdateContexts"), PropKind::Bool),
        PropertyDecl::new(vm.space.names.intern("SkillEffectUpdateIterval"), PropKind::Float),
        PropertyDecl::new(vm.space.names.intern("ActionSkillArchetype"), obj_kind.clone()),
    ];
    let def_cls = vm
        .space
        .classes
        .define("WillowGame.SkillDefinition", Some(obj_cls), def_decls)
        .unwrap();
    let sk_decls = vec![
        PropertyDecl::new(vm.space.names.intern("SkillState"), PropKind::Byte { enum_: None }),
        PropertyDecl::new(vm.space.names.intern("Definition"), obj_kind.clone()),
        PropertyDecl::new(vm.space.names.intern("StartTime"), PropKind::Float),
        PropertyDecl::new(vm.space.names.intern("Duration"), PropKind::FloatAttribute)
            .with_flags(PropertyDecl::STACK_ATTRIBUTE),
        PropertyDecl::new(vm.space.names.intern("NextContextUpdateTime"), PropKind::Float),
        PropertyDecl::new(vm.space.names.intern("bForceRefreshModifiersNextTick"), PropKind::Bool),
        PropertyDecl::new(vm.space.names.intern("bWantsToDeactivate"), PropKind::Bool),
        PropertyDecl::new(vm.space.names.intern("SkillInstigator"), obj_kind.clone()),
        PropertyDecl::new(vm.space.names.intern("CachedActionSkill"), obj_kind),
    ];
    let cold_skill_sub = vm
        .space
        .classes
        .define("WillowGame.ColdSubSkill", Some(cold_skill_base), sk_decls)
        .unwrap();

    let wi = vm.instantiate(wi_cls, "WI").unwrap();
    let mut actors = Actors::new(actor_cls);
    actors.place_world_info(wi).unwrap();
    vm.add_service(actors).unwrap();
    let def = vm.instantiate(def_cls, "Def").unwrap();
    let sk = vm.instantiate(cold_skill_sub, "ColdSk").unwrap();
    let set_p = |vm: &mut Vm, o: ObjRef, name: &str, v: Value| {
        let cls = vm.space.heap.get(o).unwrap().class;
        let p = vm.space.prop(cls, name).unwrap();
        vm.space.write(o, PropAddr::scalar(p), v).unwrap();
    };
    set_p(&mut vm, wi, "TimeSeconds", Value::Float(20.0));
    set_p(&mut vm, def, "DurationType", Value::Byte(1));
    set_p(&mut vm, sk, "SkillState", Value::Byte(SkillState::Active.byte()));
    set_p(&mut vm, sk, "Definition", Value::Object(Some(def)));
    set_p(&mut vm, sk, "StartTime", Value::Float(10.0));
    set_p(&mut vm, sk, "Duration", Value::Float(5.0));

    let before_writes = vm.space.heap.committed_writes();
    let before_loads = vm.defs.load_transitions();
    let before_code_loads = vm.class_code_loads();
    match force_refresh(&mut vm, sk) {
        Err(VmError::NotYet(n)) => {
            assert_eq!(n.missing, Missing::NotRead);
            assert!(!ow_core::notyet::is_partial_writes(&n.what), "preflight refusal must not be partial: {n}");
            assert!(n.what.contains("Deactivate"), "{n}");
        }
        other => panic!("expected NotRead in preflight for unloaded Skill.Deactivate, got {other:?}"),
    }
    assert_eq!(vm.class_code_loads(), before_code_loads, "preflight must not load class code");
    assert_eq!(vm.defs.load_transitions(), before_loads, "preflight must not load defs");
    assert_eq!(vm.space.heap.committed_writes(), before_writes, "preflight must not write");

    let _ = std::fs::remove_dir_all(&dir);
}
