//! Owner: lane W7-AI (part 3). The movement rules on an invented "Core" package (AGENTS.md rule 9): a `ToyAction`
//! (an `Object`, not an actor, with the action-sequence fields) whose states call the waits, a `ToyHandle`, a
//! `ToyComponent` with target records and a `ToyMind`. The natives are registered by their keys with this module's
//! bodies (the stock paths are checked separately). Every value is invented.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};

use ow_attr::AttributeSystem;
use ow_core::Missing;
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_object::heap::ObjectSpace;
use ow_object::ids::PropAddr;
use ow_package::testkit::reflect::toy_array_of;
use ow_package::testkit::script::{Asm, CPF_OPT, FunctionSpec, Param, ScriptToy};
use ow_package::testkit::{Export, ints};
use ow_vm::api::StubPolicy;

use super::*;
use crate::awareness::Vec3;
use crate::awareness::actions::install_locomotion;

const FUNC_FINAL: u32 = 0x1;
const FUNC_NATIVE: u32 = 0x400;
const FUNC_PUBLIC: u32 = 0x20000;
const NATIVE: u32 = FUNC_NATIVE | FUNC_FINAL | FUNC_PUBLIC;
const OPERATOR: u32 = FUNC_NATIVE | 0x1000 | 0x23000;

/// A quarter second (exact in binary).
const DT: f32 = 0.25;

fn param(kind: &str, name: &str, flags: u64) -> Param {
    Param { flags, ..Param::new(kind, name) }
}

fn native(t: &mut ScriptToy, owner: i32, name: &str, params: &[Param], ret: Option<(&str, i32)>, number: u16) -> i32 {
    let mut s = FunctionSpec::new(NATIVE, name);
    s.native = number;
    t.function(owner, name, params, ret, &[], &s, |_| None).function
}

/// `Trace = Trace $ text`.
fn append(a: &mut Asm, trace: i32, text: &str) {
    let mut constant = vec![0x1F];
    constant.extend_from_slice(text.as_bytes());
    constant.push(0);
    a.stmt().raw(&[0x0F]).instance(trace).native(112, |a| {
        a.instance(trace).raw(&constant);
    });
}

/// `GotoState(name)`.
fn goto(t: &mut ScriptToy, a: &mut Asm, name: &str) {
    let mut constant = vec![0x21];
    constant.extend_from_slice(&t.p.fname(name, 0));
    a.stmt().native(113, |a| {
        a.raw(&constant);
    });
}

/// A float constant.
fn float(a: &mut Asm, v: f32) {
    a.raw(&[0x1E]).raw(&v.to_le_bytes());
}

fn finish(t: &mut ScriptToy, mut a: Asm, labels: &[(&str, u32)]) -> (Asm, u16) {
    let at = a.here();
    a.stmt().raw(&[0x0C]);
    for &(name, offset) in labels {
        let f = t.p.fname(name, 0);
        a.raw(&f).i32(i32::try_from(offset).unwrap());
    }
    let none = t.none;
    a.raw(&none).i32(0);
    a.end();
    (a, u16::try_from(at + 1).unwrap())
}

fn state(t: &mut ScriptToy, owner: i32, name: &str, code: &(Asm, u16)) -> i32 {
    let none = t.none;
    let mut payload = ints(&[0]);
    payload.extend_from_slice(&none);
    payload.extend_from_slice(&ints(&[0, 0, 0, 0, 0, 0, 0]));
    let (a, label) = code;
    payload.extend_from_slice(&ints(&[i32::try_from(a.memory_size()).unwrap(), i32::try_from(a.bytes.len()).unwrap()]));
    payload.extend_from_slice(&a.bytes);
    payload.extend_from_slice(&0u32.to_le_bytes());
    payload.extend_from_slice(&label.to_le_bytes());
    payload.extend_from_slice(&0u16.to_le_bytes());
    payload.extend_from_slice(&ints(&[0]));
    let mut export = Export::new(t.import("State"), name, payload);
    export.outer = owner;
    t.p.add_export_with(export)
}

/// One state of `ToyAction`: Begin: "a"; `call`; "b"; Stop.
fn wait_state(t: &mut ScriptToy, action: i32, trace: i32, name: &str, call: impl FnOnce(&mut Asm)) {
    let mut a = Asm::new();
    let begin = a.here();
    append(&mut a, trace, "a");
    call(a.stmt());
    append(&mut a, trace, "b");
    a.stmt().raw(&[0x08]);
    let code = finish(t, a, &[("Begin", begin)]);
    state(t, action, name, &code);
}

/// The package (module documentation). `ToyAction`'s states: `Sleeping` (Sleep(0.5)), `Uninit` (`Uninit()` clears
/// `bInitialized`), `Path` (WaitForPath), `Follow` (FollowPath), `FinishP` (FinishPath), `Turn` (WaitForPawnToTurn),
/// `Stopping` (WaitForPawnToStop), and `PingA` / `PingB`, which append "x" and go to each other.
fn package() -> Vec<u8> {
    let mut t = ScriptToy::with_imports(&[
        "Class", "Function", "State", "StrProperty", "NameProperty", "FloatProperty", "BoolProperty", "IntProperty",
        "ObjectProperty", "ArrayProperty",
    ]);
    let object = t.class("Object", 0);
    let mut concat = FunctionSpec::new(OPERATOR, "$");
    concat.native = 112;
    t.function(object, "Concat_StrStr", &[param("Str", "A", 0), param("Str", "B", 0)], Some(("Str", 0)), &[], &concat, |_| None);
    native(
        &mut t,
        object,
        "GotoState",
        &[param("Name", "NewState", CPF_OPT), param("Name", "Label", CPF_OPT), param("Bool", "bForceEvents", CPF_OPT), param("Bool", "bKeepStack", CPF_OPT)],
        None,
        113,
    );
    let handle = t.class("ToyHandle", object);
    t.prop("Bool", handle, "bInitialized", 0, 0);
    let mind = t.class("ToyMind", object);
    for name in ["Pawn", "FollowActor", "ScriptedMoveTarget", "ScriptedFocus", "MyWillowPawn", "AIClass"] {
        t.prop("Object", mind, name, 0, object);
    }
    t.prop("Bool", mind, "bScriptedHoldPosition", 0, 0);
    t.prop("Int", mind, "PopulationOpportunityIndex", 0, 0);
    let record = t.class("ToyRecord", object);
    t.prop("Object", record, "Target", 0, object);
    let component = t.class("ToyComponent", object);
    t.prop("Object", component, "CurrentTarget", 0, object);
    native(&mut t, component, "GetTargetRecord", &[param("Bool", "bParent", CPF_OPT)], Some(("Object", object)), 0);
    native(&mut t, component, "GetTargetRecordFor", &[Param { type_ref: object, ..param("Object", "A", 0) }, param("Bool", "bParent", CPF_OPT)], Some(("Object", object)), 0);
    toy_array_of(&mut t, component, "Targets", "Object", object);
    for name in ["IsTooFarFromHome", "IsInScriptedMovement", "ShouldLookAtPlayer"] {
        native(&mut t, mind, name, &[], Some(("Bool", 0)), 0);
    }

    let action = t.class("ToyAction", object);
    let trace = t.prop("Str", action, "Trace", 0, 0);
    t.prop("Bool", action, "bInitialized", 0, 0);
    t.prop("Float", action, "LatentFloat", 0, 0);
    for name in ["ParentSequence", "ChildSequence", "MyNavHandle", "MyWillowPawn", "MyWillowMind", "MyGearboxPawn"] {
        t.prop("Object", action, name, 0, object);
    }
    t.prop("Bool", action, "bDoWorkFinished", 0, 0);
    t.prop("Int", action, "LastYawCheck", 0, 0);
    let sleep = native(&mut t, action, "Sleep", &[param("Float", "Seconds", 0)], None, 0);
    native(&mut t, action, "InterruptLatentAction", &[], None, 0);
    let uninit = native(&mut t, action, "Uninit", &[], None, 0);
    let waits: Vec<(&str, i32)> = ["WaitForPath", "FollowPath", "FinishPath", "WaitForPawnToTurn", "WaitForPawnToStop"]
        .iter()
        .map(|n| (*n, native(&mut t, action, n, &[], None, 0)))
        .collect();
    wait_state(&mut t, action, trace, "Sleeping", |a| {
        a.final_function(sleep, |a| float(a, 0.5));
    });
    wait_state(&mut t, action, trace, "Uninit", |a| {
        a.final_function(uninit, |_| {});
    });
    for (state_name, (_, f)) in ["Path", "Follow", "FinishP", "Turn", "Stopping"].iter().zip(&waits) {
        let f = *f;
        wait_state(&mut t, action, trace, state_name, |a| {
            a.final_function(f, |_| {});
        });
    }
    for (name, next) in [("PingA", "PingB"), ("PingB", "PingA")] {
        let mut a = Asm::new();
        let begin = a.here();
        append(&mut a, trace, "x");
        goto(&mut t, &mut a, next);
        let code = finish(&mut t, a, &[("Begin", begin)]);
        state(&mut t, action, name, &code);
    }
    t.build()
}

/// A movement host whose path is valid once `valid` is set.
#[derive(Default)]
struct Paths {
    valid: bool,
}

impl Locomotion for Paths {
    fn create_path(&mut self, _: &mut Vm, _: ObjRef, _: Vec3) -> Result<bool, VmError> {
        Ok(false)
    }
    fn clear_path(&mut self, _: &mut Vm, _: ObjRef, _: bool) -> Result<bool, VmError> {
        Ok(false)
    }
    fn path_is_valid(&mut self, _: &mut Vm, _: ObjRef) -> Result<bool, VmError> {
        Ok(self.valid)
    }
    fn invalidate_path(&mut self, _: &mut Vm, _: ObjRef) -> Result<(), VmError> {
        Ok(())
    }
    fn reached_destination(&mut self, _: &mut Vm, _: ObjRef) -> Result<bool, VmError> {
        Ok(false)
    }
    fn can_move_to(&mut self, _: &mut Vm, _: ObjRef, _: Vec3) -> Result<bool, VmError> {
        Ok(false)
    }
    fn set_movement_speed(&mut self, _: &mut Vm, _: ObjRef, _: u8) -> Result<(), VmError> {
        Ok(())
    }
    fn nearest_on_navmesh(&mut self, _: &mut Vm, _: ObjRef) -> Result<Option<Vec3>, VmError> {
        Ok(None)
    }
}

struct Run {
    vm: Vm,
    dir: PathBuf,
}

impl Drop for Run {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

static NEXT: AtomicU32 = AtomicU32::new(0);

fn start() -> Run {
    let dir = std::env::temp_dir().join(format!("ow-ai-movement-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
    let _ = std::fs::remove_dir_all(&dir);
    let defs = DefStore::from_synthetic(&dir, &[("Core.upk", &package())], IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
    let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), ParityMode::Off)
        .with_stub_policy(StubPolicy::refuse_all());
    ow_vm::natives_core::register(&mut vm).unwrap();
    let bodies: [(&str, NativeFn); 15] = [
        ("ToyAction.Sleep(float)", Rc::new(n_sleep)),
        ("ToyAction.InterruptLatentAction()", Rc::new(n_interrupt)),
        ("ToyAction.WaitForPath()", Rc::new(n_wait_for_path)),
        ("ToyAction.FollowPath()", Rc::new(n_follow_path)),
        ("ToyAction.FinishPath()", Rc::new(n_finish_path)),
        ("ToyAction.WaitForPawnToTurn()", Rc::new(n_wait_for_turn)),
        ("ToyAction.WaitForPawnToStop()", Rc::new(n_wait_for_stop)),
        (
            "ToyAction.Uninit()",
            Rc::new(|c: &mut NativeCall<'_>| {
                let me = this(c)?;
                write(c.vm, me, "bInitialized", Value::Bool(false))?;
                Ok(Value::None)
            }),
        ),
        ("ToyComponent.GetTargetRecord(bool)", Rc::new(n_target_record)),
        ("ToyComponent.GetTargetRecordFor(object,bool)", Rc::new(n_target_record_for)),
        ("ToyMind.IsTooFarFromHome()", Rc::new(n_too_far_from_home)),
        ("ToyMind.IsInScriptedMovement()", Rc::new(n_in_scripted_movement)),
        ("ToyMind.ShouldLookAtPlayer()", Rc::new(n_look_at_player)),
        ("ToyMind.CheckForPerch()", Rc::new(n_check_for_perch)),
        ("ToyMind.GetPopOpDen()", Rc::new(n_pop_op_den)),
    ];
    for (key, body) in bodies {
        if key.starts_with("ToyMind.CheckForPerch") || key.starts_with("ToyMind.GetPopOpDen") {
            continue; // not declared by the toy: their bodies are tested directly
        }
        vm.register_native(key, body).unwrap();
    }
    Run { vm, dir }
}

impl Run {
    fn make(&mut self, class: &str) -> ObjRef {
        let c = self.vm.find_class(&format!("Core.{class}")).unwrap();
        self.vm.instantiate(c, "").unwrap()
    }

    fn set(&mut self, o: ObjRef, name: &str, v: Value) {
        let class = self.vm.space.heap.get(o).unwrap().class;
        let prop = self.vm.space.prop(class, name).unwrap();
        self.vm.space.write(o, PropAddr::scalar(prop), v).unwrap();
    }

    fn read(&mut self, o: ObjRef, name: &str) -> Value {
        get(&mut self.vm, o, name).unwrap().unwrap()
    }

    /// A `ToyAction` with `bInitialized` set, in `state`.
    fn action(&mut self, state: &str) -> ObjRef {
        let o = self.make("ToyAction");
        self.set(o, "bInitialized", Value::Bool(true));
        self.goto(o, state);
        o
    }

    fn goto(&mut self, o: ObjRef, state: &str) {
        let f = self.vm.find_function("Core.Object.GotoState").unwrap();
        let state = Value::Name(self.vm.space.names.intern(state));
        self.vm.call(f, Some(o), vec![state]).unwrap();
    }

    fn trace(&mut self, o: ObjRef) -> String {
        match self.read(o, "Trace") {
            Value::Str(s) => s.to_string(),
            other => panic!("Trace is {other:?}"),
        }
    }

    fn step(&mut self, o: ObjRef) -> Result<(), VmError> {
        step_action(&mut self.vm, o, DT)
    }

    fn call(&mut self, o: ObjRef, path: &str, args: Vec<Value>) -> Result<Value, VmError> {
        let f = self.vm.find_function(path).unwrap();
        Ok(self.vm.call(f, Some(o), args)?.ret)
    }
}

fn missing(e: VmError) -> Missing {
    match e {
        VmError::NotYet(n) => {
            assert_eq!(n.record, RECORD_MOVEMENT, "{n}");
            n.missing
        }
        other => panic!("expected NotYet, got {other}"),
    }
}

/// `Sleep(0.5)` at a quarter-second step: started in the first step, polled from the next; the remainder goes 0.5,
/// 0.25, then 0 < 0.125 ends it, and the end writes 0.
#[test]
fn sleep_waits_on_latent_float_and_ends_below_half_the_delta() {
    let mut r = start();
    let o = r.action("Sleeping");
    r.step(o).unwrap();
    assert_eq!((r.trace(o), r.read(o, "LatentFloat")), ("a".into(), Value::Float(0.5)));
    r.step(o).unwrap();
    assert_eq!((r.trace(o), r.read(o, "LatentFloat")), ("a".into(), Value::Float(0.25)));
    r.step(o).unwrap();
    assert_eq!((r.trace(o), r.read(o, "LatentFloat")), ("ab".into(), Value::Float(0.0)));
}

/// With `bInitialized` clear the step runs no code and the sleep's poll changes nothing; set again, both go on.
#[test]
fn the_step_and_the_sleep_are_gated_by_b_initialized() {
    let mut r = start();
    let o = r.action("Sleeping");
    r.set(o, "bInitialized", Value::Bool(false));
    r.step(o).unwrap();
    assert_eq!(r.trace(o), "", "no code runs while bInitialized is clear");
    r.set(o, "bInitialized", Value::Bool(true));
    r.step(o).unwrap();
    assert_eq!(r.read(o, "LatentFloat"), Value::Float(0.5));
    r.set(o, "bInitialized", Value::Bool(false));
    r.step(o).unwrap();
    assert_eq!(r.read(o, "LatentFloat"), Value::Float(0.5), "the poll changes nothing while clear");
    // Cleared by the code itself: the run stops after that statement and resumes after it once set again.
    let u = r.action("Uninit");
    r.step(u).unwrap();
    assert_eq!(r.trace(u), "a");
    r.set(u, "bInitialized", Value::Bool(true));
    r.step(u).unwrap();
    assert_eq!(r.trace(u), "ab");
}

/// The action step ends at the fifth state change (five runs); the actor step allows five restarts (six runs).
#[test]
fn the_fifth_state_change_ends_an_action_step() {
    let mut r = start();
    let o = r.action("PingA");
    r.step(o).unwrap();
    assert_eq!(r.trace(o), "xxxxx");
    let p = r.action("PingA");
    ow_vm::states::process_state(&mut r.vm, p, DT).unwrap();
    assert_eq!(r.trace(p), "xxxxxx", "the actor step, for comparison");
}

/// `InterruptLatentAction` ends the wait at once: the next step continues after it, and `LatentFloat` is 0.
#[test]
fn interrupt_ends_the_wait_and_clears_latent_float() {
    let mut r = start();
    let o = r.action("Sleeping");
    r.step(o).unwrap();
    r.call(o, "Core.ToyAction.InterruptLatentAction", vec![]).unwrap();
    assert_eq!(r.read(o, "LatentFloat"), Value::Float(0.0));
    r.step(o).unwrap();
    assert_eq!(r.trace(o), "ab");
}

/// `WaitForPath`: no handle, or a handle not initialised, is no wait; otherwise it ends on the first valid poll;
/// with no movement host the poll is `NotYet { LayerAbsent }`.
#[test]
fn wait_for_path_follows_the_handle_and_the_path_validity() {
    let mut r = start();
    let o = r.action("Path");
    r.step(o).unwrap();
    assert_eq!(r.trace(o), "ab", "no handle: no wait");
    let h = r.make("ToyHandle");
    let o = r.action("Path");
    r.set(o, "MyNavHandle", Value::Object(Some(h)));
    r.step(o).unwrap();
    assert_eq!(r.trace(o), "ab", "a handle not initialised: no wait");
    r.set(h, "bInitialized", Value::Bool(true));
    let o = r.action("Path");
    let pawn = r.make("ToyHandle");
    r.set(o, "MyNavHandle", Value::Object(Some(h)));
    r.set(o, "MyWillowPawn", Value::Object(Some(pawn)));
    r.step(o).unwrap();
    assert_eq!(r.trace(o), "a");
    assert!(matches!(missing(r.step(o).unwrap_err()), Missing::LayerAbsent(_)), "no movement host");
    let paths = Rc::new(RefCell::new(Paths::default()));
    install_locomotion(&mut r.vm, paths.clone()).unwrap();
    r.step(o).unwrap();
    assert_eq!(r.trace(o), "a", "the path is not valid yet");
    paths.borrow_mut().valid = true;
    r.step(o).unwrap();
    assert_eq!(r.trace(o), "ab");
}

/// `FollowPath`: an invalid path is no wait; a valid one needs the nav mesh. `FinishPath`: no handle is no wait; one
/// needs the nav mesh.
#[test]
fn follow_and_finish_path_stop_at_the_nav_mesh() {
    let mut r = start();
    let paths = Rc::new(RefCell::new(Paths::default()));
    install_locomotion(&mut r.vm, paths.clone()).unwrap();
    let pawn = r.make("ToyHandle");
    let o = r.action("Follow");
    r.set(o, "MyWillowPawn", Value::Object(Some(pawn)));
    r.step(o).unwrap();
    assert_eq!(r.trace(o), "ab", "an invalid path: no wait");
    paths.borrow_mut().valid = true;
    let o = r.action("Follow");
    r.set(o, "MyWillowPawn", Value::Object(Some(pawn)));
    assert!(matches!(missing(r.step(o).unwrap_err()), Missing::LayerAbsent(l) if l == NAV_MESH));
    let o = r.action("FinishP");
    r.step(o).unwrap();
    assert_eq!(r.trace(o), "ab", "no handle: no wait");
    let h = r.make("ToyHandle");
    let o = r.action("FinishP");
    r.set(o, "MyNavHandle", Value::Object(Some(h)));
    assert!(matches!(missing(r.step(o).unwrap_err()), Missing::LayerAbsent(l) if l == NAV_MESH));
}

/// `WaitForPawnToTurn` always waits; with no pawn the first poll ends it; with a pawn missing `Rotation`
/// preflight refuses as a script error. `WaitForPawnToStop` with no `MyGearboxPawn` refuses as a script error
/// (section 2.2: confirmed native dereferences without null check).
#[test]
fn the_pawn_waits_end_or_refuse_missing_preconditions() {
    let mut r = start();
    let o = r.action("Turn");
    r.step(o).unwrap();
    assert_eq!(r.trace(o), "a", "it always waits");
    r.step(o).unwrap();
    assert_eq!(r.trace(o), "ab", "no pawn: the first poll ends it");
    let pawn = r.make("ToyHandle");
    let o = r.action("Turn");
    r.set(o, "MyWillowPawn", Value::Object(Some(pawn)));
    assert!(matches!(r.step(o), Err(VmError::Script { .. })), "missing Rotation on toy handle");
    let o = r.action("Stopping");
    r.step(o).unwrap();
    assert_eq!(r.trace(o), "a");
    assert!(matches!(r.step(o), Err(VmError::Script { .. })), "WaitForPawnToStop refuses None MyGearboxPawn");
}

/// The turn rule: within 255 units it ends; a larger error on the same side as before continues; a sign change within
/// a quarter turn ends it; beyond a quarter turn it continues. Yaw is atan2 in 65535 units per turn.
#[test]
fn the_turn_wait_rule_and_the_yaw() {
    assert!(!turn_wait_continues(1000, 800, 0), "within 255");
    assert!(turn_wait_continues(1000, 0, -500), "same side, error 1000");
    assert!(!turn_wait_continues(1000, 2000, 0), "error -1000 after +1000: crossed zero");
    assert!(turn_wait_continues(0, 20000, -100), "error beyond a quarter turn");
    assert!(turn_wait_continues(0, -300, 40000), "a wrapped previous error beyond a quarter turn");
    assert_eq!(yaw_of(1.0, 0.0), 0);
    assert_eq!(yaw_of(0.0, 1.0), 16384);
    assert_eq!(yaw_of(-1.0, 0.0), 32768);
}

/// Rule-engine `step_action` runs `ParentSequence` child-finished cleanup (clearing `ParentSequence`/`ChildSequence`
/// and ending parent's latent wait); tree-action `step_tree_action` NEVER notifies `ParentSequence`.
#[test]
fn child_running_out_of_code_notifies_parent_in_rule_step_but_not_tree_step() {
    let mut r = start();
    // 1. Rule-engine step notifies ParentSequence and ends parent's pending host latent + clears LatentFloat.
    let parent = r.action("Sleeping");
    r.step(parent).unwrap();
    assert_eq!(r.trace(parent), "a");
    assert_eq!(r.read(parent, "LatentFloat"), Value::Float(0.5));
    let child = r.action("Uninit");
    r.set(child, "ParentSequence", Value::Object(Some(parent)));
    r.set(parent, "ChildSequence", Value::Object(Some(child)));
    r.step(child).unwrap();
    r.set(child, "bInitialized", Value::Bool(true));
    r.step(child).unwrap();
    assert!(!ow_vm::states::has_state_code(&mut r.vm, child).unwrap());
    assert_eq!(r.read(child, "ParentSequence"), Value::Object(None), "child.ParentSequence cleared");
    assert_eq!(r.read(parent, "ChildSequence"), Value::Object(None), "parent.ChildSequence cleared");
    assert_eq!(r.read(parent, "LatentFloat"), Value::Float(0.0), "parent EndLatentAction cleared LatentFloat");
    // Parent's pending wait was ended by EndLatentAction so its next step completes immediately!
    r.step(parent).unwrap();
    assert_eq!(r.trace(parent), "ab", "parent resumed past poll wait");

    // 2. Tree-action step (`step_tree_action`) NEVER notifies ParentSequence and is gated on !bDoWorkFinished.
    let parent2 = r.action("Sleeping");
    r.step(parent2).unwrap();
    let child2 = r.action("Uninit");
    r.set(child2, "ParentSequence", Value::Object(Some(parent2)));
    r.set(parent2, "ChildSequence", Value::Object(Some(child2)));
    r.set(child2, "bDoWorkFinished", Value::Bool(true));
    step_tree_action(&mut r.vm, child2, DT).unwrap();
    assert_eq!(r.trace(child2), "", "bDoWorkFinished == true blocks step_tree_action");
    r.set(child2, "bDoWorkFinished", Value::Bool(false));
    step_tree_action(&mut r.vm, child2, DT).unwrap();
    r.set(child2, "bInitialized", Value::Bool(true));
    step_tree_action(&mut r.vm, child2, DT).unwrap();
    assert!(!ow_vm::states::has_state_code(&mut r.vm, child2).unwrap());
    assert_eq!(r.read(child2, "ParentSequence"), Value::Object(Some(parent2)), "tree step does not notify parent");
    assert_eq!(r.read(parent2, "ChildSequence"), Value::Object(Some(child2)));
    assert_eq!(r.read(parent2, "LatentFloat"), Value::Float(0.5), "parent wait untouched by tree step");
}

/// `GetTargetRecord` is `GetTargetRecordFor(CurrentTarget)`; the first record whose `Target` is the actor, or None.
#[test]
fn target_records_are_found_in_targets() {
    let mut r = start();
    let c = r.make("ToyComponent");
    let (a, b) = (r.make("ToyHandle"), r.make("ToyHandle"));
    let (ra, rb) = (r.make("ToyRecord"), r.make("ToyRecord"));
    r.set(ra, "Target", Value::Object(Some(a)));
    r.set(rb, "Target", Value::Object(Some(b)));
    r.set(c, "Targets", Value::array(vec![Value::Object(None), Value::Object(Some(ra)), Value::Object(Some(rb))]));
    let get = |r: &mut Run, args| r.call(c, "Core.ToyComponent.GetTargetRecordFor", args).unwrap();
    assert_eq!(get(&mut r, vec![Value::Object(Some(b))]), Value::Object(Some(rb)));
    assert_eq!(get(&mut r, vec![Value::Object(Some(b)), Value::Bool(true)]), Value::Object(Some(rb)), "no parent here");
    assert_eq!(get(&mut r, vec![Value::Object(None)]), Value::Object(None));
    assert_eq!(get(&mut r, vec![Value::Object(Some(c))]), Value::Object(None), "no record for it");
    assert_eq!(r.call(c, "Core.ToyComponent.GetTargetRecord", vec![]).unwrap(), Value::Object(None), "no current target");
    r.set(c, "CurrentTarget", Value::Object(Some(a)));
    assert_eq!(r.call(c, "Core.ToyComponent.GetTargetRecord", vec![]).unwrap(), Value::Object(Some(ra)));
}

/// The mind's baseline queries without a world/den: return false / None cleanly (no `NotRead`).
#[test]
fn the_mind_queries_answer_baseline_without_world_or_den() {
    let mut r = start();
    let m = r.make("ToyMind");
    let x = r.make("ToyHandle");
    let ask = |r: &mut Run, name: &str| r.call(m, &format!("Core.ToyMind.{name}"), vec![]);
    assert_eq!(ask(&mut r, "IsTooFarFromHome").unwrap(), Value::Bool(false), "no Pawn");
    r.set(m, "Pawn", Value::Object(Some(x)));
    assert_eq!(ask(&mut r, "IsTooFarFromHome").unwrap(), Value::Bool(false), "no den -> false");
    assert_eq!(ask(&mut r, "IsInScriptedMovement").unwrap(), Value::Bool(false));
    r.set(m, "bScriptedHoldPosition", Value::Bool(true));
    assert_eq!(ask(&mut r, "IsInScriptedMovement").unwrap(), Value::Bool(true));
    // Non-Pawn FollowActor is not cleared and keeps IsInScriptedMovement true.
    r.set(m, "bScriptedHoldPosition", Value::Bool(false));
    r.set(m, "FollowActor", Value::Object(Some(x)));
    assert_eq!(ask(&mut r, "IsInScriptedMovement").unwrap(), Value::Bool(true));
    assert_eq!(r.read(m, "FollowActor"), Value::Object(Some(x)));
    assert_eq!(ask(&mut r, "ShouldLookAtPlayer").unwrap(), Value::Bool(false), "no MyWillowPawn or AIClass");
    r.set(m, "MyWillowPawn", Value::Object(Some(x)));
    r.set(m, "AIClass", Value::Object(Some(x)));
    assert_eq!(ask(&mut r, "ShouldLookAtPlayer").unwrap(), Value::Bool(false), "no world -> false");
    assert_eq!(get_pop_op_den(&r.vm, m).unwrap(), None);
}

// ---------------------------------------------------------------------------------------------------------------
// Section 6.3 synthetic unit tests: WaitForPawnToTurn, WaitForPawnToStop, rule-engine StopSequence/AttachedRule,
// IsInScriptedMovement, GetPopOpDen/IsTooFarFromHome, ShouldLookAtPlayer, CheckForPerch
// ---------------------------------------------------------------------------------------------------------------

fn prop_d(vm: &mut Vm, name: &str, kind: PropKind) -> ow_object::layout::PropertyDecl {
    ow_object::layout::PropertyDecl::new(vm.space.names.intern(name), kind)
}

fn def_struct(vm: &mut Vm, path: &str, fields: &[(&str, PropKind)]) -> ow_object::ids::StructId {
    let decls = fields.iter().map(|(n, k)| prop_d(vm, n, k.clone())).collect();
    vm.space.classes.define_struct(path, None, decls).unwrap()
}

fn def_enum(vm: &mut Vm, path: &str, names: &[&str]) -> ow_object::ids::EnumId {
    let ids = names.iter().map(|n| vm.space.names.intern(n)).collect();
    vm.space.classes.define_enum(path, ids).unwrap()
}

fn def_cls(
    vm: &mut Vm,
    path: &str,
    base: ow_object::ids::ClassId,
    props: &[(&str, PropKind)],
) -> ow_object::ids::ClassId {
    let decls = props.iter().map(|(n, k)| prop_d(vm, n, k.clone())).collect();
    vm.space.classes.define(path, Some(base), decls).unwrap()
}

fn mk(vm: &mut Vm, c: ow_object::ids::ClassId, name: &str) -> ObjRef {
    vm.space.alloc(c, name, None, ow_object::heap::Origin::Runtime).unwrap()
}

fn rot_val(sid: ow_object::ids::StructId, pitch: i32, yaw: i32, roll: i32) -> Value {
    Value::structure(sid, vec![Value::Int(pitch), Value::Int(yaw), Value::Int(roll)])
}

fn vec_val(sid: ow_object::ids::StructId, x: f32, y: f32, z: f32) -> Value {
    Value::structure(sid, vec![Value::Float(x), Value::Float(y), Value::Float(z)])
}

/// Section 6.3: `WaitForPawnToTurn` with live `MyWillowPawn` (`AimOffset == None` using `Actor.Rotation`,
/// `AimOffset != None` with `bArbitraryOrientation == false` clamping `Aim.X`, `bArbitraryOrientation == true`
/// with and without `bUseLikeHeadLookAt`, `WillowPlayerPawn` using `Controller.Rotation`, and `FacingPolicy`).
#[test]
fn wait_for_pawn_to_turn_uses_rotation_and_aim_offset() {
    let mut r = start();
    let obj = r.vm.find_class("Core.Object").unwrap();
    let o = PropKind::Object { class: obj };
    let rot_s = def_struct(&mut r.vm, "Toy.Rotator", &[
        ("Pitch", PropKind::Int),
        ("Yaw", PropKind::Int),
        ("Roll", PropKind::Int),
    ]);
    let vec2_s = def_struct(&mut r.vm, "Toy.Vector2D", &[
        ("X", PropKind::Float),
        ("Y", PropKind::Float),
    ]);
    let policy_enum = def_enum(&mut r.vm, "Toy.EFacingPolicy", &["FACE_NoChange", "FACE_Target"]);
    let ao_cls = def_cls(&mut r.vm, "WillowGame.WillowAnimNodeAimOffset", obj, &[
        ("Aim", PropKind::Struct(vec2_s)),
        ("YawRange", PropKind::Float),
        ("PitchRangeUp", PropKind::Float),
        ("PitchRangeDown", PropKind::Float),
        ("bArbitraryOrientation", PropKind::Bool),
        ("bUseLikeHeadLookAt", PropKind::Bool),
    ]);
    let pawn_cls = def_cls(&mut r.vm, "WillowGame.WillowAIPawn", obj, &[
        ("Rotation", PropKind::Struct(rot_s)),
        ("DesiredRotation", PropKind::Struct(rot_s)),
        ("AimOffset", o.clone()),
    ]);
    let player_pawn_cls = def_cls(&mut r.vm, "WillowGame.WillowPlayerPawn", pawn_cls, &[
        ("Controller", o.clone()),
    ]);
    let ctrl_cls = def_cls(&mut r.vm, "Engine.Controller", obj, &[("Rotation", PropKind::Struct(rot_s))]);
    let mind_cls = def_cls(&mut r.vm, "Toy.TurnMind", obj, &[
        ("FacingPolicy", PropKind::Byte { enum_: Some(policy_enum) }),
    ]);

    // 1. AimOffset == None: Actor.Rotation -> LastYawCheck recorded; continues while > 255, ends when <= 255.
    let pawn = mk(&mut r.vm, pawn_cls, "AIPawn");
    let mind = mk(&mut r.vm, mind_cls, "TurnMind");
    r.set(mind, "FacingPolicy", Value::Byte(1)); // FACE_Target
    r.set(pawn, "Rotation", rot_val(rot_s, 0, 0, 0));
    r.set(pawn, "DesiredRotation", rot_val(rot_s, 0, 1000, 0));
    let act = r.action("Turn");
    r.set(act, "MyWillowPawn", Value::Object(Some(pawn)));
    r.set(act, "MyWillowMind", Value::Object(Some(mind)));
    r.step(act).unwrap();
    assert_eq!(r.trace(act), "a");
    assert_eq!(r.read(act, "LastYawCheck"), Value::Int(0));
    // Turn partway to yaw 500 (error = 500 > 255, same side as previous 1000) -> continues, updates LastYawCheck.
    r.set(pawn, "Rotation", rot_val(rot_s, 0, 500, 0));
    r.step(act).unwrap();
    assert_eq!(r.trace(act), "a");
    assert_eq!(r.read(act, "LastYawCheck"), Value::Int(500));
    // Turn to yaw 900 (error = 100 <= 255) -> ends!
    r.set(pawn, "Rotation", rot_val(rot_s, 0, 900, 0));
    r.step(act).unwrap();
    assert_eq!(r.trace(act), "ab");

    // 2. Overshoot across zero within 16383 ends the wait; FACE_NoChange ends immediately.
    r.set(pawn, "Rotation", rot_val(rot_s, 0, 0, 0));
    r.set(pawn, "DesiredRotation", rot_val(rot_s, 0, 1000, 0));
    let act2 = r.action("Turn");
    r.set(act2, "MyWillowPawn", Value::Object(Some(pawn)));
    r.set(act2, "MyWillowMind", Value::Object(Some(mind)));
    r.step(act2).unwrap();
    r.set(pawn, "Rotation", rot_val(rot_s, 0, 2000, 0)); // error -1000 after +1000 -> crossed zero!
    r.step(act2).unwrap();
    assert_eq!(r.trace(act2), "ab");

    // 3. AimOffset set (bArbitraryOrientation == false): adds clamped Aim.X * YawRange * 182.04445 to actor yaw.
    let ao = mk(&mut r.vm, ao_cls, "AimOffset_0");
    r.set(ao, "Aim", Value::structure(vec2_s, vec![Value::Float(2.0), Value::Float(0.0)])); // clamped to 1.0
    r.set(ao, "YawRange", Value::Float(90.0)); // +90 deg = +16384 units
    r.set(ao, "PitchRangeUp", Value::Float(45.0));
    r.set(ao, "PitchRangeDown", Value::Float(45.0));
    r.set(ao, "bArbitraryOrientation", Value::Bool(false));
    r.set(pawn, "Rotation", rot_val(rot_s, 0, 0, 0));
    r.set(pawn, "AimOffset", Value::Object(Some(ao)));
    let dir = pawn_aim_direction(&r.vm, pawn).unwrap();
    assert_eq!(yaw_of(dir[0], dir[1]), 16384);

    // 4. bArbitraryOrientation == true && bUseLikeHeadLookAt == true -> LayerAbsent (skeletal socket transforms).
    r.set(ao, "bArbitraryOrientation", Value::Bool(true));
    r.set(ao, "bUseLikeHeadLookAt", Value::Bool(true));
    let err = pawn_aim_direction(&r.vm, pawn).unwrap_err();
    assert!(matches!(err, VmError::NotYet(ref n) if matches!(n.missing, Missing::LayerAbsent(_))), "{err:?}");

    // 5. bArbitraryOrientation == true && bUseLikeHeadLookAt == false -> matrix composition succeeds.
    r.set(ao, "bUseLikeHeadLookAt", Value::Bool(false));
    let dir_arb = pawn_aim_direction(&r.vm, pawn).unwrap();
    assert_eq!(yaw_of(dir_arb[0], dir_arb[1]), 16384);

    // 6. Non-finite Aim.X refused cleanly.
    r.set(ao, "Aim", Value::structure(vec2_s, vec![Value::Float(f32::NAN), Value::Float(0.0)]));
    assert!(matches!(pawn_aim_direction(&r.vm, pawn), Err(VmError::Script { .. })));

    // 7. WillowPlayerPawn uses Controller.Rotation when Controller is set.
    let pp = mk(&mut r.vm, player_pawn_cls, "PlayerPawn");
    let ctrl = mk(&mut r.vm, ctrl_cls, "PlayerCtrl");
    r.set(ctrl, "Rotation", rot_val(rot_s, 0, 16384, 0));
    r.set(pp, "Controller", Value::Object(Some(ctrl)));
    let pdir = pawn_aim_direction(&r.vm, pp).unwrap();
    assert_eq!(yaw_of(pdir[0], pdir[1]), 16384);
}

/// Section 6.3: `WaitForPawnToStop` with live `MyGearboxPawn` (velocity/acceleration non-zero -> pending,
/// zero -> done, NaN -> error).
#[test]
fn wait_for_pawn_to_stop_checks_velocity_and_acceleration_and_rejects_nan() {
    let mut r = start();
    let obj = r.vm.find_class("Core.Object").unwrap();
    let vec_s = def_struct(&mut r.vm, "Toy.Vector", &[
        ("X", PropKind::Float),
        ("Y", PropKind::Float),
        ("Z", PropKind::Float),
    ]);
    let pawn_cls = def_cls(&mut r.vm, "Toy.StopPawn", obj, &[
        ("Velocity", PropKind::Struct(vec_s)),
        ("Acceleration", PropKind::Struct(vec_s)),
    ]);
    let pawn = mk(&mut r.vm, pawn_cls, "StopPawn");
    r.set(pawn, "Velocity", vec_val(vec_s, 100.0, 0.0, 0.0));
    r.set(pawn, "Acceleration", vec_val(vec_s, 0.0, 0.0, 0.0));
    let act = r.action("Stopping");
    r.set(act, "MyGearboxPawn", Value::Object(Some(pawn)));
    r.step(act).unwrap();
    assert_eq!(r.trace(act), "a");
    r.step(act).unwrap();
    assert_eq!(r.trace(act), "a", "moving -> pending");
    r.set(pawn, "Velocity", vec_val(vec_s, 0.0, 0.0, 0.0));
    r.set(pawn, "Acceleration", vec_val(vec_s, 0.0, f32::NAN, 0.0));
    assert!(matches!(r.step(act), Err(VmError::Script { .. })), "NaN rejected");
    r.set(pawn, "Acceleration", vec_val(vec_s, 0.0, 0.0, 0.0));
    r.step(act).unwrap();
    assert_eq!(r.trace(act), "ab", "both zero -> done");
}

/// Section 6.3: `WillowMind.IsInScriptedMovement` clears `FollowActor` ONLY when it is an `Engine.Pawn`
/// with `bDeleteMe || bIsDead`; a live `Pawn` or a non-`Pawn` (even with `bDeleteMe`) stays set.
#[test]
fn is_in_scripted_movement_follow_actor_clearing_rules() {
    let mut r = start();
    let obj = r.vm.find_class("Core.Object").unwrap();
    let pawn_cls = def_cls(&mut r.vm, "Engine.Pawn", obj, &[
        ("bDeleteMe", PropKind::Bool),
        ("bIsDead", PropKind::Bool),
    ]);
    let prop_actor_cls = def_cls(&mut r.vm, "Engine.StaticMeshActor", obj, &[("bDeleteMe", PropKind::Bool)]);
    let m = r.make("ToyMind");
    let ask = |r: &mut Run| r.call(m, "Core.ToyMind.IsInScriptedMovement", vec![]).unwrap();

    // 1. Live Pawn: kept, returns true.
    let p_live = mk(&mut r.vm, pawn_cls, "LivePawn");
    r.set(m, "FollowActor", Value::Object(Some(p_live)));
    assert_eq!(ask(&mut r), Value::Bool(true));
    assert_eq!(r.read(m, "FollowActor"), Value::Object(Some(p_live)));

    // 2. Dead Pawn (bIsDead): cleared, returns false.
    r.set(p_live, "bIsDead", Value::Bool(true));
    assert_eq!(ask(&mut r), Value::Bool(false));
    assert_eq!(r.read(m, "FollowActor"), Value::Object(None));

    // 3. Deleted Pawn (bDeleteMe): cleared, returns false.
    let p_del = mk(&mut r.vm, pawn_cls, "DelPawn");
    r.set(p_del, "bDeleteMe", Value::Bool(true));
    r.set(m, "FollowActor", Value::Object(Some(p_del)));
    assert_eq!(ask(&mut r), Value::Bool(false));
    assert_eq!(r.read(m, "FollowActor"), Value::Object(None));

    // 4. Non-Pawn actor with bDeleteMe == true: NOT cleared, returns true!
    let crate_actor = mk(&mut r.vm, prop_actor_cls, "Crate");
    r.set(crate_actor, "bDeleteMe", Value::Bool(true));
    r.set(m, "FollowActor", Value::Object(Some(crate_actor)));
    assert_eq!(ask(&mut r), Value::Bool(true));
    assert_eq!(r.read(m, "FollowActor"), Value::Object(Some(crate_actor)));
}

/// Section 6.3: `WillowMind.GetPopOpDen` (valid den, out-of-range, non-den) and `IsTooFarFromHome`.
#[test]
fn get_pop_op_den_and_is_too_far_from_home() {
    let mut r = start();
    let obj = r.vm.find_class("Core.Object").unwrap();
    let o = PropKind::Object { class: obj };
    let vec_s = def_struct(&mut r.vm, "Toy.Vector", &[
        ("X", PropKind::Float),
        ("Y", PropKind::Float),
        ("Z", PropKind::Float),
    ]);
    let opp_entry = def_struct(&mut r.vm, "Toy.PopOppEntry", &[("LoadedOpportunity", o.clone())]);
    let globals_cls = def_cls(&mut r.vm, "GearboxFramework.GearboxGlobals", obj, &[
        ("ThePopulationMaster", o.clone()),
    ]);
    let master_cls = def_cls(&mut r.vm, "GearboxFramework.PopulationMaster", obj, &[
        ("OpportunityList", PropKind::Array(Box::new(PropKind::Struct(opp_entry)))),
    ]);
    let den_cls = def_cls(&mut r.vm, "WillowGame.PopulationOpportunityDen", obj, &[
        ("Location", PropKind::Struct(vec_s)),
        ("PatrolRadius", PropKind::Float),
    ]);
    let non_den_cls = def_cls(&mut r.vm, "WillowGame.PopulationOpportunityPoint", obj, &[]);
    let pawn_cls = def_cls(&mut r.vm, "Toy.HomePawn", obj, &[("Location", PropKind::Struct(vec_s))]);

    let globals = mk(&mut r.vm, globals_cls, "Globals");
    let master = mk(&mut r.vm, master_cls, "PopMaster");
    let den = mk(&mut r.vm, den_cls, "Den_0");
    let non_den = mk(&mut r.vm, non_den_cls, "Point_1");
    r.set(den, "Location", vec_val(vec_s, 0.0, 0.0, 0.0));
    r.set(den, "PatrolRadius", Value::Float(500.0));
    let e0 = Value::structure(opp_entry, vec![Value::Object(Some(den))]);
    let e1 = Value::structure(opp_entry, vec![Value::Object(Some(non_den))]);
    r.set(master, "OpportunityList", Value::array(vec![e0, e1]));
    r.set(globals, "ThePopulationMaster", Value::Object(Some(master)));
    let wq = ow_world::query::install(&mut r.vm).unwrap();
    wq.borrow_mut().set_globals(globals);

    let m = r.make("ToyMind");
    r.set(m, "PopulationOpportunityIndex", Value::Int(0));
    assert_eq!(get_pop_op_den(&r.vm, m).unwrap(), Some(den));
    r.set(m, "PopulationOpportunityIndex", Value::Int(1));
    assert_eq!(get_pop_op_den(&r.vm, m).unwrap(), None, "non-den returns None");
    r.set(m, "PopulationOpportunityIndex", Value::Int(5));
    assert_eq!(get_pop_op_den(&r.vm, m).unwrap(), None, "out-of-range returns None");
    r.set(m, "PopulationOpportunityIndex", Value::Int(-1));
    assert_eq!(get_pop_op_den(&r.vm, m).unwrap(), None, "negative returns None");

    // IsTooFarFromHome: strict 2D distance > PatrolRadius.
    let pawn = mk(&mut r.vm, pawn_cls, "HomePawn");
    r.set(m, "Pawn", Value::Object(Some(pawn)));
    r.set(m, "PopulationOpportunityIndex", Value::Int(0));
    r.set(pawn, "Location", vec_val(vec_s, 500.0, 0.0, 9999.0)); // exactly 500 2D -> false
    assert_eq!(r.call(m, "Core.ToyMind.IsTooFarFromHome", vec![]).unwrap(), Value::Bool(false));
    r.set(pawn, "Location", vec_val(vec_s, 501.0, 0.0, 0.0)); // > 500 -> true
    assert_eq!(r.call(m, "Core.ToyMind.IsTooFarFromHome", vec![]).unwrap(), Value::Bool(true));
}

/// Section 6.3: `WillowMind.ShouldLookAtPlayer` (`LookAtPlayer` `Object.Flag` expiry, `PawnsUsingMe` pruning
/// clearing `MissionsAcceptedByPrimaryUser` + invoking `OnNewPrimaryUser`, and `bWatchPlayerWhenUsed` fallback).
#[test]
fn should_look_at_player_flag_primary_user_and_watch_timer() {
    let mut r = start();
    let obj = r.vm.find_class("Core.Object").unwrap();
    let o = PropKind::Object { class: obj };
    let byte = PropKind::Byte { enum_: None };
    let flag_s = def_struct(&mut r.vm, "Core.Object.Flag", &[
        ("Value", byte.clone()),
        ("Raised", byte.clone()),
        ("Lowered", byte),
        ("RaisedTime", PropKind::Float),
        ("LoweredTime", PropKind::Float),
        ("Duration", PropKind::Float),
    ]);
    let wi_cls = def_cls(&mut r.vm, "Engine.WorldInfo", obj, &[("TimeSeconds", PropKind::Float)]);
    let user_cls = def_cls(&mut r.vm, "Toy.UserPawn", obj, &[("bDeleteMe", PropKind::Bool)]);
    let ai_pawn_cls = def_cls(&mut r.vm, "WillowGame.WillowAIPawn", obj, &[
        ("PawnsUsingMe", PropKind::Array(Box::new(o.clone()))),
        ("MissionsAcceptedByPrimaryUser", PropKind::Array(Box::new(o.clone()))),
    ]);
    let ai_class_cls = def_cls(&mut r.vm, "Toy.AIClass", obj, &[
        ("bWatchPlayerWhenUsed", PropKind::Bool),
        ("WatchPlayerTime", PropKind::Float),
    ]);
    let mind_cls = def_cls(&mut r.vm, "Toy.LookMind", obj, &[
        ("WorldInfo", o.clone()),
        ("MyWillowPawn", o.clone()),
        ("AIClass", o.clone()),
        ("LookAtPlayer", PropKind::Struct(flag_s)),
        ("LastUsedTime", PropKind::Float),
    ]);

    let new_primary_calls = Rc::new(RefCell::new(0u32));
    let npc_ref = new_primary_calls.clone();
    let on_new_f = r
        .vm
        .declare_function(
            ow_vm::api::FunctionDecl::native(
                ow_core::ObjectPath::parse("WillowGame.WillowAIPawn.OnNewPrimaryUser").unwrap(),
                "WillowGame.WillowAIPawn.OnNewPrimaryUser",
            )
            .with_owner(ai_pawn_cls),
        )
        .unwrap();
    r.vm.register_native_for(
        on_new_f,
        Rc::new(move |_| {
            *npc_ref.borrow_mut() += 1;
            Ok(Value::None)
        }),
    )
    .unwrap();
    let look_f = r
        .vm
        .declare_function(
            ow_vm::api::FunctionDecl::native(
                ow_core::ObjectPath::parse("Toy.LookMind.ShouldLookAtPlayer").unwrap(),
                "Toy.LookMind.ShouldLookAtPlayer",
            )
            .with_owner(mind_cls),
        )
        .unwrap();
    r.vm.register_native_for(look_f, Rc::new(n_look_at_player)).unwrap();

    let wi = mk(&mut r.vm, wi_cls, "WorldInfo");
    let pawn = mk(&mut r.vm, ai_pawn_cls, "LookPawn");
    let ai_cls = mk(&mut r.vm, ai_class_cls, "LookAIClass");
    let mind = mk(&mut r.vm, mind_cls, "LookMind");
    r.set(wi, "TimeSeconds", Value::Float(10.0));
    r.set(mind, "WorldInfo", Value::Object(Some(wi)));
    r.set(mind, "MyWillowPawn", Value::Object(Some(pawn)));
    r.set(mind, "AIClass", Value::Object(Some(ai_cls)));

    let make_flag = |val: u8, raised_t: f32, dur: f32| {
        Value::structure(flag_s, vec![
            Value::Byte(val),
            Value::Byte(val),
            Value::Byte(1 - val),
            Value::Float(raised_t),
            Value::Float(0.0),
            Value::Float(dur),
        ])
    };

    // 1. Active unexpired LookAtPlayer flag -> true.
    r.set(mind, "LookAtPlayer", make_flag(1, 8.0, 5.0));
    assert_eq!(r.vm.call(look_f, Some(mind), vec![]).unwrap().ret, Value::Bool(true));

    // 2. Expired LookAtPlayer flag lowers itself; with no users and watch off -> false.
    r.set(mind, "LookAtPlayer", make_flag(1, 2.0, 5.0)); // 10 - 2 = 8 > 5
    assert_eq!(r.vm.call(look_f, Some(mind), vec![]).unwrap().ret, Value::Bool(false));
    let lowered = r.read(mind, "LookAtPlayer");
    assert_eq!(ow_combat::hit::access::field(&r.vm, &lowered, "Value"), Some(Value::Byte(0)));
    assert_eq!(ow_combat::hit::access::field(&r.vm, &lowered, "Lowered"), Some(Value::Byte(1)));
    assert_eq!(ow_combat::hit::access::field(&r.vm, &lowered, "LoweredTime"), Some(Value::Float(10.0)));
    assert_eq!(ow_combat::hit::access::field(&r.vm, &lowered, "Duration"), Some(Value::Float(0.0)));

    // 3. PawnsUsingMe with leading None + bDeleteMe + live user: prunes, clears missions, calls OnNewPrimaryUser.
    let dead_u = mk(&mut r.vm, user_cls, "DeadUser");
    let live_u = mk(&mut r.vm, user_cls, "LiveUser");
    let mission_tag = mk(&mut r.vm, user_cls, "MissionTag");
    r.set(dead_u, "bDeleteMe", Value::Bool(true));
    r.set(pawn, "PawnsUsingMe", Value::array(vec![
        Value::Object(None),
        Value::Object(Some(dead_u)),
        Value::Object(Some(live_u)),
    ]));
    r.set(pawn, "MissionsAcceptedByPrimaryUser", Value::array(vec![Value::Object(Some(mission_tag))]));
    assert_eq!(r.vm.call(look_f, Some(mind), vec![]).unwrap().ret, Value::Bool(true));
    assert_eq!(*new_primary_calls.borrow(), 1);
    assert_eq!(array(&mut r.vm, pawn, "PawnsUsingMe").unwrap(), vec![Value::Object(Some(live_u))]);
    assert!(array(&mut r.vm, pawn, "MissionsAcceptedByPrimaryUser").unwrap().is_empty());

    // 4. Fallback: bWatchPlayerWhenUsed && LastUsedTime > 0 && now - LastUsedTime < WatchPlayerTime.
    r.set(pawn, "PawnsUsingMe", Value::array(vec![]));
    r.set(ai_cls, "bWatchPlayerWhenUsed", Value::Bool(true));
    r.set(ai_cls, "WatchPlayerTime", Value::Float(4.0));
    r.set(mind, "LastUsedTime", Value::Float(7.5)); // 10 - 7.5 = 2.5 < 4.0 -> true
    assert_eq!(r.vm.call(look_f, Some(mind), vec![]).unwrap().ret, Value::Bool(true));
    r.set(mind, "LastUsedTime", Value::Float(5.0)); // 10 - 5.0 = 5.0 >= 4.0 -> false
    assert_eq!(r.vm.call(look_f, Some(mind), vec![]).unwrap().ret, Value::Bool(false));
    r.set(mind, "LastUsedTime", Value::Float(0.0)); // LastUsedTime <= 0 -> false
    assert_eq!(r.vm.call(look_f, Some(mind), vec![]).unwrap().ret, Value::Bool(false));
}

/// Section 6.3: `WillowMind.CheckForPerch` (`bFoundPerches` `LayerAbsent` gate, `!IsOnCooldown`, `BodyTag` in
/// `AnimMap`, `TargetVolumes` `Touching`, `CanUseExpression`, combat `UseHeight`/`UseRadius`, and `bClosest`).
#[test]
fn check_for_perch_filters_and_selects_closest() {
    let mut r = start();
    let obj = r.vm.find_class("Core.Object").unwrap();
    let o = PropKind::Object { class: obj };
    let vec_s = def_struct(&mut r.vm, "Toy.Vector", &[
        ("X", PropKind::Float),
        ("Y", PropKind::Float),
        ("Z", PropKind::Float),
    ]);
    let opp_entry = def_struct(&mut r.vm, "Toy.PerchOppEntry", &[("LoadedOpportunity", o.clone())]);
    let anim_entry = def_struct(&mut r.vm, "Toy.PerchAnimEntry", &[("Key", o.clone())]);

    let wi_cls = def_cls(&mut r.vm, "Engine.WorldInfo", obj, &[("TimeSeconds", PropKind::Float)]);
    let globals_cls = def_cls(&mut r.vm, "GearboxFramework.GearboxGlobals", obj, &[
        ("ThePopulationMaster", o.clone()),
    ]);
    let master_cls = def_cls(&mut r.vm, "GearboxFramework.PopulationMaster", obj, &[
        ("OpportunityList", PropKind::Array(Box::new(PropKind::Struct(opp_entry)))),
    ]);
    let den_cls = def_cls(&mut r.vm, "WillowGame.PopulationOpportunityDen", obj, &[
        ("bFoundPerches", PropKind::Bool),
        ("Perches", PropKind::Array(Box::new(o.clone()))),
    ]);
    let body_cls = def_cls(&mut r.vm, "Toy.BodyClass", obj, &[("BodyTag", o.clone())]);
    let pawn_cls = def_cls(&mut r.vm, "Toy.PerchPawn", obj, &[
        ("BodyClass", o.clone()),
        ("Location", PropKind::Struct(vec_s)),
    ]);
    let comp_cls = def_cls(&mut r.vm, "Toy.PerchComp", obj, &[("CurrentTarget", o.clone())]);
    let vol_cls = def_cls(&mut r.vm, "Toy.TargetVol", obj, &[
        ("Touching", PropKind::Array(Box::new(o.clone()))),
    ]);
    let expr_cls = def_cls(&mut r.vm, "Toy.PerchExpr", obj, &[("Allow", PropKind::Bool)]);
    let perch_def_cls = def_cls(&mut r.vm, "Toy.PerchDef", obj, &[
        ("bCombatPerch", PropKind::Bool),
        ("AnimMap", PropKind::Array(Box::new(PropKind::Struct(anim_entry)))),
        ("CanUseExpression", o.clone()),
    ]);
    let perch_cls = def_cls(&mut r.vm, "Toy.Perch", obj, &[
        ("User", o.clone()),
        ("PerchDef", o.clone()),
        ("bEnabled", PropKind::Bool),
        ("bDeleteMe", PropKind::Bool),
        ("CooldownTime", PropKind::Float),
        ("TargetVolumes", PropKind::Array(Box::new(o.clone()))),
        ("Location", PropKind::Struct(vec_s)),
        ("UseHeight", PropKind::Float),
        ("UseRadius", PropKind::Float),
    ]);
    let mind_cls = def_cls(&mut r.vm, "Toy.PerchMind", obj, &[
        ("WorldInfo", o.clone()),
        ("Pawn", o.clone()),
        ("MyWillowPawn", o.clone()),
        ("AIComponent", o.clone()),
        ("Location", PropKind::Struct(vec_s)),
        ("PopulationOpportunityIndex", PropKind::Int),
        ("CombatPerch", o.clone()),
        ("PatrolPerch", o.clone()),
    ]);

    // Bind CanUseExpression.Evaluate(context) -> bool.
    let mut eval_decl = ow_vm::api::FunctionDecl::native(
        ow_core::ObjectPath::parse("Toy.PerchExpr.Evaluate").unwrap(),
        "Toy.PerchExpr.Evaluate",
    )
    .with_owner(expr_cls);
    eval_decl.params = vec![prop_d(&mut r.vm, "Context", o.clone())];
    eval_decl.result = Some(prop_d(&mut r.vm, "ReturnValue", PropKind::Bool));
    let eval_f = r.vm.declare_function(eval_decl).unwrap();
    r.vm.register_native_for(
        eval_f,
        Rc::new(|c: &mut NativeCall<'_>| {
            let e = c.this.unwrap();
            Ok(Value::Bool(get(c.vm, e, "Allow")?.is_some_and(|v| truth(c.vm, &v))))
        }),
    )
    .unwrap();

    let mut check_decl = ow_vm::api::FunctionDecl::native(
        ow_core::ObjectPath::parse("Toy.PerchMind.CheckForPerch").unwrap(),
        "Toy.PerchMind.CheckForPerch",
    )
    .with_owner(mind_cls);
    check_decl.params = vec![prop_d(&mut r.vm, "bCombat", PropKind::Bool), prop_d(&mut r.vm, "bClosest", PropKind::Bool)];
    let check_f = r.vm.declare_function(check_decl).unwrap();
    r.vm.register_native_for(check_f, Rc::new(n_check_for_perch)).unwrap();

    let wi = mk(&mut r.vm, wi_cls, "WI");
    r.set(wi, "TimeSeconds", Value::Float(10.0));
    let globals = mk(&mut r.vm, globals_cls, "G");
    let master = mk(&mut r.vm, master_cls, "M");
    let den = mk(&mut r.vm, den_cls, "Den");
    r.set(master, "OpportunityList", Value::array(vec![Value::structure(opp_entry, vec![Value::Object(Some(den))])]));
    r.set(globals, "ThePopulationMaster", Value::Object(Some(master)));
    let wq = ow_world::query::install(&mut r.vm).unwrap();
    wq.borrow_mut().set_globals(globals);

    let tag_good = mk(&mut r.vm, obj, "BodyTag_Bullymong");
    let tag_other = mk(&mut r.vm, obj, "BodyTag_Human");
    let body = mk(&mut r.vm, body_cls, "Body");
    r.set(body, "BodyTag", Value::Object(Some(tag_good)));
    let pawn = mk(&mut r.vm, pawn_cls, "Pawn");
    r.set(pawn, "BodyClass", Value::Object(Some(body)));
    r.set(pawn, "Location", vec_val(vec_s, 0.0, 0.0, 0.0));
    let target = mk(&mut r.vm, obj, "PlayerTarget");
    let comp = mk(&mut r.vm, comp_cls, "Comp");
    r.set(comp, "CurrentTarget", Value::Object(Some(target)));
    let mind = mk(&mut r.vm, mind_cls, "Mind");
    r.set(mind, "WorldInfo", Value::Object(Some(wi)));
    r.set(mind, "Pawn", Value::Object(Some(pawn)));
    r.set(mind, "MyWillowPawn", Value::Object(Some(pawn)));
    r.set(mind, "AIComponent", Value::Object(Some(comp)));
    r.set(mind, "Location", vec_val(vec_s, 0.0, 0.0, 0.0));
    r.set(mind, "PopulationOpportunityIndex", Value::Int(0));

    // 1. bFoundPerches == false -> NotYet { LayerAbsent } ("world actor spatial query") before any write.
    let err = r.vm.call(check_f, Some(mind), vec![Value::Bool(true), Value::Bool(true)]).unwrap_err();
    assert!(matches!(err, VmError::NotYet(ref n) if matches!(n.missing, Missing::LayerAbsent(_))), "{err:?}");

    // Build perches testing every filter!
    r.set(den, "bFoundPerches", Value::Bool(true));
    let vol_hit = mk(&mut r.vm, vol_cls, "VolHit");
    r.set(vol_hit, "Touching", Value::array(vec![Value::Object(Some(target))]));
    let vol_miss = mk(&mut r.vm, vol_cls, "VolMiss");
    let expr_yes = mk(&mut r.vm, expr_cls, "ExprYes");
    r.set(expr_yes, "Allow", Value::Bool(true));
    let expr_no = mk(&mut r.vm, expr_cls, "ExprNo");
    r.set(expr_no, "Allow", Value::Bool(false));

    let make_def = |r: &mut Run, name: &str, tag: ObjRef, expr: Option<ObjRef>| {
        let d = mk(&mut r.vm, perch_def_cls, name);
        r.set(d, "bCombatPerch", Value::Bool(true));
        r.set(d, "AnimMap", Value::array(vec![Value::structure(anim_entry, vec![Value::Object(Some(tag))])]));
        r.set(d, "CanUseExpression", Value::Object(expr));
        d
    };
    let def_good = make_def(&mut r, "DefGood", tag_good, Some(expr_yes));
    let def_bad_tag = make_def(&mut r, "DefBadTag", tag_other, None);
    let def_bad_expr = make_def(&mut r, "DefBadExpr", tag_good, Some(expr_no));

    let make_perch = |r: &mut Run, name: &str, def: ObjRef, cooldown: f32, x: f32, vols: Vec<ObjRef>| {
        let p = mk(&mut r.vm, perch_cls, name);
        r.set(p, "PerchDef", Value::Object(Some(def)));
        r.set(p, "bEnabled", Value::Bool(true));
        r.set(p, "CooldownTime", Value::Float(cooldown));
        r.set(p, "Location", vec_val(vec_s, x, 0.0, 0.0));
        r.set(p, "UseHeight", Value::Float(500.0));
        r.set(p, "UseRadius", Value::Float(1000.0));
        r.set(p, "TargetVolumes", Value::array(vols.into_iter().map(|v| Value::Object(Some(v))).collect()));
        p
    };
    let p_cooldown = make_perch(&mut r, "P_Cooldown", def_good, 20.0, 50.0, vec![]); // now 10 < 20 -> rejected
    let p_bad_tag = make_perch(&mut r, "P_BadTag", def_bad_tag, 0.0, 60.0, vec![]);
    let p_bad_vol = make_perch(&mut r, "P_BadVol", def_good, 0.0, 70.0, vec![vol_miss]);
    let p_bad_expr = make_perch(&mut r, "P_BadExpr", def_bad_expr, 0.0, 80.0, vec![]);
    let p_far = make_perch(&mut r, "P_Far", def_good, 0.0, 400.0, vec![]); // valid, empty TargetVolumes
    let p_near = make_perch(&mut r, "P_Near", def_good, 5.0, 200.0, vec![vol_hit]); // valid, closer!
    r.set(den, "Perches", Value::array(vec![
        Value::Object(Some(p_cooldown)),
        Value::Object(Some(p_bad_tag)),
        Value::Object(Some(p_bad_vol)),
        Value::Object(Some(p_bad_expr)),
        Value::Object(Some(p_far)),
        Value::Object(Some(p_near)),
    ]));

    r.vm.call(check_f, Some(mind), vec![Value::Bool(true), Value::Bool(true)]).unwrap();
    assert_eq!(r.read(mind, "CombatPerch"), Value::Object(Some(p_near)), "closest valid candidate picked");
    assert_eq!(r.read(p_near, "User"), Value::Object(Some(pawn)), "User set to MyWillowPawn");

    // Live existing perch in slot is kept untouched.
    r.vm.call(check_f, Some(mind), vec![Value::Bool(true), Value::Bool(true)]).unwrap();
    assert_eq!(r.read(mind, "CombatPerch"), Value::Object(Some(p_near)));

    // Existing perch with bDeleteMe is dropped and replaced with remaining candidate (p_far) using random pick.
    r.set(p_near, "bDeleteMe", Value::Bool(true));
    r.vm.call(check_f, Some(mind), vec![Value::Bool(true), Value::Bool(false)]).unwrap();
    assert_eq!(r.read(mind, "CombatPerch"), Value::Object(Some(p_far)), "dropped bDeleteMe and picked p_far");

    // With no valid candidates remaining, slot is cleared.
    r.set(p_far, "bDeleteMe", Value::Bool(true));
    r.vm.call(check_f, Some(mind), vec![Value::Bool(true), Value::Bool(true)]).unwrap();
    assert_eq!(r.read(mind, "CombatPerch"), Value::Object(None), "no candidate clears slot");
}

/// Section 6.2 & 6.3: `IsActionReadyToFinish` on real state code (false while `StateFrame.Code != None` both
/// mid-state with no latent action and paused at a latent wait; true once code runs out) and rule-engine
/// `StopSequence()` + `AttachedRule.MyActionSequence` restoration.
#[test]
fn real_state_code_ready_to_finish_and_rule_engine_stop_sequence() {
    let mut r = start();
    let obj = r.vm.find_class("Core.Object").unwrap();
    let o = PropKind::Object { class: obj };
    let rule_cls = def_cls(&mut r.vm, "Toy.AttachedRule", obj, &[("MyActionSequence", o.clone())]);
    let toy_act = r.vm.find_class("Core.ToyAction").unwrap();
    let sub_cls = def_cls(&mut r.vm, "WillowGame.WillowActionSequencePawn", toy_act, &[
        ("AttachedRule", o.clone()),
    ]);
    let stop_calls = Rc::new(RefCell::new(Vec::<ObjRef>::new()));
    let sc_ref = stop_calls.clone();
    let stop_f = r
        .vm
        .declare_function(
            ow_vm::api::FunctionDecl::native(
                ow_core::ObjectPath::parse("WillowGame.WillowActionSequencePawn.StopSequence").unwrap(),
                "WillowGame.WillowActionSequencePawn.StopSequence",
            )
            .with_owner(sub_cls),
        )
        .unwrap();
    r.vm.register_native_for(
        stop_f,
        Rc::new(move |c: &mut NativeCall<'_>| {
            sc_ref.borrow_mut().push(c.this.unwrap());
            Ok(Value::None)
        }),
    )
    .unwrap();
    let ready_f = r
        .vm
        .declare_function(
            ow_vm::api::FunctionDecl::native(
                ow_core::ObjectPath::parse("GearboxFramework.ActionSequence.IsActionReadyToFinish").unwrap(),
                "GearboxFramework.ActionSequence.IsActionReadyToFinish",
            )
            .with_owner(toy_act),
        )
        .unwrap();
    use ow_vm::api::NativePack as _;
    super::super::actions::Pack.register(&mut r.vm).unwrap();

    // 1. Mid-state with NO latent action pending (Uninit paused after clearing bInitialized): Code != None -> false!
    let a = mk(&mut r.vm, sub_cls, "SubAct");
    r.set(a, "bInitialized", Value::Bool(true));
    r.goto(a, "Uninit");
    assert_eq!(r.vm.call(ready_f, Some(a), vec![]).unwrap().ret, Value::Bool(false), "has state code before step");
    r.step(a).unwrap();
    assert!(!ow_vm::states::latent_pending(&mut r.vm, a).unwrap(), "no latent action pending");
    assert_eq!(r.vm.call(ready_f, Some(a), vec![]).unwrap().ret, Value::Bool(false), "still has state code");
    r.set(a, "bInitialized", Value::Bool(true));
    r.step(a).unwrap();
    assert_eq!(r.vm.call(ready_f, Some(a), vec![]).unwrap().ret, Value::Bool(true), "state code ran out");

    // 2. Rule-engine child finishing invokes child.StopSequence() and restores parent.AttachedRule.MyActionSequence.
    let rule = mk(&mut r.vm, rule_cls, "Rule_0");
    let parent = mk(&mut r.vm, sub_cls, "RuleParent");
    let child = mk(&mut r.vm, sub_cls, "RuleChild");
    r.set(parent, "bInitialized", Value::Bool(true));
    r.set(parent, "AttachedRule", Value::Object(Some(rule)));
    r.set(parent, "ChildSequence", Value::Object(Some(child)));
    r.set(rule, "MyActionSequence", Value::Object(Some(child)));
    r.set(child, "bInitialized", Value::Bool(true));
    r.set(child, "ParentSequence", Value::Object(Some(parent)));
    r.goto(child, "Uninit");
    r.step(child).unwrap();
    r.set(child, "bInitialized", Value::Bool(true));
    r.step(child).unwrap();
    assert_eq!(*stop_calls.borrow(), vec![child], "StopSequence() called on child");
    assert_eq!(r.read(rule, "MyActionSequence"), Value::Object(Some(parent)), "AttachedRule.MyActionSequence restored");
}

/// `register` binds the stock paths in Off and nothing under Reference (its list, [`bodies`]).
#[test]
fn register_binds_the_stock_paths_in_off_only() {
    let mut r = start();
    let off: Vec<&str> = bodies(&r.vm).into_iter().map(|(p, _)| p).collect();
    assert_eq!(off.len(), 14);
    for path in [SLEEP, WAIT_FOR_PATH, FOLLOW_PATH, FINISH_PATH, WAIT_FOR_TURN, WAIT_FOR_STOP, TARGET_RECORD, POP_OP_DEN] {
        assert!(off.iter().any(|p| *p == path), "{path}");
    }
    r.vm.parity = ParityMode::Reference;
    assert!(bodies(&r.vm).is_empty(), "nothing under Reference");
}

/// Review r1 of #397: `bParent` on a component with a parent is `NotYet` (the den's records are not modelled); without
/// `bParent`, or on a lone component, the component's own list answers. The natives ask the awareness state, which
/// knows no parent for a component it does not hold.
#[test]
fn b_parent_on_a_component_with_a_parent_is_not_yet() {
    let mut r = start();
    let c = r.make("ToyComponent");
    let a = r.make("ToyHandle");
    let ra = r.make("ToyRecord");
    r.set(ra, "Target", Value::Object(Some(a)));
    r.set(c, "Targets", Value::array(vec![Value::Object(Some(ra))]));
    let parent = record_for_parent(&mut r.vm, c, Some(a), true, true).unwrap_err();
    assert_eq!(missing(parent), Missing::NotPorted);
    assert_eq!(record_for_parent(&mut r.vm, c, Some(a), false, true).unwrap(), Value::Object(Some(ra)), "no bParent");
    assert_eq!(record_for_parent(&mut r.vm, c, Some(a), true, false).unwrap(), Value::Object(Some(ra)), "a lone component");
    assert_eq!(record_for_parent(&mut r.vm, c, None, true, true).unwrap(), Value::Object(None), "no actor");
    assert!(!crate::awareness::vm::component_has_parent(&mut r.vm, c).unwrap(), "no awareness state: lone");
    let got = r.call(c, "Core.ToyComponent.GetTargetRecordFor", vec![Value::Object(Some(a)), Value::Bool(true)]).unwrap();
    assert_eq!(got, Value::Object(Some(ra)), "through the native, lone");
}

#[test]
fn pre_sol_check_call_preflights_stop_sequence_write_free() {
    use crate::awareness::vm::tests::decl;
    let mut r = start();
    let obj_cls = r.vm.space.classes.define("Toy.StopRoot", None, vec![]).unwrap();
    let o = PropKind::Object { class: obj_cls };
    let seq_props = vec![
        decl(&mut r.vm, "ParentSequence", o.clone()),
        decl(&mut r.vm, "ChildSequence", o.clone()),
        decl(&mut r.vm, "AttachedRule", o),
    ];
    let seq_cls = r.vm.space.classes.define("Toy.UnboundStopSeq", Some(obj_cls), seq_props).unwrap();
    let stop_f = r
        .vm
        .declare_function(
            ow_vm::api::FunctionDecl::native(
                ow_core::ObjectPath::parse("Toy.UnboundStopSeq.StopSequence").unwrap(),
                "Toy.UnboundStopSeq.StopSequence",
            )
            .with_owner(seq_cls),
        )
        .unwrap();
    // Intentionally leave StopSequence unbound: preflight_stop_sequence's Vm::check_call must reject write-free.
    r.vm.declare_method(seq_cls, "StopSequence", None, stop_f).unwrap();

    let parent = mk(&mut r.vm, seq_cls, "ParentSeq");
    let child = mk(&mut r.vm, seq_cls, "ChildSeq");
    r.set(parent, "ChildSequence", Value::Object(Some(child)));
    r.set(child, "ParentSequence", Value::Object(Some(parent)));

    let before = r.vm.space.heap.committed_writes();
    let err = notify_parent_child_finished(&mut r.vm, parent).unwrap_err();
    assert!(matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotPorted), "{err:?}");
    assert_eq!(r.vm.space.heap.committed_writes(), before, "unbound StopSequence must refuse write-free");
    assert_eq!(r.read(child, "ParentSequence"), Value::Object(Some(parent)));
    assert_eq!(r.read(parent, "ChildSequence"), Value::Object(Some(child)));
}
