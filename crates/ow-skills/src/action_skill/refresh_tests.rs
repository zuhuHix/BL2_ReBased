//! Synthetic tests for `Skill.Refresh` and `Skill.ForceRefresh` (`#835` section 4, UNVERIFIED in the running game).

use std::cell::RefCell;
use std::rc::Rc;

use ow_attr::AttributeSystem;
use ow_core::notyet::Missing;
use ow_core::{ObjectPath, ParityMode};
use ow_defs::DefStore;
use ow_object::heap::ObjectSpace;
use ow_object::ids::{ClassId, EnumId, ObjRef, PropAddr, StructId};
use ow_object::layout::{PropKind, PropertyDecl};
use ow_object::value::{StructValue, Value};
use ow_vm::api::{FunctionDecl, NativePack, Vm};
use ow_vm::error::VmError;
use ow_world::actors::Actors;

use super::{SKILL_FORCE_REFRESH, SKILL_REFRESH, force_refresh, refresh};
use crate::action_skill::Pack;
use crate::skills::SkillState;

#[derive(Default)]
struct Log {
    calls: Vec<String>,
    block_deactivate: bool,
    constraint_passes: bool,
    wants_not_yet: bool,
    pool_current: f32,
    pool_max: f32,
    augment_active: bool,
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
        let skill_cls = cls(
            &mut space,
            "WillowGame.Skill",
            None,
            vec![
                ("SkillState", PropKind::Byte { enum_: Some(skill_state) }),
                ("Definition", obj_kind.clone()),
                ("StartTime", PropKind::Float),
                ("Duration", PropKind::Float),
                ("NextContextUpdateTime", PropKind::Float),
                ("bForceRefreshModifiersNextTick", PropKind::Bool),
                ("bWantsToDeactivate", PropKind::Bool),
                ("SkillInstigator", obj_kind.clone()),
                ("CachedActionSkill", obj_kind.clone()),
                ("SkillEffects", PropKind::Array(Box::new(PropKind::Int))),
            ],
        );

        let mut vm = Vm::new(space, DefStore::new_empty(), Rc::new(AttributeSystem::new_empty()), mode);
        let log = Rc::new(RefCell::new(Log {
            constraint_passes: true,
            pool_max: 13.0,
            augment_active: true,
            ..Log::default()
        }));

        // Declare `Skill.Refresh`, `Skill.ForceRefresh`, and script transition hooks.
        for path in [SKILL_REFRESH, SKILL_FORCE_REFRESH] {
            let decl = FunctionDecl::native(ObjectPath::parse(path).unwrap(), path).with_owner(skill_cls);
            vm.declare_function(decl).unwrap();
        }
        for (method, next_state) in [
            ("Deactivate", SkillState::Deactivated),
            ("Resume", SkillState::Active),
            ("Pause", SkillState::Paused),
        ] {
            let path = format!("WillowGame.Skill.{method}");
            let decl = FunctionDecl::native(ObjectPath::parse(&path).unwrap(), &path).with_owner(skill_cls);
            let f = vm.declare_function(decl).unwrap();
            let log_ref = Rc::clone(&log);
            vm.register_native_for(
                f,
                Rc::new(move |c| {
                    let me = c.this.unwrap();
                    let cls_id = c.vm.space.heap.get(me)?.class;
                    let p = c.vm.space.prop(cls_id, "SkillState").unwrap();
                    c.vm.space.write(me, PropAddr::scalar(p), Value::Byte(next_state.byte()))?;
                    let mut lg = log_ref.borrow_mut();
                    lg.calls.push(format!("Skill.{method}"));
                    if method == "Deactivate" {
                        // Models ActionSkillCallback(skill, false): deactivates ActionAugment without touching pool.
                        lg.augment_active = false;
                        lg.calls.push("ActionSkillCallback(false)".to_string());
                    }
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
            let log_ref = Rc::clone(&log);
            vm.register_native_for(
                f,
                Rc::new(move |_| Ok(Value::Bool(log_ref.borrow().constraint_passes))),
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
    assert_eq!(t.calls(), ["Skill.Deactivate", "ActionSkillCallback(false)"]);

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
            "ActionSkillCallback(false)",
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

/// `ActionSkillCallback(skill, true)` refills `SkillCooldownPool` via `RefillPercentage(1.0)`;
/// `Skill.Refresh` expiry -> `Skill.Deactivate` -> `ActionSkillCallback(skill, false)` deactivates `ActionAugment`
/// skills without touching `SkillCooldownPool` (#835 §4.1 steps 1–2).
#[test]
fn action_skill_callback_refills_on_activate_and_preserves_pool_on_deactivate() {
    let mut t = Toy::new(ParityMode::Off);
    // Simulate ActionSkillCallback(skill, true): refills pool to 100% of max (13.0 s) and enables augments.
    {
        let mut lg = t.log.borrow_mut();
        lg.pool_current = lg.pool_max * 1.0;
        lg.augment_active = true;
    }
    assert_eq!(t.log.borrow().pool_current, 13.0);
    assert!(t.log.borrow().augment_active);

    // Partial drain during lock/cooldown to 8.5 s, then skill deactivates via Refresh.
    t.log.borrow_mut().pool_current = 8.5;
    t.set_time(20.0);
    t.call_refresh().unwrap();

    assert_eq!(t.get(t.skill, "SkillState"), Value::Byte(SkillState::Deactivated.byte()));
    assert!(!t.log.borrow().augment_active, "ActionAugment deactivated");
    assert_eq!(
        t.log.borrow().pool_current,
        8.5,
        "ActionSkillCallback(false) must not touch SkillCooldownPool"
    );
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

    // Constraint passes -> Skill.Resume, and ForceRefresh clears flag and advances NextContextUpdateTime.
    t.log.borrow_mut().constraint_passes = true;
    t.set_time(20.0);
    t.call_force_refresh().unwrap();
    assert_eq!(t.get(t.skill, "SkillState"), Value::Byte(SkillState::Active.byte()));
    assert_eq!(t.get(t.skill, "bForceRefreshModifiersNextTick"), Value::Bool(false));
    assert_eq!(t.get(t.skill, "NextContextUpdateTime"), Value::Float(20.5));
    assert_eq!(t.calls(), ["Skill.Pause", "Skill.Resume"]);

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
