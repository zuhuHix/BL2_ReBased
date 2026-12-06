//! Tests of the action adapter on invented classes (AGENTS.md rule 9), in both parity modes, over part 1's invented
//! world (`super::super::vm::tests`). The action events are script of an invented package class calling invented
//! natives.
//! AI-assisted (Claude Code).

use std::cell::RefCell;
use std::rc::Rc;

use ow_combat::hit::access::{get, set};
use ow_core::{DetMap, Missing, ObjectPath, ParityMode};
use ow_object::ids::{ClassId, ObjRef};
use ow_object::layout::{PropKind, PropertyDecl};
use ow_object::value::Value;
use ow_vm::api::{FunctionDecl, NativeCall, NativePack, Vm};
use ow_vm::error::VmError;

use ow_package::testkit::script::{Asm, FunctionSpec, Param, ScriptToy};

use super::super::vm::tests::{Env, class, decl, env, env_with, host, make};
use super::*;

/// What the invented actions answer and what they saw.
#[derive(Default)]
struct Script {
    log: Vec<String>,
    /// Action name -> its CanRun failure while there is no target.
    fails: DetMap<String, String>,
    has_target: bool,
    /// Whether the patrol finishes at its next Update.
    patrol_done: bool,
    /// Whether the patrol's Start calls Finish at once.
    start_finishes: bool,
    /// Whether the patrol's Start enters the state `Busy`, and whether Stop leaves it again.
    start_enters: bool,
    stop_resets: bool,
    stop_errors: bool,
    stop_not_yet: bool,
    query_init: bool,
    init_answers: Vec<(String, Result<Value, VmError>)>,
    query_start: bool,
    start_answer: Option<Result<Value, VmError>>,
    /// Whether the patrol finishes when it hears `Target_Acquired`.
    finish_on_acquired: bool,
    /// On these events, the `Note` native points the mind's `AIComponent` at the event component for the call, calls
    /// `ActivateEvent` on it with the declared function (a reentrant callback, review r3 of #429), restores the
    /// mind's own component, and keeps each answer. `(events, mind, its component, event component, function)`.
    reenter: Option<(Vec<String>, ObjRef, ObjRef, ObjRef, ow_object::ids::FuncId)>,
    reentered: Vec<(String, Result<Value, VmError>)>,
}

fn name_of(vm: &Vm, o: ObjRef) -> String {
    vm.space.heap.get(o).map(|h| vm.space.names.text(h.name).into_owned()).unwrap_or_default()
}

fn declare(
    vm: &mut Vm,
    owner: ClassId,
    path: &str,
    params: Vec<PropertyDecl>,
    result: Option<PropKind>,
) -> ow_object::ids::FuncId {
    let mut d = FunctionDecl::native(ObjectPath::parse(path).unwrap(), path).with_owner(owner);
    d.params = params.into_iter().map(|p| p.with_flags(PropertyDecl::PARAM)).collect();
    d.result = result.map(|k| decl(vm, "ReturnValue", k).with_flags(PropertyDecl::RETURN));
    vm.declare_function(d).unwrap()
}

struct World {
    e: Env,
    script: Rc<RefCell<Script>>,
    action_class: ClassId,
}

const NATIVE: u32 = 0x400 | 0x20000;
const SCRIPT: u32 = 0x1 | 0x2 | 0x20000;

/// `ToyActions.ToyAction`: an invented action class whose events are script. Each event calls the native
/// `Note(Name)` with its own name (ActivateEvent with the event's name), and `CanRun` returns the native `Answer()`.
/// `ToyActions.ToyTimedAction`, its subclass, declares an `Update(float DeltaTime)` the stock events do not have.
fn toy_actions() -> Vec<u8> {
    let mut t = ScriptToy::new(&["Object", "Name", "Bool", "Float"]);
    let core = t.p.add_import("Core", "Package", 0, "Core");
    let object = t.p.add_import("Core", "Class", core, "Object");
    let class = t.class("ToyAction", object);
    t.prop("Object", class, "MyWillowPawn", 0, object);
    t.prop("Object", class, "MyWillowMind", 0, object);
    // The flags and links the action-sequence natives read (W7-AI-LOCK); `AI` is an object here, an interface in the
    // game (the natives take either).
    for flag in ["bInitialized", "bInAtomicSection", "bDoWorkFinished"] {
        t.prop("Bool", class, flag, 0, 0);
    }
    t.prop("Object", class, "AI", 0, object);
    t.prop("Object", class, "ParentSequence", 0, object);
    let note = t
        .function(class, "Note", &[Param::new("Name", "What")], None, &[], &FunctionSpec::new(NATIVE, "Note"), |_| None)
        .function;
    let answer = t
        .function(class, "Answer", &[], Some(("Name", 0)), &[], &FunctionSpec::new(NATIVE, "Answer"), |_| None)
        .function;
    for event in ["Init", "Start", "Stop", "Update"] {
        let mut p = t.p.clone();
        let name = p.fname(event, 0);
        let _ = p;
        t.function(class, event, &[], None, &[], &FunctionSpec::new(SCRIPT, event), |_| {
            let mut a = Asm::new();
            a.stmt().final_function(note, |a| {
                a.raw(&[0x21]).raw(&name);
            });
            a.stmt().return_nothing();
            a.end();
            Some(a)
        });
    }
    t.function(
        class,
        "ActivateEvent",
        &[Param::new("Name", "EventName")],
        None,
        &[],
        &FunctionSpec::new(SCRIPT, "ActivateEvent"),
        |ids| {
            let mut a = Asm::new();
            let param = ids.get("EventName");
            a.stmt().final_function(note, |a| {
                a.local(param);
            });
            a.stmt().return_nothing();
            a.end();
            Some(a)
        },
    );
    t.function(class, "CanRun", &[], Some(("Name", 0)), &[], &FunctionSpec::new(SCRIPT, "CanRun"), |_| {
        let mut a = Asm::new();
        a.stmt().raw(&[0x04]).final_function(answer, |_| {});
        a.stmt().return_nothing();
        a.end();
        Some(a)
    });
    let timed = t.class("ToyTimedAction", class);
    t.function(timed, "Update", &[Param::new("Float", "DeltaTime")], None, &[], &FunctionSpec::new(SCRIPT, "Update"), |_| {
        let mut a = Asm::new();
        a.stmt().return_nothing();
        a.end();
        Some(a)
    });
    t.build()
}

/// Part 1's world, a tree of a root priority node over Attack (node 1) and Patrol (node 2) of the toy action class:
/// Attack cannot run without a target; Patrol always can; the patrol finishes from its Update when told to.
fn world(mode: ParityMode) -> World {
    let mut e = env_with(mode, &[("ToyActions", toy_actions())]);
    let vm = &mut e.vm;
    let action_class = vm.find_class("ToyActions.ToyAction").unwrap();
    let script = Rc::new(RefCell::new(Script::default()));
    script.borrow_mut().fails.insert("Attack".to_string(), "NoTarget".to_string());
    let s = script.clone();
    let note = vm.find_function("ToyActions.ToyAction.Note").unwrap();
    let key = vm.function(note).unwrap().native_key.clone().unwrap();
    vm.register_native(
        &key,
        Rc::new(move |c: &mut NativeCall<'_>| {
            let me = c.this.unwrap();
            let name = name_of(c.vm, me);
            let what = match c.arg(0)? {
                Value::Name(n) => c.vm.space.names.text(*n).into_owned(),
                _ => String::new(),
            };
            if what == "Target_Acquired" {
                s.borrow_mut().has_target = true;
            }
            s.borrow_mut().log.push(format!("{what} {name}"));
            let hook = s.borrow().reenter.clone().filter(|(events, ..)| events.contains(&what));
            if let Some((_, mind, own, component, f)) = hook {
                set(c.vm, mind, "AIComponent", Value::Object(Some(component)))?;
                let event_name = Value::Name(c.vm.space.names.intern("Invented"));
                let answer = c.vm.call(f, Some(component), vec![event_name]).map(|r| r.ret);
                set(c.vm, mind, "AIComponent", Value::Object(Some(own)))?;
                s.borrow_mut().reentered.push((what.clone(), answer));
            }
            if what == "Init" && s.borrow().query_init {
                let others = {
                    let service = brains(c.vm)?;
                    let registry = borrow(&service)?;
                    registry.owners.keys().copied().filter(|a| *a != me).collect::<Vec<_>>()
                };
                let f = c.vm.find_function(READ_AS_ANALYST[3])?;
                for action in std::iter::once(me).chain(others) {
                    let label = format!("{name} queries {}", name_of(c.vm, action));
                    let answer = c.vm.call(f, Some(action), vec![]).map(|r| r.ret);
                    s.borrow_mut().init_answers.push((label, answer));
                }
            }
            let (enters, resets, finishes, on_acquired) = {
                let s = s.borrow();
                (s.start_enters, s.stop_resets, s.start_finishes, s.finish_on_acquired)
            };
            if name == "Patrol" && what == "Target_Acquired" && on_acquired {
                let f = c.vm.find_function(FINISH)?;
                c.vm.call(f, Some(me), vec![Value::Bool(false)])?;
            }
            if name == "Patrol" && what == "Start" && enters {
                let busy = c.vm.space.names.intern("Busy");
                c.vm.space.heap.get_mut(me)?.state = Some(busy);
            }
            if name == "Patrol" && what == "Stop" && resets {
                c.vm.space.heap.get_mut(me)?.state = None;
            }
            if name == "Patrol" && what == "Start" && finishes {
                let f = c.vm.find_function(FINISH)?;
                c.vm.call(f, Some(me), vec![Value::Bool(false)])?;
            }
            if name == "Patrol" && what == "Stop" && s.borrow().stop_errors {
                return Err(error("invented Stop failure".to_string()));
            }
            if name == "Patrol" && what == "Stop" && s.borrow().stop_not_yet {
                return Err(NotYet::not_ported("invented Stop NotYet", RECORD_HOLDS_AND_MOVEMENT).into());
            }
            if name == "Patrol" && what == "Start" && s.borrow().query_start {
                let f = c.vm.find_function(READ_AS_ANALYST[3])?;
                let answer = c.vm.call(f, Some(me), vec![]).map(|r| r.ret);
                s.borrow_mut().start_answer = Some(answer);
            }
            // The patrol's script finishes it from Update when told to (as `AttackFinished` calls Finish).
            if what == "Update" && name == "Patrol" && s.borrow().patrol_done {
                let f = c.vm.find_function(FINISH)?;
                c.vm.call(f, Some(me), vec![Value::Bool(false)])?;
            }
            Ok(Value::None)
        }),
    )
    .unwrap();
    let s = script.clone();
    let answer = vm.find_function("ToyActions.ToyAction.Answer").unwrap();
    let key = vm.function(answer).unwrap().native_key.clone().unwrap();
    vm.register_native(
        &key,
        Rc::new(move |c: &mut NativeCall<'_>| {
            let name = name_of(c.vm, c.this.unwrap());
            let fail = if s.borrow().has_target { None } else { s.borrow().fails.get(&name).cloned() };
            Ok(Value::Name(c.vm.space.names.intern(fail.as_deref().unwrap_or("None"))))
        }),
    )
    .unwrap();
    let failed = decl(vm, "bFailed", PropKind::Bool).with_flags(PropertyDecl::OPTIONAL);
    declare(vm, action_class, FINISH, vec![failed], None);
    declare_lock_natives(vm, action_class);
    Pack.register(vm).unwrap();
    // The tree.
    let attack = make(vm, action_class, "Attack");
    let patrol = make(vm, action_class, "Patrol");
    let node = |vm: &mut Vm, kind: u8, children: Vec<i32>, action: Option<ObjRef>| {
        let mut v = vm.space.classes.default_value(&PropKind::Struct(e.tree_node)).unwrap();
        ow_combat::hit::access::set_field(vm, &mut v, "Type", Value::Byte(kind));
        let conds = vec![Value::Object(None); children.len()];
        ow_combat::hit::access::set_field(
            vm,
            &mut v,
            "Children",
            Value::Array(Rc::new(children.into_iter().map(Value::Int).collect())),
        );
        ow_combat::hit::access::set_field(vm, &mut v, "Conditions", Value::Array(Rc::new(conds)));
        ow_combat::hit::access::set_field(vm, &mut v, "bInterrupt", Value::Bool(true));
        ow_combat::hit::access::set_field(vm, &mut v, "Action", Value::Object(action));
        v
    };
    let nodes =
        vec![node(vm, 3, vec![1, 2], None), node(vm, 1, vec![], Some(attack)), node(vm, 1, vec![], Some(patrol))];
    set(vm, e.aidef, "NodeList", Value::Array(Rc::new(nodes))).unwrap();
    World { e, script, action_class }
}

fn brain_at(w: &mut World, h: &mut super::super::vm::tests::ToyHost, t: f32) -> Result<BrainReport, VmError> {
    let dt = t - w.e.vm.clock.time_seconds();
    w.e.vm.clock.advance(dt);
    tick_brain(&mut w.e.vm, h, w.e.mind, w.e.globals)
}

/// Perceive, choose, start: patrol without a target; on acquisition the events go to the running action first; the
/// patrol is not atomic, so it is not locked (W7-AI-LOCK) and the state update hands over to the attack; (An atomic patrol is `an_atomic_running_action_is_not_yet_in_both_modes`.)
#[test]
fn the_brain_perceives_chooses_and_starts() {
    for mode in [ParityMode::Off, ParityMode::Reference] {
        let mut w = world(mode);
        let mut h = host(&w.e, 1.0);
        let first = brain_at(&mut w, &mut h, 0.25).unwrap();
        assert!(first.built);
        assert_eq!(
            first.changes.last().and_then(|c| c.started),
            Some(2),
            "{mode:?}: patrol; log {:?}; report {:?}",
            w.script.borrow().log,
            first
        );
        let b = brain(&w.e.vm, w.e.mind).unwrap();
        let patrol = b.actions[2].unwrap();
        assert_eq!(get(&mut w.e.vm, patrol, "MyWillowPawn").unwrap(), Some(Value::Object(Some(w.e.ai))));
        assert_eq!(w.script.borrow().log[..2], ["Init Attack", "Init Patrol"]);
        // The player is noticed: the events, running action first.
        let next = brain_at(&mut w, &mut h, 0.5).unwrap();
        let log = w.script.borrow().log.clone();
        let acquired: Vec<&String> = log.iter().filter(|l| l.starts_with("Target_Acquired")).collect();
        assert_eq!(acquired, ["Target_Acquired Patrol", "Target_Acquired Attack"]);
        // Not locked (bInAtomicSection clear): the patrol can no longer stay (the attack interrupts), so it stops and
        // the attack starts.
        assert_eq!(next.changes.last().map(|c| (c.stopped, c.started)), Some((Some((2, true)), Some(1))), "{mode:?}");
        assert_eq!(brain(&w.e.vm, w.e.mind).unwrap().tree.current, Some(1), "{mode:?}");
        assert!(w.script.borrow().log.iter().any(|l| l == "Start Attack"));
    }
}

/// The component's holds (G26): a hold needs a tag and is not doubled; a release removes the pair.
#[test]
fn holds_are_name_and_tag_pairs() {
    for mode in [ParityMode::Off, ParityMode::Reference] {
        let mut e = env(mode);
        let vm = &mut e.vm;
        let (hn, tg) = (decl(vm, "HoldName", PropKind::Name), decl(vm, "Tag", PropKind::Object { class: e.object }));
        let hold = vm.space.classes.define_struct("Toy.ToyObject.ToyHold", None, vec![hn, tg]).unwrap();
        let holder =
            class(vm, "Toy.ToyHolder", e.object, &[("Holds", PropKind::Array(Box::new(PropKind::Struct(hold))))]);
        let name = decl(vm, "HoldName", PropKind::Name);
        let tag = decl(vm, "Tag", PropKind::Object { class: e.object });
        let hold_f = declare(vm, holder, "GearboxFramework.AIComponent.Hold", vec![name.clone(), tag.clone()], None);
        let release_f = declare(vm, holder, "GearboxFramework.AIComponent.Release", vec![name, tag], None);
        let on_hold_f = declare(vm, holder, "GearboxFramework.AIComponent.OnHold", vec![], Some(PropKind::Bool));
        Pack.register(vm).unwrap();
        let component = make(vm, holder, "ToyComponent_9");
        let t = make(vm, e.object, "ToyTag");
        let n = Value::Name(vm.space.names.intern("Attack"));
        let on = |vm: &mut Vm| vm.call(on_hold_f, Some(component), vec![]).unwrap().ret;
        assert_eq!(on(vm), Value::Bool(false));
        vm.call(hold_f, Some(component), vec![n.clone(), Value::Object(None)]).unwrap();
        assert_eq!(on(vm), Value::Bool(false), "{mode:?}: no tag, no hold");
        vm.call(hold_f, Some(component), vec![n.clone(), Value::Object(Some(t))]).unwrap();
        vm.call(hold_f, Some(component), vec![n.clone(), Value::Object(Some(t))]).unwrap();
        assert_eq!(ow_combat::hit::access::array(vm, component, "Holds").unwrap().len(), 1, "not doubled");
        assert_eq!(on(vm), Value::Bool(true));
        vm.call(release_f, Some(component), vec![n, Value::Object(Some(t))]).unwrap();
        assert_eq!(on(vm), Value::Bool(false));
    }
}

/// `WillowAIComponent`'s own `Hold`, `Release` and `OnHold` (NATIVE_AI_HOLDS_AND_SCRIPTED_MOVEMENT.md section 1.1):
/// Off validates the `WillowAIComponent` receiver (refusing a non-`WillowAIComponent` holder with a script error and
/// leaving `Holds` untouched); Reference keeps the base rule unchanged.
#[test]
fn willow_base_hold_kind_reference_invariance_and_off_receiver_check() {
    for mode in [ParityMode::Off, ParityMode::Reference] {
        let mut e = env(mode);
        let vm = &mut e.vm;
        let (hn, tg) = (decl(vm, "HoldName", PropKind::Name), decl(vm, "Tag", PropKind::Object { class: e.object }));
        let hold = vm.space.classes.define_struct("Toy.ToyObject.ToyHold", None, vec![hn, tg]).unwrap();
        let holder =
            class(vm, "Toy.ToyWillowHolder", e.object, &[("Holds", PropKind::Array(Box::new(PropKind::Struct(hold))))]);
        let name = decl(vm, "HoldName", PropKind::Name);
        let tag = decl(vm, "Tag", PropKind::Object { class: e.object });
        let [hold_path, release_path, on_hold_path] = WILLOW_BASE_KIND;
        let hold_f = declare(vm, holder, hold_path, vec![name.clone(), tag.clone()], None);
        let release_f = declare(vm, holder, release_path, vec![name, tag], None);
        let on_hold_f = declare(vm, holder, on_hold_path, vec![], Some(PropKind::Bool));
        Pack.register(vm).unwrap();
        let component = make(vm, holder, "ToyWillowComponent_1");
        let t = make(vm, e.object, "ToyTag");
        let n = Value::Name(vm.space.names.intern("Attack"));
        let held = vm.call(hold_f, Some(component), vec![n.clone(), Value::Object(Some(t))]);
        let released = vm.call(release_f, Some(component), vec![n, Value::Object(Some(t))]);
        let on = vm.call(on_hold_f, Some(component), vec![]);
        match mode {
            ParityMode::Off => {
                for r in [held.map(|_| ()), released.map(|_| ()), on.map(|_| ())] {
                    assert!(matches!(r, Err(VmError::Script { .. })), "{r:?}");
                }
                assert!(ow_combat::hit::access::array(vm, component, "Holds").unwrap().is_empty(), "nothing changed");
            }
            _ => {
                held.unwrap();
                released.unwrap();
                assert_eq!(on.unwrap().ret, Value::Bool(false), "Reference: the base rule, as before");
            }
        }
    }
}

/// Review r1 of #842 (finding 3): in Off, `TargetOnHold` shares `ow-combat`'s exact-class admission (admitting
/// `AIComponent`, `WillowAIComponent`, and its three verified subclasses; refusing unknown subclasses and cold
/// receivers as `NotRead`, and fixed-array `TargetHolds` as `VmError::Script`). Reference stays unchanged.
#[test]
fn target_on_hold_enforces_exact_class_residency_and_scalar_array_in_off() {
    let mut vm = Vm::new(
        ow_object::heap::ObjectSpace::new(),
        ow_defs::DefStore::new_empty(),
        Rc::new(ow_attr::AttributeSystem::new_empty()),
        ParityMode::Off,
    );
    let obj = vm.space.classes.define("Core.Object", None, vec![]).unwrap();
    let (hn, tg) = (decl(&mut vm, "HoldName", PropKind::Name), decl(&mut vm, "Tag", PropKind::Object { class: obj }));
    let hold = vm.space.classes.define_struct("Toy.ToyObject.ToyTargetHold", None, vec![hn, tg]).unwrap();
    let list_kind = PropKind::Array(Box::new(PropKind::Struct(hold)));
    let base = class(&mut vm, ow_combat::holds::COMPONENT, obj, &[("TargetHolds", list_kind)]);
    let wc = class(&mut vm, ow_combat::holds::WILLOW_COMPONENT, base, &[]);
    let bb = class(&mut vm, ow_combat::holds::WILLOW_COMPONENT_SUBCLASSES[0], wc, &[]);
    let unknown = class(&mut vm, "WillowGame.ToyUnknownTargetHoldComp", wc, &[]);
    let target_on = declare(&mut vm, base, "GearboxFramework.AIComponent.TargetOnHold", vec![], Some(PropKind::Bool));
    Pack.register(&mut vm).unwrap();

    for cls in [base, wc, bb] {
        let c = make(&mut vm, cls, "Admitted");
        assert_eq!(vm.call(target_on, Some(c), vec![]).unwrap().ret, Value::Bool(false));
    }
    let unk = make(&mut vm, unknown, "Unknown");
    assert!(matches!(
        vm.call(target_on, Some(unk), vec![]),
        Err(VmError::NotYet(ref n)) if n.missing == ow_core::Missing::NotRead
    ));
    let cold = vm.space.alloc_stand_in(wc, "Cold", ow_object::heap::Origin::Default { class: wc }).unwrap();
    let loads = vm.defs.load_transitions();
    assert!(matches!(
        vm.call(target_on, Some(cold), vec![]),
        Err(VmError::NotYet(ref n)) if n.missing == ow_core::Missing::NotRead
    ));
    assert_eq!(vm.defs.load_transitions(), loads);

    // Fixed-array `TargetHolds[2]` refuses as VmError::Script instead of reading element 0.
    let mut vm2 = Vm::new(
        ow_object::heap::ObjectSpace::new(),
        ow_defs::DefStore::new_empty(),
        Rc::new(ow_attr::AttributeSystem::new_empty()),
        ParityMode::Off,
    );
    let obj2 = vm2.space.classes.define("Core.Object", None, vec![]).unwrap();
    let mut fixed = decl(&mut vm2, "TargetHolds", PropKind::Array(Box::new(PropKind::Int)));
    fixed.array_dim = 2;
    let bad_base = vm2.space.classes.define(ow_combat::holds::COMPONENT, Some(obj2), vec![fixed]).unwrap();
    let bad_on = declare(&mut vm2, bad_base, "GearboxFramework.AIComponent.TargetOnHold", vec![], Some(PropKind::Bool));
    Pack.register(&mut vm2).unwrap();
    let bad_c = make(&mut vm2, bad_base, "BadFixed");
    assert!(matches!(vm2.call(bad_on, Some(bad_c), vec![]), Err(VmError::Script { .. })));
}

struct ToyMoves {
    calls: Vec<String>,
}

impl Locomotion for ToyMoves {
    fn create_path(&mut self, _vm: &mut Vm, _handle: ObjRef, dest: Vec3) -> Result<bool, VmError> {
        self.calls.push(format!("path {dest:?}"));
        Ok(true)
    }
    fn clear_path(&mut self, _vm: &mut Vm, _handle: ObjRef, _stop: bool) -> Result<bool, VmError> {
        Ok(true)
    }
    fn path_is_valid(&mut self, _vm: &mut Vm, _pawn: ObjRef) -> Result<bool, VmError> {
        Ok(true)
    }
    fn invalidate_path(&mut self, _vm: &mut Vm, _pawn: ObjRef) -> Result<(), VmError> {
        Ok(())
    }
    fn reached_destination(&mut self, _vm: &mut Vm, _pawn: ObjRef) -> Result<bool, VmError> {
        Ok(false)
    }
    fn can_move_to(&mut self, vm: &mut Vm, pawn: ObjRef, goal: Vec3) -> Result<bool, VmError> {
        self.calls.push(format!("can move {} to {goal:?}", name_of(vm, pawn)));
        Ok(true)
    }
    fn set_movement_speed(&mut self, _vm: &mut Vm, _pawn: ObjRef, speed: u8) -> Result<(), VmError> {
        self.calls.push(format!("speed {speed}"));
        Ok(())
    }
    fn nearest_on_navmesh(&mut self, _vm: &mut Vm, _pawn: ObjRef) -> Result<Option<Vec3>, VmError> {
        Ok(None)
    }
}

/// Movement goes to the host for the action's pawn; a latent move is `NotYet` (an ow-vm seam). (The action-sequence
/// natives, `NotYet` here until W7-AI-LOCK, have their own tests below.)
#[test]
fn movement_goes_to_the_host_and_the_unread_is_not_yet() {
    for mode in [ParityMode::Off, ParityMode::Reference] {
        let mut w = world(mode);
        let vm = &mut w.e.vm;
        let goal = decl(vm, "GoalPoint", PropKind::Struct(w.e.vector));
        let can_move = declare(
            vm,
            w.action_class,
            "WillowGame.WillowActionSequencePawn.CanMoveTo",
            vec![goal],
            Some(PropKind::Bool),
        );
        let follow = declare(vm, w.action_class, "WillowGame.WillowActionSequencePawn.FollowPath", vec![], None);
        Pack.register(vm).unwrap();
        let action = make(vm, w.action_class, "Mover");
        set(vm, action, "MyWillowPawn", Value::Object(Some(w.e.ai))).unwrap();
        let goal = super::super::vm::tests::vec3(w.e.vector, [100.0, 0.0, 0.0]);
        let err = vm.call(can_move, Some(action), vec![goal.clone()]).unwrap_err();
        assert!(matches!(err, VmError::NotYet(n) if matches!(n.missing, Missing::LayerAbsent(_))), "no host yet");
        let moves = Rc::new(RefCell::new(ToyMoves { calls: vec![] }));
        install_locomotion(vm, moves.clone()).unwrap();
        assert_eq!(vm.call(can_move, Some(action), vec![goal]).unwrap().ret, Value::Bool(true));
        assert_eq!(moves.borrow().calls, ["can move ToyBeast_0 to [100.0, 0.0, 0.0]"]);
        let err = vm.call(follow, Some(action), vec![]).unwrap_err();
        assert!(matches!(err, VmError::NotYet(n) if matches!(n.missing, Missing::LayerAbsent(_))), "{mode:?}: latent");
    }
}

/// A Start that calls Finish at once, with no TimedReset, would be selected and finish again for ever: the
/// application of the queued finishes is bounded and names the action (review r1 M3).
#[test]
fn a_start_that_finishes_at_once_is_bounded() {
    for mode in [ParityMode::Off, ParityMode::Reference] {
        let mut w = world(mode);
        let mut h = host(&w.e, 1.0);
        w.script.borrow_mut().start_finishes = true;
        let err = brain_at(&mut w, &mut h, 0.25).unwrap_err();
        let text = err.to_string();
        assert!(text.contains("Finish calls") && text.contains("the last from ToyAction (node 2)"), "{text}");
        let starts = w.script.borrow().log.iter().filter(|l| *l == "Start Patrol").count();
        assert!(starts > 1 && starts < 30, "{mode:?}: {starts} starts");
    }
}

/// After Stop: under Reference, the default-state call stays `NotYet { NotRead }` (unchanged);
/// in Off, `StopState` clears `bInAtomicSection` and calls `GotoState('Auto', false, false)` (section 1.3, UNVERIFIED).
#[test]
fn stop_must_leave_the_action_in_its_rest_state() {
    for mode in [ParityMode::Off, ParityMode::Reference] {
        let mut w = world(mode);
        let mut h = host(&w.e, 1.0);
        w.script.borrow_mut().start_enters = true;
        brain_at(&mut w, &mut h, 0.25).unwrap();
        assert_eq!(brain(&w.e.vm, w.e.mind).unwrap().tree.current, Some(2));
        w.script.borrow_mut().patrol_done = true;
        match mode {
            ParityMode::Reference => {
                let err = brain_at(&mut w, &mut h, 0.3125).unwrap_err();
                assert!(matches!(&err, VmError::NotYet(n) if n.missing == Missing::NotRead), "{mode:?}: {err}");
                assert!(err.to_string().contains("in state Busy after Stop"), "{err}");
                assert_eq!(brain(&w.e.vm, w.e.mind).unwrap().tree.current, Some(2), "{mode:?}: the tree as it was");
                let b = brain(&w.e.vm, w.e.mind).unwrap();
                let action = b.actions[2].unwrap();
                assert_eq!(
                    borrow(&brains(&mut w.e.vm).unwrap()).unwrap().running.get(&w.e.mind),
                    Some(&Running::Action(action))
                );
                assert_eq!(
                    w.e.vm.space.heap.get(action).unwrap().state.map(|n| w.e.vm.space.names.text(n).into_owned()),
                    Some("Busy".to_string())
                );
                w.script.borrow_mut().stop_resets = true;
                let report = brain_at(&mut w, &mut h, 0.375).unwrap();
                assert_eq!(report.changes.first().and_then(|c| c.stopped), Some((2, false)), "{mode:?}: {report:?}");
            }
            ParityMode::Off => {
                let b = brain(&w.e.vm, w.e.mind).unwrap();
                let action = b.actions[2].unwrap();
                set(&mut w.e.vm, action, "bInAtomicSection", Value::Bool(true)).unwrap();
                // Prevent immediate restart from re-entering Busy so we can inspect post-Stop state.
                w.script.borrow_mut().start_enters = false;
                let report = brain_at(&mut w, &mut h, 0.3125).unwrap();
                assert_eq!(report.changes.first().and_then(|c| c.stopped), Some((2, false)), "{report:?}");
                assert_eq!(get(&mut w.e.vm, action, "bInAtomicSection").unwrap(), Some(Value::Bool(false)));
                assert_eq!(w.e.vm.space.heap.get(action).unwrap().state, None);
            }
        }
    }
}

/// A brain that fails to build is not built again each tick (review r1 L3): the error is answered again and the
/// archetypes are not copied again.
#[test]
fn a_failed_build_is_kept() {
    for mode in [ParityMode::Off, ParityMode::Reference] {
        let mut w = world(mode);
        let mut h = host(&w.e, 1.0);
        let vm = &mut w.e.vm;
        let mut nodes = ow_combat::hit::access::array(vm, w.e.aidef, "NodeList").unwrap();
        ow_combat::hit::access::set_field(vm, &mut nodes[2], "Type", Value::Byte(9));
        set(vm, w.e.aidef, "NodeList", Value::Array(Rc::new(nodes))).unwrap();
        let first = brain_at(&mut w, &mut h, 0.25).unwrap_err();
        assert!(first.to_string().contains("node 2 has the node type 9"), "{first}");
        let objects = w.e.vm.space.heap.len();
        let again = brain_at(&mut w, &mut h, 0.5).unwrap_err();
        assert_eq!(again, first, "{mode:?}");
        assert_eq!(w.e.vm.space.heap.len(), objects, "{mode:?}: nothing copied again");
        assert!(w.script.borrow().log.is_empty(), "no Init raised");
    }
}

/// The setup checks are not kept (review r2): a mind whose AIDef is unbound at its first tick builds once it is bound;
/// a failure kept for one AIDef is not answered for another.
#[test]
fn a_setup_failure_is_not_kept() {
    for mode in [ParityMode::Off, ParityMode::Reference] {
        let mut w = world(mode);
        let mut h = host(&w.e, 1.0);
        let vm = &mut w.e.vm;
        let good = ow_combat::hit::access::array(vm, w.e.aidef, "NodeList").unwrap();
        set(vm, w.e.component, "AIDef", Value::Object(None)).unwrap();
        let first = brain_at(&mut w, &mut h, 0.25).unwrap_err();
        assert!(matches!(&first, VmError::NotYet(n) if n.missing == Missing::NotRead), "{mode:?}: {first}");
        set(&mut w.e.vm, w.e.component, "AIDef", Value::Object(Some(w.e.aidef))).unwrap();
        let built = brain_at(&mut w, &mut h, 0.3125).unwrap();
        assert!(built.built, "{mode:?}: built once the AIDef is bound");
        // A kept failure, then another AIDef: built for that one.
        let mut w = world(mode);
        let vm = &mut w.e.vm;
        let mut bad = good.clone();
        ow_combat::hit::access::set_field(vm, &mut bad[2], "Type", Value::Byte(9));
        set(vm, w.e.aidef, "NodeList", Value::Array(Rc::new(bad))).unwrap();
        let mut h = host(&w.e, 1.0);
        assert!(brain_at(&mut w, &mut h, 0.25).is_err());
        let vm = &mut w.e.vm;
        let class = vm.space.heap.get(w.e.aidef).unwrap().class;
        let other = make(vm, class, "OtherDef");
        set(vm, other, "NodeList", Value::Array(Rc::new(good.clone()))).unwrap();
        set(vm, w.e.component, "AIDef", Value::Object(Some(other))).unwrap();
        assert!(brain_at(&mut w, &mut h, 0.3125).unwrap().built, "{mode:?}: another AIDef is built");
    }
}

/// An event is raised with exactly the parameters it declares: one that declares more is an error, not a silent
/// zero (review r1 M1: the stock `Update` declares none).
#[test]
fn an_event_with_undeclared_parameters_is_an_error() {
    for mode in [ParityMode::Off, ParityMode::Reference] {
        let mut w = world(mode);
        let vm = &mut w.e.vm;
        let timed = vm.find_class("ToyActions.ToyTimedAction").unwrap();
        let action = make(vm, timed, "Timed");
        let err = event(vm, action, "Update", vec![]).unwrap_err();
        assert!(err.to_string().contains("Update declares 1 parameters and the adapter passes 0"), "{mode:?}: {err}");
        assert_eq!(event(vm, action, "Update", vec![Value::Float(0.0625)]).unwrap(), Value::None);
    }
}

/// A Finish called from an event handler takes effect before the running action's Update: the finished patrol gets
/// no Update, the attack it hands over to does (review r1 L6).
#[test]
fn a_finish_from_an_event_comes_before_the_update() {
    for mode in [ParityMode::Off, ParityMode::Reference] {
        let mut w = world(mode);
        let mut h = host(&w.e, 1.0);
        brain_at(&mut w, &mut h, 0.25).unwrap();
        w.script.borrow_mut().finish_on_acquired = true;
        w.script.borrow_mut().log.clear();
        let _ = brain_at(&mut w, &mut h, 0.5);
        let log = w.script.borrow().log.clone();
        let at = log.iter().position(|l| l == "Target_Acquired Patrol").expect("the event");
        assert!(!log[at..].iter().any(|l| l == "Update Patrol"), "{mode:?}: {log:?}");
        assert!(log[at..].iter().any(|l| l == "Update Attack"), "{mode:?}: {log:?}");
    }
}

/// Declares the seven action-sequence natives at their stock paths on the toy action class (as `Finish` is), so
/// [`Pack`] binds them outside Reference. `RangeIsValid` and `GetRangeValue` take the invented range struct.
fn declare_lock_natives(vm: &mut Vm, owner: ClassId) {
    let range = vm.space.classes.struct_by_path("Toy.ToyObject.ToyRange").unwrap();
    for (i, path) in READ_AS_ANALYST.iter().enumerate() {
        let (params, result) = match i {
            0 | 1 => (vec![], None),
            2..=4 => (vec![], Some(PropKind::Bool)),
            5 => (vec![decl(vm, "Range", PropKind::Struct(range))], Some(PropKind::Bool)),
            _ => (vec![decl(vm, "Range", PropKind::Struct(range))], Some(PropKind::Float)),
        };
        declare(vm, owner, path, params, result);
    }
}

fn call(w: &mut World, i: usize, this: ObjRef, args: Vec<Value>) -> Result<Value, VmError> {
    let f = w.e.vm.find_function(READ_AS_ANALYST[i]).unwrap();
    w.e.vm.call(f, Some(this), args).map(|r| r.ret)
}

fn range(w: &World, min: f32, max: f32) -> Value {
    let s = w.e.vm.space.classes.struct_by_path("Toy.ToyObject.ToyRange").unwrap();
    Value::structure(s, vec![Value::Float(min), Value::Float(max)])
}

/// Off (section 1.2): on an uninitialized action (`bInitialized == false`), `StartAtomic`/`StopAtomic` are no-ops
/// and `IsAtomic` returns false; once `bInitialized == true`, start/stop toggle `bInAtomicSection` (no nesting/count);
/// and the range natives draw once from `CrtStream::AiDecision` only for valid ranges.
#[test]
fn the_atomic_and_range_natives_follow_the_note_in_off() {
    let mut w = world(ParityMode::Off);
    let a = make(&mut w.e.vm, w.action_class, "Toy_Atomic");
    let flag = |w: &mut World| get(&mut w.e.vm, a, "bInAtomicSection").unwrap();
    // Not initialized: no-ops and IsAtomic == false (no NotRead).
    assert_eq!(call(&mut w, 0, a, vec![]).unwrap(), Value::None);
    assert_eq!(call(&mut w, 2, a, vec![]).unwrap(), Value::Bool(false));
    assert_eq!(call(&mut w, 1, a, vec![]).unwrap(), Value::None);
    assert_eq!(flag(&mut w), Some(Value::Bool(false)), "nothing changed");
    set(&mut w.e.vm, a, "bInitialized", Value::Bool(true)).unwrap();
    assert_eq!(call(&mut w, 2, a, vec![]).unwrap(), Value::Bool(false));
    // Start, start again (no nesting), one stop ends it.
    call(&mut w, 0, a, vec![]).unwrap();
    call(&mut w, 0, a, vec![]).unwrap();
    assert_eq!(flag(&mut w), Some(Value::Bool(true)));
    assert_eq!(call(&mut w, 2, a, vec![]).unwrap(), Value::Bool(true));
    call(&mut w, 1, a, vec![]).unwrap();
    assert_eq!(call(&mut w, 2, a, vec![]).unwrap(), Value::Bool(false), "no count");
    // The range natives.
    for (min, max, valid) in [(1.0, 2.0, true), (2.0, 2.0, true), (0.0, 2.0, false), (1.0, 0.0, false), (3.0, 2.0, false)]
    {
        let r = range(&w, min, max);
        assert_eq!(call(&mut w, 5, a, vec![r]).unwrap(), Value::Bool(valid), "{min} {max}");
    }
    let before = w.e.vm.rng.clone();
    let r = range(&w, 0.0, 2.0);
    assert_eq!(call(&mut w, 6, a, vec![r]).unwrap(), Value::Float(0.0));
    assert_eq!(w.e.vm.rng, before, "no draw for an invalid range");
    let mut expect = w.e.vm.rng.clone();
    let draw = f32::from(expect.crt(ow_core::rand::CrtStream::AiDecision).rand15());
    let r = range(&w, 1.0, 3.0);
    assert_eq!(call(&mut w, 6, a, vec![r]).unwrap(), Value::Float(1.0 + 2.0 * draw / 32767.0));
    assert_eq!(w.e.vm.rng, expect, "one draw of the AI stream");
}

/// Under Reference the seven natives stay unbound (the stub policy: there is no C++ AI); in Off they are bound.
#[test]
fn the_action_sequence_natives_stay_unbound_under_reference() {
    for (mode, bound) in [(ParityMode::Reference, false), (ParityMode::Off, true)] {
        let mut w = world(mode);
        for path in READ_AS_ANALYST {
            let f = w.e.vm.find_function(path).unwrap();
            let key = w.e.vm.function(f).unwrap().native_key.clone().unwrap();
            assert_eq!(w.e.vm.has_native(&key), bound, "{mode:?} {path}");
        }
    }
}

/// `IsActionReadyToFinish` (section 1.5, UNVERIFIED): checks `StateFrame.Code == None` up `ParentSequence`
/// across all native subclasses (including `WillowActionSequencePawn` and `Action_AnimAttack`), refuses an
/// uninitialized action with no state frame, and refuses a cycle.
#[test]
fn ready_to_finish_walks_the_parent_chain() {
    let mut w = world(ParityMode::Off);
    let child = make(&mut w.e.vm, w.action_class, "Toy_Child");
    let parent = make(&mut w.e.vm, w.action_class, "Toy_Parent");
    // Uninitialized action with no state frame is refused (native dereferences StateFrame without null check).
    assert!(matches!(call(&mut w, 4, child, vec![]), Err(VmError::Script { .. })));
    set(&mut w.e.vm, child, "bInitialized", Value::Bool(true)).unwrap();
    set(&mut w.e.vm, parent, "bInitialized", Value::Bool(true)).unwrap();
    assert_eq!(call(&mut w, 4, child, vec![]).unwrap(), Value::Bool(true), "no code, no parent");
    set(&mut w.e.vm, child, "ParentSequence", Value::Object(Some(parent))).unwrap();
    assert_eq!(call(&mut w, 4, child, vec![]).unwrap(), Value::Bool(true), "nor in the parent");
    let vm = &mut w.e.vm;
    assert_eq!(ready_to_finish(vm, child, &mut |_, _| Ok(false)), Ok(true));
    assert_eq!(ready_to_finish(vm, child, &mut |_, o| Ok(o == parent)), Ok(false), "the parent has code");
    assert_eq!(ready_to_finish(vm, child, &mut |_, o| Ok(o == child)), Ok(false), "the child has code");
    set(vm, parent, "ParentSequence", Value::Object(Some(child))).unwrap();
    assert!(matches!(ready_to_finish(vm, child, &mut |_, _| Ok(false)), Err(VmError::Script { .. })), "a loop");
    // WillowActionSequencePawn and Action_AnimAttack share the exact same body (no NotRead).
    let pawn_class = class(vm, ACTION_SEQUENCE_PAWN, w.action_class, &[]);
    let anim_attack_class = class(vm, "WillowGame.Action_AnimAttack", pawn_class, &[]);
    for cls in [pawn_class, anim_attack_class] {
        let a = make(vm, cls, "Toy_SubAction");
        set(vm, a, "bInitialized", Value::Bool(true)).unwrap();
        assert_eq!(ready_to_finish(vm, a, &mut |_, _| Ok(false)), Ok(true));
        assert_eq!(ready_to_finish(vm, a, &mut |_, _| Ok(true)), Ok(false));
    }
}

/// `IsRunning` (section 1.2, UNVERIFIED): false when `AI` is unset; true during `Start` and while running for
/// the running action, false for non-running actions and during `Init`.
#[test]
fn is_running_requires_represented_ai_setup() {
    let mut w = world(ParityMode::Off);
    let mut h = host(&w.e, 1.0);
    let stray = make(&mut w.e.vm, w.action_class, "Toy_Stray");
    assert_eq!(call(&mut w, 3, stray, vec![]).unwrap(), Value::Bool(false), "null AI");
    let ai = w.e.ai;
    set(&mut w.e.vm, stray, "AI", Value::Object(Some(ai))).unwrap();
    assert_eq!(call(&mut w, 3, stray, vec![]).unwrap(), Value::Bool(false), "stray AI has no running state");
    w.script.borrow_mut().query_start = true;
    brain_at(&mut w, &mut h, 0.25).unwrap();
    // During Start(), CurrentState is already set -> IsRunning() == true!
    assert_eq!(w.script.borrow().start_answer.clone().unwrap().unwrap(), Value::Bool(true));
    let b = brain(&w.e.vm, w.e.mind).unwrap();
    let attack = b.actions[1].unwrap();
    let patrol = b.actions[2].unwrap();
    assert_eq!(get(&mut w.e.vm, attack, "AI").unwrap(), Some(Value::Object(Some(w.e.mind))));
    assert_eq!(get(&mut w.e.vm, patrol, "AI").unwrap(), Some(Value::Object(Some(w.e.mind))));
    assert_eq!(call(&mut w, 3, patrol, vec![]).unwrap(), Value::Bool(true), "running action");
    assert_eq!(call(&mut w, 3, attack, vec![]).unwrap(), Value::Bool(false), "non-running action");
    // Without a Brains service, an action with null AI still returns false without manufacturing a service.
    let mut e = env(ParityMode::Off);
    let act_cls = class(&mut e.vm, "Toy.ToyBareAction", e.object, &[("AI", PropKind::Object { class: e.object })]);
    let action = make(&mut e.vm, act_cls, "UnrepresentedAction");
    let f = declare(&mut e.vm, act_cls, READ_AS_ANALYST[3], vec![], Some(PropKind::Bool));
    e.vm.register_native(READ_AS_ANALYST[3], Rc::new(n_is_running)).unwrap();
    assert!(e.vm.service::<Brains>().is_none());
    assert_eq!(e.vm.call(f, Some(action), vec![]).unwrap().ret, Value::Bool(false));
    assert!(e.vm.service::<Brains>().is_none(), "query does not manufacture a service");
}

/// A Stop error preserves the original error, tree/current-action agreement and the script's side effects.
#[test]
fn stop_error_keeps_the_running_action() {
    for mode in [ParityMode::Off, ParityMode::Reference] {
        let mut w = world(mode);
        let mut h = host(&w.e, 1.0);
        w.script.borrow_mut().start_enters = true;
        brain_at(&mut w, &mut h, 0.25).unwrap();
        let action = brain(&w.e.vm, w.e.mind).unwrap().actions[2].unwrap();
        w.script.borrow_mut().patrol_done = true;
        w.script.borrow_mut().stop_resets = true;
        w.script.borrow_mut().stop_errors = true;
        let err = brain_at(&mut w, &mut h, 0.3125).unwrap_err();
        assert_eq!(err, error("invented Stop failure".to_string()));
        assert_eq!(brain(&w.e.vm, w.e.mind).unwrap().tree.current, Some(2));
        assert_eq!(
            borrow(&brains(&mut w.e.vm).unwrap()).unwrap().running.get(&w.e.mind),
            Some(&Running::Action(action))
        );
        assert_eq!(w.e.vm.space.heap.get(action).unwrap().state, None, "Stop side effect retained");
        w.script.borrow_mut().stop_errors = false;
        w.script.borrow_mut().has_target = true;
        brain_at(&mut w, &mut h, 0.375).unwrap();
        assert_eq!(brain(&w.e.vm, w.e.mind).unwrap().tree.current, Some(1));
        let attack = brain(&w.e.vm, w.e.mind).unwrap().actions[1].unwrap();
        assert_eq!(
            borrow(&brains(&mut w.e.vm).unwrap()).unwrap().running.get(&w.e.mind),
            Some(&Running::Action(attack))
        );
    }
}

/// The tree's lock (section 1.4, UNVERIFIED):
/// - Under Reference: unchanged (`NotYet { NotRead }` when `bInAtomicSection` is set).
/// - In Off: locked iff `bInitialized && bInAtomicSection` is true (leaves running action untouched when both are
///   true; allows switch when `bInitialized` is false even if `bInAtomicSection` is true).
#[test]
fn an_atomic_running_action_locks_in_off_and_stays_not_yet_in_reference() {
    for mode in [ParityMode::Off, ParityMode::Reference] {
        let mut w = world(mode);
        let mut h = host(&w.e, 1.0);
        brain_at(&mut w, &mut h, 0.25).unwrap();
        let patrol = brain(&w.e.vm, w.e.mind).unwrap().actions[2].unwrap();
        set(&mut w.e.vm, patrol, "bInAtomicSection", Value::Bool(true)).unwrap();
        match mode {
            ParityMode::Reference => {
                match brain_at(&mut w, &mut h, 0.5) {
                    Err(VmError::NotYet(n)) => {
                        assert_eq!(n.missing, Missing::NotRead);
                        assert!(n.what.contains("\"running\""), "{}", n.what);
                    }
                    other => panic!("Reference: {other:?}"),
                }
                assert_eq!(brain(&w.e.vm, w.e.mind).unwrap().tree.current, Some(2));
            }
            ParityMode::Off => {
                // Both bInitialized (set by InitAI) and bInAtomicSection are true -> locked (no switch to Attack).
                let report = brain_at(&mut w, &mut h, 0.5).unwrap();
                assert!(report.changes.is_empty(), "locked: no state switch: {report:?}");
                assert_eq!(brain(&w.e.vm, w.e.mind).unwrap().tree.current, Some(2));
                // Clear bInitialized while keeping bInAtomicSection true -> NOT locked -> switches to Attack!
                set(&mut w.e.vm, patrol, "bInitialized", Value::Bool(false)).unwrap();
                let next = brain_at(&mut w, &mut h, 0.75).unwrap();
                assert_eq!(next.changes.last().map(|c| (c.stopped, c.started)), Some((Some((2, true)), Some(1))));
                assert_eq!(brain(&w.e.vm, w.e.mind).unwrap().tree.current, Some(1));
            }
        }
    }
}

/// Off (section 1.2): during `Init()`, `InitAI` has already set `AI` on every created action, and no action is
/// running yet, so `IsRunning()` answers `false` for self and sibling actions.
#[test]
fn init_queries_answer_false_for_self_and_other_created_actions() {
    let mut w = world(ParityMode::Off);
    let mut h = host(&w.e, 1.0);
    w.script.borrow_mut().query_init = true;
    brain_at(&mut w, &mut h, 0.25).unwrap();
    let answers = w.script.borrow().init_answers.clone();
    let labels: Vec<&str> = answers.iter().map(|(label, _)| label.as_str()).collect();
    assert_eq!(
        labels,
        ["Attack queries Attack", "Attack queries Patrol", "Patrol queries Patrol", "Patrol queries Attack"]
    );
    for (label, answer) in answers {
        assert_eq!(answer.unwrap(), Value::Bool(false), "{label}");
    }
}

// ---------------------------------------------------------------------------------------------------------------
// AIComponent.ActivateEvent (section 1.6, UNVERIFIED in game)
// ---------------------------------------------------------------------------------------------------------------

/// An invented component class with the fields the note reads (`AI`, `AIDef`, `CurrentState` as a pointer struct)
/// and the native declared at the game's path; returns the component and the declared function.
fn event_component(w: &mut World, ai: Option<ObjRef>, aidef: Option<ObjRef>) -> (ObjRef, ow_object::ids::FuncId) {
    let vm = &mut w.e.vm;
    let core_object = vm.find_class("Core.Object").unwrap();
    let dummy = decl(vm, "Dummy", PropKind::Int);
    let pointer = vm.space.classes.define_struct("Toy.ToyObject.ToyPointer", None, vec![dummy]).unwrap();
    let o = PropKind::Object { class: core_object };
    let toy_object = vm.find_class("Toy.ToyObject").unwrap();
    let c = class(vm, "Toy.ToyEventComponent", toy_object, &[
        ("AI", PropKind::Interface { class: core_object }),
        ("AIDef", o),
        ("CurrentState", PropKind::Struct(pointer)),
    ]);
    let name = decl(vm, "EventName", PropKind::Name);
    let f = declare(vm, c, ACTIVATE_EVENT, vec![name], Some(PropKind::Bool));
    register_activate_event(vm).unwrap();
    let me = make(vm, c, "Component");
    set(vm, me, "AI", Value::Interface(ai)).unwrap();
    set(vm, me, "AIDef", Value::Object(aidef)).unwrap();
    (me, f)
}

fn activate(w: &mut World, me: ObjRef, f: ow_object::ids::FuncId) -> Result<Value, VmError> {
    let name = Value::Name(w.e.vm.space.names.intern("Invented"));
    w.e.vm.call(f, Some(me), vec![name]).map(|r| r.ret)
}

fn invented_log(w: &World) -> Vec<String> {
    w.script.borrow().log.iter().filter(|l| l.starts_with("Invented")).cloned().collect()
}

/// Off (section 1.6): `ActivateEvent` delivers directly over `AIDef.NodeList` in index order (when no action is
/// running) and always returns `false`; Reference leaves the key unbound.
#[test]
fn activate_event_delivers_over_nodelist_in_off_and_stays_unbound_in_reference() {
    let mut w = world(ParityMode::Off);
    let (mind, aidef) = (w.e.mind, w.e.aidef);
    let (me, f) = event_component(&mut w, Some(mind), Some(aidef));
    assert_eq!(activate(&mut w, me, f).unwrap(), Value::Bool(false));
    assert_eq!(invented_log(&w), ["Invented Attack", "Invented Patrol"]);

    let mut w = world(ParityMode::Reference);
    let (mind, aidef) = (w.e.mind, w.e.aidef);
    let (_me, f) = event_component(&mut w, Some(mind), Some(aidef));
    let key = w.e.vm.function(f).unwrap().native_key.clone().unwrap();
    assert!(!w.e.vm.has_native(&key), "Reference binds nothing");
}

/// Off (section 1.6): when a brain is running Patrol (node 2), `ActivateEvent` delivers to the running action first
/// (`Patrol`), then remaining per-AI `NodeList[i].Action` entries in index order (`Attack`), and returns `false`.
#[test]
fn activate_event_delivers_running_action_first_then_remaining_per_ai_nodes() {
    let mut w = world(ParityMode::Off);
    let mut h = host(&w.e, 1.0);
    brain_at(&mut w, &mut h, 0.25).unwrap();
    assert_eq!(brain(&w.e.vm, w.e.mind).unwrap().tree.current, Some(2));
    // Component's AIDef was replaced with the per-AI clone by InitAI during build.
    let per_ai_def = object(&mut w.e.vm, w.e.component, "AIDef").unwrap().unwrap();
    assert_ne!(per_ai_def, w.e.aidef, "InitAI cloned AIDef");
    let mind = w.e.mind;
    let (me, f) = event_component(&mut w, Some(mind), Some(per_ai_def));
    assert_eq!(activate(&mut w, me, f).unwrap(), Value::Bool(false));
    assert_eq!(invented_log(&w), ["Invented Patrol", "Invented Attack"]);
}

/// Off: a script callback during a tick with `AI == None` returns `false` without delivering.
#[test]
fn activate_event_from_a_callback_with_unset_ai_answers_false() {
    let mut w = world(ParityMode::Off);
    let (mind, aidef) = (w.e.mind, w.e.aidef);
    let (me, f) = event_component(&mut w, None, Some(aidef));
    let own = w.e.component;
    w.script.borrow_mut().reenter = Some((vec!["Init".to_string(), "Start".to_string()], mind, own, me, f));
    let mut h = host(&w.e, 1.0);
    brain_at(&mut w, &mut h, 0.25).unwrap();
    let answers = std::mem::take(&mut w.script.borrow_mut().reentered);
    let events: Vec<&str> = answers.iter().map(|(e, _)| e.as_str()).collect();
    assert!(events.contains(&"Init") && events.contains(&"Start"), "{events:?}");
    for (ev, answer) in answers {
        assert_eq!(answer.unwrap(), Value::Bool(false), "{ev}");
    }
    assert!(invented_log(&w).is_empty());
}

/// Off: a valid list with no `Action` set answers false.
#[test]
fn activate_event_with_no_recipient_answers_false() {
    let mut w = world(ParityMode::Off);
    let (mind, aidef) = (w.e.mind, w.e.aidef);
    set(&mut w.e.vm, aidef, "NodeList", Value::Array(Rc::new(Vec::new()))).unwrap();
    let (me, f) = event_component(&mut w, Some(mind), Some(aidef));
    assert_eq!(activate(&mut w, me, f).unwrap(), Value::Bool(false));
    let mut w = world(ParityMode::Off);
    let vm = &mut w.e.vm;
    let mut nodes = array(vm, w.e.aidef, "NodeList").unwrap();
    for n in nodes.iter_mut() {
        set_field(vm, n, "Action", Value::Object(None));
    }
    set(vm, w.e.aidef, "NodeList", Value::Array(Rc::new(nodes))).unwrap();
    let (mind, aidef) = (w.e.mind, w.e.aidef);
    let (me, f) = event_component(&mut w, Some(mind), Some(aidef));
    assert_eq!(activate(&mut w, me, f).unwrap(), Value::Bool(false));
}

/// Off: a `NodeList` that is not an array, and a `CurrentState.Dummy` that is not an int, are errors.
#[test]
fn activate_event_with_malformed_fields_is_an_error() {
    let mut w = world(ParityMode::Off);
    let vm = &mut w.e.vm;
    let core_object = vm.find_class("Core.Object").unwrap();
    let c = class(vm, "Toy.ToyIntListDef", core_object, &[("NodeList", PropKind::Int)]);
    let def = make(vm, c, "IntListDef");
    let mind = w.e.mind;
    let (me, f) = event_component(&mut w, Some(mind), Some(def));
    let e = activate(&mut w, me, f).unwrap_err();
    assert!(e.to_string().contains("NodeList"), "{e}");

    let mut w = world(ParityMode::Off);
    let vm = &mut w.e.vm;
    let core_object = vm.find_class("Core.Object").unwrap();
    let dummy = decl(vm, "Dummy", PropKind::Float);
    let pointer = vm.space.classes.define_struct("Toy.ToyObject.ToyFloatPointer", None, vec![dummy]).unwrap();
    let c = class(vm, "Toy.ToyFloatComponent", core_object, &[
        ("AI", PropKind::Interface { class: core_object }),
        ("AIDef", PropKind::Object { class: core_object }),
        ("CurrentState", PropKind::Struct(pointer)),
    ]);
    let name = decl(vm, "EventName", PropKind::Name);
    let f = declare(vm, c, ACTIVATE_EVENT, vec![name], Some(PropKind::Bool));
    register_activate_event(vm).unwrap();
    let me = make(vm, c, "Component");
    let (mind, aidef) = (w.e.mind, w.e.aidef);
    set(&mut w.e.vm, me, "AI", Value::Interface(Some(mind))).unwrap();
    set(&mut w.e.vm, me, "AIDef", Value::Object(Some(aidef))).unwrap();
    let e = activate(&mut w, me, f).unwrap_err();
    assert!(e.to_string().contains("int"), "{e}");
    assert!(invented_log(&w).is_empty());
}

/// Off: a node `Action` of the wrong kind is an error with nothing delivered.
#[test]
fn activate_event_with_a_wrong_kind_action_is_an_error_with_nothing_delivered() {
    let mut w = world(ParityMode::Off);
    let vm = &mut w.e.vm;
    let core_object = vm.find_class("Core.Object").unwrap();
    let action = decl(vm, "Action", PropKind::Int);
    let node = vm.space.classes.define_struct("Toy.ToyObject.ToyIntNode", None, vec![action]).unwrap();
    let c = class(vm, "Toy.ToyIntDef", core_object, &[("NodeList", PropKind::Array(Box::new(PropKind::Struct(node))))]);
    let def = make(vm, c, "IntDef");
    let mut nodes = Vec::new();
    for i in 0..2 {
        let mut n = vm.space.classes.struct_defaults(node).unwrap();
        set_field(vm, &mut n, "Action", Value::Int(i + 1));
        nodes.push(n);
    }
    set(vm, def, "NodeList", Value::Array(Rc::new(nodes))).unwrap();
    let mind = w.e.mind;
    let (me, f) = event_component(&mut w, Some(mind), Some(def));
    let e = activate(&mut w, me, f).unwrap_err();
    assert!(e.to_string().contains("Action"), "{e}");
    assert!(invented_log(&w).is_empty());
}

/// Off: a `CurrentState` without a `Dummy` is an error, not "not running".
#[test]
fn activate_event_without_the_state_pointer_is_an_error() {
    let mut w = world(ParityMode::Off);
    let vm = &mut w.e.vm;
    let core_object = vm.find_class("Core.Object").unwrap();
    let other = decl(vm, "Other", PropKind::Int);
    let pointer = vm.space.classes.define_struct("Toy.ToyObject.ToyNoDummy", None, vec![other]).unwrap();
    let c = class(vm, "Toy.ToyBareComponent", core_object, &[
        ("AI", PropKind::Interface { class: core_object }),
        ("AIDef", PropKind::Object { class: core_object }),
        ("CurrentState", PropKind::Struct(pointer)),
    ]);
    let name = decl(vm, "EventName", PropKind::Name);
    let f = declare(vm, c, ACTIVATE_EVENT, vec![name], Some(PropKind::Bool));
    register_activate_event(vm).unwrap();
    let me = make(vm, c, "Component");
    let (mind, aidef) = (w.e.mind, w.e.aidef);
    set(&mut w.e.vm, me, "AI", Value::Interface(Some(mind))).unwrap();
    set(&mut w.e.vm, me, "AIDef", Value::Object(Some(aidef))).unwrap();
    let e = activate(&mut w, me, f).unwrap_err();
    assert!(e.to_string().contains("declares no Dummy"), "{e}");
    assert!(invented_log(&w).is_empty());
}

/// Off: an unset `AI` or `AIDef` does nothing and answers false.
#[test]
fn activate_event_does_nothing_without_ai_or_definition() {
    for (with_ai, with_def) in [(false, true), (true, false), (false, false)] {
        let mut w = world(ParityMode::Off);
        let (mind, aidef) = (w.e.mind, w.e.aidef);
        let (me, f) = event_component(&mut w, with_ai.then_some(mind), with_def.then_some(aidef));
        assert_eq!(activate(&mut w, me, f).unwrap(), Value::Bool(false));
        assert!(invented_log(&w).is_empty(), "{with_ai} {with_def}");
    }
}

/// Off: a raw non-zero `CurrentState.Dummy` without a represented running action is refused as a script error
/// without delivering anything.
#[test]
fn activate_event_with_unrepresented_current_state_pointer_is_an_error() {
    let mut w = world(ParityMode::Off);
    let (mind, aidef) = (w.e.mind, w.e.aidef);
    let (me, f) = event_component(&mut w, Some(mind), Some(aidef));
    let mut state = get(&mut w.e.vm, me, "CurrentState").unwrap().unwrap();
    ow_combat::hit::access::set_field(&w.e.vm, &mut state, "Dummy", Value::Int(1));
    set(&mut w.e.vm, me, "CurrentState", state).unwrap();
    let err = activate(&mut w, me, f).unwrap_err();
    assert!(matches!(err, VmError::Script { .. }), "{err:?}");
    assert!(invented_log(&w).is_empty());
}

// ---------------------------------------------------------------------------------------------------------------
// Section 6 synthetic tests: Willow holds, InitAI/InitSequence, Tick hold bFailed, StopState GotoState('Auto')
// ---------------------------------------------------------------------------------------------------------------

/// Section 6.1: `WillowAIComponent.Hold` / `Release` / `OnHold`, hard-attach parent delegation (`SpawnParent`,
/// `BodyClass.bOnlyDisplayParentInfoWhileAttached` + `Base`, `Owner`, `DrivenVehicle` NotRead, cycle bound),
/// and VM dispatch to pure-script `WillowPawn.SetLookAtTarget`.
#[test]
fn willow_holds_hard_attach_parent_and_set_look_at_target() {
    let mut e = env(ParityMode::Off);
    let vm = &mut e.vm;
    let core_obj = vm.find_class("Core.Object").unwrap();
    let o_core = PropKind::Object { class: core_obj };

    let (hn, tg) = (decl(vm, "HoldName", PropKind::Name), decl(vm, "Tag", o_core.clone()));
    let hold_struct = vm.space.classes.define_struct("WillowGame.AIComponent.AIHoldData", None, vec![hn, tg]).unwrap();
    let body_cls = class(vm, "WillowGame.AIBodyClass", e.object, &[
        ("bOnlyDisplayParentInfoWhileAttached", PropKind::Bool),
    ]);
    let willow_pawn = class(vm, "WillowGame.WillowPawn", e.object, &[
        ("bHardAttach", PropKind::Bool),
        ("DrivenVehicle", o_core.clone()),
        ("Owner", o_core.clone()),
        ("LookAtTarget", o_core.clone()),
        ("LookAtOffset", PropKind::Struct(e.vector)),
    ]);
    let willow_ai_pawn = class(vm, "WillowGame.WillowAIPawn", willow_pawn, &[
        ("SpawnParent", o_core.clone()),
        ("BodyClass", o_core.clone()),
        ("Base", o_core.clone()),
        ("MyWillowMind", o_core.clone()),
    ]);
    // Subclass of WillowAIComponent with full schema (Holds of AIHoldData, Owner, CurrentTarget).
    let base_willow_comp = vm.find_class("WillowGame.WillowAIComponent").unwrap();
    let full_comp = class(vm, "WillowGame.WillowAIBlackboardComponent", base_willow_comp, &[
        ("Owner", o_core.clone()),
        ("Holds", PropKind::Array(Box::new(PropKind::Struct(hold_struct)))),
        ("CurrentTarget", o_core.clone()),
    ]);
    // Declare SetLookAtTarget on WillowPawn and bind a pure two-line body (LookAtTarget = arg0; LookAtOffset = arg1).
    let look_log = Rc::new(RefCell::new(Vec::<Option<ObjRef>>::new()));
    let log_ref = look_log.clone();
    let p_target = decl(vm, "NewTarget", o_core.clone());
    let p_offset = decl(vm, "NewOffset", PropKind::Struct(e.vector));
    let set_look_f = declare(
        vm,
        willow_pawn,
        "WillowGame.WillowPawn.SetLookAtTarget",
        vec![p_target, p_offset],
        None,
    );
    vm.register_native_for(
        set_look_f,
        Rc::new(move |c: &mut NativeCall<'_>| {
            let p = c.this.unwrap();
            let target = match c.arg(0)? {
                Value::Object(o) => *o,
                _ => None,
            };
            let offset = c.arg(1)?.clone();
            set(c.vm, p, "LookAtTarget", Value::Object(target))?;
            set(c.vm, p, "LookAtOffset", offset)?;
            log_ref.borrow_mut().push(target);
            Ok(Value::None)
        }),
    )
    .unwrap();

    let name_p = decl(vm, "HoldName", PropKind::Name);
    let tag_p = decl(vm, "Tag", o_core.clone());
    let hold_f = declare(vm, base_willow_comp, WILLOW_BASE_KIND[0], vec![name_p.clone(), tag_p.clone()], None);
    let release_f = declare(vm, base_willow_comp, WILLOW_BASE_KIND[1], vec![name_p, tag_p], None);
    let on_hold_f = declare(vm, base_willow_comp, WILLOW_BASE_KIND[2], vec![], Some(PropKind::Bool));
    Pack.register(vm).unwrap();

    let mind_cls = vm.find_class("WillowGame.WillowMind").unwrap();
    let make_ai = |vm: &mut Vm, tag: &str| {
        let p = make(vm, willow_ai_pawn, &format!("Pawn_{tag}"));
        let m = make(vm, mind_cls, &format!("Mind_{tag}"));
        let c = make(vm, full_comp, &format!("Comp_{tag}"));
        set(vm, p, "MyWillowMind", Value::Object(Some(m))).unwrap();
        set(vm, m, "MyWillowPawn", Value::Object(Some(p))).unwrap();
        set(vm, m, "AIComponent", Value::Object(Some(c))).unwrap();
        set(vm, c, "Owner", Value::Object(Some(m))).unwrap();
        (p, m, c)
    };
    let (parent_pawn, _pm, parent_comp) = make_ai(vm, "Parent");
    let (child_pawn, _cm, child_comp) = make_ai(vm, "Child");
    let target_actor = make(vm, e.object, "TargetActor");
    let tag_obj = make(vm, e.object, "HoldTag");
    set(vm, child_comp, "CurrentTarget", Value::Object(Some(target_actor))).unwrap();
    set(vm, child_pawn, "LookAtTarget", Value::Object(Some(target_actor))).unwrap();
    let hold_name = Value::Name(vm.space.names.intern("Test"));

    // 1. Empty Holds, bHardAttach = false -> OnHold() false.
    assert_eq!(vm.call(on_hold_f, Some(child_comp), vec![]).unwrap().ret, Value::Bool(false));

    // 2. Hold('Test', tag) appends pair, OnHold() true, SetLookAtTarget(None, (0,0,0)) runs.
    vm.call(hold_f, Some(child_comp), vec![hold_name.clone(), Value::Object(Some(tag_obj))]).unwrap();
    assert_eq!(vm.call(on_hold_f, Some(child_comp), vec![]).unwrap().ret, Value::Bool(true));
    assert_eq!(get(vm, child_pawn, "LookAtTarget").unwrap(), Some(Value::Object(None)));
    assert_eq!(*look_log.borrow(), vec![None]);

    // 3. Duplicate Hold (or Tag == None) while already on hold still runs OnHold() -> SetLookAtTarget(None).
    vm.call(hold_f, Some(child_comp), vec![hold_name.clone(), Value::Object(None)]).unwrap();
    assert_eq!(look_log.borrow().len(), 2);

    // 4. Release('Test', tag) removes pair, OnHold() false, SetLookAtTarget(CurrentTarget, (0,0,0)) runs.
    vm.call(release_f, Some(child_comp), vec![hold_name.clone(), Value::Object(Some(tag_obj))]).unwrap();
    assert_eq!(vm.call(on_hold_f, Some(child_comp), vec![]).unwrap().ret, Value::Bool(false));
    assert_eq!(get(vm, child_pawn, "LookAtTarget").unwrap(), Some(Value::Object(Some(target_actor))));
    assert_eq!(look_log.borrow().last().copied(), Some(Some(target_actor)));

    // 5. Hard-attached child with SpawnParent -> held parent AI pawn: child OnHold() true even with empty child Holds.
    set(vm, child_pawn, "bHardAttach", Value::Bool(true)).unwrap();
    set(vm, child_pawn, "SpawnParent", Value::Object(Some(parent_pawn))).unwrap();
    vm.call(hold_f, Some(parent_comp), vec![hold_name.clone(), Value::Object(Some(tag_obj))]).unwrap();
    assert_eq!(vm.call(on_hold_f, Some(child_comp), vec![]).unwrap().ret, Value::Bool(true));
    vm.call(release_f, Some(parent_comp), vec![hold_name.clone(), Value::Object(Some(tag_obj))]).unwrap();
    assert_eq!(vm.call(on_hold_f, Some(child_comp), vec![]).unwrap().ret, Value::Bool(false));

    // 6. GetParent fallback: BodyClass.bOnlyDisplayParentInfoWhileAttached + Base (WillowPawn).
    set(vm, child_pawn, "SpawnParent", Value::Object(None)).unwrap();
    let bc = make(vm, body_cls, "BodyClass_1");
    set(vm, bc, "bOnlyDisplayParentInfoWhileAttached", Value::Bool(true)).unwrap();
    set(vm, child_pawn, "BodyClass", Value::Object(Some(bc))).unwrap();
    set(vm, child_pawn, "Base", Value::Object(Some(parent_pawn))).unwrap();
    vm.call(hold_f, Some(parent_comp), vec![hold_name.clone(), Value::Object(Some(tag_obj))]).unwrap();
    assert_eq!(vm.call(on_hold_f, Some(child_comp), vec![]).unwrap().ret, Value::Bool(true));

    // 7. GetParent fallback: Owner (WillowPawn) when BodyClass flag is false.
    set(vm, bc, "bOnlyDisplayParentInfoWhileAttached", Value::Bool(false)).unwrap();
    assert_eq!(vm.call(on_hold_f, Some(child_comp), vec![]).unwrap().ret, Value::Bool(false));
    set(vm, child_pawn, "Owner", Value::Object(Some(parent_pawn))).unwrap();
    assert_eq!(vm.call(on_hold_f, Some(child_comp), vec![]).unwrap().ret, Value::Bool(true));

    // 8. DrivenVehicle fallback -> NotYet { NotRead } without mutating Holds.
    let veh = make(vm, e.object, "ToyVeh");
    set(vm, child_pawn, "DrivenVehicle", Value::Object(Some(veh))).unwrap();
    let err = vm.call(hold_f, Some(child_comp), vec![hold_name.clone(), Value::Object(Some(tag_obj))]).unwrap_err();
    assert!(matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotRead), "{err:?}");
    assert!(array(vm, child_comp, "Holds").unwrap().is_empty(), "preflight refused before mutating Holds");
    set(vm, child_pawn, "DrivenVehicle", Value::Object(None)).unwrap();

    // 9. Cycle in SpawnParent refuses cleanly without infinite recursion.
    set(vm, parent_pawn, "bHardAttach", Value::Bool(true)).unwrap();
    set(vm, child_pawn, "SpawnParent", Value::Object(Some(parent_pawn))).unwrap();
    set(vm, parent_pawn, "SpawnParent", Value::Object(Some(child_pawn))).unwrap();
    vm.call(release_f, Some(parent_comp), vec![hold_name, Value::Object(Some(tag_obj))]).unwrap_err();
    let cyc = vm.call(on_hold_f, Some(child_comp), vec![]).unwrap_err();
    assert!(matches!(cyc, VmError::Script { .. }), "{cyc:?}");
}

/// Section 6.2: `WillowAIComponent.InitAI`, `WillowAIDenComponent.InitAI`, `GearboxMind.InitSequence`, and
/// `WillowMind.InitSequence` (early return when `WillowGameInfo` missing, per-AI `AIDef` and action cloning,
/// `MyGearbox*`/`MyWillow*`/`WillowAI`, vehicle `Driver`, `SharedThreatDens` den-group binding).
#[test]
fn init_ai_and_init_sequence_clone_per_ai_and_gate_on_game_info() {
    let mut e = env(ParityMode::Off);
    let vm = &mut e.vm;
    let core_obj = vm.find_class("Core.Object").unwrap();
    let o_core = PropKind::Object { class: core_obj };

    let wi_cls = class(vm, "Engine.WorldInfo", e.object, &[("Game", o_core.clone())]);
    let other_game_cls = class(vm, "Engine.GameInfo", e.object, &[]);
    let willow_game_cls = class(vm, "WillowGame.WillowGameInfo", other_game_cls, &[]);
    let gbx_pawn_cls = class(vm, "GearboxFramework.GearboxPawn", e.object, &[]);
    let willow_ai_pawn_cls = class(vm, "WillowGame.WillowAIPawn", gbx_pawn_cls, &[]);
    let veh_cls = class(vm, "Engine.Vehicle", e.object, &[("Driver", o_core.clone())]);
    let ai_class_cls = class(vm, "WillowGame.AIClassDefinition", e.object, &[("AIDef", o_core.clone())]);
    let den_cls = class(vm, "WillowGame.PopulationOpportunityDen", e.object, &[
        ("WorldInfo", o_core.clone()),
        ("AIComponent", o_core.clone()),
        ("SharedThreatDens", PropKind::Array(Box::new(o_core.clone()))),
    ]);

    let seq_base = class(vm, "GearboxFramework.ActionSequence", e.object, &[
        ("bInitialized", PropKind::Bool),
        ("AI", PropKind::Interface { class: core_obj }),
    ]);
    let seq_gbx = class(vm, "GearboxFramework.ActionSequencePawn", seq_base, &[
        ("MyGearboxMind", o_core.clone()),
        ("MyGearboxPawn", o_core.clone()),
    ]);
    let seq_willow = class(vm, "WillowGame.WillowActionSequencePawn", seq_gbx, &[
        ("MyWillowMind", o_core.clone()),
        ("MyWillowPawn", o_core.clone()),
        ("WillowAI", o_core.clone()),
    ]);
    let init_calls = Rc::new(RefCell::new(Vec::<ObjRef>::new()));
    let init_log = init_calls.clone();
    let init_f = declare(vm, seq_base, "GearboxFramework.ActionSequence.Init", vec![], None);
    vm.register_native_for(
        init_f,
        Rc::new(move |c: &mut NativeCall<'_>| {
            init_log.borrow_mut().push(c.this.unwrap());
            Ok(Value::None)
        }),
    )
    .unwrap();

    let bb_obj = make(vm, e.object, "SharedBlackboard");
    let p_alleg = decl(vm, "Allegiance", o_core.clone());
    let get_bb_f = declare(
        vm,
        willow_game_cls,
        "WillowGame.WillowGameInfo.GetAIBlackboard",
        vec![p_alleg],
        Some(o_core.clone()),
    );
    vm.register_native_for(get_bb_f, Rc::new(move |_| Ok(Value::Object(Some(bb_obj))))).unwrap();

    let node_decls = vec![
        decl(vm, "AI", PropKind::Interface { class: core_obj }),
        decl(vm, "Action", o_core.clone()),
        decl(vm, "ActiveChild", PropKind::Int),
        decl(vm, "NextActiveChild", PropKind::Int),
        decl(vm, "LastRandomChild", PropKind::Int),
        decl(vm, "NextSequentialChild", PropKind::Int),
    ];
    let node_struct = vm.space.classes.define_struct("Toy.InitAINode", None, node_decls).unwrap();
    let def_cls = class(vm, "Toy.FullAIDef", e.object, &[
        ("TargetingDef", o_core.clone()),
        ("NodeList", PropKind::Array(Box::new(PropKind::Struct(node_struct)))),
    ]);
    let base_willow_comp = vm.find_class("WillowGame.WillowAIComponent").unwrap();
    let init_comp_cls = class(vm, "WillowGame.WillowAIDenComponent", base_willow_comp, &[
        ("bInitialized", PropKind::Bool),
        ("AI", PropKind::Interface { class: core_obj }),
        ("Owner", o_core.clone()),
        ("AIDef", o_core.clone()),
        ("TargetingDef", o_core.clone()),
        ("MyWillowMind", o_core.clone()),
        ("MyBlackboard", o_core.clone()),
        ("ParentDenAI", o_core.clone()),
    ]);
    let mind_base = vm.find_class("WillowGame.WillowMind").unwrap();
    let full_mind_cls = class(vm, "Toy.FullWillowMind", mind_base, &[
        ("WorldInfo", o_core.clone()),
        ("AIClass", o_core.clone()),
    ]);

    let arch = make(vm, seq_willow, "ArchAction");
    let target_def = make(vm, e.object, "SharedTargetingDef");
    let template_def = make(vm, def_cls, "TemplateAIDef");
    set(vm, template_def, "TargetingDef", Value::Object(Some(target_def))).unwrap();
    let mut node_val = vm.space.classes.struct_defaults(node_struct).unwrap();
    set_field(vm, &mut node_val, "Action", Value::Object(Some(arch)));
    set_field(vm, &mut node_val, "ActiveChild", Value::Int(5));
    set_field(vm, &mut node_val, "NextSequentialChild", Value::Int(3));
    set(vm, template_def, "NodeList", Value::Array(Rc::new(vec![node_val]))).unwrap();

    let ai_class_obj = make(vm, ai_class_cls, "BullymongClass");
    set(vm, ai_class_obj, "AIDef", Value::Object(Some(template_def))).unwrap();

    let wi = make(vm, wi_cls, "WorldInfo_0");
    let plain_game = make(vm, other_game_cls, "PlainGame");
    let willow_game = make(vm, willow_game_cls, "WillowGame");

    let pawn1 = make(vm, willow_ai_pawn_cls, "AIPawn_1");
    let mind1 = make(vm, full_mind_cls, "Mind_1");
    let comp1 = make(vm, init_comp_cls, "Comp_1");
    set(vm, mind1, "Pawn", Value::Object(Some(pawn1))).unwrap();
    set(vm, mind1, "AIComponent", Value::Object(Some(comp1))).unwrap();
    set(vm, mind1, "WorldInfo", Value::Object(Some(wi))).unwrap();
    set(vm, mind1, "AIClass", Value::Object(Some(ai_class_obj))).unwrap();
    set(vm, comp1, "AI", Value::Interface(Some(mind1))).unwrap();
    set(vm, comp1, "Owner", Value::Object(Some(mind1))).unwrap();

    // 1. Missing WillowGameInfo (Game == None, then Game == plain GameInfo): early return, nothing written.
    assert!(!init_ai(vm, comp1).unwrap());
    assert_eq!(get(vm, comp1, "bInitialized").unwrap(), Some(Value::Bool(false)));
    assert_eq!(get(vm, comp1, "AIDef").unwrap(), Some(Value::Object(None)));
    set(vm, wi, "Game", Value::Object(Some(plain_game))).unwrap();
    assert!(!init_ai(vm, comp1).unwrap());
    assert_eq!(get(vm, comp1, "bInitialized").unwrap(), Some(Value::Bool(false)));

    // 2. Valid WillowGameInfo: clones AIDef, copies TargetingDef, clones action, sets all fields & invokes Init().
    set(vm, wi, "Game", Value::Object(Some(willow_game))).unwrap();
    assert!(init_ai(vm, comp1).unwrap());
    assert_eq!(get(vm, comp1, "bInitialized").unwrap(), Some(Value::Bool(true)));
    assert_eq!(get(vm, comp1, "MyBlackboard").unwrap(), Some(Value::Object(Some(bb_obj))));
    assert_eq!(get(vm, comp1, "MyWillowMind").unwrap(), Some(Value::Object(Some(mind1))));
    assert_eq!(get(vm, comp1, "TargetingDef").unwrap(), Some(Value::Object(Some(target_def))));
    let cloned_def = object(vm, comp1, "AIDef").unwrap().unwrap();
    assert_ne!(cloned_def, template_def, "per-AI AIDef copy");
    let nodes = array(vm, cloned_def, "NodeList").unwrap();
    assert_eq!(field(vm, &nodes[0], "ActiveChild"), Some(Value::Int(-1)));
    assert_eq!(field(vm, &nodes[0], "NextActiveChild"), Some(Value::Int(-1)));
    assert_eq!(field(vm, &nodes[0], "LastRandomChild"), Some(Value::Int(-1)));
    assert_eq!(field(vm, &nodes[0], "NextSequentialChild"), Some(Value::Int(0)));
    let action1 = object_of(field(vm, &nodes[0], "Action")).unwrap();
    assert_ne!(action1, arch, "per-AI Action copy");
    assert_eq!(get(vm, action1, "bInitialized").unwrap(), Some(Value::Bool(true)));
    assert_eq!(get(vm, action1, "AI").unwrap(), Some(Value::Interface(Some(mind1))));
    assert_eq!(get(vm, action1, "MyGearboxMind").unwrap(), Some(Value::Object(Some(mind1))));
    assert_eq!(get(vm, action1, "MyGearboxPawn").unwrap(), Some(Value::Object(Some(pawn1))));
    assert_eq!(get(vm, action1, "MyWillowMind").unwrap(), Some(Value::Object(Some(mind1))));
    assert_eq!(get(vm, action1, "MyWillowPawn").unwrap(), Some(Value::Object(Some(pawn1))));
    assert_eq!(get(vm, action1, "WillowAI").unwrap(), Some(Value::Object(Some(comp1))));
    assert_eq!(*init_calls.borrow(), vec![action1]);

    // 3. WillowMind.InitSequence with vehicle Pawn resolves vehicle.Driver for MyWillowPawn.
    let veh = make(vm, veh_cls, "Runner");
    set(vm, veh, "Driver", Value::Object(Some(pawn1))).unwrap();
    set(vm, mind1, "Pawn", Value::Object(Some(veh))).unwrap();
    let seq_veh = make(vm, seq_willow, "VehSeq");
    init_sequence(vm, mind1, seq_veh).unwrap();
    assert_eq!(get(vm, seq_veh, "MyWillowPawn").unwrap(), Some(Value::Object(Some(pawn1))));

    // 4. WillowAIDenComponent.InitAI binds den-group to self, then second den joins via SharedThreatDens.
    let den1 = make(vm, den_cls, "Den_1");
    let den_comp1 = make(vm, init_comp_cls, "DenComp_1");
    set(vm, den1, "WorldInfo", Value::Object(Some(wi))).unwrap();
    set(vm, den1, "AIComponent", Value::Object(Some(den_comp1))).unwrap();
    set(vm, den_comp1, "Owner", Value::Object(Some(den1))).unwrap();
    set(vm, den_comp1, "AI", Value::Interface(Some(den1))).unwrap();
    assert!(init_ai(vm, den_comp1).unwrap());
    assert_eq!(den_group(vm, den_comp1), Some(den_comp1));
    assert_eq!(get(vm, den_comp1, "ParentDenAI").unwrap(), Some(Value::Object(Some(den_comp1))));

    let den2 = make(vm, den_cls, "Den_2");
    let den_comp2 = make(vm, init_comp_cls, "DenComp_2");
    set(vm, den2, "WorldInfo", Value::Object(Some(wi))).unwrap();
    set(vm, den2, "AIComponent", Value::Object(Some(den_comp2))).unwrap();
    set(vm, den2, "SharedThreatDens", Value::Array(Rc::new(vec![Value::Object(Some(den1))]))).unwrap();
    set(vm, den_comp2, "Owner", Value::Object(Some(den2))).unwrap();
    set(vm, den_comp2, "AI", Value::Interface(Some(den2))).unwrap();
    assert!(init_ai(vm, den_comp2).unwrap());
    assert_eq!(den_group(vm, den_comp2), Some(den_comp1));
    assert_eq!(get(vm, den_comp2, "ParentDenAI").unwrap(), Some(Value::Object(Some(den_comp1))));
}

/// Section 6.2: `AIComponent.Tick` while on hold calls `StopState(bFailed = true)` in Off, and keeps
/// `bFailed = false` under Reference.
#[test]
fn tick_on_hold_stops_with_b_failed_true_in_off_and_false_in_reference() {
    for mode in [ParityMode::Off, ParityMode::Reference] {
        let mut w = world(mode);
        let mut h = host(&w.e, 1.0);
        brain_at(&mut w, &mut h, 0.25).unwrap();
        assert_eq!(brain(&w.e.vm, w.e.mind).unwrap().tree.current, Some(2));
        // Put component on hold.
        let tag = make(&mut w.e.vm, w.e.object, "HoldTag");
        set(&mut w.e.vm, w.e.component, "Holds", Value::Array(Rc::new(vec![Value::Object(Some(tag))]))).unwrap();
        let report = brain_at(&mut w, &mut h, 0.3125).unwrap();
        let expected_failed = mode == ParityMode::Off;
        assert_eq!(
            report.changes,
            vec![Change { stopped: Some((2, expected_failed)), started: None }],
            "{mode:?}"
        );
        assert_eq!(brain(&w.e.vm, w.e.mind).unwrap().tree.current, None);
    }
}

/// Section 6.2: `StopState` runs `GotoState('Auto', false, false)` through the real VM state machine:
/// - on a class WITH an `auto` state (`STATE_AUTO = 2`), transitions from `Busy` to that `auto` state;
/// - on a class WITHOUT an `auto` state, transitions from `Busy` to `None`;
/// - clears `bInAtomicSection` only when `Owner` is live (`!bDeleteMe`).
#[test]
fn stop_state_transitions_via_goto_state_auto_through_vm_state_machine() {
    use ow_package::testkit::reflect::{ClassBodySpec, class_body};
    use ow_package::testkit::{Export, ints};
    use ow_package::testkit::script::{CPF_OPT, Param};

    fn make_state(t: &mut ScriptToy, owner: i32, name: &str, state_flags: u16) -> i32 {
        let none = t.none;
        let mut a = Asm::new();
        let at = a.here();
        a.stmt().raw(&[0x0C]);
        a.raw(&none).i32(0);
        a.end();
        let label = u16::try_from(at + 1).unwrap();
        let mut payload = ints(&[0]);
        payload.extend_from_slice(&none);
        payload.extend_from_slice(&ints(&[0, 0, 0, 0, 0, 0, 0]));
        payload.extend_from_slice(&ints(&[i32::try_from(a.memory_size()).unwrap(), i32::try_from(a.bytes.len()).unwrap()]));
        payload.extend_from_slice(&a.bytes);
        payload.extend_from_slice(&0u32.to_le_bytes());
        payload.extend_from_slice(&label.to_le_bytes());
        payload.extend_from_slice(&state_flags.to_le_bytes());
        payload.extend_from_slice(&ints(&[0]));
        let mut export = Export::new(t.import("State"), name, payload);
        export.outer = owner;
        t.p.add_export_with(export)
    }

    let pkg = {
        let mut t = ScriptToy::with_imports(&["Class", "Function", "State", "NameProperty", "BoolProperty"]);
        let auto_class = |t: &mut ScriptToy, name: &str, parent: i32, flags: u16| -> i32 {
            let mut body = class_body(&mut t.p, &ClassBodySpec::new(parent, 0, 0));
            body[46..48].copy_from_slice(&flags.to_le_bytes());
            let mut export = Export::new(t.import("Class"), name, body);
            export.super_ = parent;
            t.p.add_export_with(export)
        };
        let object = auto_class(&mut t, "Object", 0, ow_vm::states::STATE_AUTO);
        let mut gs = FunctionSpec::new(NATIVE, "GotoState");
        gs.native = 113;
        t.function(
            object,
            "GotoState",
            &[
                Param { flags: CPF_OPT, ..Param::new("Name", "NewState") },
                Param { flags: CPF_OPT, ..Param::new("Name", "Label") },
                Param { flags: CPF_OPT, ..Param::new("Bool", "bForceEvents") },
                Param { flags: CPF_OPT, ..Param::new("Bool", "bKeepStack") },
            ],
            None,
            &[],
            &gs,
            |_| None,
        );
        // Class with an auto state (`Idle`, STATE_AUTO = 2) and a non-auto state (`Busy`, 0).
        let with_auto = auto_class(&mut t, "WithAuto", object, 0);
        make_state(&mut t, with_auto, "Idle", ow_vm::states::STATE_AUTO);
        make_state(&mut t, with_auto, "Busy", 0);
        // Class flagged auto on itself (no auto state -> GotoState('Auto') transitions to None).
        let no_auto = auto_class(&mut t, "NoAuto", object, ow_vm::states::STATE_AUTO);
        make_state(&mut t, no_auto, "Busy", 0);
        t.build()
    };

    let dir = std::env::temp_dir().join(format!("ow-ai-auto-state-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let defs = ow_defs::DefStore::from_synthetic(
        &dir,
        &[("Core.upk", &pkg)],
        ow_defs::identity::IdentityPolicy::FirstInScanOrder,
        ParityMode::Off,
    )
    .unwrap();
    let mut vm = Vm::new(
        ow_object::heap::ObjectSpace::new(),
        defs,
        Rc::new(ow_attr::AttributeSystem::new_empty()),
        ParityMode::Off,
    );
    ow_vm::natives_core::register(&mut vm).unwrap();

    let goto_f = vm.find_function("Core.Object.GotoState").unwrap();
    let with_auto_c = vm.find_class("Core.WithAuto").unwrap();
    let no_auto_c = vm.find_class("Core.NoAuto").unwrap();
    let a1 = vm.instantiate(with_auto_c, "ActWithAuto").unwrap();
    let a2 = vm.instantiate(no_auto_c, "ActNoAuto").unwrap();
    let busy = Value::Name(vm.space.names.intern("Busy"));
    vm.call(goto_f, Some(a1), vec![busy.clone()]).unwrap();
    vm.call(goto_f, Some(a2), vec![busy]).unwrap();
    assert_eq!(vm.space.heap.get(a1).unwrap().state.map(|n| vm.space.names.text(n).into_owned()), Some("Busy".into()));
    assert_eq!(vm.space.heap.get(a2).unwrap().state.map(|n| vm.space.names.text(n).into_owned()), Some("Busy".into()));

    goto_state_auto(&mut vm, a1).unwrap();
    goto_state_auto(&mut vm, a2).unwrap();
    assert_eq!(vm.space.heap.get(a1).unwrap().state.map(|n| vm.space.names.text(n).into_owned()), Some("Idle".into()));
    assert_eq!(vm.space.heap.get(a2).unwrap().state, None);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Section 6.2 & preflight: `StopState` skips clearing `bInAtomicSection` and `GotoState('Auto')` when `Owner` is
/// `bDeleteMe`; `array_dim != 1` scalar property is rejected by preflight without writes.
#[test]
fn stop_state_respects_owner_delete_me_and_preflight_rejects_non_scalar_array_dim() {
    let mut w = world(ParityMode::Off);
    let mut h = host(&w.e, 1.0);
    // Add Owner + bDeleteMe on mind/component to test StopState's live-owner guard.
    let vm = &mut w.e.vm;
    let owner_cls = class(vm, "Toy.DelOwner", w.e.object, &[("bDeleteMe", PropKind::Bool)]);
    let owner = make(vm, owner_cls, "DeletedOwner");
    set(vm, owner, "bDeleteMe", Value::Bool(true)).unwrap();
    assert!(!owner_is_live(vm, owner).unwrap(), "bDeleteMe owner is not live");

    // Non-scalar array_dim == 2 for bInitialized is refused cleanly by preflight.
    let mut arr_bool = decl(vm, "bInitialized", PropKind::Bool);
    arr_bool.array_dim = 2;
    let atomic_d = decl(vm, "bInAtomicSection", PropKind::Bool);
    let bad_cls = vm.space.classes.define("Toy.ArrayDimAction", Some(w.e.object), vec![
        arr_bool,
        atomic_d,
    ]).unwrap();
    let bad_action = make(vm, bad_cls, "BadAction");
    let f = w.e.vm.find_function(READ_AS_ANALYST[0]).unwrap();
    let err = w.e.vm.call(f, Some(bad_action), vec![]).unwrap_err();
    assert!(matches!(err, VmError::Script { .. }), "array_dim != 1 refused: {err:?}");
    let _ = (&mut h, &mut w);
}

#[test]
fn actions_pack_register_in_off_has_zero_native_shadows_and_residency_is_on_deref() {
    let mut e = env(ParityMode::Off);
    let vm = &mut e.vm;
    let w_cls = vm.find_class("WillowGame.WillowAIComponent").unwrap();
    let obj_k = PropKind::Object { class: e.object };
    let hold_p = decl(vm, "HoldName", PropKind::Name);
    let tag_p = decl(vm, "Tag", obj_k);
    declare(vm, w_cls, WILLOW_BASE_KIND[0], vec![hold_p.clone(), tag_p.clone()], None);
    declare(vm, w_cls, WILLOW_BASE_KIND[1], vec![hold_p, tag_p], None);
    declare(vm, w_cls, WILLOW_BASE_KIND[2], vec![], Some(PropKind::Bool));
    vm.audit_native_shadows();
    Pack.register(vm).unwrap();
    assert!(
        vm.native_shadows().is_empty(),
        "actions::Pack::register must incur zero self-shadows: {:?}",
        vm.native_shadows()
    );

    // Non-WillowMind slotless Owner on WillowAIComponent.OnHold is never dereferenced and returns false cleanly.
    let core_obj = vm.find_class("Core.Object").unwrap();
    let o_core = PropKind::Object { class: core_obj };
    let (hn, tg) = (decl(vm, "HoldName", PropKind::Name), decl(vm, "Tag", o_core.clone()));
    let hold_struct = vm.space.classes.define_struct("WillowGame.AIComponent.AIHoldData", None, vec![hn, tg]).unwrap();
    let full_comp = class(vm, "WillowGame.WillowAIResidencyTestComp", w_cls, &[
        ("Owner", o_core.clone()),
        ("Holds", PropKind::Array(Box::new(PropKind::Struct(hold_struct)))),
        ("CurrentTarget", o_core),
    ]);
    let non_mind_cls = class(vm, "Toy.NonMindOwner", e.object, &[("Dummy", PropKind::Bool)]);
    let lazy_owner = vm
        .space
        .alloc_stand_in(non_mind_cls, "LazyOwner", ow_object::heap::Origin::Default { class: non_mind_cls })
        .unwrap();
    let comp = make(vm, full_comp, "WComp");
    set(vm, comp, "Owner", Value::Object(Some(lazy_owner))).unwrap();
    let on_hold_f = vm.find_function(WILLOW_BASE_KIND[2]).unwrap();
    assert_eq!(vm.call(on_hold_f, Some(comp), vec![]).unwrap().ret, Value::Bool(false));
}

#[test]
fn goto_state_auto_tolerates_missing_core_package_and_propagates_corrupt_core_package() {
    let dir = std::env::temp_dir().join(format!(
        "ow_ai_goto_state_auto_{}_{}",
        std::process::id(),
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();

    let make_vm = |root: &std::path::Path| {
        Vm::new(
            ow_object::heap::ObjectSpace::new(),
            ow_defs::DefStore::new(
                ow_package::store::PackageStore::open(root.to_path_buf()).unwrap(),
                ow_defs::identity::IdentityPolicy::default(),
                ParityMode::Off,
            ),
            Rc::new(ow_attr::registry::AttributeSystem::new_empty()),
            ParityMode::Off,
        )
    };

    // 1. Minimal toy directory omitting Core.upk: falls back cleanly without PackageNotFound error.
    let mut vm = make_vm(&dir);
    let root = vm.space.classes.define("Core.Object", None, vec![]).unwrap();
    let act_cls = vm.space.classes.define("Toy.ToyAction", Some(root), vec![]).unwrap();
    let action = make(&mut vm, act_cls, "Action_0");
    let fake_state = vm.space.names.intern("Working");
    vm.space.heap.get_mut(action).unwrap().state = Some(fake_state);
    goto_state_auto(&mut vm, action).unwrap();
    assert_eq!(vm.space.heap.get(action).unwrap().state, None);

    // 2. Corrupt Core.upk in the directory: real package load error is propagated.
    std::fs::write(dir.join("Core.upk"), b"NOT_A_VALID_UPK").unwrap();
    let mut vm_corrupt = make_vm(&dir);
    let root2 = vm_corrupt.space.classes.define("Core.Object", None, vec![]).unwrap();
    let act_cls2 = vm_corrupt.space.classes.define("Toy.ToyAction", Some(root2), vec![]).unwrap();
    let action2 = make(&mut vm_corrupt, act_cls2, "Action_1");
    let err = goto_state_auto(&mut vm_corrupt, action2).unwrap_err();
    assert!(matches!(err, VmError::Script { .. }), "corrupt Core.upk must propagate error, got {err:?}");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn pre_sol_check_call_preflights_hold_set_look_at_target_and_activate_event_write_free() {
    let mut e = env(ParityMode::Off);
    let vm = &mut e.vm;
    let w_cls = vm.find_class("WillowGame.WillowAIComponent").unwrap();
    let o_core = PropKind::Object { class: e.object };
    let hold_p = decl(vm, "HoldName", PropKind::Name);
    let tag_p = decl(vm, "Tag", o_core.clone());
    declare(vm, w_cls, WILLOW_BASE_KIND[0], vec![hold_p, tag_p], None);
    Pack.register(vm).unwrap();
    let vec_fields = vec![
        decl(vm, "X", PropKind::Float),
        decl(vm, "Y", PropKind::Float),
        decl(vm, "Z", PropKind::Float),
    ];
    let vec_s = vm
        .space
        .classes
        .define_struct("Core.Object.Vector", None, vec_fields)
        .unwrap();
    let (hn, tg) = (decl(vm, "HoldName", PropKind::Name), decl(vm, "Tag", o_core.clone()));
    let hold_struct = vm.space.classes.define_struct("WillowGame.AIComponent.AIHoldData", None, vec![hn, tg]).unwrap();
    let pawn_cls = class(
        vm,
        "Toy.HoldPreflightPawn",
        e.object,
        &[("bHardAttach", PropKind::Bool), ("Base", o_core.clone())],
    );
    let base_mind = vm.space.classes.by_path("WillowGame.WillowMind").unwrap();
    let mind_cls = class(vm, "Toy.HoldPreflightMind", base_mind, &[("MyWillowPawn", o_core.clone())]);
    let comp_cls = class(
        vm,
        "WillowGame.WillowHoldPreflightComp",
        w_cls,
        &[
            ("Owner", o_core.clone()),
            ("Holds", PropKind::Array(Box::new(PropKind::Struct(hold_struct)))),
            ("CurrentTarget", o_core.clone()),
        ],
    );
    let p_target = decl(vm, "NewTarget", o_core.clone()).with_flags(PropertyDecl::PARAM);
    let p_off = decl(vm, "NewOffset", PropKind::Struct(vec_s)).with_flags(PropertyDecl::PARAM);
    let look_f = vm
        .declare_function(
            FunctionDecl::native(
                ObjectPath::parse("WillowGame.WillowPawn.SetLookAtTarget").unwrap(),
                "WillowGame.WillowPawn.SetLookAtTarget",
            )
            .with_owner(pawn_cls)
            .with_params(vec![p_target, p_off]),
        )
        .unwrap();
    // Intentionally leave SetLookAtTarget unbound: Vm::check_call must reject BEFORE Holds is mutated.
    vm.declare_method(pawn_cls, "SetLookAtTarget", None, look_f).unwrap();

    let pawn = make(vm, pawn_cls, "Pawn0");
    let mind = make(vm, mind_cls, "Mind0");
    set(vm, mind, "MyWillowPawn", Value::Object(Some(pawn))).unwrap();
    let comp = make(vm, comp_cls, "Comp0");
    set(vm, comp, "Owner", Value::Object(Some(mind))).unwrap();
    let tag = make(vm, e.object, "Tag0");
    let hold_name = vm.space.names.intern("Cutscene");
    let hold_f = vm.find_function(WILLOW_BASE_KIND[0]).unwrap();

    let before = vm.space.heap.committed_writes();
    let err = vm
        .call(hold_f, Some(comp), vec![Value::Name(hold_name), Value::Object(Some(tag))])
        .unwrap_err();
    assert!(matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotPorted), "{err:?}");
    assert_eq!(vm.space.heap.committed_writes(), before, "unbound SetLookAtTarget must refuse before mutating Holds");
}

#[test]
fn off_on_hold_refuses_direct_and_inherited_skipped_holds_write_free() {
    use ow_defs::DefStore;
    use ow_defs::identity::IdentityPolicy;
    use ow_package::testkit::Export;
    use ow_package::testkit::reflect::{toy_array_of, toy_struct};
    use ow_package::testkit::script::{FunctionSpec, ScriptToy};

    let mut t = ScriptToy::with_imports(&[
        "Class",
        "Function",
        "ScriptStruct",
        "IntProperty",
        "BoolProperty",
        "NameProperty",
        "ObjectProperty",
        "ArrayProperty",
        "StructProperty",
    ]);
    let object = t.class("Object", 0);
    let comp_cls = t.class("WillowAIComponent", object);
    let hold_struct = toy_struct(&mut t, comp_cls, "HoldEntry", None);
    t.prop("Name", hold_struct, "HoldName", 0, 0);
    t.prop("Object", hold_struct, "Tag", 0, object);
    t.prop("Object", comp_cls, "Owner", 0, object);
    toy_array_of(&mut t, comp_cls, "Holds", "Struct", hold_struct);
    t.function(
        comp_cls,
        "OnHold",
        &[],
        Some(("Bool", 0)),
        &[],
        &FunctionSpec::new(0x400 | 0x20000, "OnHold"),
        |_| None,
    );

    let mut skip_body = 0i32.to_le_bytes().to_vec();
    skip_body.extend(t.p.int_tag("Holds", 1));
    skip_body.extend_from_slice(&t.none);
    let skip_idx = t
        .p
        .add_export_with(Export::new(comp_cls, "SkippedComp", skip_body));

    let mut child_body = 0i32.to_le_bytes().to_vec();
    child_body.extend_from_slice(&t.none);
    let mut child_exp = Export::new(comp_cls, "ChildSkippedComp", child_body);
    child_exp.archetype = skip_idx;
    t.p.add_export_with(child_exp);

    let pkg = t.build();
    let dir = std::env::temp_dir().join(format!("ow_ai_skip_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let defs = DefStore::from_synthetic(
        &dir,
        &[("WillowGame.upk", pkg.as_slice())],
        IdentityPolicy::FirstInScanOrder,
        ParityMode::Off,
    )
    .unwrap();
    let mut vm = Vm::new(
        ow_object::heap::ObjectSpace::new(),
        defs,
        Rc::new(ow_attr::AttributeSystem::new_empty()),
        ParityMode::Off,
    );
    Pack.register(&mut vm).unwrap();
    let on_hold_f = vm.find_function(WILLOW_BASE_KIND[2]).unwrap();
    let direct = vm
        .defs
        .find(&mut vm.space, &ObjectPath::parse("WillowGame.SkippedComp").unwrap())
        .unwrap()
        .unwrap();
    let child = vm
        .defs
        .find(&mut vm.space, &ObjectPath::parse("WillowGame.ChildSkippedComp").unwrap())
        .unwrap()
        .unwrap();

    for comp in [direct, child] {
        let before = marks(&vm);
        let err = vm.call(on_hold_f, Some(comp), vec![]).unwrap_err();
        assert!(
            matches!(&err, VmError::NotYet(n) if n.missing == Missing::NotRead && n.what.contains("skipped property Holds")),
            "expected NotRead for skipped Holds, got {err:?}"
        );
        assert_eq!(marks(&vm), before, "skipped Holds refusal must be write-free and load-free");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Hydrogen r1 (High #1a): in `ParityMode::Off`, `StopState` (`VmTree::stop`) snapshots `marks(vm)` before
/// `sync_current_state_dummy(..., 0)`, `Stop()`, and the `bInAtomicSection = false` write, so any subsequent
/// `NotYet` refusal (from `Stop()` or `goto_state_auto`) carries `after_partial_writes`.
#[test]
fn stop_state_post_write_not_yet_carries_after_partial_writes() {
    // 1. Stop() raises NotYet after CurrentState.Dummy = 0 was written.
    let mut w = world(ParityMode::Off);
    let mut h = host(&w.e, 1.0);
    {
        let vm = &mut w.e.vm;
        let dummy = decl(vm, "Dummy", PropKind::Int);
        let pointer = vm.space.classes.define_struct("Toy.ToyObject.StopPtr", None, vec![dummy]).unwrap();
        let base_comp = vm.find_class("WillowGame.WillowAIComponent").unwrap();
        let comp_cls = class(vm, "Toy.StopStateComp", base_comp, &[("CurrentState", PropKind::Struct(pointer))]);
        let comp = make(vm, comp_cls, "StopComp_0");
        set(vm, comp, "UpdateRate", Value::Float(0.2)).unwrap();
        set(vm, comp, "AIDef", Value::Object(Some(w.e.aidef))).unwrap();
        set(vm, comp, "TargetingDef", Value::Object(Some(w.e.targeting))).unwrap();
        set(vm, w.e.mind, "AIComponent", Value::Object(Some(comp))).unwrap();
        w.e.component = comp;
    }
    brain_at(&mut w, &mut h, 0.25).unwrap();
    assert_eq!(brain(&w.e.vm, w.e.mind).unwrap().tree.current, Some(2));
    let cur_state = get(&mut w.e.vm, w.e.component, "CurrentState").unwrap().unwrap();
    assert_eq!(field(&w.e.vm, &cur_state, "Dummy"), Some(Value::Int(1)));

    w.script.borrow_mut().patrol_done = true;
    w.script.borrow_mut().stop_not_yet = true;
    let err = brain_at(&mut w, &mut h, 0.3125).unwrap_err();
    match &err {
        VmError::NotYet(n) => {
            assert_eq!(n.missing, Missing::NotPorted);
            assert!(
                n.what.starts_with("stopped after partial writes: "),
                "Stop() NotYet after CurrentState.Dummy=0 write must carry after_partial_writes: {}",
                n.what
            );
        }
        other => panic!("expected NotYet after partial writes, got {other:?}"),
    }
    assert_eq!(brain(&w.e.vm, w.e.mind).unwrap().tree.current, Some(2));
    let restored = get(&mut w.e.vm, w.e.component, "CurrentState").unwrap().unwrap();
    assert_eq!(field(&w.e.vm, &restored, "Dummy"), Some(Value::Int(1)));

    // 2. goto_state_auto raises NotYet after Stop() and bInAtomicSection = false write.
    let mut w2 = world(ParityMode::Off);
    let mut h2 = host(&w2.e, 1.0);
    {
        let vm = &mut w2.e.vm;
        let core_obj = vm.find_class("Core.Object").unwrap();
        let gs_params = vec![
            decl(vm, "NewState", PropKind::Name).with_flags(PropertyDecl::OPTIONAL),
            decl(vm, "Label", PropKind::Name).with_flags(PropertyDecl::OPTIONAL),
            decl(vm, "bForceEvents", PropKind::Bool).with_flags(PropertyDecl::OPTIONAL),
            decl(vm, "bKeepStack", PropKind::Bool).with_flags(PropertyDecl::OPTIONAL),
        ];
        let gs = declare(vm, core_obj, "Core.Object.GotoState", gs_params, None);
        vm.register_native_for(
            gs,
            Rc::new(|_| Err(NotYet::not_read("invented GotoState NotYet", RECORD_HOLDS_AND_MOVEMENT).into())),
        )
        .unwrap();
    }
    brain_at(&mut w2, &mut h2, 0.25).unwrap();
    let patrol = brain(&w2.e.vm, w2.e.mind).unwrap().actions[2].unwrap();
    set(&mut w2.e.vm, patrol, "bInAtomicSection", Value::Bool(true)).unwrap();
    w2.script.borrow_mut().patrol_done = true;
    let err2 = brain_at(&mut w2, &mut h2, 0.3125).unwrap_err();
    match &err2 {
        VmError::NotYet(n) => {
            assert_eq!(n.missing, Missing::NotRead);
            assert!(
                n.what.starts_with("stopped after partial writes: "),
                "goto_state_auto NotYet after bInAtomicSection=false must carry after_partial_writes: {}",
                n.what
            );
        }
        other => panic!("expected NotYet after partial writes, got {other:?}"),
    }
    assert_eq!(get(&mut w2.e.vm, patrol, "bInAtomicSection").unwrap(), Some(Value::Bool(false)));
}

/// Hydrogen r1 (High #1b): `preflight_aidef_for_init` inspects `tdef.TargetingDef` (refusing skipped
/// `TargetingDef` write-free in preflight), and post-write `NotYet` refusals in `init_ai` (including skipped
/// `TargetingDef` returned by `GetAIDefinition` and trailing forced `state_update` refusals) carry
/// `after_partial_writes`.
#[test]
fn init_ai_preflights_skipped_targeting_def_write_free_and_marks_post_write_refusals() {
    use ow_defs::DefStore;
    use ow_defs::identity::IdentityPolicy;
    use ow_package::testkit::Export;
    use ow_package::testkit::reflect::{toy_array_of, toy_struct};
    use ow_package::testkit::script::ScriptToy;

    let mut t = ScriptToy::with_imports(&[
        "Class",
        "ScriptStruct",
        "IntProperty",
        "BoolProperty",
        "ObjectProperty",
        "ArrayProperty",
        "StructProperty",
    ]);
    let object = t.class("Object", 0);
    let node_struct = toy_struct(&mut t, object, "InitNode", None);
    t.prop("Object", node_struct, "Action", 0, object);
    let aidef_cls = t.class("AIDefinition", object);
    t.prop("Object", aidef_cls, "TargetingDef", 0, object);
    toy_array_of(&mut t, aidef_cls, "NodeList", "Struct", node_struct);

    // Direct skipped TargetingDef (written as IntProperty instead of ObjectProperty).
    let mut skip_body = 0i32.to_le_bytes().to_vec();
    skip_body.extend(t.p.int_tag("TargetingDef", 1));
    skip_body.extend_from_slice(&t.none);
    let skip_idx = t.p.add_export_with(Export::new(aidef_cls, "SkippedTargetingDef", skip_body));

    // Inherited skipped TargetingDef via archetype chain.
    let mut child_body = 0i32.to_le_bytes().to_vec();
    child_body.extend_from_slice(&t.none);
    let mut child_exp = Export::new(aidef_cls, "ChildSkippedTargetingDef", child_body);
    child_exp.archetype = skip_idx;
    t.p.add_export_with(child_exp);

    let pkg = t.build();
    let dir = std::env::temp_dir().join(format!("ow_ai_init_skip_tdef_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let defs = DefStore::from_synthetic(
        &dir,
        &[("WillowGame.upk", pkg.as_slice())],
        IdentityPolicy::FirstInScanOrder,
        ParityMode::Off,
    )
    .unwrap();
    let mut vm = Vm::new(
        ow_object::heap::ObjectSpace::new(),
        defs,
        Rc::new(ow_attr::AttributeSystem::new_empty()),
        ParityMode::Off,
    );
    let root = vm.find_class("WillowGame.Object").unwrap();
    let o_root = PropKind::Object { class: root };
    let ai_cls = class(&mut vm, "Toy.PreflightAI", root, &[("Pawn", o_root.clone()), ("AIComponent", o_root.clone())]);
    let comp_cls = class(
        &mut vm,
        "GearboxFramework.AIComponent",
        root,
        &[
            ("bInitialized", PropKind::Bool),
            ("AI", o_root.clone()),
            ("AIDef", o_root.clone()),
            ("TargetingDef", o_root.clone()),
        ],
    );
    let direct_def = vm
        .defs
        .find(&mut vm.space, &ObjectPath::parse("WillowGame.SkippedTargetingDef").unwrap())
        .unwrap()
        .unwrap();
    let child_def = vm
        .defs
        .find(&mut vm.space, &ObjectPath::parse("WillowGame.ChildSkippedTargetingDef").unwrap())
        .unwrap()
        .unwrap();

    // 1. Write-free preflight refusal when template_def is known up front (direct + inherited skip).
    for skipped in [direct_def, child_def] {
        let ai = make(&mut vm, ai_cls, "AI_Pre");
        let comp = make(&mut vm, comp_cls, "Comp_Pre");
        set(&mut vm, ai, "AIComponent", Value::Object(Some(comp))).unwrap();
        set(&mut vm, comp, "AI", Value::Object(Some(ai))).unwrap();
        set(&mut vm, comp, "AIDef", Value::Object(Some(skipped))).unwrap();
        let before = marks(&vm);
        let err = init_ai(&mut vm, comp).unwrap_err();
        match &err {
            VmError::NotYet(n) => {
                assert_eq!(n.missing, Missing::NotRead);
                assert!(n.what.contains("skipped property TargetingDef"), "{}", n.what);
                assert!(
                    !n.what.starts_with("stopped after partial writes: "),
                    "preflight refusal must be write-free: {}",
                    n.what
                );
            }
            other => panic!("expected write-free NotRead, got {other:?}"),
        }
        assert_eq!(marks(&vm), before, "preflight must not commit any write or load");
        assert_eq!(get(&mut vm, comp, "bInitialized").unwrap(), Some(Value::Bool(false)));
    }

    // 2. Post-write refusal when GetAIDefinition() returns the skipped-TargetingDef AIDef after bInitialized=true.
    let get_def_ai_cls = class(
        &mut vm,
        "Toy.GetDefAI",
        ai_cls,
        &[],
    );
    let get_def_f = declare(&mut vm, get_def_ai_cls, "Toy.GetDefAI.GetAIDefinition", vec![], Some(o_root.clone()));
    vm.register_native_for(get_def_f, Rc::new(move |_| Ok(Value::Object(Some(direct_def))))).unwrap();
    let ai_post = make(&mut vm, get_def_ai_cls, "AI_Post");
    let comp_post = make(&mut vm, comp_cls, "Comp_Post");
    set(&mut vm, ai_post, "AIComponent", Value::Object(Some(comp_post))).unwrap();
    set(&mut vm, comp_post, "AI", Value::Object(Some(ai_post))).unwrap();
    let err_post = init_ai(&mut vm, comp_post).unwrap_err();
    match &err_post {
        VmError::NotYet(n) => {
            assert_eq!(n.missing, Missing::NotRead);
            assert!(
                n.what.starts_with("stopped after partial writes: "),
                "post-write GetAIDefinition refusal must carry after_partial_writes: {}",
                n.what
            );
            assert!(n.what.contains("skipped property TargetingDef"), "{}", n.what);
        }
        other => panic!("expected post-write NotRead, got {other:?}"),
    }
    assert_eq!(get(&mut vm, comp_post, "bInitialized").unwrap(), Some(Value::Bool(true)));
    let _ = std::fs::remove_dir_all(&dir);

    // 3. Post-write refusal from trailing forced state_update (node with Resource -> NotRead) carries after_partial_writes.
    let mut w = world(ParityMode::Off);
    let vm = &mut w.e.vm;
    let core_obj = vm.find_class("Core.Object").unwrap();
    let o_core = PropKind::Object { class: core_obj };
    let base_comp = vm.find_class("GearboxFramework.AIComponent").unwrap_or_else(|_| {
        class(vm, "GearboxFramework.AIComponent", w.e.object, &[])
    });
    let comp_cls2 = class(
        vm,
        "Toy.ResourceInitComp",
        base_comp,
        &[
            ("bInitialized", PropKind::Bool),
            ("AI", PropKind::Interface { class: core_obj }),
            ("AIDef", o_core.clone()),
            ("TargetingDef", o_core.clone()),
        ],
    );
    let comp2 = make(vm, comp_cls2, "ResComp");
    let res_obj = make(vm, w.e.object, "ToyResource");
    let mut nodes = array(vm, w.e.aidef, "NodeList").unwrap();
    set_field(vm, &mut nodes[0], "Resource", Value::Object(Some(res_obj)));
    set(vm, w.e.aidef, "NodeList", Value::Array(Rc::new(nodes))).unwrap();
    set(vm, comp2, "AI", Value::Interface(Some(w.e.mind))).unwrap();
    set(vm, comp2, "AIDef", Value::Object(Some(w.e.aidef))).unwrap();
    set(vm, w.e.mind, "AIComponent", Value::Object(Some(comp2))).unwrap();
    let err_res = init_ai(vm, comp2).unwrap_err();
    match &err_res {
        VmError::NotYet(n) => {
            assert_eq!(n.missing, Missing::NotRead);
            assert!(
                n.what.starts_with("stopped after partial writes: "),
                "trailing forced state_update refusal must carry after_partial_writes: {}",
                n.what
            );
            assert!(n.what.contains("Resource"), "{}", n.what);
        }
        other => panic!("expected post-write NotRead from trailing forced state_update, got {other:?}"),
    }
}

/// Hydrogen r1 (High #2): `InitAI` (dispatched via script native `WillowAIComponent.InitAI` sharing `Brains` with
/// `tick_brain`) registers the `Brain`, runs the trailing forced periodic state update (`bForce = true`, even when
/// `now < UpdateRate`), and a subsequent `tick_brain` does NOT double-clone `AIDef` or double-call `Action.Init()`;
/// additionally, if `InitAI` ran before `Pawn` was bound (so `Brains` does not yet hold `mind`), `tick_brain` adopts
/// the already-initialized `AIComponent` cleanly without double-cloning or double-`Init()`ing.
#[test]
fn init_ai_runs_forced_state_update_and_tick_brain_does_not_double_clone_or_init() {
    // Part 1: WillowAIComponent.InitAI via script native dispatch -> forced state update + subsequent tick_brain.
    let mut w = world(ParityMode::Off);
    let (init_ai_f, comp, template_def) = {
        let vm = &mut w.e.vm;
        let core_obj = vm.find_class("Core.Object").unwrap();
        let o_core = PropKind::Object { class: core_obj };
        let wi_cls = class(vm, "Engine.WorldInfo", w.e.object, &[("Game", o_core.clone())]);
        let game_cls = class(vm, "WillowGame.WillowGameInfo", w.e.object, &[]);
        let dummy = decl(vm, "Dummy", PropKind::Int);
        let ptr_struct = vm.space.classes.define_struct("Toy.ToyObject.InitStatePtr", None, vec![dummy]).unwrap();
        let (hn, tg) = (decl(vm, "HoldName", PropKind::Name), decl(vm, "Tag", o_core.clone()));
        let hold_struct =
            vm.space.classes.define_struct("WillowGame.AIComponent.InitAIHoldData", None, vec![hn, tg]).unwrap();
        let base_pawn = vm.find_class("Engine.Pawn").unwrap();
        let hard_pawn_cls = class(vm, "Toy.InitAIPawn", base_pawn, &[("bHardAttach", PropKind::Bool)]);
        let hard_pawn = make(vm, hard_pawn_cls, "InitBeast_0");
        set(vm, hard_pawn, "Controller", Value::Object(Some(w.e.mind))).unwrap();
        let alleg = get(vm, w.e.ai, "Allegiance").unwrap().unwrap();
        let cyl = get(vm, w.e.ai, "CylinderComponent").unwrap().unwrap();
        set(vm, hard_pawn, "Allegiance", alleg).unwrap();
        set(vm, hard_pawn, "CylinderComponent", cyl).unwrap();
        set(vm, w.e.mind, "Pawn", Value::Object(Some(hard_pawn))).unwrap();
        set(vm, w.e.mind, "MyWillowPawn", Value::Object(Some(hard_pawn))).unwrap();
        w.e.ai = hard_pawn;
        let base_willow_comp = vm.find_class("WillowGame.WillowAIComponent").unwrap();
        let full_comp_cls = class(
            vm,
            "Toy.FullInitWillowComp",
            base_willow_comp,
            &[
                ("bInitialized", PropKind::Bool),
                ("AI", PropKind::Interface { class: core_obj }),
                ("Owner", o_core.clone()),
                ("CurrentState", PropKind::Struct(ptr_struct)),
                ("Holds", PropKind::Array(Box::new(PropKind::Struct(hold_struct)))),
                ("MyBlackboard", o_core.clone()),
            ],
        );
        let init_ai_f = declare(vm, base_willow_comp, INIT_AI_PATHS[1], vec![], None);
        Pack.register(vm).unwrap();

        let wi = make(vm, wi_cls, "WI_0");
        let game = make(vm, game_cls, "Game_0");
        set(vm, wi, "Game", Value::Object(Some(game))).unwrap();
        set(vm, w.e.mind, "WorldInfo", Value::Object(Some(wi))).unwrap();

        let comp = make(vm, full_comp_cls, "FullComp_0");
        set(vm, comp, "UpdateRate", Value::Float(0.2)).unwrap();
        set(vm, comp, "AI", Value::Interface(Some(w.e.mind))).unwrap();
        set(vm, comp, "Owner", Value::Object(Some(w.e.mind))).unwrap();
        set(vm, comp, "AIDef", Value::Object(Some(w.e.aidef))).unwrap();
        set(vm, comp, "TargetingDef", Value::Object(Some(w.e.targeting))).unwrap();
        set(vm, w.e.mind, "AIComponent", Value::Object(Some(comp))).unwrap();
        w.e.component = comp;
        (init_ai_f, comp, w.e.aidef)
    };
    let mut h = host(&w.e, 1.0);

    // Clock is at t = 0.0 (< UpdateRate 0.2): forced state update (bForce = true) MUST still run.
    assert_eq!(w.e.vm.clock.time_seconds(), 0.0);
    w.e.vm.call(init_ai_f, Some(comp), vec![]).unwrap();

    assert_eq!(get(&mut w.e.vm, comp, "bInitialized").unwrap(), Some(Value::Bool(true)));
    let cloned_def = object(&mut w.e.vm, comp, "AIDef").unwrap().unwrap();
    assert_ne!(cloned_def, template_def, "InitAI cloned AIDef");
    assert_eq!(
        *w.script.borrow().log,
        ["Init Attack", "Init Patrol", "Start Patrol"],
        "InitAI must Init() actions and immediately run the forced state update starting Patrol"
    );
    let b_after_init = brain(&w.e.vm, w.e.mind).expect("InitAI registered Brain in shared Brains service");
    assert_eq!(b_after_init.tree.current, Some(2), "forced state update started Patrol");
    let patrol = b_after_init.actions[2].unwrap();
    let attack = b_after_init.actions[1].unwrap();
    assert_eq!(call(&mut w, 3, patrol, vec![]).unwrap(), Value::Bool(true), "Patrol IsRunning after InitAI");
    assert_eq!(call(&mut w, 3, attack, vec![]).unwrap(), Value::Bool(false), "Attack not running after InitAI");
    let cur_state = get(&mut w.e.vm, comp, "CurrentState").unwrap().unwrap();
    assert_eq!(field(&w.e.vm, &cur_state, "Dummy"), Some(Value::Int(1)));

    // Subsequent tick_brain (before and after UpdateRate) must reuse the registered Brain without double-cloning or double-Init().
    let r1 = brain_at(&mut w, &mut h, 0.05).unwrap();
    assert!(!r1.built, "tick_brain must reuse Brain registered by InitAI");
    let r2 = brain_at(&mut w, &mut h, 0.25).unwrap();
    assert!(!r2.built);

    assert_eq!(object(&mut w.e.vm, comp, "AIDef").unwrap(), Some(cloned_def), "AIDef must not be double-cloned");
    let b_after_tick = brain(&w.e.vm, w.e.mind).unwrap();
    assert_eq!(b_after_tick.actions, b_after_init.actions, "Actions must not be double-cloned");
    let log = w.script.borrow().log.clone();
    assert_eq!(log.iter().filter(|l| *l == "Init Attack").count(), 1, "Attack.Init called once: {log:?}");
    assert_eq!(log.iter().filter(|l| *l == "Init Patrol").count(), 1, "Patrol.Init called once: {log:?}");
    assert!(log.iter().any(|l| l == "Update Patrol"), "Patrol ticked cleanly: {log:?}");

    // Part 2: Adoption path — InitAI runs before Pawn is bound (Brains has no entry yet), then Pawn is bound
    // and tick_brain adopts the already-initialized AIComponent without double-cloning or double-Init().
    let mut w2 = world(ParityMode::Off);
    let mut h2 = host(&w2.e, 1.0);
    let (comp2, template_def2, saved_pawn) = {
        let vm = &mut w2.e.vm;
        let core_obj = vm.find_class("Core.Object").unwrap();
        let o_core = PropKind::Object { class: core_obj };
        let base_comp = class(vm, "GearboxFramework.AIComponent", w2.e.object, &[]);
        let comp_cls = class(
            vm,
            "Toy.AdoptBaseComp",
            base_comp,
            &[
                ("bInitialized", PropKind::Bool),
                ("AI", PropKind::Interface { class: core_obj }),
                ("AIDef", o_core.clone()),
                ("TargetingDef", o_core.clone()),
                ("UpdateRate", PropKind::Float),
                ("CurrentTarget", o_core.clone()),
                ("ScriptedTarget", o_core.clone()),
                ("Holds", PropKind::Array(Box::new(o_core.clone()))),
                ("LastStateUpdateTime", PropKind::Float),
                ("LastTargetUpdateTime", PropKind::Float),
            ],
        );
        let comp2 = make(vm, comp_cls, "AdoptComp_0");
        set(vm, comp2, "UpdateRate", Value::Float(0.2)).unwrap();
        set(vm, comp2, "AI", Value::Interface(Some(w2.e.mind))).unwrap();
        set(vm, comp2, "AIDef", Value::Object(Some(w2.e.aidef))).unwrap();
        set(vm, comp2, "TargetingDef", Value::Object(Some(w2.e.targeting))).unwrap();
        set(vm, w2.e.mind, "AIComponent", Value::Object(Some(comp2))).unwrap();
        let saved_pawn = w2.e.ai;
        set(vm, w2.e.mind, "Pawn", Value::Object(None)).unwrap();
        w2.e.component = comp2;
        (comp2, w2.e.aidef, saved_pawn)
    };

    assert!(init_ai(&mut w2.e.vm, comp2).unwrap());
    assert!(brain(&w2.e.vm, w2.e.mind).is_none(), "no Brain yet while Pawn is None");
    let cloned_def2 = object(&mut w2.e.vm, comp2, "AIDef").unwrap().unwrap();
    assert_ne!(cloned_def2, template_def2);
    let init_nodes = array(&mut w2.e.vm, cloned_def2, "NodeList").unwrap();
    let init_actions = vec![
        None,
        object_of(field(&w2.e.vm, &init_nodes[1], "Action")),
        object_of(field(&w2.e.vm, &init_nodes[2], "Action")),
    ];
    assert_eq!(*w2.script.borrow().log, ["Init Attack", "Init Patrol"]);

    // Now bind Pawn and tick_brain: must adopt cloned_def2 and init_actions without double-cloning or double-Init().
    set(&mut w2.e.vm, w2.e.mind, "Pawn", Value::Object(Some(saved_pawn))).unwrap();
    let report = brain_at(&mut w2, &mut h2, 0.25).unwrap();
    assert!(report.built, "Brain was adopted on first tick after Pawn bound");
    assert_eq!(object(&mut w2.e.vm, comp2, "AIDef").unwrap(), Some(cloned_def2), "AIDef not double-cloned");
    let adopted = brain(&w2.e.vm, w2.e.mind).unwrap();
    assert_eq!(adopted.actions, init_actions, "Actions not double-cloned");
    assert_eq!(adopted.tree.current, Some(2), "Patrol selected and started on tick");
    let log2 = w2.script.borrow().log.clone();
    assert_eq!(log2.iter().filter(|l| *l == "Init Attack").count(), 1, "Attack.Init not called twice: {log2:?}");
    assert_eq!(log2.iter().filter(|l| *l == "Init Patrol").count(), 1, "Patrol.Init not called twice: {log2:?}");
}
