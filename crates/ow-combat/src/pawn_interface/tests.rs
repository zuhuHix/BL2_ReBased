//! Tests of `Pawn`'s and `WillowAIPawn`'s `QueryInterface` answers, one per branch of NATIVE_PAWN_AI_INTERFACE.md
//! section 2, on invented classes and objects (AGENTS.md rule 9). AI-assisted (Claude Code).
//!
//! The pawn, controller, vehicle and mesh classes and the interface `IToyThing` are decoded class exports of an
//! invented `Engine.upk` (so the interface tables are read, as the installed ones are); the classes whose answers the
//! note leaves open, and `WillowAIPawn`, are defined by hand at their installed paths, over those. A "read" answer is
//! stood in for by a rule a test registers on an invented class (`ToyAnswering*`), since the note reads none.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};

use ow_attr::registry::AttributeSystem;
use ow_core::{Missing, ParityMode};
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_object::heap::ObjectSpace;
use ow_object::ids::{ClassId, ObjRef};
use ow_object::layout::{PropKind, PropertyDecl};
use ow_object::value::Value;
use ow_core::PackageName;
use ow_package::testkit::reflect::{ClassBodySpec, class_body};
use ow_package::testkit::script::ScriptToy;
use ow_package::testkit::{Export, ints};
use ow_vm::api::Vm;
use ow_vm::error::VmError;

use super::*;
use crate::hit::access::set;

static NEXT: AtomicU32 = AtomicU32::new(0);

const INTERFACE: u32 = 2 | 0x4000;

/// A class export with a decodable body naming `table`'s interfaces, and its default object.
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

/// The invented `Engine.upk`: `Object`; the interface `IToyThing`; `Pawn` with `Controller`, `DrivenVehicle` and
/// `Mesh`; `ToyThingPawn` (a pawn listing `IToyThing`) and `ToyInheritingPawn` (its subclass, which lists nothing);
/// `Controller` and `Vehicle` (a pawn), each with `Controller` where the rule reads it; `SkeletalMeshComponent`; and the
/// classes that stand in for read answers: `ToyAnsweringController` and `ToyAnsweringMesh`.
/// The fixture's `Owner` declarations.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Owners {
    /// `ActorComponent` declares none; `SkeletalMeshComponent` declares one to `Engine.Actor`.
    Plain,
    /// `ActorComponent` declares `Owner` as an int.
    Mistyped,
    /// `SkeletalMeshComponent` declares `Owner` to `ToyOwnerActor`, a subclass of `Engine.Actor` never instantiated, so
    /// the class table holds it only as a reserved name until something defines it (review r1 of #524, item 3).
    Reserved,
    /// As [`Owners::Reserved`], with `ToyOwnerActor` also declaring a property of a kind the port cannot lay out: its
    /// ancestry is readable from the class records, its layout is not (review r2 of #524, item 1).
    Unsupported,
}

/// [`engine`] with the `Owner` declarations of `owners`.
fn engine_with(owners: Owners, attached: Attached) -> Vec<u8> {
    let mistyped = owners == Owners::Mistyped;
    let mut t =
        ScriptToy::with_imports(&["Class", "ObjectProperty", "IntProperty", "ToyUnsupportedProperty", "BoolProperty"]);
    let object = real_class(&mut t, "Object", 0, 1, 2, &[]);
    let thing = real_class(&mut t, "IToyThing", object, object, INTERFACE, &[]);
    let anim = real_class(&mut t, "IAnimBehavior", object, object, INTERFACE, &[]);
    let balanced = real_class(&mut t, "IBalancedActor", object, object, INTERFACE, &[]);
    // `Engine.Actor`, the class a component's `Owner` must reference (lane IMPL-LINK11-QUERY-INTERFACE).
    let actor = real_class(&mut t, "Actor", object, object, 2, &[]);
    let pawn = real_class(&mut t, "Pawn", actor, object, 2, &[]);
    for field in ["Controller", "DrivenVehicle", "Mesh"] {
        t.prop("Object", pawn, field, 0, object);
    }
    let thing_pawn = real_class(&mut t, "ToyThingPawn", pawn, object, 2, &[thing]);
    real_class(&mut t, "ToyInheritingPawn", thing_pawn, object, 2, &[]);
    let controller = real_class(&mut t, "Controller", actor, object, 2, &[]);
    // A controller listing the interface, for the direct mesh query's owner forwarding.
    real_class(&mut t, "ToyThingController", controller, object, 2, &[thing]);
    // `Controller`'s rule reads these; `WillowVehicle` reads `bIsHumanPlayer` for `IsAIControlled`.
    for field in ["Pawn", "PlayerReplicationInfo"] {
        t.prop("Object", controller, field, 0, object);
    }
    t.prop("Bool", controller, "bIsHumanPlayer", 0, 0);
    real_class(&mut t, "PlayerController", controller, object, 2, &[]);
    let vehicle = real_class(&mut t, "Vehicle", pawn, object, 2, &[]);
    t.prop("Object", vehicle, "Driver", 0, object);
    // `ActorComponent` without `Owner` (for the missing-declaration case), `SkeletalMeshComponent` under it declaring
    // `Owner`, a subclass of it, a custom component with `Owner`, and another component class without `Owner`.
    let actor_component = real_class(&mut t, "ActorComponent", object, object, 2, &[]);
    if mistyped {
        t.prop("Int", actor_component, "Owner", 0, 0);
    }
    // `bAttached`, declared on `ActorComponent` (NATIVE_WILLOWAICOMPONENT_QUERYINTERFACE.md r1), as `attached` says.
    match attached {
        Attached::Bool => t.prop("Bool", actor_component, "bAttached", 0, 0),
        Attached::Int => t.prop("Int", actor_component, "bAttached", 0, 0),
        Attached::Missing => 0,
    };
    let component = real_class(&mut t, "SkeletalMeshComponent", actor_component, object, 2, &[]);
    let owner_target = if matches!(owners, Owners::Reserved | Owners::Unsupported) {
        let target = real_class(&mut t, "ToyOwnerActor", actor, object, 2, &[]);
        if owners == Owners::Unsupported {
            t.prop("ToyUnsupported", target, "Odd", 0, 0);
        }
        target
    } else {
        actor
    };
    t.prop("Object", component, "Owner", 0, owner_target);
    real_class(&mut t, "ToySubMesh", component, object, 2, &[]);
    let custom_comp = real_class(&mut t, "ToyCustomComponent", actor_component, object, 2, &[]);
    t.prop("Object", custom_comp, "Owner", 0, actor);
    real_class(&mut t, "ToyAnimMesh", component, object, 2, &[anim]);
    real_class(&mut t, "ToyBalancedVehicle", vehicle, object, 2, &[balanced]);
    real_class(&mut t, "ToyPlainComponent", actor_component, object, 2, &[]);
    real_class(&mut t, "ToyAnsweringController", controller, object, 2, &[]);
    real_class(&mut t, "ToyAnsweringMesh", component, object, 2, &[]);
    // A holder whose `Held` names a pawn export, which the store keeps as an unloaded handle until it is loaded.
    // It also names a skeletal mesh export, an unloaded receiver for the component rule (review r1 of #524, item 1).
    let holder = real_class(&mut t, "ToyHolder", object, object, 2, &[]);
    t.prop("Object", holder, "Held", 0, actor);
    t.prop("Object", holder, "HeldMesh", 0, component);
    let held = t.p.next_export() + 1;
    let mut payload = ints(&[0]);
    payload.extend(t.p.object_tag("Held", held));
    payload.extend(t.p.object_tag("HeldMesh", held + 1));
    payload.extend_from_slice(&t.none);
    t.p.add_export_with(Export::new(holder, "ToyHolder_0", payload));
    let mut payload = ints(&[0]);
    payload.extend_from_slice(&t.none);
    t.p.add_export_with(Export::new(pawn, "ToyLazyPawn_0", payload));
    let mut payload = ints(&[0]);
    payload.extend_from_slice(&t.none);
    t.p.add_export_with(Export::new(component, "ToyLazyMesh_0", payload));
    t.build()
}

/// A synthetic `WillowGame.upk` holding `IPlayerMaster`, `WillowPlayerController` (listing `IPlayerMaster` and
/// declaring `MyWillowPawn`), and `WillowAIPawn` (declaring `PlayerMaster`).
fn willow_game() -> Vec<u8> {
    let mut t = ScriptToy::with_imports(&["Class", "ObjectProperty"]);
    let engine = t.p.add_import("Core", "Package", 0, "Engine");
    let object = t.p.add_import("Core", "Class", engine, "Object");
    let pawn = t.p.add_import("Core", "Class", engine, "Pawn");
    let player_controller = t.p.add_import("Core", "Class", engine, "PlayerController");
    let master = real_class(&mut t, "IPlayerMaster", object, object, INTERFACE, &[]);
    let wpc = real_class(&mut t, "WillowPlayerController", player_controller, object, 2, &[master]);
    t.prop("Object", wpc, "MyWillowPawn", 0, object);
    let ai_pawn = real_class(&mut t, "WillowAIPawn", pawn, object, 2, &[]);
    t.prop("Object", ai_pawn, "PlayerMaster", 0, object);
    t.build()
}

/// How the invented `ActorComponent` declares `bAttached`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Attached {
    Bool,
    Int,
    Missing,
}

struct Env {
    vm: Vm,
    dir: PathBuf,
    iface: ClassId,
}

impl Drop for Env {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

impl Env {
    /// The invented world in `mode`, with the hand-defined classes and (in Off) the pawn rules registered.
    fn new(mode: ParityMode) -> Env {
        Env::with(mode, Owners::Plain)
    }

    fn with(mode: ParityMode, owners: Owners) -> Env {
        Env::build(mode, owners, Attached::Bool)
    }

    /// The world with `bAttached` on the AI components declared as `attached` says.
    fn with_attached(attached: Attached) -> Env {
        Env::build(ParityMode::Off, Owners::Plain, attached)
    }

    fn build(mode: ParityMode, owners: Owners, attached: Attached) -> Env {
        let dir = std::env::temp_dir().join(format!(
            "ow-combat-pawn-interface-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let engine = engine_with(owners, attached);
        let willow = willow_game();
        let defs = DefStore::from_synthetic(
            &dir,
            &[("Engine.upk", engine.as_slice()), ("WillowGame.upk", willow.as_slice())],
            IdentityPolicy::FirstInScanOrder,
            mode,
        )
        .unwrap();
        let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), mode);
        vm.defs.code_mut().1.load(&PackageName::parse("Engine").unwrap()).unwrap();
        vm.defs.code_mut().1.load(&PackageName::parse("WillowGame").unwrap()).unwrap();
        let class = |vm: &mut Vm, path: &str| vm.find_class(path).unwrap();
        let (object, _pawn, controller) =
            (class(&mut vm, "Engine.Object"), class(&mut vm, "Engine.Pawn"), class(&mut vm, "Engine.Controller"));
        let vehicle = class(&mut vm, "Engine.Vehicle");
        let wpc = class(&mut vm, "WillowGame.WillowPlayerController");
        let wai = class(&mut vm, "WillowGame.WillowAIPawn");
        let master = class(&mut vm, "WillowGame.IPlayerMaster");
        vm.resolve_interface_tables(wpc);
        let mind = vm.space.classes.define("GearboxFramework.GearboxMind", Some(controller), vec![]).unwrap();
        let my_pawn = PropertyDecl::new(vm.space.names.intern("MyWillowPawn"), PropKind::Object { class: object });
        vm.space.classes.define("WillowGame.WillowMind", Some(mind), vec![my_pawn]).unwrap();
        let my_vehicle_prop =
            PropertyDecl::new(vm.space.names.intern("MyVehicle"), PropKind::Object { class: object });
        let classes = &mut vm.space.classes;
        classes.define("WillowGame.WillowPendingLevelPlayerController", Some(wpc), vec![]).unwrap();
        classes.define("WillowGame.WillowAICranePawn", Some(wai), vec![]).unwrap();
        classes.define("WillowGame.DeployableTurretActor", Some(wai), vec![]).unwrap();
        let wv = classes.define("WillowGame.WillowVehicle", Some(vehicle), vec![]).unwrap();
        classes.define("WillowGame.WillowVehicle_WheeledVehicle", Some(wv), vec![]).unwrap();
        classes.define("WillowGame.WillowVehicle_Turret", Some(wv), vec![]).unwrap();
        classes.define("WillowGame.WillowWeaponPawn", Some(vehicle), vec![my_vehicle_prop]).unwrap();
        classes.define("Toy.IToyPlayerMasterChild", Some(master), vec![]).unwrap();
        classes.define("GearboxFramework.IAIInterface", Some(object), vec![]).unwrap();
        classes.define("WillowGame.IWeatherBehavior", Some(object), vec![]).unwrap();
        // The AI components (lane IMPL-WILLOWAICOMPONENT-QUERYINTERFACE), at their installed paths under the decoded
        // `ActorComponent` (whose `bAttached` they inherit): `Owner` to `Engine.Actor` on `AIComponent`,
        // `WillowAIComponent` under it, and subclasses of that.
        let (actor, actor_component) = (class(&mut vm, "Engine.Actor"), class(&mut vm, "Engine.ActorComponent"));
        let decls = vec![ow_object::layout::PropertyDecl::new(
            vm.space.names.intern("Owner"),
            ow_object::layout::PropKind::Object { class: actor },
        )];
        let classes = &mut vm.space.classes;
        let ai = classes.define(AI_COMPONENT, Some(actor_component), decls).unwrap();
        let willow = classes.define(WILLOW_AI_COMPONENT, Some(ai), vec![]).unwrap();
        classes.define("WillowGame.WillowAIBlackboardComponent", Some(willow), vec![]).unwrap();
        classes.define("WillowGame.ToySubWillowAIComponent", Some(willow), vec![]).unwrap();
        register(&mut vm).unwrap();
        let iface = class(&mut vm, "Engine.IToyThing");
        Env { vm, dir, iface }
    }

    fn make(&mut self, path: &str, name: &str) -> ObjRef {
        let class = self.vm.find_class(path).unwrap();
        self.vm.instantiate(class, name).unwrap()
    }

    fn link(&mut self, o: ObjRef, field: &str, to: ObjRef) {
        set(&mut self.vm, o, field, Value::Object(Some(to))).unwrap();
    }

    /// Registers on `path` a stand-in for a read answer: `answer` for every question, and each question noted.
    fn answers(&mut self, path: &str, answer: Option<ObjRef>) -> Rc<RefCell<Vec<ObjRef>>> {
        let asked = Rc::new(RefCell::new(Vec::new()));
        let noted = asked.clone();
        let class = self.vm.find_class(path).unwrap();
        self.vm
            .register_interface_rule(
                class,
                Rc::new(move |_vm: &mut Vm, this, _iface| {
                    noted.borrow_mut().push(this);
                    Ok(answer)
                }),
            )
            .unwrap();
        asked
    }

    fn ask(&mut self, o: ObjRef) -> Result<Option<ObjRef>, VmError> {
        self.vm.query_interface(o, self.iface)
    }
}

/// A `NotYet { NotPorted }` of the read-only dispatch's own (gaps section 1), met through `Controller`'s read-only
/// rule, naming `words` (its record is the dispatch's since review r2 of #648).
fn not_read_gm(r: Result<Option<ObjRef>, VmError>, words: &str) {
    match r {
        Err(VmError::NotYet(n)) => {
            assert_eq!(n.missing, Missing::NotPorted, "{n}");
            assert_eq!(n.record, ow_vm::api::DISPATCH_RECORD);
            assert!(n.what.contains(words), "{n}");
        }
        other => panic!("expected NotYet naming {words:?}, got {other:?}"),
    }
}

fn not_ported(r: Result<Option<ObjRef>, VmError>, words: &str) {
    match r {
        Err(VmError::NotYet(n)) => {
            assert_eq!(n.missing, Missing::NotPorted, "{n}");
            assert_eq!(n.record, GAPS_RECORD, "{n}");
            assert!(n.to_string().contains(words), "{n}");
        }
        other => panic!("expected NotYet NotPorted naming {words:?}, got {other:?}"),
    }
}

/// Step 1: a pawn whose class lists the interface answers itself, and so does one that only inherits it, before any
/// controller is asked (theirs here would be NotYet).
#[test]
fn a_pawn_whose_class_lists_the_interface_answers_itself_inherited_too() {
    let mut e = Env::new(ParityMode::Off);
    let mind = e.make("WillowGame.WillowMind", "Mind_0");
    for class in ["Engine.ToyThingPawn", "Engine.ToyInheritingPawn"] {
        let pawn = e.make(class, "Pawn_0");
        e.link(pawn, "Controller", mind);
        assert_eq!(e.ask(pawn).unwrap(), Some(pawn), "{class}");
    }
}

/// Step 2, a set controller: its answer; when it declines, the driven vehicle's controller is not asked and the `Mesh`
/// is; with no mesh, none.
#[test]
fn a_set_controller_answers_and_a_declining_one_leads_to_the_mesh_not_the_vehicle() {
    let mut e = Env::new(ParityMode::Off);
    let answer = e.make("Engine.Object", "Answer_0");
    let pawn = e.make("Engine.Pawn", "Pawn_0");
    let controller = e.make("Engine.ToyAnsweringController", "Controller_0");
    e.link(pawn, "Controller", controller);
    let asked = e.answers("Engine.ToyAnsweringController", Some(answer));
    assert_eq!(e.ask(pawn).unwrap(), Some(answer));
    assert_eq!(*asked.borrow(), [controller]);

    let mut e = Env::new(ParityMode::Off);
    let (pawn, controller) = (e.make("Engine.Pawn", "Pawn_0"), e.make("Engine.ToyAnsweringController", "Declines"));
    let vehicle = e.make("Engine.Vehicle", "Vehicle_0");
    let vehicle_controller = e.make("Engine.ToyAnsweringController", "WouldAnswer");
    e.link(pawn, "Controller", controller);
    e.link(pawn, "DrivenVehicle", vehicle);
    e.link(vehicle, "Controller", vehicle_controller);
    let asked = e.answers("Engine.ToyAnsweringController", None);
    // No mesh: none, and only the pawn's own controller was asked.
    assert_eq!(e.ask(pawn).unwrap(), None);
    assert_eq!(*asked.borrow(), [controller], "the vehicle's controller is not asked");
    let mesh_answer = e.make("Engine.Object", "MeshAnswer");
    let mesh = e.make("Engine.ToyAnsweringMesh", "Mesh_0");
    e.link(pawn, "Mesh", mesh);
    let mesh_asked = e.answers("Engine.ToyAnsweringMesh", Some(mesh_answer));
    assert_eq!(e.ask(pawn).unwrap(), Some(mesh_answer));
    assert_eq!(*mesh_asked.borrow(), [mesh]);
    assert_eq!(*asked.borrow(), [controller, controller], "still never the vehicle's");
}

/// Step 2, no controller: the driven vehicle's controller; a vehicle with no controller leads on to the mesh; nothing
/// set at all answers none.
#[test]
fn with_no_controller_the_driven_vehicle_s_controller_then_the_mesh_then_none() {
    let mut e = Env::new(ParityMode::Off);
    let answer = e.make("Engine.Object", "Answer_0");
    let pawn = e.make("Engine.Pawn", "Pawn_0");
    assert_eq!(e.ask(pawn).unwrap(), None, "nothing to ask: none");
    let vehicle = e.make("Engine.Vehicle", "Vehicle_0");
    e.link(pawn, "DrivenVehicle", vehicle);
    let mesh = e.make("Engine.ToyAnsweringMesh", "Mesh_0");
    e.link(pawn, "Mesh", mesh);
    let mesh_asked = e.answers("Engine.ToyAnsweringMesh", None);
    assert_eq!(e.ask(pawn).unwrap(), None, "a vehicle with no controller: on to the mesh, which declines");
    assert_eq!(*mesh_asked.borrow(), [mesh]);
    let vehicle_controller = e.make("Engine.ToyAnsweringController", "Driver");
    e.link(vehicle, "Controller", vehicle_controller);
    let asked = e.answers("Engine.ToyAnsweringController", Some(answer));
    assert_eq!(e.ask(pawn).unwrap(), Some(answer));
    assert_eq!(*asked.borrow(), [vehicle_controller]);
}

/// All previously open `QueryInterface` answers are now implemented in `ParityMode::Off` (decision `2026-12-05-59`):
/// `WillowPlayerController` runs `Controller`'s rule with `MyWillowPawn`, `ActorComponent` subclasses inherit
/// `Owner` delegation, and the read-only chain from `Controller` through `Pawn` to `Mesh` succeeds instead of stopping
/// with `NotPorted`.
#[test]
fn closed_answers_run_without_not_read_on_ordinary_and_read_only_paths() {
    let mut e = Env::new(ParityMode::Off);
    let ai = e.vm.find_class(AI_INTERFACE).unwrap();
    let pawn = e.make("Engine.Pawn", "Pawn_0");
    let mind = e.make("WillowGame.WillowMind", "Mind_0");
    e.link(pawn, "Controller", mind);
    assert_eq!(e.ask(pawn).unwrap(), None);
    assert_eq!(e.ask(mind).unwrap(), None);
    assert_eq!(e.vm.query_interface(mind, ai).unwrap(), None);

    // WillowPlayerController runs Controller's rule with MyWillowPawn (no NotRead on IAIInterface).
    let player = e.make("WillowGame.WillowPlayerController", "Player_0");
    e.link(pawn, "Controller", player);
    assert_eq!(e.vm.query_interface(pawn, ai).unwrap(), None);
    assert_eq!(e.vm.query_interface(player, ai).unwrap(), None);
    assert_eq!(e.ask(player).unwrap(), None);
    assert_eq!(e.ask(pawn).unwrap(), None);

    let plain = e.make("Engine.Controller", "Plain_0");
    e.link(pawn, "Controller", plain);
    assert_eq!(e.vm.query_interface(pawn, ai).unwrap(), None);

    // Any ActorComponent subclass inherits ActorComponent's rule (no NotRead on ToySubMesh).
    let lone = e.make("Engine.Pawn", "Lone_0");
    let mesh = e.make("Engine.ToySubMesh", "Mesh_0");
    e.link(lone, "Mesh", mesh);
    assert_eq!(e.ask(lone).unwrap(), None);
    assert_eq!(e.ask(mesh).unwrap(), None);
    let owner = e.make("Engine.ToyThingPawn", "Owner_0");
    e.link(mesh, "Owner", owner);
    assert_eq!(e.ask(mesh).unwrap(), Some(owner));
    assert_eq!(e.ask(lone).unwrap(), Some(owner));

    // Read-only chain Controller -> Pawn -> Mesh (SkeletalMeshComponent) now succeeds (no NotPorted).
    let held = e.make("Engine.Pawn", "Held_0");
    let skeletal = e.make("Engine.SkeletalMeshComponent", "Skeletal_0");
    e.link(skeletal, "Owner", owner);
    e.link(held, "Mesh", skeletal);
    let asker = e.make("Engine.Controller", "Asker_0");
    e.link(asker, "Pawn", held);
    for path in ["Engine.Controller", "Engine.Pawn", "Engine.SkeletalMeshComponent", "Engine.ToyThingPawn"] {
        let c = e.vm.find_class(path).unwrap();
        e.vm.resolve_interface_tables(c);
    }
    let iface = e.iface;
    assert_eq!(read_only::query_read_only(&e.vm, asker, Some(iface)).unwrap(), Some(owner));
    // Unowned skeletal mesh in the same read-only chain declines cleanly with Ok(None).
    set(&mut e.vm, skeletal, "Owner", Value::Object(None)).unwrap();
    assert_eq!(read_only::query_read_only(&e.vm, asker, Some(iface)).unwrap(), None);
}

/// A question asked twice: a controller whose answer asks the pawn back gets none for it at once, and the pawn takes
/// the controller's none and goes on to its mesh.
#[test]
fn a_question_asked_twice_gets_none_and_the_asker_goes_on() {
    let mut e = Env::new(ParityMode::Off);
    let pawn = e.make("Engine.Pawn", "Pawn_0");
    let controller = e.make("Engine.ToyAnsweringController", "AsksBack");
    let (mesh, mesh_answer) = (e.make("Engine.ToyAnsweringMesh", "Mesh_0"), e.make("Engine.Object", "MeshAnswer"));
    e.link(pawn, "Controller", controller);
    e.link(pawn, "Mesh", mesh);
    let inner = Rc::new(RefCell::new(Vec::new()));
    let seen = inner.clone();
    let class = e.vm.find_class("Engine.ToyAnsweringController").unwrap();
    e.vm
        .register_interface_rule(
            class,
            Rc::new(move |vm: &mut Vm, _this, iface| {
                let back = vm.query_interface(pawn, iface)?;
                seen.borrow_mut().push(back);
                Ok(back)
            }),
        )
        .unwrap();
    e.answers("Engine.ToyAnsweringMesh", Some(mesh_answer));
    assert_eq!(e.ask(pawn).unwrap(), Some(mesh_answer));
    assert_eq!(*inner.borrow(), [None], "the inner question to the pawn got none");
    assert!(!e.vm.interface_asked(pawn, e.iface), "the chain is unwound");
}

/// `WillowAIPawn` (and subclasses `WillowAICranePawn`, `DeployableTurretActor`): per-class reentrancy guard on `this`
/// across any interface, `Pawn`'s rule first; only when it declines and the asked class is exact
/// `WillowGame.IPlayerMaster`, forwards `PlayerMaster.QueryInterface(IPlayerMaster)` when set (else none).
#[test]
fn willow_ai_pawn_delegates_i_player_master_to_player_master() {
    for path in ["WillowGame.WillowAIPawn", "WillowGame.WillowAICranePawn", "WillowGame.DeployableTurretActor"] {
        let mut e = Env::new(ParityMode::Off);
        let master = e.vm.find_class("WillowGame.IPlayerMaster").unwrap();
        let child = e.vm.find_class("Toy.IToyPlayerMasterChild").unwrap();
        let answer = e.make("Engine.Object", "Answer_0");
        let pm_answer = e.make("Engine.Object", "MasterAnswer_0");
        let pawn = e.make(path, "AIPawn_0");
        assert_eq!(e.ask(pawn).unwrap(), None, "{path}: Pawn's rule nothing to ask");
        assert_eq!(e.vm.query_interface(pawn, master).unwrap(), None, "{path}: absent PlayerMaster -> None");
        // Exactly IPlayerMaster: an interface derived from it gets Pawn's none.
        assert_eq!(e.vm.query_interface(pawn, child).unwrap(), None, "{path}: derived interface does not delegate");
        // Set PlayerMaster that answers: delegates when Pawn's rule declines.
        let pm = e.make("Engine.ToyAnsweringController", "PlayerMaster_0");
        e.link(pawn, "PlayerMaster", pm);
        let asked = e.answers("Engine.ToyAnsweringController", Some(pm_answer));
        assert_eq!(e.vm.query_interface(pawn, master).unwrap(), Some(pm_answer), "{path}: PlayerMaster answers");
        assert_eq!(*asked.borrow(), [pm]);
        // Pawn's rule answers first without reaching PlayerMaster.
        let mesh = e.make("Engine.ToyAnsweringMesh", "Mesh_0");
        e.link(pawn, "Mesh", mesh);
        e.answers("Engine.ToyAnsweringMesh", Some(answer));
        assert_eq!(e.vm.query_interface(pawn, master).unwrap(), Some(answer), "{path}: Pawn's rule answered first");

        // Separate Env for declining PlayerMaster -> None.
        let mut e2 = Env::new(ParityMode::Off);
        let master2 = e2.vm.find_class("WillowGame.IPlayerMaster").unwrap();
        let pawn2 = e2.make(path, "AIPawn_1");
        let pm2 = e2.make("Engine.ToyAnsweringController", "PlayerMaster_1");
        e2.link(pawn2, "PlayerMaster", pm2);
        e2.answers("Engine.ToyAnsweringController", None);
        assert_eq!(e2.vm.query_interface(pawn2, master2).unwrap(), None, "{path}: declining PlayerMaster -> None");
    }
    // Unloaded PlayerMaster -> NotPorted without loading; non-IPlayerMaster never reads it.
    let mut e = Env::new(ParityMode::Off);
    let master = e.vm.find_class("WillowGame.IPlayerMaster").unwrap();
    let (lazy, _) = lazy_handles(&mut e);
    let pawn_lazy = e.make("WillowGame.WillowAIPawn", "AIPawnLazy");
    e.link(pawn_lazy, "PlayerMaster", lazy);
    assert_eq!(e.ask(pawn_lazy).unwrap(), None, "non-IPlayerMaster never reads unloaded PlayerMaster");
    assert!(e.vm.defs.is_unloaded(&e.vm.space, lazy), "PlayerMaster stays unloaded for non-IPlayerMaster");
    not_ported(e.vm.query_interface(pawn_lazy, master), "goes to its PlayerMaster, an unloaded");
    assert!(e.vm.defs.is_unloaded(&e.vm.space, lazy), "PlayerMaster stays unloaded");

    // PlayerMaster set to a WillowPlayerController (implements IPlayerMaster), plain Object declining,
    // and self-cycle / 2-node mutual cycle breaking cleanly.
    let pawn = e.make("WillowGame.WillowAIPawn", "AIPawn_0");
    let child_iface = e.vm.find_class("Toy.IToyPlayerMasterChild").unwrap();
    let player = e.make("WillowGame.WillowPlayerController", "PlayerMaster_0");
    e.link(pawn, "PlayerMaster", player);
    assert_eq!(e.vm.query_interface(pawn, master).unwrap(), Some(player));
    assert_eq!(e.ask(pawn).unwrap(), None, "non-IPlayerMaster ignores PlayerMaster");
    assert_eq!(e.vm.query_interface(pawn, child_iface).unwrap(), None, "exact IPlayerMaster only");

    let plain = e.make("Engine.Object", "Plain_0");
    e.link(pawn, "PlayerMaster", plain);
    assert_eq!(e.vm.query_interface(pawn, master).unwrap(), None);

    e.link(pawn, "PlayerMaster", pawn);
    assert_eq!(e.vm.query_interface(pawn, master).unwrap(), None, "self-cycle breaks cleanly");
    let peer = e.make("WillowGame.WillowAIPawn", "AIPawn_1");
    e.link(pawn, "PlayerMaster", peer);
    e.link(peer, "PlayerMaster", pawn);
    assert_eq!(e.vm.query_interface(pawn, master).unwrap(), None, "mutual cycle breaks cleanly");

    // Per-class reentrancy guard breaks cycles across DIFFERENT interfaces on the same WillowAIPawn:
    // while pawn is answering IToyThing, its controller asks pawn for IPlayerMaster (even with a valid PlayerMaster).
    let mut e2 = Env::new(ParityMode::Off);
    let pawn2 = e2.make("WillowGame.WillowAIPawn", "AIPawn_Reent");
    let player2 = e2.make("WillowGame.WillowPlayerController", "PlayerMaster_Reent");
    let master_iface2 = e2.vm.find_class("WillowGame.IPlayerMaster").unwrap();
    e2.link(pawn2, "PlayerMaster", player2);
    let ctrl2 = e2.make("Engine.ToyAnsweringController", "CrossIfaceController");
    e2.link(pawn2, "Controller", ctrl2);
    let inner = Rc::new(RefCell::new(Vec::new()));
    let seen = inner.clone();
    let ctrl_class = e2.vm.find_class("Engine.ToyAnsweringController").unwrap();
    e2.vm
        .register_interface_rule(
            ctrl_class,
            Rc::new(move |vm: &mut Vm, _this, _iface| {
                let back = vm.query_interface(pawn2, master_iface2)?;
                seen.borrow_mut().push(back);
                Ok(None)
            }),
        )
        .unwrap();
    assert_eq!(e2.ask(pawn2).unwrap(), None);
    assert_eq!(*inner.borrow(), [None], "reentrancy on WillowAIPawn breaks across interfaces");
}

/// `WillowVehicle` (and subclasses): `IAnimBehavior` -> `Mesh` shortcut, AI-controlled `IAIInterface` -> `Controller`
/// shortcut, human-controlled skips shortcut and runs `Pawn`'s rule, other interfaces run `Pawn`'s rule directly.
#[test]
fn willow_vehicle_anim_ai_and_pawn_fallback_rules() {
    for path in [
        "WillowGame.WillowVehicle",
        "WillowGame.WillowVehicle_WheeledVehicle",
        "WillowGame.WillowVehicle_Turret",
    ] {
        // 1a. IAnimBehavior: Mesh shortcut wins ahead of Controller.
        {
            let mut e = Env::new(ParityMode::Off);
            let anim = e.vm.find_class("Engine.IAnimBehavior").unwrap();
            let anim_ans = e.make("Engine.Object", "AnimAnswer");
            let ctrl_ans = e.make("Engine.Object", "CtrlAnswer");
            let v = e.make(path, "Veh_0");
            let ctrl = e.make("Engine.ToyAnsweringController", "Ctrl_0");
            let mesh = e.make("Engine.ToyAnsweringMesh", "Mesh_0");
            e.link(v, "Controller", ctrl);
            e.link(v, "Mesh", mesh);
            let ctrl_asked = e.answers("Engine.ToyAnsweringController", Some(ctrl_ans));
            let mesh_asked = e.answers("Engine.ToyAnsweringMesh", Some(anim_ans));
            assert_eq!(e.vm.query_interface(v, anim).unwrap(), Some(anim_ans), "{path}: Mesh ahead of Controller");
            assert_eq!(*mesh_asked.borrow(), [mesh]);
            assert!(ctrl_asked.borrow().is_empty(), "{path}: Controller not asked when Mesh answered IAnimBehavior");
            // 5. Other interface runs Pawn's rule directly (Controller ahead of Mesh).
            assert_eq!(e.ask(v).unwrap(), Some(ctrl_ans), "{path}: other interface -> Pawn's rule");
            assert_eq!(*ctrl_asked.borrow(), [ctrl]);
        }
        // 1b. IAnimBehavior: Mesh declines -> falls through to Pawn's rule (Controller answers).
        {
            let mut e = Env::new(ParityMode::Off);
            let anim = e.vm.find_class("Engine.IAnimBehavior").unwrap();
            let ctrl_ans = e.make("Engine.Object", "CtrlAnswer");
            let v = e.make(path, "Veh_0");
            let ctrl = e.make("Engine.ToyAnsweringController", "Ctrl_0");
            let mesh = e.make("Engine.ToyAnsweringMesh", "Mesh_0");
            e.link(v, "Controller", ctrl);
            e.link(v, "Mesh", mesh);
            e.answers("Engine.ToyAnsweringMesh", None);
            e.answers("Engine.ToyAnsweringController", Some(ctrl_ans));
            assert_eq!(e.vm.query_interface(v, anim).unwrap(), Some(ctrl_ans), "{path}: Mesh declined -> Pawn fallback");
        }
        // 2a & 3. IAIInterface: AI controller shortcut vs human controller Pawn fallback.
        {
            let mut e = Env::new(ParityMode::Off);
            let ai = e.vm.find_class(AI_INTERFACE).unwrap();
            let ctrl_ans = e.make("Engine.Object", "CtrlAnswer");
            let v = e.make(path, "Veh_0");
            let ctrl = e.make("Engine.ToyAnsweringController", "Ctrl_0");
            e.link(v, "Controller", ctrl);
            set(&mut e.vm, ctrl, "bIsHumanPlayer", Value::Bool(false)).unwrap();
            let ai_asked = e.answers("Engine.ToyAnsweringController", Some(ctrl_ans));
            assert_eq!(e.vm.query_interface(v, ai).unwrap(), Some(ctrl_ans), "{path}: AI controller shortcut");
            assert_eq!(*ai_asked.borrow(), [ctrl]);
            set(&mut e.vm, ctrl, "bIsHumanPlayer", Value::Bool(true)).unwrap();
            assert_eq!(e.vm.query_interface(v, ai).unwrap(), Some(ctrl_ans), "{path}: human runs Pawn's rule");
            assert_eq!(*ai_asked.borrow(), [ctrl, ctrl]);
        }
        // 2b. IAIInterface: AI controller declines -> falls through to Pawn's rule -> Mesh answers.
        {
            let mut e = Env::new(ParityMode::Off);
            let ai = e.vm.find_class(AI_INTERFACE).unwrap();
            let mesh_ans = e.make("Engine.Object", "MeshAnswer");
            let v = e.make(path, "Veh_0");
            let ctrl = e.make("Engine.ToyAnsweringController", "Ctrl_0");
            let mesh = e.make("Engine.ToyAnsweringMesh", "Mesh_0");
            e.link(v, "Controller", ctrl);
            e.link(v, "Mesh", mesh);
            set(&mut e.vm, ctrl, "bIsHumanPlayer", Value::Bool(false)).unwrap();
            e.answers("Engine.ToyAnsweringController", None);
            e.answers("Engine.ToyAnsweringMesh", Some(mesh_ans));
            assert_eq!(e.vm.query_interface(v, ai).unwrap(), Some(mesh_ans), "{path}: AI controller declined -> Mesh");
        }
        // 4. IAIInterface with Controller absent and DrivenVehicle.Controller AI: safely falls through to Pawn's rule.
        {
            let mut e = Env::new(ParityMode::Off);
            let ai = e.vm.find_class(AI_INTERFACE).unwrap();
            let ctrl_ans = e.make("Engine.Object", "CtrlAnswer");
            let v2 = e.make(path, "Veh_1");
            let dv = e.make("Engine.Vehicle", "DV_0");
            let dv_ctrl = e.make("Engine.ToyAnsweringController", "DVCtrl_0");
            set(&mut e.vm, dv_ctrl, "bIsHumanPlayer", Value::Bool(false)).unwrap();
            e.link(dv, "Controller", dv_ctrl);
            e.link(v2, "DrivenVehicle", dv);
            let dv_asked = e.answers("Engine.ToyAnsweringController", Some(ctrl_ans));
            assert_eq!(e.vm.query_interface(v2, ai).unwrap(), Some(ctrl_ans), "{path}: DrivenVehicle.Controller fallback");
            assert_eq!(*dv_asked.borrow(), [dv_ctrl]);
        }
    }

    // Unloaded controller during IAIInterface query -> NotPorted without loading.
    let mut e = Env::new(ParityMode::Off);
    let ai = e.vm.find_class(AI_INTERFACE).unwrap();
    let (lazy, _) = lazy_handles(&mut e);
    let v = e.make("WillowGame.WillowVehicle", "VehLazy");
    e.link(v, "Controller", lazy);
    not_ported(e.vm.query_interface(v, ai), "reading bIsHumanPlayer of");
    assert!(e.vm.defs.is_unloaded(&e.vm.space, lazy));
}

/// `WillowWeaponPawn`: exact `Engine.IBalancedActor` delegates directly to `MyVehicle` (no fallback to `Pawn`'s rule
/// when `MyVehicle` declines); falls through to `Pawn`'s rule when `MyVehicle` is absent or for any other interface.
#[test]
fn willow_weapon_pawn_balanced_actor_and_pawn_fallback() {
    let mut e = Env::new(ParityMode::Off);
    let balanced = e.vm.find_class(BALANCED_ACTOR_INTERFACE).unwrap();
    let ai = e.vm.find_class(AI_INTERFACE).unwrap();
    let ctrl_ans = e.make("Engine.Object", "CtrlAns");

    let wp = e.make("WillowGame.WillowWeaponPawn", "WP_0");
    let ctrl = e.make("Engine.ToyAnsweringController", "Ctrl_0");
    e.link(wp, "Controller", ctrl);
    e.answers("Engine.ToyAnsweringController", Some(ctrl_ans));

    // MyVehicle absent -> falls through to Pawn's rule (Controller answers).
    assert_eq!(e.vm.query_interface(wp, balanced).unwrap(), Some(ctrl_ans));

    // MyVehicle set and answering -> returns MyVehicle's answer ahead of Controller.
    let veh = e.make("Engine.ToyBalancedVehicle", "Veh_0");
    e.link(wp, "MyVehicle", veh);
    assert_eq!(e.vm.query_interface(wp, balanced).unwrap(), Some(veh));

    // MyVehicle set and declining -> returns None WITHOUT falling through to Pawn's rule (Controller would answer!).
    let plain_veh = e.make("Engine.Vehicle", "PlainVeh_0");
    e.link(wp, "MyVehicle", plain_veh);
    assert_eq!(e.vm.query_interface(wp, balanced).unwrap(), None, "no fallback to Pawn when MyVehicle declines");

    // Another interface skips MyVehicle and runs Pawn's rule.
    assert_eq!(e.vm.query_interface(wp, ai).unwrap(), Some(ctrl_ans));
    assert_eq!(e.ask(wp).unwrap(), Some(ctrl_ans));

    // Unloaded MyVehicle on IBalancedActor -> NotPorted without loading.
    let (lazy, _) = lazy_handles(&mut e);
    e.link(wp, "MyVehicle", lazy);
    not_ported(e.vm.query_interface(wp, balanced), "goes to its MyVehicle, an unloaded");
    assert!(e.vm.defs.is_unloaded(&e.vm.space, lazy));
}

/// Registering again keeps the first rule; Reference registers nothing, so a pawn gets the plain answer there (the
/// native's use of the rule is `ow_vm`'s `query_interface_takes_a_registered_class_answer`).
#[test]
fn registering_twice_keeps_the_rule_and_reference_registers_none() {
    let mut e = Env::new(ParityMode::Off);
    let pawn = e.make("Engine.Pawn", "Pawn_0");
    let mind = e.make("WillowGame.WillowMind", "Mind_0");
    e.link(pawn, "Controller", mind);
    register(&mut e.vm).unwrap();
    assert_eq!(e.ask(pawn).unwrap(), None, "the mind's Controller rule declines; the pawn has no mesh");
    let mut r = Env::new(ParityMode::Reference);
    let pawn = r.make("Engine.Pawn", "Pawn_0");
    let mind = r.make("WillowGame.WillowMind", "Mind_0");
    r.link(pawn, "Controller", mind);
    let class = r.vm.find_class(PAWN).unwrap();
    assert!(r.vm.interface_rule_for(class).is_none());
    assert_eq!(r.ask(pawn).unwrap(), None, "Reference: the plain answer");
}

// ---------------------------------------------------------------------------------------------------------------
// A component's answer (NATIVE_PAWN_AI_INTERFACE.md section 6, with the hub's rulings on review of #512; lane
// IMPL-LINK11-QUERY-INTERFACE)
// ---------------------------------------------------------------------------------------------------------------

/// Pawn first, with the mesh's ownership known and no controller: the pawn asks its mesh, the mesh's plain answer is
/// none, its `Owner` is the pawn, which is still answering the same question, so the VM's guard gives none at once.
/// The pawn's answer is none, and nothing is written.
#[test]
fn a_pawn_s_mesh_owned_by_the_pawn_meets_the_cycle_guard() {
    let mut e = Env::new(ParityMode::Off);
    let pawn = e.make("Engine.Pawn", "Pawn_0");
    let mesh = e.make("Engine.SkeletalMeshComponent", "Mesh_0");
    e.link(pawn, "Mesh", mesh);
    e.link(mesh, "Owner", pawn);
    let before: Vec<_> = [pawn, mesh].iter().map(|&o| e.vm.space.heap.get(o).unwrap().slots.clone()).collect();
    assert_eq!(e.ask(pawn).unwrap(), None);
    let after: Vec<_> = [pawn, mesh].iter().map(|&o| e.vm.space.heap.get(o).unwrap().slots.clone()).collect();
    assert_eq!(before, after, "no writes");
}

/// A direct mesh query (the note's section 6.3, case 2): the mesh's `Owner` is a pawn whose `Controller` lists the
/// interface, so the pawn answers through its controller before any cycle, and the mesh answers that controller.
/// `Owner` None answers none.
#[test]
fn a_direct_mesh_query_forwards_to_its_owner() {
    let mut e = Env::new(ParityMode::Off);
    let pawn = e.make("Engine.Pawn", "Pawn_0");
    let controller = e.make("Engine.ToyThingController", "Controller_0");
    e.link(pawn, "Controller", controller);
    let mesh = e.make("Engine.SkeletalMeshComponent", "Mesh_0");
    e.link(mesh, "Owner", pawn);
    // The controller answers by `Controller`'s read-only rule (lane IMPL-GEARBOXMIND-QUERYINTERFACE), which reads only
    // interface entries resolved at set-up: cold, it is `NotRead`; resolved, the answer is the controller.
    not_read_gm(e.ask(mesh), "the interface table of Engine.ToyThingController has an entry not resolved at set-up");
    let class = e.vm.space.heap.get(controller).unwrap().class;
    e.vm.resolve_interface_tables(class);
    assert_eq!(e.ask(mesh).unwrap(), Some(controller));
    set(&mut e.vm, mesh, "Owner", Value::Object(None)).unwrap();
    assert_eq!(e.ask(mesh).unwrap(), None);
}

/// Every `ActorComponent` subclass inherits `ActorComponent`'s rule: subclasses with a valid `Owner` delegate to it,
/// and a subclass without `Owner` declared produces a `VmError::Script`.
#[test]
fn other_component_classes_inherit_actor_component_rule() {
    let mut e = Env::new(ParityMode::Off);
    let owner = e.make("Engine.ToyThingPawn", "Owner_0");
    let sub = e.make("Engine.ToySubMesh", "Sub_0");
    e.link(sub, "Owner", owner);
    assert_eq!(e.ask(sub).unwrap(), Some(owner));
    let custom = e.make("Engine.ToyCustomComponent", "Custom_0");
    e.link(custom, "Owner", owner);
    assert_eq!(e.ask(custom).unwrap(), Some(owner));
    set(&mut e.vm, custom, "Owner", Value::Object(None)).unwrap();
    assert_eq!(e.ask(custom).unwrap(), None);
    let plain = e.make("Engine.ToyPlainComponent", "Plain_0");
    assert_eq!(
        script_text(e.ask(plain)),
        "ActorComponent.QueryInterface: Engine.ToyPlainComponent declares no Owner"
    );
}

/// A `NotYet` from the plain answer passes through unchanged, before `Owner` is read: the receiver's class is made an
/// engine-native stand-in, whose derivation the plain answer cannot decide.
#[test]
fn a_not_yet_from_the_plain_answer_passes_through() {
    let mut e = Env::new(ParityMode::Off);
    let owner = e.make("Engine.ToyThingPawn", "Owner_0");
    let mesh = e.make("Engine.SkeletalMeshComponent", "Mesh_0");
    e.link(mesh, "Owner", owner);
    let class = e.vm.find_class("Engine.SkeletalMeshComponent").unwrap();
    e.vm.space.classes.mark_native(class).unwrap();
    match e.ask(mesh).unwrap_err() {
        VmError::NotYet(n) => {
            // Unchanged: the VM's own kind, record and text, with no step prefix of this rule's.
            assert_eq!(n.missing, Missing::NotPorted);
            assert_eq!(n.record, "decision 2026-11-15-08 (engine-native stand-in classes)");
            assert!(n.what.starts_with("whether a class derives from another through the engine-native class"), "{n}");
        }
        other => panic!("expected the plain answer's NotYet, got {other:?}"),
    }
}

fn script_text(r: Result<Option<ObjRef>, VmError>) -> String {
    match r.unwrap_err() {
        VmError::Script { message, .. } => message,
        other => panic!("expected a Script error, got {other:?}"),
    }
}

/// `Owner` missing and mistyped: the note's two `VmError::Script` texts.
#[test]
fn a_missing_or_mistyped_owner_is_a_script_error() {
    let mut e = Env::new(ParityMode::Off);
    let component = e.make("Engine.ActorComponent", "Component_0");
    assert_eq!(script_text(e.ask(component)), "ActorComponent.QueryInterface: Engine.ActorComponent declares no Owner");
    let mut e = Env::with(ParityMode::Off, Owners::Mistyped);
    let component = e.make("Engine.ActorComponent", "Component_0");
    assert_eq!(
        script_text(e.ask(component)),
        "ActorComponent.QueryInterface: Engine.ActorComponent.Owner is not an object reference to Engine.Actor"
    );
}

/// An unloaded `Owner`: `NotYet { NotPorted }` under this note, and nothing loaded (a load is a store write).
#[test]
fn an_unloaded_owner_is_not_ported_and_not_loaded() {
    let mut e = Env::new(ParityMode::Off);
    let path = ow_core::ObjectPath::parse("Engine.ToyHolder_0").unwrap();
    let holder = e.vm.defs.find(&mut e.vm.space, &path).unwrap().unwrap();
    let lazy = crate::hit::access::object(&mut e.vm, holder, "Held").unwrap().expect("a held pawn");
    assert!(e.vm.defs.is_unloaded(&e.vm.space, lazy), "the fixture's pawn is a lazy handle");
    let mesh = e.make("Engine.SkeletalMeshComponent", "Mesh_0");
    e.link(mesh, "Owner", lazy);
    not_ported(e.ask(mesh), "ActorComponent.QueryInterface: the Owner Engine.ToyLazyPawn_0 of");
    assert!(e.vm.defs.is_unloaded(&e.vm.space, lazy), "still not loaded");
}

/// Reference registers none of it: a mesh gives its plain answer.
#[test]
fn reference_keeps_the_plain_component_answer() {
    let mut e = Env::new(ParityMode::Reference);
    let owner = e.make("Engine.ToyThingPawn", "Owner_0");
    let mesh = e.make("Engine.SkeletalMeshComponent", "Mesh_0");
    e.link(mesh, "Owner", owner);
    assert_eq!(e.ask(mesh).unwrap(), None);
}

/// The holder's lazy handles: (the pawn, the skeletal mesh), both still unloaded.
fn lazy_handles(e: &mut Env) -> (ObjRef, ObjRef) {
    let path = ow_core::ObjectPath::parse("Engine.ToyHolder_0").unwrap();
    let holder = e.vm.defs.find(&mut e.vm.space, &path).unwrap().unwrap();
    let pawn = crate::hit::access::object(&mut e.vm, holder, "Held").unwrap().expect("a held pawn");
    let mesh = crate::hit::access::object(&mut e.vm, holder, "HeldMesh").unwrap().expect("a held mesh");
    for o in [pawn, mesh] {
        assert!(e.vm.defs.is_unloaded(&e.vm.space, o), "the fixture's handles are lazy");
    }
    (pawn, mesh)
}

/// Review r1 of #524, item 1: the unloaded-receiver check runs only after the plain answer returns None. An unloaded
/// exact-class receiver whose class derives from the asked class answers itself; a plain `NotYet` passes through; a
/// plain None meets the check. Nothing is loaded.
#[test]
fn an_unloaded_receiver_is_checked_only_after_a_plain_none() {
    let mut e = Env::new(ParityMode::Off);
    let (_, mesh) = lazy_handles(&mut e);
    let base = e.vm.find_class("Engine.ActorComponent").unwrap();
    assert_eq!(e.vm.query_interface(mesh, base).unwrap(), Some(mesh), "the plain answer");
    not_ported(e.ask(mesh), "ActorComponent.QueryInterface: the component Engine.ToyLazyMesh_0 is an unloaded definition handle");
    let class = e.vm.find_class("Engine.SkeletalMeshComponent").unwrap();
    e.vm.space.classes.mark_native(class).unwrap();
    match e.ask(mesh).unwrap_err() {
        VmError::NotYet(n) => assert_eq!(n.record, "decision 2026-11-15-08 (engine-native stand-in classes)"),
        other => panic!("expected the plain answer's NotYet, got {other:?}"),
    }
    assert!(e.vm.defs.is_unloaded(&e.vm.space, mesh), "still not loaded");
}

/// Review r1 of #524, item 2: forwarding loads nothing. A mesh forwards to a loaded pawn with no controller whose
/// `DrivenVehicle` is an unloaded handle: the pawn rule's next read needs it, so the answer is a typed `NotRead`, and the
/// vehicle stays unloaded.
#[test]
fn owner_forwarding_never_loads_a_definition() {
    let mut e = Env::new(ParityMode::Off);
    let (vehicle, _) = lazy_handles(&mut e);
    let pawn = e.make("Engine.Pawn", "Pawn_0");
    e.link(pawn, "DrivenVehicle", vehicle);
    let mesh = e.make("Engine.SkeletalMeshComponent", "Mesh_0");
    e.link(mesh, "Owner", pawn);
    not_ported(e.ask(mesh), "the pawn QueryInterface rule: reading Controller of Engine.ToyLazyPawn_0, an unloaded definition handle");
    assert!(e.vm.defs.is_unloaded(&e.vm.space, vehicle), "the vehicle stays unloaded");
}

/// Review r1 of #524, item 3: an `Owner` declared to a subclass of `Engine.Actor` that nothing instantiates is a valid
/// declaration, its ancestry read from the class metadata at registration: `Owner` None answers None, never a Script
/// error.
#[test]
fn an_owner_declared_to_an_uninstantiated_actor_subclass_is_valid() {
    let mut e = Env::with(ParityMode::Off, Owners::Reserved);
    let mesh = e.make("Engine.SkeletalMeshComponent", "Mesh_0");
    assert_eq!(e.ask(mesh).unwrap(), None);
}

/// Review r2 of #524, item 1: the `Owner` target's ancestry is read from the class records alone, so a target whose
/// layout the port cannot build does not fail the registration, and `Owner` None still answers None.
#[test]
fn an_owner_target_with_an_unsupported_layout_is_judged_from_its_class_records() {
    let mut e = Env::with(ParityMode::Off, Owners::Unsupported);
    let target = e.vm.space.classes.by_path("Engine.ToyOwnerActor");
    assert!(
        target.is_none_or(|t| !e.vm.space.classes.get_layout(t).is_some_and(|l| l.is_defined())),
        "the target's layout was never built"
    );
    let mesh = e.make("Engine.SkeletalMeshComponent", "Mesh_0");
    assert_eq!(e.ask(mesh).unwrap(), None);
    // The fixture is what it claims: building the target's layout fails.
    assert!(e.vm.find_class("Engine.ToyOwnerActor").is_err(), "the target's layout is unsupported");
}

/// Review r2 of #524, item 2: a refusal names its object best effort. A component whose outer chain is longer than
/// `PathName`'s limit, with an unloaded `Owner`, still gives the typed `NotRead`, naming the component by its own name.
#[test]
fn a_refusal_names_a_deep_component_by_its_leaf_name() {
    let mut e = Env::new(ParityMode::Off);
    let (lazy, _) = lazy_handles(&mut e);
    let class = e.vm.find_class("Engine.Object").unwrap();
    let mut outer = e.vm.space.alloc(class, "Link_0", None, ow_object::heap::Origin::Runtime).unwrap();
    for i in 1..80 {
        outer = e.vm.space.alloc(class, &format!("Link_{i}"), Some(outer), ow_object::heap::Origin::Runtime).unwrap();
    }
    let mesh_class = e.vm.find_class("Engine.SkeletalMeshComponent").unwrap();
    let mesh = e.vm.space.alloc(mesh_class, "DeepMesh_0", Some(outer), ow_object::heap::Origin::Runtime).unwrap();
    let defaults = e.vm.defs.class_default(&mut e.vm.space, "Engine.SkeletalMeshComponent").unwrap();
    let slots = e.vm.space.heap.get(defaults).unwrap().slots.clone();
    e.vm.space.heap.get_mut(mesh).unwrap().slots = slots;
    e.link(mesh, "Owner", lazy);
    assert!(ow_vm::path_name::path_name(&e.vm, mesh).is_err(), "the chain is past PathName's limit");
    not_ported(e.ask(mesh), "of DeepMesh_0 is an unloaded definition handle");
}

// ---------------------------------------------------------------------------------------------------------------
// The AI components (NATIVE_WILLOWAICOMPONENT_QUERYINTERFACE.md, with the hub's ruling on an unattached component;
// lane IMPL-WILLOWAICOMPONENT-QUERYINTERFACE)
// ---------------------------------------------------------------------------------------------------------------

/// #518's counters: heap committed writes, generator draws and definition-store load transitions.
fn counters(vm: &Vm) -> (u64, u64, u64) {
    (vm.space.heap.committed_writes(), vm.rng.draws(), (vm.defs.load_transitions() + vm.class_code_loads()))
}

impl Env {
    /// The question, checked write-, load- and draw-free.
    fn ask_counted(&mut self, o: ObjRef) -> Result<Option<ObjRef>, VmError> {
        let before = counters(&self.vm);
        let r = self.ask(o);
        assert_eq!(counters(&self.vm), before, "no write, draw or load: {r:?}");
        r
    }

    fn attach(&mut self, o: ObjRef, attached: bool) {
        set(&mut self.vm, o, "bAttached", Value::Bool(attached)).unwrap();
    }
}

fn ai_not_ported(r: Result<Option<ObjRef>, VmError>, words: &str) {
    match r {
        Err(VmError::NotYet(n)) => {
            assert_eq!(n.missing, Missing::NotPorted, "{n}");
            assert_eq!(n.record, AI_COMPONENT_RECORD, "{n}");
            assert!(n.what.contains(words), "{n}");
        }
        other => panic!("expected NotYet NotPorted naming {words:?}, got {other:?}"),
    }
}

/// A spawned mind's component (#605 sets its `Owner`): all `AIComponent` subclasses take `ActorComponent`'s rule and
/// answer what their `Owner` answers, attached or not (`bAttached` is read only when `Owner` is None).
#[test]
fn an_owned_ai_component_answers_its_owner_s_answer() {
    let mut e = Env::new(ParityMode::Off);
    let pawn = e.make("Engine.Pawn", "Pawn_0");
    let controller = e.make("Engine.ToyThingController", "Controller_0");
    e.link(pawn, "Controller", controller);
    let class = e.vm.space.heap.get(controller).unwrap().class;
    e.vm.resolve_interface_tables(class);
    for path in [
        AI_COMPONENT,
        WILLOW_AI_COMPONENT,
        "WillowGame.WillowAIBlackboardComponent",
        "WillowGame.ToySubWillowAIComponent",
    ] {
        let component = e.make(path, "AIComponent_0");
        e.link(component, "Owner", pawn);
        for attached in [false, true] {
            e.attach(component, attached);
            assert_eq!(e.ask_counted(component).unwrap(), Some(controller), "{path}, attached {attached}");
        }
    }
}

/// The rest of the note's component cases, for both exact classes: a class the component derives from is its plain
/// answer (itself) before `Owner` is read; an `Owner` that declines gives none; a question that comes back to the
/// component (its owner pawn asks its `Mesh`, the component) gives none at once.
#[test]
fn an_ai_component_s_plain_answer_a_declining_owner_and_a_question_back() {
    let mut e = Env::new(ParityMode::Off);
    let base = e.vm.find_class("Engine.ActorComponent").unwrap();
    for path in [AI_COMPONENT, WILLOW_AI_COMPONENT] {
        let component = e.make(path, "AIComponent_0");
        let before = counters(&e.vm);
        assert_eq!(e.vm.query_interface(component, base).unwrap(), Some(component), "{path}: the plain answer");
        assert_eq!(counters(&e.vm), before);
        let pawn = e.make("Engine.Pawn", "Pawn_0");
        e.link(component, "Owner", pawn);
        assert_eq!(e.ask_counted(component).unwrap(), None, "{path}: the owner declines");
        e.link(pawn, "Mesh", component);
        assert_eq!(e.ask_counted(component).unwrap(), None, "{path}: the question back gets none");
        assert!(!e.vm.interface_asked(component, e.iface), "the chain is unwound");
    }
}

/// A map-placed mind's component (no spawn sets `Owner`): `Owner` None on an unattached AI component is the hub's
/// `NotYet { NotRead }`; an attached one answers none. `ActorComponent` and `SkeletalMeshComponent` keep "`Owner` None
/// answers none" with `bAttached` false: the ruling does not reach them.
#[test]
fn an_unowned_ai_component_is_refused_unless_attached() {
    let mut e = Env::new(ParityMode::Off);
    let mesh = e.make("Engine.SkeletalMeshComponent", "Mesh_0");
    e.attach(mesh, false);
    assert_eq!(e.ask_counted(mesh).unwrap(), None, "SkeletalMeshComponent: Owner None answers none");
    let mut e = Env::with(ParityMode::Off, Owners::Reserved);
    let mesh = e.make("Engine.SkeletalMeshComponent", "Mesh_0");
    e.attach(mesh, false);
    assert_eq!(e.ask_counted(mesh).unwrap(), None, "SkeletalMeshComponent (another Owner target): none");
    for path in [
        AI_COMPONENT,
        WILLOW_AI_COMPONENT,
        "WillowGame.WillowAIBlackboardComponent",
        "WillowGame.ToySubWillowAIComponent",
    ] {
        let component = e.make(path, "AIComponent_0");
        e.attach(component, false);
        ai_not_ported(
            e.ask_counted(component),
            "has no Owner and is not attached: the attach step that sets Owner is not ported (asked for Engine.IToyThing)",
        );
        e.attach(component, true);
        assert_eq!(e.ask_counted(component).unwrap(), None, "{path}: attached, Owner None answers none");
    }
}

/// `bAttached` undeclared or not a bool is a `VmError::Script`, and only once `Owner` reads None: an owned component
/// still answers its owner's answer.
#[test]
fn a_missing_or_mistyped_b_attached_is_a_script_error_only_when_unowned() {
    for attached in [Attached::Missing, Attached::Int] {
        let mut e = Env::with_attached(attached);
        for path in [AI_COMPONENT, WILLOW_AI_COMPONENT, "WillowGame.WillowAIBlackboardComponent"] {
            let component = e.make(path, "AIComponent_0");
            assert_eq!(
                script_text(e.ask_counted(component)),
                format!("ActorComponent.QueryInterface: {path}.bAttached is not declared as a bool"),
                "{attached:?}"
            );
            let owner = e.make("Engine.ToyThingPawn", "Owner_0");
            e.link(component, "Owner", owner);
            assert_eq!(e.ask_counted(component).unwrap(), Some(owner), "{attached:?}: Owner set, bAttached not read");
        }
        // The other component classes never read it.
        let mesh = e.make("Engine.SkeletalMeshComponent", "Mesh_0");
        assert_eq!(e.ask_counted(mesh).unwrap(), None, "{attached:?}");
    }
}

/// Minimal synthetic classes without optional fields: `WillowAIPawn` without `PlayerMaster` succeeds on `IAIInterface`
/// and gives `Script` on `IPlayerMaster`; `WillowVehicle` with missing/non-bool `bIsHumanPlayer` gives `Script` on
/// `IAIInterface`; `WillowWeaponPawn` without `MyVehicle` succeeds on `IAIInterface` and gives `Script` on
/// `IBalancedActor`.
#[test]
fn lazy_and_bad_field_checks_on_pawn_overrides() {
    let dir = std::env::temp_dir().join(format!(
        "ow-combat-pawn-iface-bad-fields-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let mut t = ScriptToy::with_imports(&["Class", "ObjectProperty", "IntProperty"]);
    let object = real_class(&mut t, "Object", 0, 1, 2, &[]);
    let balanced = real_class(&mut t, "IBalancedActor", object, object, INTERFACE, &[]);
    let pawn = real_class(&mut t, "Pawn", object, object, 2, &[]);
    for f in ["Controller", "DrivenVehicle", "Mesh"] {
        t.prop("Object", pawn, f, 0, object);
    }
    let controller = real_class(&mut t, "Controller", object, object, 2, &[]);
    for f in ["Pawn", "PlayerReplicationInfo"] {
        t.prop("Object", controller, f, 0, object);
    }
    // Intentionally mistype bIsHumanPlayer as Int!
    t.prop("Int", controller, "bIsHumanPlayer", 0, 0);
    let vehicle = real_class(&mut t, "Vehicle", pawn, object, 2, &[]);
    let bytes = t.build();
    let defs = DefStore::from_synthetic(&dir, &[("Engine.upk", bytes.as_slice())], IdentityPolicy::FirstInScanOrder, ParityMode::Off)
        .unwrap();
    let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), ParityMode::Off);
    vm.defs.code_mut().1.load(&PackageName::parse("Engine").unwrap()).unwrap();
    let obj = vm.find_class("Engine.Object").unwrap();
    let p_cls = vm.find_class("Engine.Pawn").unwrap();
    let v_cls = vm.find_class("Engine.Vehicle").unwrap();
    let c_cls = vm.find_class("Engine.Controller").unwrap();
    let ai_iface = vm.space.classes.define(AI_INTERFACE, Some(obj), vec![]).unwrap();
    let pm_iface = vm.space.classes.define(PLAYER_MASTER_INTERFACE, Some(obj), vec![]).unwrap();
    let bal_iface = vm.find_class(BALANCED_ACTOR_INTERFACE).unwrap();
    // WillowAIPawn WITHOUT PlayerMaster declared.
    let wai_cls = vm.space.classes.define(WILLOW_AI_PAWN, Some(p_cls), vec![]).unwrap();
    // WillowVehicle.
    let wv_cls = vm.space.classes.define(WILLOW_VEHICLE, Some(v_cls), vec![]).unwrap();
    // WillowWeaponPawn WITHOUT MyVehicle declared.
    let wwp_cls = vm.space.classes.define(WILLOW_WEAPON_PAWN, Some(v_cls), vec![]).unwrap();
    register(&mut vm).unwrap();
    vm.resolve_interface_tables(c_cls);

    // WillowAIPawn without PlayerMaster: IAIInterface succeeds, IPlayerMaster -> Script.
    let wai = vm.instantiate(wai_cls, "WAI_0").unwrap();
    assert_eq!(vm.query_interface(wai, ai_iface).unwrap(), None);
    assert!(script_text(vm.query_interface(wai, pm_iface)).contains("has no property PlayerMaster"));

    // WillowVehicle with mistyped Int bIsHumanPlayer: IAIInterface -> Script.
    let wv = vm.instantiate(wv_cls, "WV_0").unwrap();
    let bad_ctrl = vm.instantiate(c_cls, "BadCtrl_0").unwrap();
    set(&mut vm, wv, "Controller", Value::Object(Some(bad_ctrl))).unwrap();
    assert!(script_text(vm.query_interface(wv, ai_iface)).contains("bIsHumanPlayer is not declared as a scalar bool"));

    // WillowWeaponPawn without MyVehicle: IAIInterface succeeds, IBalancedActor -> Script.
    let wwp = vm.instantiate(wwp_cls, "WWP_0").unwrap();
    assert_eq!(vm.query_interface(wwp, ai_iface).unwrap(), None);
    assert!(script_text(vm.query_interface(wwp, bal_iface)).contains("has no property MyVehicle"));

    // Zero native shadows in ow-vm after registration.
    assert!(vm.native_shadows().is_empty());
    let _ = std::fs::remove_dir_all(&dir);
    let _ = (balanced, vehicle);
}
