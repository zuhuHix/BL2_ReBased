//! Tests of the hold kinds on invented classes and values (AGENTS.md rule 9), in both parity modes. The classes are
//! defined straight into the class table at the paths the natives read (`GearboxFramework.AIComponent`,
//! `Engine.Controller`), with only the properties they read. AI-assisted (Claude Code).

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};

use ow_attr::registry::AttributeSystem;
use ow_core::{Missing, ObjectPath, ParityMode};
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{ClassId, FuncId, ObjRef, StructId};
use ow_object::layout::{PropKind, PropertyDecl};
use ow_object::value::Value;
use ow_package::testkit::script::ScriptToy;
use ow_vm::api::{FunctionDecl, NativeCall, Vm};
use ow_vm::error::VmError;

use super::*;
use crate::hit::access::{array, field, get, set};

static NEXT: AtomicU32 = AtomicU32::new(0);

/// An invented world: a component class with the four lists and an `Owner`, a controller class, a pawn class with
/// the two motion vectors, a plain class, and the thirteen natives declared at their installed paths.
struct Env {
    vm: Vm,
    dir: PathBuf,
    component: ClassId,
    controller: ClassId,
    pawn: ClassId,
    thing: ClassId,
    vector: StructId,
    natives: Vec<(String, FuncId)>,
}

impl Drop for Env {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

impl Env {
    fn new(mode: ParityMode) -> Env {
        let dir = std::env::temp_dir().join(format!(
            "ow-combat-holds-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let core = {
            let mut t = ScriptToy::new(&[]);
            t.class("Object", 0);
            t.build()
        };
        let defs = DefStore::from_synthetic(
            &dir,
            &[("Core.upk", core.as_slice())],
            IdentityPolicy::FirstInScanOrder,
            mode,
        )
        .expect("store");
        let mut vm = Vm::new(
            ObjectSpace::new(),
            defs,
            Rc::new(AttributeSystem::new_empty()),
            mode,
        );
        let core_object = vm.find_class("Core.Object").unwrap();
        let root = vm
            .space
            .classes
            .define("Toy.ToyObject", Some(core_object), vec![])
            .unwrap();
        let o = PropKind::Object { class: root };
        let axes = ["X", "Y", "Z"].map(|n| decl(&mut vm, n, PropKind::Float)).to_vec();
        let vector = vm
            .space
            .classes
            .define_struct("Toy.ToyObject.Vector", None, axes)
            .unwrap();
        let pair = vec![
            decl(&mut vm, "HoldName", PropKind::Name),
            decl(&mut vm, "Tag", o.clone()),
        ];
        let hold = vm
            .space
            .classes
            .define_struct("Toy.ToyObject.AIHoldData", None, pair)
            .unwrap();
        let list = PropKind::Array(Box::new(PropKind::Struct(hold)));
        let mut props = vec![("Owner", o.clone())];
        // The fields the spawn's component update reads and writes (lane IMPL-SPAWN-COMPONENT-ATTACH).
        props.push(("Scene", o.clone()));
        for f in ["bAttached", "bNeedsReattach", "bNeedsUpdateTransform", "bSkipChildComponentUpdate"] {
            props.push((f, PropKind::Bool));
        }
        for (_, name) in KINDS {
            props.push((name, list.clone()));
        }
        let component = class(&mut vm, COMPONENT, root, &props);
        let controller = class(&mut vm, "Engine.Controller", root, &[("Pawn", o.clone())]);
        let pawn = class(
            &mut vm,
            "Toy.ToyPawn",
            root,
            &[
                ("Velocity", PropKind::Struct(vector)),
                ("Acceleration", PropKind::Struct(vector)),
            ],
        );
        let thing = class(&mut vm, "Toy.ToyThing", root, &[]);
        let mut natives = Vec::new();
        for (kind, _) in KINDS {
            for (name, ret) in [
                (format!("Hold{kind}"), None),
                (format!("Release{kind}"), None),
                (format!("{kind}OnHold"), Some(PropKind::Bool)),
            ] {
                let path = format!("{COMPONENT}.{name}");
                let params = if ret.is_none() {
                    vec![
                        decl(&mut vm, "HoldName", PropKind::Name),
                        decl(&mut vm, "Tag", o.clone()),
                    ]
                } else {
                    vec![]
                };
                let f = declare(&mut vm, component, &path, params, ret);
                natives.push((name, f));
            }
        }
        let f = declare(&mut vm, root, GET_AI_COMPONENT, vec![], Some(o));
        natives.push(("GetAIComponent".to_string(), f));
        Env {
            vm,
            dir,
            component,
            controller,
            pawn,
            thing,
            vector,
            natives,
        }
    }

    fn native(&self, name: &str) -> FuncId {
        self.natives.iter().find(|(n, _)| n == name).expect(name).1
    }

    fn make(&mut self, class: ClassId, name: &str) -> ObjRef {
        self.vm
            .space
            .alloc(class, name, None, Origin::Runtime)
            .unwrap()
    }

    fn call(&mut self, name: &str, this: ObjRef, args: Vec<Value>) -> Result<Value, VmError> {
        let f = self.native(name);
        Ok(self.vm.call(f, Some(this), args)?.ret)
    }

    fn hold(&mut self, verb: &str, this: ObjRef, reason: &str, tag: Option<ObjRef>) -> Result<Value, VmError> {
        let n = Value::Name(self.vm.space.names.intern(reason));
        self.call(verb, this, vec![n, Value::Object(tag)])
    }

    /// The (name, tag) pairs of `component`'s `list`.
    fn pairs(&mut self, component: ObjRef, list: &str) -> Vec<(String, Option<ObjRef>)> {
        let items = array(&mut self.vm, component, list).unwrap();
        items
            .iter()
            .map(|v| {
                let name = match field(&self.vm, v, "HoldName") {
                    Some(Value::Name(n)) => self.vm.space.names.text(n).into_owned(),
                    other => panic!("{other:?}"),
                };
                let tag = match field(&self.vm, v, "Tag") {
                    Some(Value::Object(o)) => o,
                    other => panic!("{other:?}"),
                };
                (name, tag)
            })
            .collect()
    }

    fn vector(&self, v: [f32; 3]) -> Value {
        Value::structure(self.vector, v.iter().map(|x| Value::Float(*x)).collect())
    }
}

fn decl(vm: &mut Vm, name: &str, kind: PropKind) -> PropertyDecl {
    PropertyDecl::new(vm.space.names.intern(name), kind)
}

fn class(vm: &mut Vm, path: &str, base: ClassId, props: &[(&str, PropKind)]) -> ClassId {
    let props = props.iter().map(|(n, k)| decl(vm, n, k.clone())).collect();
    vm.space.classes.define(path, Some(base), props).unwrap()
}

fn declare(
    vm: &mut Vm,
    owner: ClassId,
    path: &str,
    params: Vec<PropertyDecl>,
    result: Option<PropKind>,
) -> FuncId {
    let mut d = FunctionDecl::native(ObjectPath::parse(path).unwrap(), path).with_owner(owner);
    d.params = params
        .into_iter()
        .map(|p| p.with_flags(PropertyDecl::PARAM))
        .collect();
    d.result = result.map(|k| decl(vm, "ReturnValue", k).with_flags(PropertyDecl::RETURN));
    vm.declare_function(d).unwrap()
}

fn not_ported(e: &VmError) -> bool {
    matches!(e, VmError::NotYet(n) if n.missing == Missing::NotPorted)
}

/// Each kind: a None tag does nothing, a pair is appended once, a release of a pair not there or with a None tag does
/// nothing, the pair's release empties the list; the other lists are untouched.
#[test]
fn each_kind_keeps_name_and_tag_pairs_on_its_own_list() {
    let mut e = Env::new(ParityMode::Off);
    register(&mut e.vm).unwrap();
    for (kind, list) in KINDS {
        let component = e.make(e.component, "ToyComponent_0");
        let (t, u) = (e.make(e.thing, "ToyTag_0"), e.make(e.thing, "ToyTag_1"));
        let on = format!("{kind}OnHold");
        let (hold, release) = (format!("Hold{kind}"), format!("Release{kind}"));
        assert_eq!(e.call(&on, component, vec![]).unwrap(), Value::Bool(false), "{kind}");
        e.hold(&hold, component, "Safe", None).unwrap();
        assert!(e.pairs(component, list).is_empty(), "{kind}: a None tag holds nothing");
        e.hold(&hold, component, "Safe", Some(t)).unwrap();
        e.hold(&hold, component, "Safe", Some(t)).unwrap();
        e.hold(&hold, component, "Safe", Some(u)).unwrap();
        e.hold(&hold, component, "Other", Some(u)).unwrap();
        assert_eq!(
            e.pairs(component, list),
            [
                ("Safe".to_string(), Some(t)),
                ("Safe".to_string(), Some(u)),
                ("Other".to_string(), Some(u))
            ],
            "{kind}: appended at the end, the same pair not twice"
        );
        assert_eq!(e.call(&on, component, vec![]).unwrap(), Value::Bool(true), "{kind}");
        for (_, other) in KINDS.iter().filter(|(k, _)| *k != kind) {
            assert!(e.pairs(component, other).is_empty(), "{kind} left {other} alone");
        }
        e.hold(&release, component, "Other", None).unwrap();
        e.hold(&release, component, "Missing", Some(u)).unwrap();
        assert_eq!(e.pairs(component, list).len(), 3, "{kind}: nothing released");
        for (name, tag) in [("Other", u), ("Safe", u), ("Safe", t)] {
            e.hold(&release, component, name, Some(tag)).unwrap();
        }
        assert!(e.pairs(component, list).is_empty(), "{kind}");
        assert_eq!(e.call(&on, component, vec![]).unwrap(), Value::Bool(false), "{kind}");
    }
}

/// Order-preserving release across all four base hold kinds (`NATIVE_HOLDS_AND_FUNC_NAME_GAPS.md` §2.1):
/// removing first, middle, or duplicate matching `(HoldName, Tag)` entries removes every match and keeps the exact
/// relative order of all remaining entries; releasing an absent pair or `None` tag writes nothing.
#[test]
fn release_removes_all_matching_entries_preserving_order() {
    let mut e = Env::new(ParityMode::Off);
    register(&mut e.vm).unwrap();
    let t = e.make(e.thing, "ToyTag_0");
    for (kind, list) in KINDS {
        let component = e.make(e.component, "ToyComponent_0");
        let hold = format!("Hold{kind}");
        let release = format!("Release{kind}");
        for name in ["A", "B", "C"] {
            e.hold(&hold, component, name, Some(t)).unwrap();
        }
        // Release first (`A`) -> [B, C].
        e.hold(&release, component, "A", Some(t)).unwrap();
        assert_eq!(e.pairs(component, list), [("B".into(), Some(t)), ("C".into(), Some(t))], "{kind}: first removed");
        // Push D -> [B, C, D], release middle (`C`) -> [B, D].
        e.hold(&hold, component, "D", Some(t)).unwrap();
        e.hold(&release, component, "C", Some(t)).unwrap();
        assert_eq!(e.pairs(component, list), [("B".into(), Some(t)), ("D".into(), Some(t))], "{kind}: middle removed");
        // Pre-populate duplicate matching entries [A, B, A, C], release A -> [B, C].
        let hold_ty = e.vm.space.classes.struct_by_path("Toy.ToyObject.AIHoldData").unwrap();
        let mk = |vm: &mut Vm, s: &str| {
            Value::structure(hold_ty, vec![Value::Name(vm.space.names.intern(s)), Value::Object(Some(t))])
        };
        let dup_list = vec![mk(&mut e.vm, "A"), mk(&mut e.vm, "B"), mk(&mut e.vm, "A"), mk(&mut e.vm, "C")];
        set(&mut e.vm, component, list, Value::array(dup_list)).unwrap();
        e.hold(&release, component, "A", Some(t)).unwrap();
        assert_eq!(e.pairs(component, list), [("B".into(), Some(t)), ("C".into(), Some(t))], "{kind}: duplicates removed");
        // Release absent pair or None tag: exact no-op (zero writes).
        let writes = e.vm.space.heap.committed_writes();
        e.hold(&release, component, "Missing", Some(t)).unwrap();
        e.hold(&release, component, "B", None).unwrap();
        assert_eq!(e.vm.space.heap.committed_writes(), writes, "{kind}: no-op writes nothing");
    }
}

/// `HoldMovement` motion side effect (`NATIVE_HOLDS_AND_FUNC_NAME_GAPS.md` §2.2):
/// - `Owner` deriving from `Engine.Controller` with base `Controller.Pawn` set zeroes `Pawn.Velocity` and
///   `Pawn.Acceleration` to `(0.0, 0.0, 0.0)` on new-pair append;
/// - reads base `Controller.Pawn` (NOT `MyWillowPawn` on `WillowMind`);
/// - duplicate `(HoldName, Tag)` is a complete no-op (leaves `Velocity`/`Acceleration` untouched);
/// - absent `Owner`, non-`Controller` `Owner`, or absent `Controller.Pawn` appends without touching motion;
/// - preflight failures (unloaded `Owner`/`Pawn` -> `NotPorted`, missing/mistyped `Velocity`/`Acceleration` -> `Script`)
///   leave `MovementHolds` untouched (zero partial writes).
#[test]
fn hold_movement_zeroes_pawn_velocity_and_acceleration_with_write_free_preflight() {
    let mut e = Env::new(ParityMode::Off);
    register(&mut e.vm).unwrap();
    let root = e.vm.space.classes.by_path("Toy.ToyObject").unwrap();
    let o = PropKind::Object { class: root };
    let willow_mind = class(&mut e.vm, "WillowGame.WillowMind", e.controller, &[("MyWillowPawn", o.clone())]);

    let component = e.make(e.component, "ToyComponent");
    let controller = e.make(e.controller, "ToyController");
    let pawn = e.make(e.pawn, "ToyPawn");
    let tag = e.make(e.thing, "ToyTag");
    set(&mut e.vm, component, "Owner", Value::Object(Some(controller))).unwrap();
    set(&mut e.vm, controller, "Pawn", Value::Object(Some(pawn))).unwrap();
    let motion = e.vector([10.0, -20.0, 30.0]);
    let zero = e.vector([0.0, 0.0, 0.0]);
    set(&mut e.vm, pawn, "Velocity", motion.clone()).unwrap();
    set(&mut e.vm, pawn, "Acceleration", motion.clone()).unwrap();

    // 1. New pair appends and zeroes Velocity + Acceleration.
    e.hold("HoldMovement", component, "Safe", Some(tag)).unwrap();
    assert_eq!(e.pairs(component, "MovementHolds"), [("Safe".into(), Some(tag))]);
    assert_eq!(get(&mut e.vm, pawn, "Velocity").unwrap(), Some(zero.clone()));
    assert_eq!(get(&mut e.vm, pawn, "Acceleration").unwrap(), Some(zero.clone()));

    // 2. Duplicate pair leaves motion untouched (zero writes).
    set(&mut e.vm, pawn, "Velocity", motion.clone()).unwrap();
    set(&mut e.vm, pawn, "Acceleration", motion.clone()).unwrap();
    let writes = e.vm.space.heap.committed_writes();
    e.hold("HoldMovement", component, "Safe", Some(tag)).unwrap();
    assert_eq!(e.vm.space.heap.committed_writes(), writes, "duplicate is a no-op");
    assert_eq!(get(&mut e.vm, pawn, "Velocity").unwrap(), Some(motion.clone()));
    assert_eq!(get(&mut e.vm, pawn, "Acceleration").unwrap(), Some(motion.clone()));

    // Release has no motion side effect.
    e.hold("ReleaseMovement", component, "Safe", Some(tag)).unwrap();
    assert!(e.pairs(component, "MovementHolds").is_empty());
    assert_eq!(get(&mut e.vm, pawn, "Velocity").unwrap(), Some(motion.clone()));

    // 3. WillowMind with Pawn absent and MyWillowPawn set: reads Controller.Pawn (NOT MyWillowPawn).
    let mind = e.make(willow_mind, "ToyWillowMind");
    set(&mut e.vm, mind, "MyWillowPawn", Value::Object(Some(pawn))).unwrap();
    set(&mut e.vm, component, "Owner", Value::Object(Some(mind))).unwrap();
    e.hold("HoldMovement", component, "MindHold", Some(tag)).unwrap();
    assert_eq!(e.pairs(component, "MovementHolds"), [("MindHold".into(), Some(tag))]);
    assert_eq!(get(&mut e.vm, pawn, "Velocity").unwrap(), Some(motion.clone()), "MyWillowPawn untouched");
    assert_eq!(get(&mut e.vm, pawn, "Acceleration").unwrap(), Some(motion.clone()));

    // When WillowMind's base Controller.Pawn IS set, new hold zeroes it.
    set(&mut e.vm, mind, "Pawn", Value::Object(Some(pawn))).unwrap();
    e.hold("HoldMovement", component, "MindHold2", Some(tag)).unwrap();
    assert_eq!(get(&mut e.vm, pawn, "Velocity").unwrap(), Some(zero.clone()));
    assert_eq!(get(&mut e.vm, pawn, "Acceleration").unwrap(), Some(zero.clone()));

    // 4. Non-Controller Owner (a Pawn): appends without touching motion.
    set(&mut e.vm, pawn, "Velocity", motion.clone()).unwrap();
    set(&mut e.vm, pawn, "Acceleration", motion.clone()).unwrap();
    set(&mut e.vm, component, "Owner", Value::Object(Some(pawn))).unwrap();
    e.hold("HoldMovement", component, "PawnOwner", Some(tag)).unwrap();
    assert_eq!(get(&mut e.vm, pawn, "Velocity").unwrap(), Some(motion.clone()));

    // 5. Preflight failures leave MovementHolds untouched (zero writes):
    // 5a. Unloaded Owner -> NotPorted, zero writes.
    let cold_ctrl = e.vm.space.alloc_stand_in(e.controller, "ColdCtrl", Origin::Default { class: e.controller }).unwrap();
    set(&mut e.vm, component, "Owner", Value::Object(Some(cold_ctrl))).unwrap();
    let writes = e.vm.space.heap.committed_writes();
    let len_before = e.pairs(component, "MovementHolds").len();
    let err = e.hold("HoldMovement", component, "ColdOwnerHold", Some(tag)).unwrap_err();
    assert!(not_ported(&err), "{err}");
    assert_eq!(e.vm.space.heap.committed_writes(), writes, "zero partial writes on unloaded Owner");
    assert_eq!(e.pairs(component, "MovementHolds").len(), len_before);

    // 5b. Unloaded Controller.Pawn -> NotPorted, zero writes.
    let cold_pawn = e.vm.space.alloc_stand_in(e.pawn, "ColdPawn", Origin::Default { class: e.pawn }).unwrap();
    set(&mut e.vm, controller, "Pawn", Value::Object(Some(cold_pawn))).unwrap();
    set(&mut e.vm, component, "Owner", Value::Object(Some(controller))).unwrap();
    let writes = e.vm.space.heap.committed_writes();
    let err = e.hold("HoldMovement", component, "ColdPawnHold", Some(tag)).unwrap_err();
    assert!(not_ported(&err), "{err}");
    assert_eq!(e.vm.space.heap.committed_writes(), writes, "zero partial writes on unloaded Pawn");
    assert_eq!(e.pairs(component, "MovementHolds").len(), len_before);

    // 5c. Missing/mistyped Velocity or Acceleration -> Script error, zero writes.
    let bad_pawn_cls = class(&mut e.vm, "Toy.BadMotionPawn", root, &[("Velocity", PropKind::Int)]);
    let bad_pawn = e.make(bad_pawn_cls, "BadPawn");
    set(&mut e.vm, controller, "Pawn", Value::Object(Some(bad_pawn))).unwrap();
    let writes = e.vm.space.heap.committed_writes();
    let err = e.hold("HoldMovement", component, "BadMotionHold", Some(tag)).unwrap_err();
    assert!(matches!(err, VmError::Script { .. }), "{err}");
    assert_eq!(e.vm.space.heap.committed_writes(), writes, "zero partial writes on mistyped Velocity");
    assert_eq!(e.pairs(component, "MovementHolds").len(), len_before);
}

/// `WillowAIComponent` and any subclass of `AIComponent` keep the base routines of all four kinds; non-`AIComponent`
/// receivers fail with a script error (not `NotRead`).
#[test]
fn willow_components_keep_the_four_kinds_routines() {
    let mut e = Env::new(ParityMode::Off);
    register(&mut e.vm).unwrap();
    let base = e.component;
    let willow = class(&mut e.vm, WILLOW_COMPONENT, base, &[]);
    let component = e.make(willow, "ToyWillowComponent");
    let tag = e.make(e.thing, "ToyTag");
    for (kind, list) in KINDS {
        e.hold(&format!("Hold{kind}"), component, "Safe", Some(tag)).unwrap();
        assert_eq!(e.pairs(component, list), vec![("Safe".to_string(), Some(tag))], "{kind}");
        assert_eq!(e.call(&format!("{kind}OnHold"), component, vec![]).unwrap(), Value::Bool(true), "{kind}");
        e.hold(&format!("Release{kind}"), component, "Safe", Some(tag)).unwrap();
        assert!(e.pairs(component, list).is_empty(), "{kind}");
    }
}

/// Hierarchy admission (`NATIVE_HOLDS_AND_FUNC_NAME_GAPS.md` §3.1): any synthetic subclass of `AIComponent` succeeds
/// for all four base kinds, while a non-`AIComponent` receiver fails with `VmError::Script` (not `NotRead`).
#[test]
fn ai_component_hierarchy_admits_subclasses_and_rejects_non_descendants() {
    let mut e = Env::new(ParityMode::Off);
    register(&mut e.vm).unwrap();
    let base = e.component;
    let subclass = class(&mut e.vm, "WillowGame.ToyOtherAIComponent", base, &[]);
    let component = e.make(subclass, "ToyOtherComponent");
    let tag = e.make(e.thing, "ToyTag");
    for (kind, list) in KINDS {
        e.hold(&format!("Hold{kind}"), component, "Safe", Some(tag)).unwrap();
        assert_eq!(e.call(&format!("{kind}OnHold"), component, vec![]).unwrap(), Value::Bool(true), "{kind}");
        e.hold(&format!("Release{kind}"), component, "Safe", Some(tag)).unwrap();
        assert!(e.pairs(component, list).is_empty(), "{kind}");
    }
    // Non-AIComponent receiver -> VmError::Script (not NotRead).
    let wrong = e.make(e.thing, "NotAComponent");
    for (kind, _) in KINDS {
        for verb in [format!("Hold{kind}"), format!("Release{kind}")] {
            let err = e.hold(&verb, wrong, "Safe", Some(tag)).unwrap_err();
            assert!(matches!(err, VmError::Script { .. }), "{verb}: {err}");
        }
        let err = e.call(&format!("{kind}OnHold"), wrong, vec![]).unwrap_err();
        assert!(matches!(err, VmError::Script { .. }), "{kind}OnHold: {err}");
    }
    assert!(e.vm.native_shadows().is_empty());
}

/// #518's three counters (heap committed writes, store load transitions, generator draws), then every heap object's
/// class, slots and origin and the store's load state: equal before and after means nothing was written, made, loaded
/// or drawn.
fn fingerprint(vm: &Vm) -> String {
    let counters = format!("{} {} {}\n", vm.space.heap.committed_writes(), (vm.defs.load_transitions() + vm.class_code_loads()), vm.rng.draws());
    let objects: String = vm
        .space
        .heap
        .handles()
        .into_iter()
        .map(|h| {
            let o = vm.space.heap.get(h).unwrap();
            format!("{h:?} {:?} {:?} {:?} {}\n", o.class, o.origin, o.slots, vm.defs.is_unloaded(&vm.space, h))
        })
        .collect();
    counters + &objects
}

/// An invented `GearboxMind` (with `AIComponent`) and a `WillowMind` under it, at the paths the native reads.
fn minds(e: &mut Env) -> (ClassId, ClassId) {
    let root = e.vm.space.classes.by_path("Toy.ToyObject").unwrap();
    let o = PropKind::Object { class: root };
    let gearbox = class(&mut e.vm, MIND, root, &[("AIComponent", o)]);
    let willow = class(&mut e.vm, "WillowGame.WillowMind", gearbox, &[]);
    (gearbox, willow)
}

/// `GetAIComponent` in Off (NATIVE_GEARBOXMIND_GETAICOMPONENT.md section 3): the mind's own `AIComponent` as it is,
/// on a `GearboxMind` and on a `WillowMind` alike; None stays None and nothing is made; a stand-in handle is returned
/// as the handle, unread. Each call leaves every heap object and the store as they were.
#[test]
fn get_ai_component_answers_the_mind_s_own_component() {
    let mut e = Env::new(ParityMode::Off);
    register(&mut e.vm).unwrap();
    let (gearbox, willow) = minds(&mut e);
    let component = e.make(e.component, "ToyComponent_0");
    let stand_in = e.vm.space.alloc_stand_in(e.component, "ToyStandIn", Origin::Resource { package: 0, index: -1 }).unwrap();
    for (mind_class, value) in [
        (gearbox, Some(component)),
        (willow, Some(component)),
        (willow, None),
        (gearbox, Some(stand_in)),
    ] {
        let mind = e.make(mind_class, "ToyMind_0");
        set(&mut e.vm, mind, "AIComponent", Value::Object(value)).unwrap();
        let before = fingerprint(&e.vm);
        assert_eq!(e.call("GetAIComponent", mind, vec![]).unwrap(), Value::Object(value));
        assert_eq!(fingerprint(&e.vm), before, "nothing written, made or loaded");
    }
}

/// A call with no receiver, or on a class outside `GearboxMind` (here a controller), is a `VmError::Script`.
#[test]
fn get_ai_component_refuses_malformed_calls_as_script_errors() {
    let mut e = Env::new(ParityMode::Off);
    register(&mut e.vm).unwrap();
    minds(&mut e);
    let f = e.native("GetAIComponent");
    let err = e.vm.call(f, None, vec![]).unwrap_err();
    assert!(matches!(err, VmError::Script { .. }), "no receiver: {err:?}");
    let controller = e.make(e.controller, "ToyController");
    let err = e.vm.call(f, Some(controller), vec![]).unwrap_err();
    assert!(matches!(&err, VmError::Script { message, .. } if message.contains("is not a GearboxMind")), "{err:?}");
}

/// A `GearboxMind` class that declares no `AIComponent`, and one whose `AIComponent` is an int holding an int: each a
/// `VmError::Script` naming the problem, with nothing written, made, loaded or drawn. Each case defines its own
/// `GearboxMind` (the class path is defined once per class table).
#[test]
fn a_mind_without_an_object_ai_component_is_a_script_error() {
    for (props, value, wanted) in [
        (vec![], None, "declares no AIComponent"),
        (vec![("AIComponent", PropKind::Int)], Some(Value::Int(3)), "not an object"),
    ] {
        let mut e = Env::new(ParityMode::Off);
        register(&mut e.vm).unwrap();
        let root = e.vm.space.classes.by_path("Toy.ToyObject").unwrap();
        let mind_class = class(&mut e.vm, MIND, root, &props);
        let mind = e.make(mind_class, "ToyMind_3");
        if let Some(v) = value {
            set(&mut e.vm, mind, "AIComponent", v).unwrap();
        }
        let before = fingerprint(&e.vm);
        let err = e.call("GetAIComponent", mind, vec![]).unwrap_err();
        assert!(matches!(&err, VmError::Script { message, .. } if message.contains(wanted)), "{wanted}: {err:?}");
        assert_eq!(fingerprint(&e.vm), before, "{wanted}: nothing written, made, loaded or drawn");
    }
}

/// Under Reference this pack binds nothing (the `hit.rs` stand-in answers there); a key bound first keeps its binding.
#[test]
fn reference_binds_nothing_and_a_key_bound_first_is_kept() {
    for mode in [ParityMode::Off, ParityMode::Reference] {
        let mut e = Env::new(mode);
        let taken = e.native("DialogOnHold");
        let key = e.vm.function(taken).unwrap().native_key.clone().unwrap();
        e.vm
            .register_native(&key, Rc::new(|_c: &mut NativeCall<'_>| Ok(Value::Bool(true))))
            .unwrap();
        register(&mut e.vm).unwrap();
        if mode == ParityMode::Reference {
            for (name, f) in e.natives.clone() {
                if name == "DialogOnHold" {
                    continue;
                }
                let key = e.vm.function(f).unwrap().native_key.clone().unwrap();
                assert!(!e.vm.has_native(&key), "{name}: unbound under Reference");
            }
        }
        let component = e.make(e.component, "ToyComponent_0");
        assert_eq!(e.call("DialogOnHold", component, vec![]).unwrap(), Value::Bool(true), "{mode:?}: kept");
    }
}

#[test]
fn callers_and_missing_layout_errors_are_not_silently_accepted() {
    let mut e = Env::new(ParityMode::Off);
    register(&mut e.vm).unwrap();
    let f = e.native("GodOnHold");
    assert!(e.vm.call(f, None, vec![]).is_err());
    let component = e.make(e.component, "ToyOne");
    let other = e.make(e.component, "ToyTwo");
    let tag = e.make(e.thing, "ToyTag");
    e.hold("HoldGod", component, "Safe", Some(tag)).unwrap();
    assert_eq!(e.call("GodOnHold", other, vec![]).unwrap(), Value::Bool(false));
    // Omitted VM arguments receive defaults; a default null tag is a no-op.
    e.call("HoldGod", component, vec![]).unwrap();
    assert_eq!(e.pairs(component, "GodHolds").len(), 1);
}

/// The template test reads only the heap (NATIVE_GEARBOXMIND_GETAICOMPONENT.md at 660d0b32): an `AIComponent` outered
/// to an `Origin::Default` object, or to an object named `Default__...`, is `NotYet { NotRead }`; a component outered to
/// a plain object is answered. Nothing is written, made or loaded either way.
#[test]
fn a_template_component_is_not_read() {
    let mut e = Env::new(ParityMode::Off);
    register(&mut e.vm).unwrap();
    let (gearbox, willow) = minds(&mut e);
    let class_default = e.vm.space.alloc(willow, "ToyDefaultMind", None, Origin::Default { class: willow }).unwrap();
    let exported_default = e.vm.space.alloc(willow, "Default__WillowMind", None, Origin::Runtime).unwrap();
    let plain = e.make(e.thing, "ToyOwner");
    for (outer, template) in [(class_default, true), (exported_default, true), (plain, false)] {
        let component = e.vm.space.alloc(e.component, "ToyAIComponent", Some(outer), Origin::Runtime).unwrap();
        let mind = e.make(gearbox, "ToyMind_1");
        set(&mut e.vm, mind, "AIComponent", Value::Object(Some(component))).unwrap();
        let before = fingerprint(&e.vm);
        let r = e.call("GetAIComponent", mind, vec![]);
        if template {
            let err = r.unwrap_err();
            assert!(matches!(&err, VmError::NotYet(n) if n.missing == Missing::NotPorted && n.what == TEMPLATE_COMPONENT
                && n.record == RECORD_GET_AI_COMPONENT), "{err}");
        } else {
            assert_eq!(r.unwrap(), Value::Object(Some(component)));
        }
        assert_eq!(fingerprint(&e.vm), before, "nothing written, made or loaded");
    }
}

/// `GearboxFramework.upk` (invented): `GearboxMind` with `AIComponent`. `GD_ToyMinds.upk` (invented): `Holder`, a mind
/// whose `AIComponent` names `Peer`, another mind export, so reading the loaded holder gives `Peer` as an unloaded
/// definition handle.
fn mind_packages() -> (Vec<u8>, Vec<u8>) {
    let framework = {
        let mut t = ScriptToy::with_imports(&["Class", "ObjectProperty"]);
        let object = t.class("Object", 0);
        let mind = t.class("GearboxMind", object);
        t.prop("Object", mind, "AIComponent", 0, object);
        t.p.build()
    };
    let minds = {
        let mut t = ScriptToy::with_imports(&["Class"]);
        let package = t.p.add_import("Core", "Package", 0, "GearboxFramework");
        let mind = t.p.add_import("Core", "Class", package, "GearboxMind");
        let mut body = ow_package::testkit::ints(&[0]);
        body.extend_from_slice(&t.none);
        let peer = t.p.add_export(mind, "Peer", body);
        let mut holder = ow_package::testkit::ints(&[0]);
        holder.extend(t.p.tag("AIComponent", "ObjectProperty", &ow_package::testkit::ints(&[peer])));
        holder.extend_from_slice(&t.none);
        t.p.add_export(mind, "Holder", holder);
        t.p.build()
    };
    (framework, minds)
}

/// A mind that is itself an unloaded definition handle is `NotYet { NotRead }` naming it, and it is not loaded.
#[test]
fn an_unloaded_mind_is_not_read_and_not_loaded() {
    let dir = std::env::temp_dir().join(format!("ow-combat-minds-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
    let _ = std::fs::remove_dir_all(&dir);
    let (framework, minds) = mind_packages();
    let files: [(&str, &[u8]); 2] = [("GearboxFramework.upk", &framework), ("GD_ToyMinds.upk", &minds)];
    let defs = DefStore::from_synthetic(&dir, &files, IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
    let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), ParityMode::Off);
    let path = ObjectPath::parse("GD_ToyMinds.Holder").unwrap();
    let holder = vm.defs.find(&mut vm.space, &path).unwrap().unwrap();
    let Value::Object(Some(peer)) = get(&mut vm, holder, "AIComponent").unwrap().unwrap() else {
        panic!("the holder names its peer")
    };
    assert!(vm.defs.is_unloaded(&vm.space, peer), "a genuinely unloaded handle");
    let before = fingerprint(&vm);
    let err = mind_ai_component(&vm, peer).unwrap_err();
    assert!(
        matches!(&err, VmError::NotYet(n) if n.missing == Missing::NotPorted && n.what.contains("Peer is an unloaded definition handle")),
        "{err}"
    );
    assert_eq!(fingerprint(&vm), before, "not loaded");
    assert!(vm.defs.is_unloaded(&vm.space, peer));
    drop(vm);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The spawn's component update sets `Owner` on the AI component: when attached to a non-`Controller` actor,
/// `HoldMovement` appends without touching motion; when attached to a `Controller` whose `Pawn` is set, `HoldMovement`
/// appends and zeroes `Pawn.Velocity` and `Pawn.Acceleration`.
#[test]
fn the_spawn_s_attach_feeds_hold_movement_owner_check() {
    let mut e = Env::new(ParityMode::Off);
    register(&mut e.vm).unwrap();
    ow_world::actors::add_empty_scene(&mut e.vm).unwrap();
    let root = e.vm.space.classes.by_path("Toy.ToyObject").unwrap();
    let o = PropKind::Object { class: root };
    let arrays = [("Components", PropKind::Array(Box::new(o.clone()))), ("AllComponents", PropKind::Array(Box::new(o)))];
    let actor_class = class(&mut e.vm, "Toy.ToyMindActor", root, &arrays);
    let actor = e.make(actor_class, "ToyMind_9");
    let component = e.make(e.component, "ToyAIComponent_9");
    set(&mut e.vm, actor, "Components", Value::array(vec![Value::Object(Some(component))])).unwrap();
    let tag = e.make(e.thing, "ToyTag");
    e.hold("HoldMovement", component, "Before", Some(tag)).unwrap();
    let instancing = ow_world::actors::Plan { template: actor, originals: vec![component], inherited: vec![] };
    let plan = ow_world::actors::component_attach::plan(&e.vm, actor, &instancing).unwrap();
    ow_world::actors::component_attach::apply(&mut e.vm, actor, &plan, &[(component, component)]).unwrap();
    assert_eq!(get(&mut e.vm, component, "Owner").unwrap(), Some(Value::Object(Some(actor))));
    // Non-Controller actor: HoldMovement succeeds and appends cleanly.
    e.hold("HoldMovement", component, "After", Some(tag)).unwrap();
    let names: Vec<String> = e.pairs(component, "MovementHolds").into_iter().map(|(n, _)| n).collect();
    assert_eq!(names, ["Before", "After"]);
}

// ---------------------------------------------------------------------------------------------------------------
// `WillowAIComponent.PhaseLockOnHold` (NATIVE_WILLOWAICOMPONENT_QUERYINTERFACE.md; lane
// IMPL-WILLOWAICOMPONENT-QUERYINTERFACE), on an invented `WillowGame.upk`
// ---------------------------------------------------------------------------------------------------------------

/// How the invented `WillowAIComponent` declares `PhaseLockHolds`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum PhaseLockField {
    Array,
    Missing,
    Int,
}

/// The invented `WillowGame.upk`: `Object`; `WillowAIComponent` with `PhaseLockHolds` as `field` says;
/// `ToySubWillowAIComponent` under it; and a holder whose `Held` names `ToyLazyComponent_0`, a `WillowAIComponent`
/// export the store keeps unloaded until it is loaded.
fn willow_package(field: PhaseLockField) -> Vec<u8> {
    let mut t = ScriptToy::new(&["Object", "Array", "Int"]);
    let object = t.class("Object", 0);
    let component = t.class("WillowAIComponent", object);
    match field {
        PhaseLockField::Array => {
            let array = t.p.next_export();
            t.prop("Array", component, "PhaseLockHolds", 0, array + 1);
            t.prop("Object", array, "PhaseLockHolds", 0, object);
        }
        PhaseLockField::Int => {
            t.prop("Int", component, "PhaseLockHolds", 0, 0);
        }
        PhaseLockField::Missing => {}
    }
    t.class("ToySubWillowAIComponent", component);
    let holder = t.class("ToyHolder", object);
    t.prop("Object", holder, "Held", 0, object);
    let held = t.p.next_export() + 1;
    let mut payload = ow_package::testkit::ints(&[0]);
    payload.extend(t.p.object_tag("Held", held));
    payload.extend_from_slice(&t.none);
    t.p.add_export_with(ow_package::testkit::Export::new(holder, "ToyHolder_0", payload));
    let mut payload = ow_package::testkit::ints(&[0]);
    payload.extend_from_slice(&t.none);
    t.p.add_export_with(ow_package::testkit::Export::new(component, "ToyLazyComponent_0", payload));
    t.build()
}

struct PhaseEnv {
    vm: Vm,
    dir: PathBuf,
    native: FuncId,
}

impl Drop for PhaseEnv {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// #518's counters: heap committed writes, generator draws and definition-store load transitions.
fn counters(vm: &Vm) -> (u64, u64, u64) {
    (vm.space.heap.committed_writes(), vm.rng.draws(), (vm.defs.load_transitions() + vm.class_code_loads()))
}

impl PhaseEnv {
    fn new(field: PhaseLockField) -> PhaseEnv {
        let dir = std::env::temp_dir().join(format!(
            "ow-combat-phase-lock-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let package = willow_package(field);
        let defs = DefStore::from_synthetic(
            &dir,
            &[("WillowGame.upk", package.as_slice())],
            IdentityPolicy::FirstInScanOrder,
            ParityMode::Off,
        )
        .expect("store");
        let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), ParityMode::Off);
        let class = vm.find_class(WILLOW_COMPONENT).unwrap();
        vm.find_class("WillowGame.ToySubWillowAIComponent").unwrap();
        let native = declare(&mut vm, class, PHASE_LOCK_ON_HOLD, vec![], Some(PropKind::Bool));
        register(&mut vm).unwrap();
        PhaseEnv { vm, dir, native }
    }

    fn make(&mut self, path: &str, name: &str) -> ObjRef {
        let class = self.vm.find_class(path).unwrap();
        self.vm.instantiate(class, name).unwrap()
    }

    /// The holder's unloaded `ToyLazyComponent_0`.
    fn lazy(&mut self) -> ObjRef {
        let path = ObjectPath::parse("WillowGame.ToyHolder_0").unwrap();
        let holder = self.vm.defs.find(&mut self.vm.space, &path).unwrap().unwrap();
        let class = self.vm.space.heap.get(holder).unwrap().class;
        let p = self.vm.space.prop(class, "Held").unwrap();
        let Value::Object(Some(o)) = self.vm.space.read(holder, ow_object::ids::PropAddr::scalar(p)).unwrap().clone()
        else {
            panic!("a held component")
        };
        assert!(self.vm.defs.is_unloaded(&self.vm.space, o), "the fixture's component is a lazy handle");
        o
    }

    /// The native on `this`, checked write-, load- and draw-free on every path.
    fn ask(&mut self, this: Option<ObjRef>) -> Result<Value, VmError> {
        let before = counters(&self.vm);
        let r = self.vm.call(self.native, this, vec![]).map(|r| r.ret);
        assert_eq!(counters(&self.vm), before, "no write, draw or load: {r:?}");
        r
    }
}

fn script_message(r: Result<Value, VmError>) -> String {
    match r {
        Err(VmError::Script { message, .. }) => message,
        other => panic!("expected a Script error, got {other:?}"),
    }
}

fn phase_not_ported(r: Result<Value, VmError>, words: &str) {
    match r {
        Err(VmError::NotYet(n)) => {
            assert_eq!(n.missing, Missing::NotPorted, "{n}");
            assert_eq!(n.record, RECORD_PHASE_LOCK, "{n}");
            assert!(n.what.contains(words), "{n}");
        }
        other => panic!("expected NotYet NotPorted naming {words:?}, got {other:?}"),
    }
}

/// `WillowAIComponent` and its subclasses: false with no entry, true with one; the list is unchanged.
#[test]
fn phase_lock_on_hold_is_whether_the_list_has_an_entry() {
    let mut e = PhaseEnv::new(PhaseLockField::Array);
    let me = e.make(WILLOW_COMPONENT, "ToyComponent_0");
    assert_eq!(e.ask(Some(me)).unwrap(), Value::Bool(false));
    let tag = e.make("WillowGame.Object", "ToyTag_0");
    set(&mut e.vm, me, "PhaseLockHolds", Value::array(vec![Value::Object(Some(tag))])).unwrap();
    assert_eq!(e.ask(Some(me)).unwrap(), Value::Bool(true));
    assert_eq!(array(&mut e.vm, me, "PhaseLockHolds").unwrap(), vec![Value::Object(Some(tag))], "unchanged");
}

/// Hierarchy admission and residency: no object is `Script`; a subclass of `WillowAIComponent` succeeds; a non-
/// `WillowAIComponent` receiver is `Script`; an unloaded receiver is `NotPorted` and stays unloaded.
#[test]
fn phase_lock_on_hold_admits_subclasses_and_refuses_wrong_class_or_unloaded() {
    let mut e = PhaseEnv::new(PhaseLockField::Array);
    assert!(script_message(e.ask(None)).contains("called without an object"));
    let sub = e.make("WillowGame.ToySubWillowAIComponent", "ToySub_0");
    assert_eq!(e.ask(Some(sub)).unwrap(), Value::Bool(false));
    let wrong = e.make("WillowGame.Object", "Wrong_0");
    assert!(script_message(e.ask(Some(wrong))).contains("is not a WillowGame.WillowAIComponent"));
    let lazy = e.lazy();
    phase_not_ported(e.ask(Some(lazy)), "the component is an unloaded definition handle");
    assert!(e.vm.defs.is_unloaded(&e.vm.space, lazy), "still not loaded");
}

/// `PhaseLockHolds` undeclared or not declared an array is `Script`, before the unloaded check: an unloaded receiver
/// gets the same `Script` error, and stays unloaded.
#[test]
fn phase_lock_on_hold_checks_the_field_before_the_unloaded_receiver() {
    for (field, words) in [
        (PhaseLockField::Missing, "declares no PhaseLockHolds"),
        (PhaseLockField::Int, "PhaseLockHolds is not an array"),
    ] {
        let mut e = PhaseEnv::new(field);
        let me = e.make(WILLOW_COMPONENT, "ToyComponent_0");
        assert!(script_message(e.ask(Some(me))).contains(words), "{field:?}");
        let lazy = e.lazy();
        assert!(script_message(e.ask(Some(lazy))).contains(words), "{field:?}: the field check comes first");
        assert!(e.vm.defs.is_unloaded(&e.vm.space, lazy), "{field:?}: still not loaded");
    }
}

/// Lane IMPL-PHASELOCK-TARGETING-AND-HOLDS (`NATIVE_STATUS_EFFECTS_APPLY_AND_PHASELOCK.md` section 4, decision
/// `2026-12-04-17`; review r1 of #842 findings 1 and 3): `WillowAIBlackboardComponent`, `WillowAIDenComponent`, and
/// `WillowAIEncounterComponent` behave identically to `WillowAIComponent` across `HoldPhaseLock` / `PhaseLockOnHold` /
/// `ReleasePhaseLock` (on `array<AIHoldData>` with `(HoldName, Tag)` pairs) / `HeadLookOnHold` and the `AIComponent`
/// typed hold queries, while unknown subclasses, cold receivers, and fixed-array declarations refuse cleanly.
#[test]
fn willow_ai_component_verified_subclasses_are_admitted_and_unknown_subclasses_refuse() {
    let mut e = Env::new(ParityMode::Off);
    let obj = e.vm.find_class("Toy.ToyObject").unwrap();
    let o = PropKind::Object { class: obj };
    let hold_ty = e.vm.space.classes.struct_by_path("Toy.ToyObject.AIHoldData").unwrap();
    let hold_arr = PropKind::Array(Box::new(PropKind::Struct(hold_ty)));
    let wc = class(
        &mut e.vm,
        WILLOW_COMPONENT,
        e.component,
        &[("PhaseLockHolds", hold_arr.clone()), ("HeadLookHolds", hold_arr.clone()), ("TargetHolds", hold_arr)],
    );
    let bb = class(&mut e.vm, WILLOW_COMPONENT_SUBCLASSES[0], wc, &[]);
    let den = class(&mut e.vm, WILLOW_COMPONENT_SUBCLASSES[1], wc, &[]);
    let enc = class(&mut e.vm, WILLOW_COMPONENT_SUBCLASSES[2], den, &[]);
    let unknown = class(&mut e.vm, "WillowGame.ToyUnknownSubAIComponent", wc, &[]);

    let pl_on = declare(&mut e.vm, wc, PHASE_LOCK_ON_HOLD, vec![], Some(PropKind::Bool));
    let p_hold = vec![decl(&mut e.vm, "HoldName", PropKind::Name), decl(&mut e.vm, "Tag", o.clone())];
    let pl_hold = declare(&mut e.vm, wc, HOLD_PHASE_LOCK, p_hold.clone(), None);
    let pl_rel = declare(&mut e.vm, wc, RELEASE_PHASE_LOCK, p_hold, None);
    let hl_on = declare(&mut e.vm, wc, HEAD_LOOK_ON_HOLD, vec![], Some(PropKind::Bool));
    register(&mut e.vm).unwrap();

    let tag1 = e.vm.instantiate(e.thing, "Tag1").unwrap();
    let name_a = Value::Name(e.vm.space.names.intern("LockA"));
    let name_b = Value::Name(e.vm.space.names.intern("LockB"));
    let demigod_hold = e.natives.iter().find(|(k, _)| k == "HoldDemigod").unwrap().1;
    let demigod_on = e.natives.iter().find(|(k, _)| k == "DemigodOnHold").unwrap().1;
    let demigod_rel = e.natives.iter().find(|(k, _)| k == "ReleaseDemigod").unwrap().1;

    for (label, cls) in [
        ("WillowAIComponent", wc),
        ("WillowAIBlackboardComponent", bb),
        ("WillowAIDenComponent", den),
        ("WillowAIEncounterComponent", enc),
        ("ToyUnknownSubAIComponent", unknown),
    ] {
        let comp = e.vm.instantiate(cls, label).unwrap();
        // PhaseLockHolds (`array<AIHoldData>`): initially false; explicit None tag ignored; omitted arg rejected via c.has.
        assert_eq!(e.vm.call(pl_on, Some(comp), vec![]).unwrap().ret, Value::Bool(false), "{label}");
        let writes = e.vm.space.heap.committed_writes();
        e.vm.call(pl_hold, Some(comp), vec![name_a.clone(), Value::Object(None)]).unwrap();
        assert_eq!(e.vm.space.heap.committed_writes(), writes, "{label}: explicit None tag writes nothing");
        assert!(
            matches!(e.vm.call(pl_hold, Some(comp), vec![name_a.clone()]), Err(VmError::Script { .. })),
            "{label}: omitted Tag arg must fail via c.has(1)"
        );
        assert!(
            matches!(e.vm.call(pl_rel, Some(comp), vec![name_a.clone()]), Err(VmError::Script { .. })),
            "{label}: omitted Tag arg on release must fail via c.has(1)"
        );
        assert_eq!(e.vm.space.heap.committed_writes(), writes);

        // Two distinct hold names on the SAME tag both stay in `PhaseLockHolds` (dedup is per (HoldName, Tag) pair!).
        e.vm.call(pl_hold, Some(comp), vec![name_a.clone(), Value::Object(Some(tag1))]).unwrap();
        e.vm.call(pl_hold, Some(comp), vec![name_a.clone(), Value::Object(Some(tag1))]).unwrap();
        assert_eq!(array(&mut e.vm, comp, "PhaseLockHolds").unwrap().len(), 1, "{label} exact-pair dedup");
        e.vm.call(pl_hold, Some(comp), vec![name_b.clone(), Value::Object(Some(tag1))]).unwrap();
        let name_c = Value::Name(e.vm.space.names.intern("LockC"));
        e.vm.call(pl_hold, Some(comp), vec![name_c.clone(), Value::Object(Some(tag1))]).unwrap();
        let items = array(&mut e.vm, comp, "PhaseLockHolds").unwrap();
        assert_eq!(items.len(), 3, "{label}: [LockA, LockB, LockC]");
        assert_eq!(e.vm.call(pl_on, Some(comp), vec![]).unwrap().ret, Value::Bool(true), "{label}");

        // Order-preserving non-last release: releasing LockA (first) leaves [LockB, LockC]; releasing LockB clears to [LockC].
        e.vm.call(pl_rel, Some(comp), vec![name_a.clone(), Value::Object(Some(tag1))]).unwrap();
        let items = array(&mut e.vm, comp, "PhaseLockHolds").unwrap();
        assert_eq!(items.len(), 2, "{label}: LockA removed, [LockB, LockC] remain");
        assert_eq!(field(&e.vm, &items[0], "HoldName"), Some(name_b.clone()));
        assert_eq!(field(&e.vm, &items[1], "HoldName"), Some(name_c.clone()));
        // Duplicate matching entries [LockA, LockB, LockA, LockC] -> releasing LockA leaves [LockB, LockC].
        let mk_e = |n: Value| Value::structure(hold_ty, vec![n, Value::Object(Some(tag1))]);
        set(
            &mut e.vm,
            comp,
            "PhaseLockHolds",
            Value::array(vec![mk_e(name_a.clone()), mk_e(name_b.clone()), mk_e(name_a.clone()), mk_e(name_c.clone())]),
        )
        .unwrap();
        e.vm.call(pl_rel, Some(comp), vec![name_a.clone(), Value::Object(Some(tag1))]).unwrap();
        let items = array(&mut e.vm, comp, "PhaseLockHolds").unwrap();
        assert_eq!(items.len(), 2, "{label}: all duplicate LockA entries removed");
        assert_eq!(field(&e.vm, &items[0], "HoldName"), Some(name_b.clone()));
        assert_eq!(field(&e.vm, &items[1], "HoldName"), Some(name_c.clone()));

        e.vm.call(pl_rel, Some(comp), vec![name_b.clone(), Value::Object(None)]).unwrap();
        e.vm.call(pl_rel, Some(comp), vec![name_b.clone(), Value::Object(Some(tag1))]).unwrap();
        e.vm.call(pl_rel, Some(comp), vec![name_c.clone(), Value::Object(Some(tag1))]).unwrap();
        assert_eq!(e.vm.call(pl_on, Some(comp), vec![]).unwrap().ret, Value::Bool(false), "{label}");

        // HeadLookOnHold: reflects HeadLookHolds.
        assert_eq!(e.vm.call(hl_on, Some(comp), vec![]).unwrap().ret, Value::Bool(false), "{label}");
        let entry = Value::structure(hold_ty, vec![name_a.clone(), Value::Object(Some(tag1))]);
        set(&mut e.vm, comp, "HeadLookHolds", Value::array(vec![entry])).unwrap();
        assert_eq!(e.vm.call(hl_on, Some(comp), vec![]).unwrap().ret, Value::Bool(true), "{label}");

        // Inherited AIComponent typed holds (Demigod + Target query) also admit all subclasses.
        e.vm.call(demigod_hold, Some(comp), vec![name_a.clone(), Value::Object(Some(tag1))]).unwrap();
        assert_eq!(e.vm.call(demigod_on, Some(comp), vec![]).unwrap().ret, Value::Bool(true), "{label}");
        e.vm.call(demigod_rel, Some(comp), vec![name_a.clone(), Value::Object(Some(tag1))]).unwrap();
        assert_eq!(e.vm.call(demigod_on, Some(comp), vec![]).unwrap().ret, Value::Bool(false), "{label}");
        assert!(!typed_hold_query_off(&e.vm, Some(comp), "TargetHolds").unwrap(), "{label}");
    }

    // Base AIComponent (non-WillowAIComponent) fails with VmError::Script on PhaseLock/HeadLook natives (not NotRead).
    let base_comp = e.vm.instantiate(e.component, "BaseAIComp").unwrap();
    for f in [pl_on, hl_on] {
        assert!(matches!(e.vm.call(f, Some(base_comp), vec![]), Err(VmError::Script { .. })));
    }
    for f in [pl_hold, pl_rel] {
        assert!(matches!(
            e.vm.call(f, Some(base_comp), vec![name_a.clone(), Value::Object(Some(tag1))]),
            Err(VmError::Script { .. })
        ));
    }

    // Cold (unloaded) receiver refuses NotPorted without loading on all five typed queries.
    let cold_wc = e.vm.space.alloc_stand_in(wc, "ColdWC", Origin::Default { class: wc }).unwrap();
    let loads_before = e.vm.defs.load_transitions();
    for list in ["MovementHolds", "DemigodHolds", "GodHolds", "DialogHolds", "TargetHolds"] {
        assert!(matches!(
            typed_hold_query_off(&e.vm, Some(cold_wc), list),
            Err(VmError::NotYet(n)) if n.missing == Missing::NotPorted
        ));
    }
    assert_eq!(e.vm.defs.load_transitions(), loads_before, "cold receiver stays unloaded");

    // Fixed-array hold list (`array_dim == 2`) refuses as VmError::Script instead of reading element 0.
    let mut bad_vm = Vm::new(
        ObjectSpace::new(),
        DefStore::new_empty(),
        Rc::new(AttributeSystem::new_empty()),
        ParityMode::Off,
    );
    let root = bad_vm.space.classes.define("Core.Object", None, vec![]).unwrap();
    let mut fixed_list = decl(&mut bad_vm, "DemigodHolds", PropKind::Array(Box::new(PropKind::Int)));
    fixed_list.array_dim = 2;
    let bad_comp_cls = bad_vm.space.classes.define(COMPONENT, Some(root), vec![fixed_list]).unwrap();
    let bad_comp = bad_vm.space.alloc(bad_comp_cls, "BadComp", None, Origin::Runtime).unwrap();
    assert!(matches!(typed_hold_query_off(&bad_vm, Some(bad_comp), "DemigodHolds"), Err(VmError::Script { .. })));
}

/// `WillowGame.ActionSkill` `QueryInterface` (ordinary + read-only) and `apply_hold_behavior` (`judge_context`)
/// (`NATIVE_HOLDS_AND_FUNC_NAME_GAPS.md` §3.2 & §5.5-5.6):
/// - `ActionSkill` & `LiftActionSkill` delegate `IAIInterface` to `MyWillowPawn` (and `None` when absent);
/// - `Engine.IWorldBody` (and subclasses) delegates to `MyWillowPawn` ahead of own class (and returns `None` if
///   `MyWillowPawn` declines even when `ActionSkill` declares `IWorldBody`), falling back to own class when
///   `MyWillowPawn` is absent;
/// - cross-interface re-entrant cycle on read-only path hits `ActionSkill`'s repeat guard and returns `None`;
/// - `apply_hold_behavior` in `Off` runs cleanly on `ActionSkill`, `WillowActionSequencePawn`, and
///   `WillowNavigationHandle` with `MyWillowMind` set (no `NotRead`);
/// - direct `apply_hold_behavior` under `ParityMode::Reference` on a `Pawn` or linked non-`Pawn` returns `NotPorted`.
#[test]
fn action_skill_query_interface_and_non_pawn_hold_contexts() {
    use ow_package::testkit::reflect::{ClassBodySpec, class_body};
    use ow_package::testkit::{Export, ints};
    use ow_vm::api::InterfaceAsking;
    use std::cell::RefCell;

    const INTERFACE: u32 = 2 | 0x4000;
    fn real_class(t: &mut ScriptToy, name: &str, super_ref: i32, within: i32, flags: u32, table: &[i32]) -> i32 {
        let at = t.p.next_export();
        let spec = ClassBodySpec {
            flags,
            interfaces: table.iter().map(|&c| (c, 0)).collect(),
            ..ClassBodySpec::new(super_ref, within, at + 1)
        };
        let body = class_body(&mut t.p, &spec);
        let mut export = Export::new(0, name, body);
        export.super_ = super_ref;
        assert_eq!(t.p.add_export_with(export), at);
        let mut default = ints(&[0]);
        default.extend_from_slice(&t.none);
        t.p.add_export_with(Export::new(at, &format!("Default__{name}"), default));
        at
    }

    let dir = std::env::temp_dir().join(format!(
        "ow-combat-action-skill-qi-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let engine = {
        let mut t = ScriptToy::with_imports(&["Class", "ObjectProperty"]);
        let object = real_class(&mut t, "Object", 0, 1, 2, &[]);
        let world_body = real_class(&mut t, "IWorldBody", object, object, INTERFACE, &[]);
        real_class(&mut t, "IToyWorldBodyChild", world_body, object, INTERFACE, &[]);
        let other = real_class(&mut t, "IOther", object, object, INTERFACE, &[]);
        let actor = real_class(&mut t, "Actor", object, object, 2, &[]);
        let pawn = real_class(&mut t, "Pawn", actor, object, 2, &[]);
        for f in ["Controller", "DrivenVehicle", "Mesh"] {
            t.prop("Object", pawn, f, 0, object);
        }
        real_class(&mut t, "WorldPawn", pawn, object, 2, &[world_body]);
        real_class(&mut t, "EchoSkillPawn", pawn, object, 2, &[]);
        let ctrl = real_class(&mut t, "Controller", actor, object, 2, &[]);
        for f in ["Pawn", "PlayerReplicationInfo"] {
            t.prop("Object", ctrl, f, 0, object);
        }
        real_class(&mut t, "PlainHoldBehavior", object, object, 2, &[]);
        let _ = other;
        t.build()
    };
    let gearbox = {
        let mut t = ScriptToy::with_imports(&["Class"]);
        let eng = t.p.add_import("Core", "Package", 0, "Engine");
        let obj = t.p.add_import("Core", "Class", eng, "Object");
        let ctrl = t.p.add_import("Core", "Class", eng, "Controller");
        let ai_iface = real_class(&mut t, "IAIInterface", obj, obj, INTERFACE, &[]);
        real_class(&mut t, "GearboxMind", ctrl, obj, 2, &[ai_iface]);
        t.build()
    };
    let willow = {
        let mut t = ScriptToy::with_imports(&["Class", "ObjectProperty"]);
        let eng = t.p.add_import("Core", "Package", 0, "Engine");
        let gf = t.p.add_import("Core", "Package", 0, "GearboxFramework");
        let obj = t.p.add_import("Core", "Class", eng, "Object");
        let actor = t.p.add_import("Core", "Class", eng, "Actor");
        let world_body = t.p.add_import("Core", "Class", eng, "IWorldBody");
        let other = t.p.add_import("Core", "Class", eng, "IOther");
        let gmind = t.p.add_import("Core", "Class", gf, "GearboxMind");
        let wmind = real_class(&mut t, "WillowMind", gmind, obj, 2, &[]);
        t.prop("Object", wmind, "MyWillowPawn", 0, obj);
        t.prop("Object", wmind, "AIComponent", 0, obj);
        let skill = real_class(&mut t, "ActionSkill", actor, obj, 2, &[world_body, other]);
        t.prop("Object", skill, "MyWillowPawn", 0, obj);
        t.prop("Object", skill, "MyWillowMind", 0, obj);
        real_class(&mut t, "LiftActionSkill", skill, obj, 2, &[]);
        let seq = real_class(&mut t, "WillowActionSequencePawn", obj, obj, 2, &[]);
        t.prop("Object", seq, "MyWillowMind", 0, obj);
        let nav = real_class(&mut t, "WillowNavigationHandle", obj, obj, 2, &[]);
        t.prop("Object", nav, "MyWillowMind", 0, obj);
        t.build()
    };

    let files = [
        ("Engine.upk", engine.as_slice()),
        ("GearboxFramework.upk", gearbox.as_slice()),
        ("WillowGame.upk", willow.as_slice()),
    ];
    let defs = DefStore::from_synthetic(&dir, &files, IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
    let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), ParityMode::Off);
    for path in [
        "Engine.Object",
        "Engine.IWorldBody",
        "Engine.IToyWorldBodyChild",
        "Engine.IOther",
        "Engine.Actor",
        "Engine.Pawn",
        "Engine.WorldPawn",
        "Engine.EchoSkillPawn",
        "Engine.Controller",
        "Engine.PlainHoldBehavior",
        "GearboxFramework.IAIInterface",
        "GearboxFramework.GearboxMind",
        "WillowGame.WillowMind",
        "WillowGame.ActionSkill",
        "WillowGame.LiftActionSkill",
        "WillowGame.WillowActionSequencePawn",
        "WillowGame.WillowNavigationHandle",
    ] {
        let c = vm.find_class(path).unwrap();
        vm.resolve_interface_tables(c);
    }
    register(&mut vm).unwrap();

    let ai_iface = vm.find_class("GearboxFramework.IAIInterface").unwrap();
    let wb_iface = vm.find_class("Engine.IWorldBody").unwrap();
    let wb_child = vm.find_class("Engine.IToyWorldBodyChild").unwrap();
    let other_iface = vm.find_class("Engine.IOther").unwrap();

    let mind_cls = vm.find_class("WillowGame.WillowMind").unwrap();
    let pawn_cls = vm.find_class("Engine.Pawn").unwrap();
    let wpawn_cls = vm.find_class("Engine.WorldPawn").unwrap();
    let mind = vm.instantiate(mind_cls, "Mind_0").unwrap();
    let pawn = vm.instantiate(pawn_cls, "Pawn_0").unwrap();
    let wpawn = vm.instantiate(wpawn_cls, "WorldPawn_0").unwrap();
    set(&mut vm, pawn, "Controller", Value::Object(Some(mind))).unwrap();

    for skill_path in ["WillowGame.ActionSkill", "WillowGame.LiftActionSkill"] {
        let cls = vm.find_class(skill_path).unwrap();
        let skill = vm.instantiate(cls, "Skill_0").unwrap();
        // Absent MyWillowPawn: IAIInterface -> None; IWorldBody -> own class (Some(skill)); IOther -> Some(skill).
        assert_eq!(vm.query_interface(skill, ai_iface).unwrap(), None, "{skill_path}: absent pawn IAIInterface");
        assert_eq!(crate::pawn_interface::read_only::query_read_only(&vm, skill, Some(ai_iface)).unwrap(), None);
        assert_eq!(vm.query_interface(skill, wb_iface).unwrap(), Some(skill), "{skill_path}: absent pawn IWorldBody");
        assert_eq!(crate::pawn_interface::read_only::query_read_only(&vm, skill, Some(wb_iface)).unwrap(), Some(skill));
        assert_eq!(vm.query_interface(skill, other_iface).unwrap(), Some(skill), "{skill_path}: own IOther");

        // Set MyWillowPawn to plain pawn (has Controller = mind, does NOT implement IWorldBody):
        // - IAIInterface delegates to MyWillowPawn -> mind;
        // - IWorldBody delegates to MyWillowPawn -> None (overrides ActionSkill's own IWorldBody!);
        // - IToyWorldBodyChild (derives from IWorldBody) delegates to MyWillowPawn -> None;
        // - IOther returns own class (Some(skill)) without delegating.
        set(&mut vm, skill, "MyWillowPawn", Value::Object(Some(pawn))).unwrap();
        assert_eq!(vm.query_interface(skill, ai_iface).unwrap(), Some(mind), "{skill_path}: IAIInterface via pawn");
        assert_eq!(crate::pawn_interface::read_only::query_read_only(&vm, skill, Some(ai_iface)).unwrap(), Some(mind));
        assert_eq!(vm.query_interface(skill, wb_iface).unwrap(), None, "{skill_path}: IWorldBody overridden by declining pawn");
        assert_eq!(crate::pawn_interface::read_only::query_read_only(&vm, skill, Some(wb_iface)).unwrap(), None);
        assert_eq!(vm.query_interface(skill, wb_child).unwrap(), None, "{skill_path}: IWorldBody subclass overridden");
        assert_eq!(vm.query_interface(skill, other_iface).unwrap(), Some(skill), "{skill_path}: non-IWorldBody own hit");

        // Set MyWillowPawn to WorldPawn (implements IWorldBody): returns WorldPawn ahead of own class.
        set(&mut vm, skill, "MyWillowPawn", Value::Object(Some(wpawn))).unwrap();
        assert_eq!(vm.query_interface(skill, wb_iface).unwrap(), Some(wpawn), "{skill_path}: IWorldBody returns pawn");
        assert_eq!(crate::pawn_interface::read_only::query_read_only(&vm, skill, Some(wb_iface)).unwrap(), Some(wpawn));
    }

    // Cross-interface cycle on read-only path: EchoSkillPawn asks back to ActionSkill for IOther -> GUARD_ACTION_SKILL returns None.
    let echo_cls = vm.find_class("Engine.EchoSkillPawn").unwrap();
    let skill_cls = vm.find_class("WillowGame.ActionSkill").unwrap();
    let cycle_skill = vm.instantiate(skill_cls, "CycleSkill").unwrap();
    let echo_pawn = vm.instantiate(echo_cls, "EchoPawn").unwrap();
    set(&mut vm, cycle_skill, "MyWillowPawn", Value::Object(Some(echo_pawn))).unwrap();
    let seen_cycle = Rc::new(RefCell::new(Vec::new()));
    let noted = seen_cycle.clone();
    vm.register_read_only_interface_rule(
        echo_cls,
        Rc::new(move |vm: &Vm, asking: &mut InterfaceAsking, _this: ObjRef, _iface: ClassId| {
            let back = vm.query_interface_read_only(asking, cycle_skill, other_iface)?;
            noted.borrow_mut().push(back);
            Ok(None)
        }),
    )
    .unwrap();
    assert_eq!(crate::pawn_interface::read_only::query_read_only(&vm, cycle_skill, Some(wb_iface)).unwrap(), None);
    assert_eq!(*seen_cycle.borrow(), [None], "GUARD_ACTION_SKILL stopped cross-interface re-entry");

    // Unloaded MyWillowPawn on ActionSkill -> NotPorted without loading.
    let cold_pawn = vm.space.alloc_stand_in(pawn_cls, "ColdSkillPawn", Origin::Default { class: pawn_cls }).unwrap();
    let lazy_skill = vm.instantiate(skill_cls, "LazySkill").unwrap();
    set(&mut vm, lazy_skill, "MyWillowPawn", Value::Object(Some(cold_pawn))).unwrap();
    assert!(not_ported(&vm.query_interface(lazy_skill, ai_iface).unwrap_err()));
    assert!(not_ported(&crate::pawn_interface::read_only::query_read_only(&vm, lazy_skill, Some(ai_iface)).unwrap_err()));

    // Preflight in Off on ActionSkill, WillowActionSequencePawn, WillowNavigationHandle with MyWillowMind set: all succeed!
    let lift_cls = vm.find_class("WillowGame.LiftActionSkill").unwrap();
    let seq_cls = vm.find_class("WillowGame.WillowActionSequencePawn").unwrap();
    let nav_cls = vm.find_class("WillowGame.WillowNavigationHandle").unwrap();
    let lift = vm.instantiate(lift_cls, "Lift_0").unwrap();
    let seq = vm.instantiate(seq_cls, "Seq_0").unwrap();
    let nav = vm.instantiate(nav_cls, "Nav_0").unwrap();
    set(&mut vm, lift, "MyWillowPawn", Value::Object(Some(pawn))).unwrap();
    set(&mut vm, lift, "MyWillowMind", Value::Object(Some(mind))).unwrap();
    set(&mut vm, seq, "MyWillowMind", Value::Object(Some(mind))).unwrap();
    set(&mut vm, nav, "MyWillowMind", Value::Object(Some(mind))).unwrap();
    preflight_hold_contexts(&mut vm, &[lift, seq, nav]).unwrap();

    // Direct preflight under ParityMode::Reference on Pawn or linked non-Pawn returns NotPorted (not NotRead).
    let defs_ref = DefStore::from_synthetic(&dir, &files, IdentityPolicy::FirstInScanOrder, ParityMode::Reference).unwrap();
    let mut vm_ref = Vm::new(ObjectSpace::new(), defs_ref, Rc::new(AttributeSystem::new_empty()), ParityMode::Reference);
    register(&mut vm_ref).unwrap();
    let ref_pawn_cls = vm_ref.find_class("Engine.Pawn").unwrap();
    let ref_seq_cls = vm_ref.find_class("WillowGame.WillowActionSequencePawn").unwrap();
    let ref_mind_cls = vm_ref.find_class("WillowGame.WillowMind").unwrap();
    let ref_pawn = vm_ref.instantiate(ref_pawn_cls, "RefPawn").unwrap();
    let ref_seq = vm_ref.instantiate(ref_seq_cls, "RefSeq").unwrap();
    let ref_mind = vm_ref.instantiate(ref_mind_cls, "RefMind").unwrap();
    set(&mut vm_ref, ref_seq, "MyWillowMind", Value::Object(Some(ref_mind))).unwrap();
    assert!(not_ported(&preflight_hold_contexts(&mut vm_ref, &[ref_pawn]).unwrap_err()));
    assert!(not_ported(&preflight_hold_contexts(&mut vm_ref, &[ref_seq]).unwrap_err()));
    let ref_skill_cls = vm_ref.find_class("WillowGame.ActionSkill").unwrap();
    assert!(vm_ref.interface_rule_for(ref_skill_cls).is_none());

    drop(vm);
    drop(vm_ref);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn off_skipped_hold_properties_and_non_controller_owner_residency() {
    use ow_package::testkit::Export;
    use ow_package::testkit::reflect::Declarations;

    // 1. HoldMovement with an unloaded non-Controller Owner checks Engine.Controller ancestry
    // before residency and succeeds without NotPorted.
    let mut e = Env::new(ParityMode::Off);
    register(&mut e.vm).unwrap();
    let comp = e.make(e.component, "Comp_UnloadedNonCtrl");
    let unloaded_thing = e
        .vm
        .space
        .alloc_stand_in(e.thing, "ColdThing", Origin::Default { class: e.thing })
        .unwrap();
    set(&mut e.vm, comp, "Owner", Value::Object(Some(unloaded_thing))).unwrap();
    let tag = e.make(e.thing, "HoldTag");
    e.hold("HoldMovement", comp, "Cutscene", Some(tag)).unwrap();
    assert_eq!(e.pairs(comp, "MovementHolds"), vec![("Cutscene".into(), Some(tag))]);

    // 2. Direct and inherited skipped-decode tags on MovementHolds refuse with typed NotRead in Off.
    let dir = std::env::temp_dir().join(format!(
        "ow-combat-holds-skipped-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let pkg = {
        let mut d = Declarations::new(&["Object", "Name", "Struct", "Array", "Int"]);
        let object = d.cls("Object", 0);
        let hold_s = d.struct_("AIHoldData", None);
        d.prop("Name", hold_s, "HoldName", 0);
        d.prop("Object", hold_s, "Tag", object);
        let ai_comp = d.cls("AIComponent", object);
        d.prop("Object", ai_comp, "Owner", object);
        d.array_of(ai_comp, "MovementHolds", "Struct", hold_s);

        // CDO with a skipped-decode tag on MovementHolds (type mismatch IntProperty vs ArrayProperty).
        let mut bad_cdo = 0i32.to_le_bytes().to_vec();
        bad_cdo.extend_from_slice(&d.p.tag("MovementHolds", "IntProperty", &1i32.to_le_bytes()));
        bad_cdo.extend_from_slice(&d.none);
        let bad_cdo_id = d.p.add_export(ai_comp, "Default__AIComponent", bad_cdo);

        // Child instance inheriting from bad_cdo without overriding MovementHolds.
        let mut child_body = 0i32.to_le_bytes().to_vec();
        child_body.extend_from_slice(&d.none);
        let mut child_exp = Export::new(ai_comp, "Comp_Inherited", child_body);
        child_exp.archetype = bad_cdo_id;
        d.p.add_export_with(child_exp);

        // Child instance inheriting from bad_cdo with a clean whole-slot override on MovementHolds.
        let mut clean_body = 0i32.to_le_bytes().to_vec();
        clean_body.extend_from_slice(&d.p.tag("MovementHolds", "ArrayProperty", &0u32.to_le_bytes()));
        clean_body.extend_from_slice(&d.none);
        let mut clean_exp = Export::new(ai_comp, "Comp_CleanOverride", clean_body);
        clean_exp.archetype = bad_cdo_id;
        d.p.add_export_with(clean_exp);

        d.p.build()
    };
    let defs = DefStore::from_synthetic(
        &dir,
        &[("GearboxFramework.upk", pkg.as_slice())],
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
    register(&mut vm).unwrap();

    let comp_cdo = vm
        .defs
        .find(&mut vm.space, &ObjectPath::parse("GearboxFramework.Default__AIComponent").unwrap())
        .unwrap()
        .unwrap();
    let comp_inh = vm
        .defs
        .find(&mut vm.space, &ObjectPath::parse("GearboxFramework.Comp_Inherited").unwrap())
        .unwrap()
        .unwrap();
    let comp_clean = vm
        .defs
        .find(&mut vm.space, &ObjectPath::parse("GearboxFramework.Comp_CleanOverride").unwrap())
        .unwrap()
        .unwrap();
    let err_cdo = typed_hold_query_off(&vm, Some(comp_cdo), "MovementHolds").unwrap_err();
    assert!(matches!(&err_cdo, VmError::NotYet(n) if n.missing == Missing::NotRead), "{err_cdo:?}");
    let err_inh = typed_hold_query_off(&vm, Some(comp_inh), "MovementHolds").unwrap_err();
    assert!(matches!(&err_inh, VmError::NotYet(n) if n.missing == Missing::NotRead), "{err_inh:?}");
    // A clean whole-slot override on the child export clears the inherited skip and returns Ok(false).
    assert!(!typed_hold_query_off(&vm, Some(comp_clean), "MovementHolds").unwrap());

    drop(vm);
    let _ = std::fs::remove_dir_all(&dir);
}
