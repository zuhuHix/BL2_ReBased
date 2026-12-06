//! Tests of `Controller`'s `QueryInterface` rule and the read-only dispatch, on invented classes and objects (AGENTS.md
//! rule 9), one per case of NATIVE_GEARBOXMIND_QUERYINTERFACE.md section 5. AI-assisted (Claude Code).
//!
//! The classes are decoded class exports of an invented `Engine.upk`, so their interface tables are read as the
//! installed ones are. `ToyObjects.upk` holds a pawn export whose `DrivenVehicle` names a vehicle export, so reading
//! it from the loaded pawn gives the store's unloaded handle. The production [`register`] binds `Engine.Controller`,
//! `Engine.PlayerController` and `Engine.Pawn`; the toy mind (`MyWillowPawn`), the toy `WillowAIPawn` and a class
//! with no read-only form are registered by the tests. Every class's table is resolved at set-up except
//! `ColdController`'s. Each refusal checks that the heap and the interface tables are as they were.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};

use ow_attr::registry::AttributeSystem;
use ow_core::{Missing, PackageName, ParityMode};
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_object::heap::ObjectSpace;
use ow_object::ids::{ClassId, ObjRef, PropAddr};
use ow_object::layout::{PropKind, PropertyDecl};
use ow_object::value::Value;
use ow_package::testkit::reflect::{ClassBodySpec, class_body};
use ow_package::testkit::script::ScriptToy;
use ow_package::testkit::{Export, ints};
use ow_vm::api::{InterfaceAsking, Vm};
use ow_vm::error::VmError;

use super::*;
use crate::hit::access::set;
use crate::pawn_interface::{pawn_answer, register, willow_ai_pawn_answer};

static NEXT: AtomicU32 = AtomicU32::new(0);

const INTERFACE: u32 = 2 | 0x4000;
/// A native class's flags (the fitted native bit, `ow_object::class_body::CLASS_NATIVE`).
// A literal, so the fixture pins bit 7 on its own (review r2 of #640): a change of the production constant fails here.
const NATIVE: u32 = 2 | (1 << 7);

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

/// The invented `Engine.upk` (module notes).
fn engine() -> Vec<u8> {
    let mut t = ScriptToy::with_imports(&["Class", "ObjectProperty", "BoolProperty"]);
    let object = real_class(&mut t, "Object", 0, 1, 2, &[]);
    let thing = real_class(&mut t, "IToyThing", object, object, INTERFACE, &[]);
    let world = real_class(&mut t, "IWorldBody", object, object, INTERFACE, &[]);
    real_class(&mut t, "ISoundBehavior", object, object, INTERFACE, &[]);
    let other = real_class(&mut t, "IOther", object, object, INTERFACE, &[]);
    let anim = real_class(&mut t, "IAnimBehavior", object, object, INTERFACE, &[]);
    let balanced = real_class(&mut t, "IBalancedActor", object, object, INTERFACE, &[]);
    let actor = real_class(&mut t, "Actor", object, object, NATIVE, &[]);
    let controller = real_class(&mut t, "Controller", actor, object, NATIVE, &[]);
    for field in ["Pawn", "PlayerReplicationInfo"] {
        t.prop("Object", controller, field, 0, object);
    }
    t.prop("Bool", controller, "bIsHumanPlayer", 0, 0);
    real_class(&mut t, "ListingController", controller, object, 2, &[thing, world]);
    real_class(&mut t, "OtherController", controller, object, 2, &[other]);
    real_class(&mut t, "ColdController", controller, object, 2, &[other]);
    let player = real_class(&mut t, "PlayerController", controller, object, NATIVE, &[]);
    real_class(&mut t, "DebugCameraController", player, object, NATIVE, &[]);
    real_class(&mut t, "Admin", player, object, 2, &[]);
    real_class(&mut t, "AIController", controller, object, NATIVE, &[]);
    let mind = real_class(&mut t, "ToyMind", controller, object, 2, &[]);
    t.prop("Object", mind, "MyWillowPawn", 0, object);
    real_class(&mut t, "BareController", object, object, 2, &[thing]);
    let pawn = real_class(&mut t, "Pawn", actor, object, NATIVE, &[]);
    for field in ["Controller", "DrivenVehicle", "Mesh"] {
        t.prop("Object", pawn, field, 0, object);
    }
    real_class(&mut t, "ThingPawn", pawn, object, 2, &[thing]);
    real_class(&mut t, "WorldPawn", pawn, object, 2, &[world]);
    let ai_pawn = real_class(&mut t, "ToyAIPawn", pawn, object, 2, &[]);
    t.prop("Object", ai_pawn, "PlayerMaster", 0, object);
    real_class(&mut t, "EchoPawn", pawn, object, 2, &[]);
    let vehicle = real_class(&mut t, "Vehicle", pawn, object, NATIVE, &[]);
    t.prop("Object", vehicle, "Driver", 0, object);
    real_class(&mut t, "BalancedVehicle", vehicle, object, 2, &[balanced]);
    let actor_component = real_class(&mut t, "ActorComponent", object, object, NATIVE, &[]);
    t.prop("Object", actor_component, "Owner", 0, actor);
    t.prop("Bool", actor_component, "bAttached", 0, 0);
    real_class(&mut t, "ToyCustomComponent", actor_component, object, 2, &[]);
    real_class(&mut t, "AnimMeshComponent", actor_component, object, 2, &[anim]);
    real_class(&mut t, "EchoOwnerActor", actor, object, 2, &[other]);
    real_class(&mut t, "ToyPRI", object, object, 2, &[thing]);
    real_class(&mut t, "ToyNotPorted", object, object, 2, &[]);
    t.build()
}

/// The invented `GameFramework.upk`: `GamePlayerController` under `Engine.PlayerController`.
fn game_framework() -> Vec<u8> {
    let mut t = ScriptToy::with_imports(&["Class"]);
    let engine = t.p.add_import("Core", "Package", 0, "Engine");
    let object = t.p.add_import("Core", "Class", engine, "Object");
    let player = t.p.add_import("Core", "Class", engine, "PlayerController");
    real_class(&mut t, "GamePlayerController", player, object, NATIVE, &[]);
    t.build()
}

/// The invented `GearboxFramework.upk`: `IAIInterface`, `GearboxAIController`, `GearboxMind`,
/// `GearboxPlayerController`, and `AIComponent`.
fn gearbox() -> Vec<u8> {
    let mut t = ScriptToy::with_imports(&["Class"]);
    let engine = t.p.add_import("Core", "Package", 0, "Engine");
    let gf = t.p.add_import("Core", "Package", 0, "GameFramework");
    let object = t.p.add_import("Core", "Class", engine, "Object");
    let ai = t.p.add_import("Core", "Class", engine, "AIController");
    let gpc = t.p.add_import("Core", "Class", gf, "GamePlayerController");
    let comp = t.p.add_import("Core", "Class", engine, "ActorComponent");
    real_class(&mut t, "IAIInterface", object, object, INTERFACE, &[]);
    let gai = real_class(&mut t, "GearboxAIController", ai, object, NATIVE, &[]);
    real_class(&mut t, "GearboxMind", gai, object, NATIVE, &[]);
    real_class(&mut t, "GearboxPlayerController", gpc, object, NATIVE, &[]);
    real_class(&mut t, "AIComponent", comp, object, NATIVE, &[]);
    t.build()
}

/// The invented `WillowGame.upk`: `IWeatherBehavior`, `IPlayerMaster`, `WillowMind`, `WillowPlayerController`,
/// `WillowPendingLevelPlayerController`, `WillowVehicle`, `WillowVehicle_WheeledVehicle`, `WillowWeaponPawn`,
/// `WillowAIComponent`, `WillowAIBlackboardComponent`, plus test subclasses implementing `IWeatherBehavior`,
/// `IAIInterface`, `IAnimBehavior`, and `IBalancedActor`.
fn willow() -> Vec<u8> {
    let mut t = ScriptToy::with_imports(&["Class", "ObjectProperty"]);
    let engine = t.p.add_import("Core", "Package", 0, "Engine");
    let gearbox = t.p.add_import("Core", "Package", 0, "GearboxFramework");
    let object = t.p.add_import("Core", "Class", engine, "Object");
    let pawn = t.p.add_import("Core", "Class", engine, "Pawn");
    let vehicle = t.p.add_import("Core", "Class", engine, "Vehicle");
    let anim = t.p.add_import("Core", "Class", engine, "IAnimBehavior");
    let balanced = t.p.add_import("Core", "Class", engine, "IBalancedActor");
    let ai_iface = t.p.add_import("Core", "Class", gearbox, "IAIInterface");
    let gpc = t.p.add_import("Core", "Class", gearbox, "GearboxPlayerController");
    let gearbox_mind = t.p.add_import("Core", "Class", gearbox, "GearboxMind");
    let ai_comp = t.p.add_import("Core", "Class", gearbox, "AIComponent");
    let weather = real_class(&mut t, "IWeatherBehavior", object, object, INTERFACE, &[]);
    let master = real_class(&mut t, "IPlayerMaster", object, object, INTERFACE, &[]);
    let mind = real_class(&mut t, "WillowMind", gearbox_mind, object, NATIVE, &[]);
    t.prop("Object", mind, "MyWillowPawn", 0, object);
    let wpc = real_class(&mut t, "WillowPlayerController", gpc, object, NATIVE, &[master]);
    t.prop("Object", wpc, "MyWillowPawn", 0, object);
    real_class(&mut t, "WillowPendingLevelPlayerController", wpc, object, 2, &[]);
    real_class(&mut t, "WeatherController", wpc, object, 2, &[weather]);
    real_class(&mut t, "WeatherPawn", pawn, object, 2, &[weather]);
    real_class(&mut t, "WeatherVehicle", vehicle, object, 2, &[weather]);
    real_class(&mut t, "WeatherPRI", object, object, 2, &[weather]);
    real_class(&mut t, "AIPawn", pawn, object, 2, &[ai_iface]);
    real_class(&mut t, "AIPRI", object, object, 2, &[ai_iface]);
    let ai_pawn = real_class(&mut t, "WillowAIPawn", pawn, object, NATIVE, &[]);
    t.prop("Object", ai_pawn, "PlayerMaster", 0, object);
    let wv = real_class(&mut t, "WillowVehicle", vehicle, object, NATIVE, &[]);
    real_class(&mut t, "WillowVehicle_WheeledVehicle", wv, object, NATIVE, &[ai_iface, anim]);
    let wwp = real_class(&mut t, "WillowWeaponPawn", vehicle, object, NATIVE, &[balanced]);
    t.prop("Object", wwp, "MyVehicle", 0, object);
    let wai_comp = real_class(&mut t, "WillowAIComponent", ai_comp, object, NATIVE, &[]);
    real_class(&mut t, "WillowAIBlackboardComponent", wai_comp, object, NATIVE, &[]);
    t.build()
}

/// `ToyObjects.upk`: `Holder`, a `ToyAIPawn` whose `DrivenVehicle` names `Vehicle_1`.
fn objects() -> Vec<u8> {
    let mut t = ScriptToy::with_imports(&["Class"]);
    let engine = t.p.add_import("Core", "Package", 0, "Engine");
    let vehicle = t.p.add_import("Core", "Class", engine, "Vehicle");
    let ai_pawn = t.p.add_import("Core", "Class", engine, "ToyAIPawn");
    let mut v = ints(&[0]);
    v.extend_from_slice(&t.none);
    let v = t.p.add_export(vehicle, "Vehicle_1", v);
    let mut holder = ints(&[0]);
    holder.extend(t.p.tag("DrivenVehicle", "ObjectProperty", &ints(&[v])));
    holder.extend_from_slice(&t.none);
    t.p.add_export(ai_pawn, "Holder", holder);
    t.p.build()
}

/// The classes the tests resolve at set-up (all but `ColdController`).
const RESOLVED: [&str; 27] = [
    "Engine.Object",
    "Engine.Actor",
    "Engine.IToyThing",
    "Engine.IWorldBody",
    "Engine.ISoundBehavior",
    "Engine.IOther",
    "Engine.IAnimBehavior",
    "Engine.IBalancedActor",
    "Engine.Controller",
    "Engine.ListingController",
    "Engine.OtherController",
    "Engine.PlayerController",
    "Engine.DebugCameraController",
    "Engine.Admin",
    "Engine.AIController",
    "Engine.ToyMind",
    "Engine.BareController",
    "Engine.Pawn",
    "Engine.ThingPawn",
    "Engine.WorldPawn",
    "Engine.ToyAIPawn",
    "Engine.EchoPawn",
    "Engine.Vehicle",
    "Engine.BalancedVehicle",
    "Engine.ActorComponent",
    "Engine.ToyCustomComponent",
    "Engine.AnimMeshComponent",
];

const RESOLVED_EXTRA: [&str; 3] = [
    "Engine.EchoOwnerActor",
    "Engine.ToyPRI",
    "Engine.ToyNotPorted",
];

/// The production classes of [`game_framework`], [`gearbox`], and [`willow`].
const PRODUCTION: [&str; 23] = [
    "GameFramework.GamePlayerController",
    "GearboxFramework.IAIInterface",
    "GearboxFramework.GearboxAIController",
    "GearboxFramework.GearboxMind",
    "GearboxFramework.GearboxPlayerController",
    "GearboxFramework.AIComponent",
    "WillowGame.IWeatherBehavior",
    "WillowGame.IPlayerMaster",
    "WillowGame.WillowMind",
    "WillowGame.WillowPlayerController",
    "WillowGame.WillowPendingLevelPlayerController",
    "WillowGame.WeatherController",
    "WillowGame.WeatherPawn",
    "WillowGame.WeatherVehicle",
    "WillowGame.WeatherPRI",
    "WillowGame.AIPawn",
    "WillowGame.AIPRI",
    "WillowGame.WillowAIPawn",
    "WillowGame.WillowVehicle",
    "WillowGame.WillowVehicle_WheeledVehicle",
    "WillowGame.WillowWeaponPawn",
    "WillowGame.WillowAIComponent",
    "WillowGame.WillowAIBlackboardComponent",
];

struct Env {
    vm: Vm,
    dir: PathBuf,
    /// What `EchoPawn`'s rule got back from its controller, each time it asked.
    echoed: Rc<RefCell<Vec<Option<ObjRef>>>>,
}

impl Drop for Env {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

impl Env {
    fn new(mode: ParityMode) -> Env {
        Env::new_with(mode, false)
    }

    /// With `production`, `GearboxFramework.upk` and `WillowGame.upk` are loaded and their classes found and resolved
    /// before [`register`] runs, so every production binding is present, on decoded classes with the native bit
    /// (review r1 of #640, item 1).
    fn new_with(mode: ParityMode, production: bool) -> Env {
        let dir = std::env::temp_dir().join(format!(
            "ow-combat-controller-interface-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let (engine, objects, gf, gearbox, willow) = (engine(), objects(), game_framework(), gearbox(), willow());
        let mut files = vec![("Engine.upk", engine.as_slice()), ("ToyObjects.upk", objects.as_slice())];
        if production {
            files.push(("GameFramework.upk", gf.as_slice()));
            files.push(("GearboxFramework.upk", gearbox.as_slice()));
            files.push(("WillowGame.upk", willow.as_slice()));
        }
        let defs = DefStore::from_synthetic(&dir, &files, IdentityPolicy::FirstInScanOrder, mode).unwrap();
        let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), mode);
        vm.defs.code_mut().1.load(&PackageName::parse("Engine").unwrap()).unwrap();
        for path in RESOLVED.iter().chain(RESOLVED_EXTRA.iter()).chain(["Engine.ColdController"].iter()) {
            vm.find_class(path).unwrap();
        }
        if production {
            for path in PRODUCTION {
                let c = vm.find_class(path).unwrap();
                vm.resolve_interface_tables(c);
            }
        } else {
            let object = vm.find_class("Engine.Object").unwrap();
            vm.space.classes.define("WillowGame.IPlayerMaster", Some(object), vec![]).unwrap();
        }
        let echoed = Rc::new(RefCell::new(Vec::new()));
        if mode == ParityMode::Off {
            register(&mut vm).unwrap();
            let c = vm.find_class("Engine.ToyMind").unwrap();
            vm.register_read_only_interface_rule(c, controller_rule("MyWillowPawn")).unwrap();
            let c = vm.find_class("Engine.ToyAIPawn").unwrap();
            vm.register_interface_rule(c, Rc::new(willow_ai_pawn_answer)).unwrap();
            vm.register_read_only_form(c, Rc::new(willow_ai_pawn_read_only)).unwrap();
            let c = vm.find_class("Engine.BareController").unwrap();
            vm.register_read_only_interface_rule(c, controller_rule("Pawn")).unwrap();
            let c = vm.find_class("Engine.ToyNotPorted").unwrap();
            vm.register_interface_rule(c, Rc::new(pawn_answer)).unwrap();
            // `EchoPawn` asks its controller the interface in its `Mesh`-free form: `IOther` when asked `IToyThing`,
            // else the same interface, and notes what it got (the guard tests).
            let c = vm.find_class("Engine.EchoPawn").unwrap();
            let (thing, other) = (vm.find_class("Engine.IToyThing").unwrap(), vm.find_class("Engine.IOther").unwrap());
            let noted = echoed.clone();
            vm.register_read_only_interface_rule(
                c,
                Rc::new(move |vm: &Vm, asking: &mut InterfaceAsking, this: ObjRef, iface: ClassId| {
                    let back = if iface == thing { other } else { iface };
                    let controller = field(vm, this, "Controller", "the echo pawn")?.expect("the echo pawn's controller");
                    let got = vm.query_interface_read_only(asking, controller, back)?;
                    noted.borrow_mut().push(got);
                    Ok(None)
                }),
            )
            .unwrap();
        }
        for path in RESOLVED.iter().chain(RESOLVED_EXTRA.iter()) {
            let c = vm.find_class(path).unwrap();
            vm.resolve_interface_tables(c);
        }
        Env { vm, dir, echoed }
    }

    fn class(&mut self, path: &str) -> ClassId {
        self.vm.find_class(path).unwrap()
    }

    fn make(&mut self, path: &str) -> ObjRef {
        let class = self.class(path);
        let name = format!("{}_{}", path.rsplit('.').next().unwrap(), NEXT.fetch_add(1, Ordering::Relaxed));
        self.vm.instantiate(class, &name).unwrap()
    }

    fn link(&mut self, o: ObjRef, field: &str, to: ObjRef) {
        assert!(set(&mut self.vm, o, field, Value::Object(Some(to))).unwrap(), "{field} declared");
    }

    /// `o` asked `iface` through the read-only entry, with [`counters`] unchanged around it in every case, an answer
    /// or a refusal (review r1 of #602, item 3).
    fn ask(&mut self, o: ObjRef, iface: &str) -> Result<Option<ObjRef>, VmError> {
        let i = self.class(iface);
        let before = counters(&self.vm);
        let r = query_read_only(&self.vm, o, Some(i));
        assert_eq!(counters(&self.vm), before, "no write, draw, load or class: {r:?}");
        r
    }

    fn state(&self) -> Counts {
        counters(&self.vm)
    }
}

/// #518's counters (heap writes, draws, load transitions), the class table's length and the name table's length.
type Counts = (u64, u64, u64, usize, usize);

fn counters(vm: &Vm) -> Counts {
    let space = &vm.space;
    (space.heap.committed_writes(), vm.rng.draws(), (vm.defs.load_transitions() + vm.class_code_loads()), space.classes.len(), space.names.len())
}

fn not_yet(r: Result<Option<ObjRef>, VmError>, missing: Missing, words: &[&str]) {
    match r {
        Err(VmError::NotYet(n)) => {
            assert_eq!(n.missing, missing, "{n}");
            for w in words {
                assert!(n.what.contains(w), "{w:?} in {n}");
            }
        }
        other => panic!("expected NotYet {missing:?} naming {words:?}, got {other:?}"),
    }
}

fn script(r: Result<Option<ObjRef>, VmError>, words: &str) {
    match r {
        Err(VmError::Script { message, .. }) => assert!(message.contains(words), "{words:?} in {message}"),
        other => panic!("expected a script error naming {words:?}, got {other:?}"),
    }
}

/// Steps 3, 4 and 5, and a controller with no pawn: itself when its class lists `I`; else its pawn's answer; with no
/// pawn none (its `PlayerReplicationInfo` is not asked); with a declining pawn, its `PlayerReplicationInfo`'s.
#[test]
fn the_branches_itself_its_pawn_none_and_its_replication_info() {
    let mut e = Env::new(ParityMode::Off);
    let listing = e.make("Engine.ListingController");
    assert_eq!(e.ask(listing, "Engine.IToyThing").unwrap(), Some(listing), "step 3");
    let c = e.make("Engine.Controller");
    let thing_pawn = e.make("Engine.ThingPawn");
    e.link(c, "Pawn", thing_pawn);
    assert_eq!(e.ask(c, "Engine.IToyThing").unwrap(), Some(thing_pawn), "step 4");
    let lone = e.make("Engine.Controller");
    let pri = e.make("Engine.ToyPRI");
    e.link(lone, "PlayerReplicationInfo", pri);
    assert_eq!(e.ask(lone, "Engine.IToyThing").unwrap(), None, "no pawn: none, the PRI not asked");
    let c = e.make("Engine.Controller");
    let plain = e.make("Engine.Pawn");
    e.link(c, "Pawn", plain);
    e.link(c, "PlayerReplicationInfo", pri);
    assert_eq!(e.ask(c, "Engine.IToyThing").unwrap(), Some(pri), "step 5");
    assert_eq!(e.ask(c, "Engine.IOther").unwrap(), None, "nobody lists it");
    // The ordinary dispatch (the script native's) gives the same answers.
    let i = e.class("Engine.IToyThing");
    let before = e.state();
    assert_eq!(e.vm.query_interface(c, i).unwrap(), Some(pri));
    assert_eq!(e.vm.query_interface(listing, i).unwrap(), Some(listing));
    assert_eq!(e.state(), before, "the ordinary dispatch writes, draws and loads nothing either");
}

/// Step 2: `IWorldBody` goes to the pawn first, and does not fall through: a declining pawn gives none although the
/// controller lists it; a pawn that lists it answers; with no pawn, step 3 answers. `ISoundBehavior` likewise.
#[test]
fn the_two_named_interfaces_go_to_the_pawn_and_do_not_fall_through() {
    let mut e = Env::new(ParityMode::Off);
    let c = e.make("Engine.ListingController");
    assert_eq!(e.ask(c, "Engine.IWorldBody").unwrap(), Some(c), "no pawn: step 3");
    let plain = e.make("Engine.Pawn");
    e.link(c, "Pawn", plain);
    assert_eq!(e.ask(c, "Engine.IWorldBody").unwrap(), None, "the pawn declined: still none");
    assert_eq!(e.ask(c, "Engine.IToyThing").unwrap(), Some(c), "another interface: step 3 as before");
    let world = e.make("Engine.WorldPawn");
    e.link(c, "Pawn", world);
    assert_eq!(e.ask(c, "Engine.IWorldBody").unwrap(), Some(world));
    assert_eq!(e.ask(c, "Engine.ISoundBehavior").unwrap(), None, "the pawn declines ISoundBehavior");
}

/// Section 3: a mind registered with `MyWillowPawn` asks that pawn, not the one in `Pawn`.
#[test]
fn a_mind_reads_my_willow_pawn() {
    let mut e = Env::new(ParityMode::Off);
    let mind = e.make("Engine.ToyMind");
    let (mine, other) = (e.make("Engine.ThingPawn"), e.make("Engine.ThingPawn"));
    e.link(mind, "MyWillowPawn", mine);
    e.link(mind, "Pawn", other);
    assert_eq!(e.ask(mind, "Engine.IToyThing").unwrap(), Some(mine));
}

/// Fields are read only when a step reaches them: a controller that answers itself at step 3 has no `Pawn` or
/// `PlayerReplicationInfo` at all, or a malformed one; the same fields reached at steps 4 and 5 are script errors.
#[test]
fn fields_are_checked_only_when_reached() {
    let mut e = Env::new(ParityMode::Off);
    let bare = e.make("Engine.BareController");
    assert_eq!(e.ask(bare, "Engine.IToyThing").unwrap(), Some(bare), "no fields declared, never read");
    script(e.ask(bare, "Engine.IOther"), "does not declare Pawn");
    let c = e.make("Engine.ListingController");
    let pri = e.class("Engine.Controller");
    let p = e.vm.space.prop(pri, "PlayerReplicationInfo").unwrap();
    let sp = &mut e.vm.space;
    *sp.heap.slot_mut(&sp.classes, c, PropAddr::scalar(p)).unwrap() = Value::Int(3);
    assert_eq!(e.ask(c, "Engine.IToyThing").unwrap(), Some(c), "a malformed PRI is never read at step 3");
    let plain = e.make("Engine.Pawn");
    e.link(c, "Pawn", plain);
    script(e.ask(c, "Engine.IOther"), "PlayerReplicationInfo holds");
    let q = e.vm.space.prop(pri, "Pawn").unwrap();
    let sp = &mut e.vm.space;
    *sp.heap.slot_mut(&sp.classes, c, PropAddr::scalar(q)).unwrap() = Value::Int(4);
    script(e.ask(c, "Engine.IOther"), "Pawn holds");
}

/// A cold interface-table entry, while the controller's class and `I` are both loaded: `NotRead`, the entry still
/// unresolved and nothing cached.
#[test]
fn a_cold_entry_is_not_read_and_stays_cold() {
    let mut e = Env::new(ParityMode::Off);
    let cold = e.make("Engine.ColdController");
    let class = e.class("Engine.ColdController");
    let left = e.vm.unresolved_interface_entries(class);
    assert!(left > 0, "the fixture's entry is cold");
    let before = e.state();
    not_yet(e.ask(cold, "Engine.IToyThing"), Missing::NotPorted, &["Engine.ColdController", "not resolved at set-up"]);
    assert_eq!(e.state(), before, "nothing written or resolved");
    assert_eq!(e.vm.unresolved_interface_entries(class), left);
}

/// Nested refusals, each typed as `NotPorted` and changing nothing: a loaded `WillowAIPawn` (the toy one) whose
/// `DrivenVehicle` is the store's unloaded handle, reached through step 4; `ToyAIPawn` asked `IPlayerMaster` (delegates
/// to `PlayerMaster` when set, none when absent); and an unloaded handle asked directly as the pawn.
#[test]
fn nested_refusals_keep_their_kind_and_change_nothing() {
    let mut e = Env::new(ParityMode::Off);
    let path = ow_core::ObjectPath::parse("ToyObjects.Holder").unwrap();
    let holder = e.vm.defs.find(&mut e.vm.space, &path).unwrap().unwrap();
    e.vm.defs.ensure_loaded(&mut e.vm.space, holder).unwrap();
    let class = e.vm.space.heap.get(holder).unwrap().class;
    let p = e.vm.space.prop(class, "DrivenVehicle").unwrap();
    let Value::Object(Some(vehicle)) = e.vm.space.read(holder, PropAddr::scalar(p)).unwrap().clone() else {
        panic!("the holder names its vehicle")
    };
    assert!(e.vm.defs.is_unloaded(&e.vm.space, vehicle), "a genuinely unloaded handle");
    let c = e.make("Engine.Controller");
    e.link(c, "Pawn", holder);
    let before = e.state();
    not_yet(
        e.ask(c, "Engine.IToyThing"),
        Missing::NotPorted,
        &["goes to its pawn, a Engine.ToyAIPawn", "reads its driven vehicle's Controller", "unloaded Engine.Vehicle"],
    );
    assert_eq!(e.state(), before);
    assert!(e.vm.defs.is_unloaded(&e.vm.space, vehicle), "still unloaded");
    let runtime = e.make("Engine.ToyAIPawn");
    e.link(c, "Pawn", runtime);
    let before = e.state();
    assert_eq!(e.ask(c, "WillowGame.IPlayerMaster").unwrap(), None, "absent PlayerMaster -> None");
    assert_eq!(e.state(), before);
    e.link(runtime, "PlayerMaster", vehicle);
    let before = e.state();
    not_yet(
        e.ask(c, "WillowGame.IPlayerMaster"),
        Missing::NotPorted,
        &["goes to its pawn", "goes to its PlayerMaster, an unloaded Engine.Vehicle"],
    );
    assert_eq!(e.state(), before);
    assert!(e.vm.defs.is_unloaded(&e.vm.space, vehicle), "still unloaded");
    e.link(c, "Pawn", vehicle);
    let before = e.state();
    not_yet(e.ask(c, "Engine.IToyThing"), Missing::NotPorted, &["goes to its pawn, an unloaded Engine.Vehicle"]);
    assert_eq!(e.state(), before);
}

/// A delegate whose class answers by a rule with no read-only form: `NotPorted`, named with the step.
#[test]
fn a_delegate_with_no_read_only_form_is_not_ported() {
    let mut e = Env::new(ParityMode::Off);
    let c = e.make("Engine.Controller");
    let (plain, odd) = (e.make("Engine.Pawn"), e.make("Engine.ToyNotPorted"));
    e.link(c, "Pawn", plain);
    e.link(c, "PlayerReplicationInfo", odd);
    let before = e.state();
    not_yet(
        e.ask(c, "Engine.IToyThing"),
        Missing::NotPorted,
        &["goes to its PlayerReplicationInfo", "Engine.ToyNotPorted's QueryInterface rule is not ported read-only"],
    );
    assert_eq!(e.state(), before);
}

/// The guard, by the controller alone: a question that comes back to the controller on the same interface gets none
/// (the dispatch guard), and so does one on another interface (the rule's own guard), although the controller lists
/// that one and answers it when asked directly.
#[test]
fn the_guard_is_keyed_by_the_controller_alone() {
    let mut e = Env::new(ParityMode::Off);
    let c = e.make("Engine.OtherController");
    let echo = e.make("Engine.EchoPawn");
    e.link(c, "Pawn", echo);
    e.link(echo, "Controller", c);
    assert_eq!(e.ask(c, "Engine.IOther").unwrap(), Some(c), "asked directly: itself");
    e.echoed.borrow_mut().clear();
    assert_eq!(e.ask(c, "Engine.IToyThing").unwrap(), None);
    assert_eq!(*e.echoed.borrow(), [None], "the pawn asked the controller IOther and got none");
    e.echoed.borrow_mut().clear();
    assert_eq!(e.ask(c, "Engine.ISoundBehavior").unwrap(), None);
    assert_eq!(*e.echoed.borrow(), [None], "the same interface back: none");
}

/// `Engine.PlayerController` runs `Controller`'s rule using `Pawn` (no `NotRead`); `None` passed directly is a caller
/// error; a world with no code layer is `LayerAbsent`; Reference registers none of it.
#[test]
fn player_controllers_none_no_code_layer_and_reference() {
    let mut e = Env::new(ParityMode::Off);
    let pc = e.make("Engine.PlayerController");
    let pawn = e.make("Engine.ThingPawn");
    e.link(pc, "Pawn", pawn);
    assert_eq!(e.ask(pc, "Engine.IToyThing").unwrap(), Some(pawn));
    let c = e.make("Engine.Controller");
    let before = e.state();
    script(query_read_only(&e.vm, c, None), "no interface class");
    assert_eq!(e.state(), before);

    let mut r = Env::new(ParityMode::Reference);
    let class = r.class("Engine.Controller");
    assert!(r.vm.interface_rule_for(class).is_none());
    assert!(!r.vm.has_read_only_interface_rule(class));

    // No code layer: a world whose code index holds no class, the controller defined by hand.
    let dir = std::env::temp_dir().join(format!("ow-combat-no-code-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
    let mut empty = ScriptToy::with_imports(&["Class"]);
    let bytes = empty.p.build();
    let defs = DefStore::from_synthetic(&dir, &[("Toy.upk", bytes.as_slice())], IdentityPolicy::FirstInScanOrder, ParityMode::Off)
        .unwrap();
    let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), ParityMode::Off);
    let object = vm.space.classes.define("Toy.Object", None, vec![]).unwrap();
    let decl = |vm: &mut Vm, n: &str| PropertyDecl::new(vm.space.names.intern(n), PropKind::Object { class: object });
    let fields = vec![decl(&mut vm, "Pawn"), decl(&mut vm, "PlayerReplicationInfo")];
    let controller = vm.space.classes.define("Toy.Controller", Some(object), fields).unwrap();
    let iface = vm.space.classes.define("Toy.IThing", Some(object), vec![]).unwrap();
    vm.register_read_only_interface_rule(controller, controller_rule("Pawn")).unwrap();
    let c = vm.instantiate(controller, "C").unwrap();
    let before = counters(&vm);
    not_yet(query_read_only(&vm, c, Some(iface)), Missing::LayerAbsent("the code layer (package class exports)"), &["no code layer"]);
    assert_eq!(counters(&vm), before);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The harness set-up: resolves the cold entry of a controller it reaches, logs each class it resolved and each set-up
/// class, and leaves an unloaded object it meets unloaded; after it, the question that was `NotRead` answers.
#[test]
fn the_set_up_resolves_what_the_rule_reaches_and_loads_no_object() {
    let mut e = Env::new(ParityMode::Off);
    let cold = e.make("Engine.ColdController");
    not_yet(e.ask(cold, "Engine.IOther"), Missing::NotPorted, &["not resolved at set-up"]);
    let path = ow_core::ObjectPath::parse("ToyObjects.Holder").unwrap();
    let holder = e.vm.defs.find(&mut e.vm.space, &path).unwrap().unwrap();
    e.vm.defs.ensure_loaded(&mut e.vm.space, holder).unwrap();
    e.link(cold, "Pawn", holder);
    e.link(holder, "Controller", cold);
    let class = e.vm.space.heap.get(holder).unwrap().class;
    let p = e.vm.space.prop(class, "DrivenVehicle").unwrap();
    let Value::Object(Some(vehicle)) = e.vm.space.read(holder, PropAddr::scalar(p)).unwrap().clone() else {
        panic!("the holder names its vehicle")
    };
    let lines = prepare(&mut e.vm, &[holder]).unwrap();
    assert!(lines.iter().all(|l| l.starts_with("harness input: ")), "{lines:?}");
    assert_eq!(SETUP_CLASSES.len(), 16);
    assert_eq!(SETUP_FIELDS.len(), 11);
    assert_eq!(lines.iter().filter(|l| l.contains("interface set-up class")).count(), SETUP_CLASSES.len(), "{lines:?}");
    assert!(lines.iter().any(|l| l.contains("interface tables of Engine.ColdController: 1 entries resolved")), "{lines:?}");
    assert!(lines.iter().any(|l| l.contains("an unloaded Engine.Vehicle is left unloaded (the rule refuses it NotPorted)")), "{lines:?}");
    assert!(e.vm.defs.is_unloaded(&e.vm.space, vehicle), "the set-up loads no object");
    assert_eq!(e.ask(cold, "Engine.IOther").unwrap(), Some(cold));
}

// ---- Lane FOLLOWUP-602-CLASS-POLICY --------------------------------------------------------------------------------

/// The ordinary dispatch's answer, with the counters unchanged around it.
fn ask_ordinary(e: &mut Env, o: ObjRef, iface: &str) -> Result<Option<ObjRef>, VmError> {
    let i = e.class(iface);
    let before = counters(&e.vm);
    let r = e.vm.query_interface(o, i);
    assert_eq!(counters(&e.vm), before, "no write, draw, load, class or name: {r:?}");
    r
}

/// The holder's `DrivenVehicle`: the store's unloaded `Vehicle_1` handle.
fn cold_vehicle(e: &mut Env) -> ObjRef {
    let path = ow_core::ObjectPath::parse("ToyObjects.Holder").unwrap();
    let holder = e.vm.defs.find(&mut e.vm.space, &path).unwrap().unwrap();
    e.vm.defs.ensure_loaded(&mut e.vm.space, holder).unwrap();
    let class = e.vm.space.heap.get(holder).unwrap().class;
    let p = e.vm.space.prop(class, "DrivenVehicle").unwrap();
    let Value::Object(Some(vehicle)) = e.vm.space.read(holder, PropAddr::scalar(p)).unwrap().clone() else {
        panic!("the holder names its vehicle")
    };
    assert!(e.vm.defs.is_unloaded(&e.vm.space, vehicle));
    vehicle
}

/// Complete `Controller` subtree coverage (`NATIVE_PAWN_INTERFACE_GAPS.md` §3.1): `Engine.Controller`,
/// `WillowGame.WillowMind`, and `WillowGame.WillowPlayerController` each carry their own rule; all other controller
/// classes (`PlayerController`, `DebugCameraController`, `Admin`, `AIController`, `GamePlayerController`,
/// `GearboxAIController`, `GearboxMind`, `GearboxPlayerController`) inherit `Controller`'s rule using `Pawn`, while
/// `WillowMind`, `WillowPlayerController`, and `WillowPendingLevelPlayerController` read `MyWillowPawn`.
#[test]
fn every_binding_present_resolves_to_the_nearest_rule_on_both_paths() {
    let mut e = Env::new_with(ParityMode::Off, true);
    for (path, own) in [
        ("Engine.Controller", true),
        ("WillowGame.WillowMind", true),
        ("WillowGame.WillowPlayerController", true),
        ("Engine.PlayerController", false),
        ("Engine.DebugCameraController", false),
        ("Engine.Admin", false),
        ("Engine.AIController", false),
        ("GameFramework.GamePlayerController", false),
        ("GearboxFramework.GearboxAIController", false),
        ("GearboxFramework.GearboxMind", false),
        ("GearboxFramework.GearboxPlayerController", false),
        ("WillowGame.WillowPendingLevelPlayerController", false),
    ] {
        let c = e.class(path);
        assert_eq!(e.vm.has_read_only_interface_rule(c), own, "{path}: read-only form");
        assert_eq!(e.vm.has_interface_rule(c), own, "{path}: ordinary rule");
    }
    let (a, b) = (e.make("Engine.WorldPawn"), e.make("Engine.WorldPawn"));
    for path in ["WillowGame.WillowMind", "WillowGame.WillowPlayerController", "WillowGame.WillowPendingLevelPlayerController"] {
        let ctrl = e.make(path);
        e.link(ctrl, "Pawn", a);
        e.link(ctrl, "MyWillowPawn", b);
        assert_eq!(e.ask(ctrl, "Engine.IWorldBody").unwrap(), Some(b), "{path} read-only: MyWillowPawn");
        assert_eq!(ask_ordinary(&mut e, ctrl, "Engine.IWorldBody").unwrap(), Some(b), "{path} ordinary: MyWillowPawn");
    }
    // All 8 non-WillowMind/non-WillowPlayerController controller classes read `Pawn`, on both paths.
    for path in [
        "Engine.Controller",
        "Engine.AIController",
        "Engine.PlayerController",
        "Engine.DebugCameraController",
        "Engine.Admin",
        "GameFramework.GamePlayerController",
        "GearboxFramework.GearboxAIController",
        "GearboxFramework.GearboxMind",
        "GearboxFramework.GearboxPlayerController",
    ] {
        let c = e.make(path);
        e.link(c, "Pawn", a);
        assert_eq!(e.ask(c, "Engine.IWorldBody").unwrap(), Some(a), "{path}, read-only: Pawn");
        assert_eq!(ask_ordinary(&mut e, c, "Engine.IWorldBody").unwrap(), Some(a), "{path}, ordinary: Pawn");
    }
    // Registering again keeps every existing binding and introduces zero native shadows.
    register(&mut e.vm).unwrap();
    assert!(e.vm.native_shadows().is_empty());
}

/// `WillowPlayerController` (and `WillowPendingLevelPlayerController`) `IAIInterface` and `IWeatherBehavior` rules
/// (`NATIVE_PAWN_INTERFACE_GAPS.md` §3.2): `IAIInterface` uses `MyWillowPawn` then `PRI` (never `Controller.Pawn`);
/// `IWeatherBehavior` falls back via base `Controller.Pawn` (non-vehicle) or `Vehicle.Driver` (vehicle) only when
/// `Controller`'s rule declines, with per-controller cross-interface cycle protection and `NotPorted` on unloaded
/// handles.
#[test]
fn willow_player_controller_ai_and_weather_behavior_rules() {
    let mut e = Env::new_with(ParityMode::Off, true);
    let ai_pawn = e.make("WillowGame.AIPawn");
    let ai_pri = e.make("WillowGame.AIPRI");
    let plain_pawn = e.make("Engine.Pawn");
    let weather_pawn = e.make("WillowGame.WeatherPawn");
    let weather_pri = e.make("WillowGame.WeatherPRI");
    let weather_veh = e.make("WillowGame.WeatherVehicle");
    let plain_veh = e.make("Engine.Vehicle");

    // 1. IAIInterface on WillowPlayerController & WillowPendingLevelPlayerController:
    //    uses MyWillowPawn, then PRI only when MyWillowPawn was set and declined; ignores Controller.Pawn.
    for path in ["WillowGame.WillowPlayerController", "WillowGame.WillowPendingLevelPlayerController"] {
        let pc = e.make(path);
        e.link(pc, "Pawn", ai_pawn);
        e.link(pc, "PlayerReplicationInfo", ai_pri);
        assert_eq!(e.ask(pc, AI_INTERFACE).unwrap(), None, "{path}: MyWillowPawn absent -> None (ignores Pawn & PRI)");
        assert_eq!(ask_ordinary(&mut e, pc, AI_INTERFACE).unwrap(), None);
        e.link(pc, "MyWillowPawn", plain_pawn);
        assert_eq!(e.ask(pc, AI_INTERFACE).unwrap(), Some(ai_pri), "{path}: MyWillowPawn declined -> PRI");
        assert_eq!(ask_ordinary(&mut e, pc, AI_INTERFACE).unwrap(), Some(ai_pri));
        e.link(pc, "MyWillowPawn", ai_pawn);
        assert_eq!(e.ask(pc, AI_INTERFACE).unwrap(), Some(ai_pawn), "{path}: MyWillowPawn answers");
        assert_eq!(ask_ordinary(&mut e, pc, AI_INTERFACE).unwrap(), Some(ai_pawn));
    }

    // 2. IWeatherBehavior: Controller's rule answers first (own class, MyWillowPawn, or PRI) without reading Pawn.
    let wc = e.make("WillowGame.WeatherController");
    assert_eq!(e.ask(wc, WEATHER_BEHAVIOR_INTERFACE).unwrap(), Some(wc), "own class answers");
    let pc = e.make("WillowGame.WillowPlayerController");
    e.link(pc, "MyWillowPawn", weather_pawn);
    e.link(pc, "Pawn", plain_pawn);
    assert_eq!(e.ask(pc, WEATHER_BEHAVIOR_INTERFACE).unwrap(), Some(weather_pawn), "MyWillowPawn answers");
    e.link(pc, "MyWillowPawn", plain_pawn);
    e.link(pc, "PlayerReplicationInfo", weather_pri);
    assert_eq!(e.ask(pc, WEATHER_BEHAVIOR_INTERFACE).unwrap(), Some(weather_pri), "PRI answers");

    // 3. IWeatherBehavior fallback: Controller's rule declines, Controller.Pawn absent -> None.
    let pc2 = e.make("WillowGame.WillowPlayerController");
    assert_eq!(e.ask(pc2, WEATHER_BEHAVIOR_INTERFACE).unwrap(), None);
    assert_eq!(ask_ordinary(&mut e, pc2, WEATHER_BEHAVIOR_INTERFACE).unwrap(), None);

    // 4. IWeatherBehavior fallback: Controller.Pawn is a non-vehicle WeatherPawn (MyWillowPawn absent or elsewhere).
    e.link(pc2, "Pawn", weather_pawn);
    assert_eq!(e.ask(pc2, WEATHER_BEHAVIOR_INTERFACE).unwrap(), Some(weather_pawn));
    assert_eq!(ask_ordinary(&mut e, pc2, WEATHER_BEHAVIOR_INTERFACE).unwrap(), Some(weather_pawn));
    e.link(pc2, "MyWillowPawn", plain_pawn);
    assert_eq!(e.ask(pc2, WEATHER_BEHAVIOR_INTERFACE).unwrap(), Some(weather_pawn));

    // 5. IWeatherBehavior fallback: Controller.Pawn is a Vehicle -> asks Vehicle.Driver (NOT the Vehicle itself!).
    e.link(pc2, "Pawn", weather_veh);
    assert_eq!(
        e.ask(pc2, WEATHER_BEHAVIOR_INTERFACE).unwrap(),
        None,
        "vehicle with absent Driver returns None even when vehicle itself implements IWeatherBehavior"
    );
    assert_eq!(ask_ordinary(&mut e, pc2, WEATHER_BEHAVIOR_INTERFACE).unwrap(), None);
    e.link(weather_veh, "Driver", weather_pawn);
    assert_eq!(e.ask(pc2, WEATHER_BEHAVIOR_INTERFACE).unwrap(), Some(weather_pawn), "delegates to Vehicle.Driver");
    assert_eq!(ask_ordinary(&mut e, pc2, WEATHER_BEHAVIOR_INTERFACE).unwrap(), Some(weather_pawn));

    // 6. Unloaded Controller.Pawn or Vehicle.Driver -> NotPorted without loading.
    let cold = cold_vehicle(&mut e);
    let pc3 = e.make("WillowGame.WillowPlayerController");
    e.link(pc3, "Pawn", cold);
    not_yet(e.ask(pc3, WEATHER_BEHAVIOR_INTERFACE), Missing::NotPorted, &["goes to its Pawn, an unloaded"]);
    assert!(e.vm.defs.is_unloaded(&e.vm.space, cold));
    e.link(plain_veh, "Driver", cold);
    e.link(pc3, "Pawn", plain_veh);
    not_yet(e.ask(pc3, WEATHER_BEHAVIOR_INTERFACE), Missing::NotPorted, &["goes to its vehicle's Driver, an unloaded"]);
    assert!(e.vm.defs.is_unloaded(&e.vm.space, cold));

    // 7. Cross-interface cycle through Controller.Pawn (EchoPawn asks IOther back to WillowPlayerController) -> None.
    let pc_cycle = e.make("WillowGame.WillowPlayerController");
    let echo = e.make("Engine.EchoPawn");
    e.link(pc_cycle, "Pawn", echo);
    e.link(echo, "Controller", pc_cycle);
    e.echoed.borrow_mut().clear();
    assert_eq!(e.ask(pc_cycle, WEATHER_BEHAVIOR_INTERFACE).unwrap(), None);
    assert_eq!(*e.echoed.borrow(), [None], "GUARD_WILLOW_PC stopped re-entry");

    // 8. Bad Pawn or Driver slot -> Script error.
    let ctrl_cls = e.class("Engine.Controller");
    let p_prop = e.vm.space.prop(ctrl_cls, "Pawn").unwrap();
    let bad_pc = e.make("WillowGame.WillowPlayerController");
    *e.vm.space.heap.slot_mut(&e.vm.space.classes, bad_pc, PropAddr::scalar(p_prop)).unwrap() = Value::Int(9);
    script(e.ask(bad_pc, WEATHER_BEHAVIOR_INTERFACE), "Pawn holds");
    let veh_cls = e.class("Engine.Vehicle");
    let d_prop = e.vm.space.prop(veh_cls, "Driver").unwrap();
    let bad_veh = e.make("Engine.Vehicle");
    *e.vm.space.heap.slot_mut(&e.vm.space.classes, bad_veh, PropAddr::scalar(d_prop)).unwrap() = Value::Int(9);
    let pc4 = e.make("WillowGame.WillowPlayerController");
    e.link(pc4, "Pawn", bad_veh);
    script(e.ask(pc4, WEATHER_BEHAVIOR_INTERFACE), "Driver holds");
}

/// `ActorComponent` read-only coverage (`NATIVE_PAWN_INTERFACE_GAPS.md` §2 & §6.1): custom subclass delegates to
/// `Owner`, cross-interface cycle through `Owner` hits `GUARD_COMPONENT`, and unattached `AIComponent` /
/// `WillowAIComponent` / `WillowAIBlackboardComponent` refuse with `NotPorted`.
#[test]
fn actor_component_read_only_delegation_cycle_and_ai_guard() {
    let mut e = Env::new_with(ParityMode::Off, true);
    let thing_pawn = e.make("Engine.ThingPawn");
    let custom = e.make("Engine.ToyCustomComponent");
    assert_eq!(e.ask(custom, "Engine.IToyThing").unwrap(), None, "absent Owner -> None");
    e.link(custom, "Owner", thing_pawn);
    assert_eq!(e.ask(custom, "Engine.IToyThing").unwrap(), Some(thing_pawn));
    assert_eq!(ask_ordinary(&mut e, custom, "Engine.IToyThing").unwrap(), Some(thing_pawn));

    // Cross-interface cycle through Owner on read-only path: Owner asks back to component for IOther -> None.
    let echo_owner_cls = e.class("Engine.EchoOwnerActor");
    let other_iface = e.class("Engine.IOther");
    let cycle_comp = e.make("Engine.ToyCustomComponent");
    let echo_owner = e.make("Engine.EchoOwnerActor");
    e.link(cycle_comp, "Owner", echo_owner);
    let seen = Rc::new(RefCell::new(Vec::new()));
    let noted = seen.clone();
    e.vm.register_read_only_interface_rule(
        echo_owner_cls,
        Rc::new(move |vm: &Vm, asking: &mut InterfaceAsking, _this: ObjRef, _iface: ClassId| {
            let back = vm.query_interface_read_only(asking, cycle_comp, other_iface)?;
            noted.borrow_mut().push(back);
            Ok(None)
        }),
    )
    .unwrap();
    assert_eq!(e.ask(cycle_comp, "Engine.IToyThing").unwrap(), None);
    assert_eq!(*seen.borrow(), [None], "GUARD_COMPONENT stopped cross-interface re-entry");

    // Unattached AI components refuse NotPorted read-only; attached return None.
    for path in [
        "GearboxFramework.AIComponent",
        "WillowGame.WillowAIComponent",
        "WillowGame.WillowAIBlackboardComponent",
    ] {
        let comp = e.make(path);
        set(&mut e.vm, comp, "bAttached", Value::Bool(false)).unwrap();
        not_yet(e.ask(comp, "Engine.IToyThing"), Missing::NotPorted, &["has no Owner and is not attached"]);
        set(&mut e.vm, comp, "bAttached", Value::Bool(true)).unwrap();
        assert_eq!(e.ask(comp, "Engine.IToyThing").unwrap(), None);
    }
}

/// `WillowVehicle` and `WillowWeaponPawn` read-only + ordinary own-class precedence tests (`NATIVE_PAWN_INTERFACE_GAPS.md`
/// §4.2, §4.3, §6.4, §6.5):
/// - `WillowVehicle_WheeledVehicle` declares both `IAIInterface` and `IAnimBehavior`:
///   - `IAnimBehavior`: `Mesh` wins ahead of own class; when `Mesh` declines, own class answers via `Pawn`'s rule.
///   - `IAIInterface` AI (`bIsHumanPlayer == false`): `Controller` wins ahead of own class; when `Controller` declines,
///     own class answers via `Pawn`'s rule.
///   - `IAIInterface` human (`bIsHumanPlayer == true`): own class wins ahead of `Controller`.
/// - `WillowWeaponPawn` declares `IBalancedActor`:
///   - `MyVehicle` set and answering -> returns `MyVehicle`;
///   - `MyVehicle` set and declining -> returns **`None`** (does NOT fall through to `WillowWeaponPawn`'s own class!);
///   - `MyVehicle` absent -> falls through to `Pawn`'s rule (own class answers!).
#[test]
fn willow_vehicle_and_weapon_pawn_own_class_precedence_on_both_paths() {
    let mut e = Env::new_with(ParityMode::Off, true);
    let veh = e.make("WillowGame.WillowVehicle_WheeledVehicle");
    let anim_mesh = e.make("Engine.AnimMeshComponent");
    let plain_mesh = e.make("Engine.ToyCustomComponent");
    let ctrl = e.make("Engine.Controller");
    let ai_pawn = e.make("WillowGame.AIPawn");
    e.link(ctrl, "Pawn", ai_pawn);
    e.link(veh, "Controller", ctrl);
    e.link(veh, "Mesh", anim_mesh);

    // IAnimBehavior: Mesh ahead of own class; Mesh declines -> own class via Pawn's rule.
    assert_eq!(e.ask(veh, "Engine.IAnimBehavior").unwrap(), Some(anim_mesh));
    assert_eq!(ask_ordinary(&mut e, veh, "Engine.IAnimBehavior").unwrap(), Some(anim_mesh));
    e.link(veh, "Mesh", plain_mesh);
    assert_eq!(e.ask(veh, "Engine.IAnimBehavior").unwrap(), Some(veh));
    assert_eq!(ask_ordinary(&mut e, veh, "Engine.IAnimBehavior").unwrap(), Some(veh));

    // IAIInterface AI (bIsHumanPlayer == false): Controller (which answers ai_pawn) ahead of own class.
    set(&mut e.vm, ctrl, "bIsHumanPlayer", Value::Bool(false)).unwrap();
    assert_eq!(e.ask(veh, AI_INTERFACE).unwrap(), Some(ai_pawn));
    assert_eq!(ask_ordinary(&mut e, veh, AI_INTERFACE).unwrap(), Some(ai_pawn));
    // Controller declines -> falls through to Pawn's rule -> own class answers!
    let plain_ctrl = e.make("Engine.Controller");
    set(&mut e.vm, plain_ctrl, "bIsHumanPlayer", Value::Bool(false)).unwrap();
    e.link(veh, "Controller", plain_ctrl);
    assert_eq!(e.ask(veh, AI_INTERFACE).unwrap(), Some(veh));
    assert_eq!(ask_ordinary(&mut e, veh, AI_INTERFACE).unwrap(), Some(veh));

    // IAIInterface human (bIsHumanPlayer == true): skips shortcut -> own class answers ahead of Controller!
    set(&mut e.vm, ctrl, "bIsHumanPlayer", Value::Bool(true)).unwrap();
    e.link(veh, "Controller", ctrl);
    assert_eq!(e.ask(veh, AI_INTERFACE).unwrap(), Some(veh));
    assert_eq!(ask_ordinary(&mut e, veh, AI_INTERFACE).unwrap(), Some(veh));

    // WillowWeaponPawn (declares IBalancedActor itself):
    let wp = e.make("WillowGame.WillowWeaponPawn");
    let bal_veh = e.make("Engine.BalancedVehicle");
    let plain_veh = e.make("Engine.Vehicle");
    // MyVehicle absent -> falls through to Pawn's rule -> own class answers.
    assert_eq!(e.ask(wp, BALANCED_ACTOR_INTERFACE).unwrap(), Some(wp));
    assert_eq!(ask_ordinary(&mut e, wp, BALANCED_ACTOR_INTERFACE).unwrap(), Some(wp));
    // MyVehicle set and answering -> returns MyVehicle ahead of own class.
    e.link(wp, "MyVehicle", bal_veh);
    assert_eq!(e.ask(wp, BALANCED_ACTOR_INTERFACE).unwrap(), Some(bal_veh));
    assert_eq!(ask_ordinary(&mut e, wp, BALANCED_ACTOR_INTERFACE).unwrap(), Some(bal_veh));
    // MyVehicle set and declining -> returns None WITHOUT falling through to own class!
    e.link(wp, "MyVehicle", plain_veh);
    assert_eq!(e.ask(wp, BALANCED_ACTOR_INTERFACE).unwrap(), None);
    assert_eq!(ask_ordinary(&mut e, wp, BALANCED_ACTOR_INTERFACE).unwrap(), None);
}

/// Review point 3: field shape and residency only where the ordered rule reaches them. A plain hit answers over a
/// cold, or a malformed, pawn it never reads; the reached branch refuses the cold pawn as `NotPorted`; a reserved but
/// undefined interface is `NotPorted` before any step.
#[test]
fn the_rule_reads_the_pawn_only_on_the_branch_that_reaches_it() {
    let mut e = Env::new(ParityMode::Off);
    let vehicle = cold_vehicle(&mut e);
    let c = e.make("Engine.ListingController");
    e.link(c, "Pawn", vehicle);
    assert_eq!(e.ask(c, "Engine.IToyThing").unwrap(), Some(c), "a plain hit, the cold pawn skipped");
    assert_eq!(ask_ordinary(&mut e, c, "Engine.IToyThing").unwrap(), Some(c));
    not_yet(e.ask(c, "Engine.IOther"), Missing::NotPorted, &["goes to its pawn, an unloaded Engine.Vehicle"]);
    assert!(e.vm.defs.is_unloaded(&e.vm.space, vehicle), "still cold");
    let controller = e.class("Engine.Controller");
    let p = e.vm.space.prop(controller, "Pawn").unwrap();
    let sp = &mut e.vm.space;
    *sp.heap.slot_mut(&sp.classes, c, PropAddr::scalar(p)).unwrap() = Value::Int(7);
    assert_eq!(e.ask(c, "Engine.IToyThing").unwrap(), Some(c), "a malformed pawn never read");
    script(e.ask(c, "Engine.IOther"), "Pawn holds");
    let reserved = e.vm.space.classes.declare("Engine.IReserved").unwrap();
    let before = counters(&e.vm);
    let r = query_read_only(&e.vm, c, Some(reserved));
    not_yet(r, Missing::NotPorted, &["Engine.IReserved", "reserved but not defined"]);
    assert_eq!(counters(&e.vm), before);
}

/// A reserved interface id (declared, no layout), passed straight through both dispatch paths: `NotPorted` with
/// counters unchanged.
#[test]
fn a_reserved_interface_is_not_ported_on_both_paths() {
    let mut e = Env::new(ParityMode::Off);
    let reserved = e.vm.space.classes.declare("Toy.IWorldBody").unwrap();
    assert!(e.vm.space.classes.get_layout(reserved).is_none_or(|l| !l.is_defined()), "reserved, not defined");
    let c = e.make("Engine.ListingController");
    let before = counters(&e.vm);
    let words = ["Toy.IWorldBody", "reserved but not defined"];
    not_yet(query_read_only(&e.vm, c, Some(reserved)), Missing::NotPorted, &words);
    not_yet(e.vm.query_interface(c, reserved), Missing::NotPorted, &words);
    assert_eq!(counters(&e.vm), before);
}

/// Direct and inherited skipped properties (`DefStore::is_skipped_or_inherited`) refuse write-free with
/// `NotYet { NotRead }` across both ordinary and read-only `QueryInterface` rules (`Controller.Pawn`,
/// `Pawn.Controller`, and `ActorComponent.Owner`), and undefined receiver class stubs refuse with `NotYet { NotRead }`.
#[test]
fn skipped_direct_and_inherited_props_and_undefined_stubs_refuse_not_read() {
    use ow_defs::identity::IdentityPolicy;
    use ow_package::testkit::reflect::Declarations;
    use ow_package::testkit::{Export, PackageBuilder};

    let mut d = Declarations::new(&["Object", "Bool"]);
    let object = d.cls("Object", 0);
    d.default_object(object, "Object");
    let iface = d.cls("IOther", object);
    d.default_object(iface, "IOther");
    let actor = d.cls("Actor", object);
    d.default_object(actor, "Actor");
    let comp = d.cls("ActorComponent", object);
    d.prop("Object", comp, "Owner", actor);
    d.default_object(comp, "ActorComponent");
    let ctrl = d.cls("Controller", actor);
    d.prop("Object", ctrl, "Pawn", actor);
    d.prop("Object", ctrl, "PlayerReplicationInfo", actor);
    d.default_object(ctrl, "Controller");
    let pawn = d.cls("Pawn", actor);
    d.prop("Object", pawn, "Controller", ctrl);
    d.prop("Object", pawn, "DrivenVehicle", actor);
    d.prop("Object", pawn, "Mesh", comp);
    d.default_object(pawn, "Pawn");
    let engine = d.build();

    let mut p = PackageBuilder::new_empty();
    let pkg_engine = p.add_import("Core", "Package", 0, "Engine");
    let cls_ctrl = p.add_import("Core", "Class", pkg_engine, "Controller");
    let cls_pawn = p.add_import("Core", "Class", pkg_engine, "Pawn");
    let cls_comp = p.add_import("Core", "Class", pkg_engine, "ActorComponent");
    let none = p.none();

    let mut c_arch_body = 0i32.to_le_bytes().to_vec();
    c_arch_body.extend(p.tag("Pawn", "IntProperty", &[0u8; 8]));
    c_arch_body.extend_from_slice(&none);
    let c_arch = p.add_export(cls_ctrl, "Ctrl_DirectSkip", c_arch_body);
    let mut c_child_body = 0i32.to_le_bytes().to_vec();
    c_child_body.extend_from_slice(&none);
    let mut c_child = Export::new(cls_ctrl, "Ctrl_InheritedSkip", c_child_body);
    c_child.archetype = c_arch;
    p.add_export_with(c_child);

    let mut p_arch_body = 0i32.to_le_bytes().to_vec();
    p_arch_body.extend(p.tag("Controller", "IntProperty", &[0u8; 8]));
    p_arch_body.extend_from_slice(&none);
    let p_arch = p.add_export(cls_pawn, "Pawn_DirectSkip", p_arch_body);
    let mut p_child_body = 0i32.to_le_bytes().to_vec();
    p_child_body.extend_from_slice(&none);
    let mut p_child = Export::new(cls_pawn, "Pawn_InheritedSkip", p_child_body);
    p_child.archetype = p_arch;
    p.add_export_with(p_child);

    let mut m_arch_body = vec![0u8; 8];
    m_arch_body.extend(p.tag("Owner", "IntProperty", &[0u8; 8]));
    m_arch_body.extend_from_slice(&none);
    let m_arch = p.add_export(cls_comp, "Comp_DirectSkip", m_arch_body);
    let mut m_child_body = vec![0u8; 8];
    m_child_body.extend_from_slice(&none);
    let mut m_child = Export::new(cls_comp, "Comp_InheritedSkip", m_child_body);
    m_child.archetype = m_arch;
    p.add_export_with(m_child);
    let gd = p.build();

    let dir = std::env::temp_dir().join(format!("ow-combat-pi-skip-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let defs = DefStore::from_synthetic(
        &dir,
        &[("Engine.upk", engine.as_slice()), ("GD_SkipPI.upk", gd.as_slice())],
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
    crate::pawn_interface::register(&mut vm).unwrap();
    let io = vm.find_class("Engine.IOther").unwrap();
    let load = |vm: &mut Vm, path: &str| {
        let h = vm
            .defs
            .find(&mut vm.space, &ow_core::ObjectPath::parse(path).unwrap())
            .unwrap()
            .unwrap();
        vm.defs.load(&mut vm.space, h).unwrap()
    };
    let ctrl_direct = load(&mut vm, "GD_SkipPI.Ctrl_DirectSkip");
    let ctrl_inherited = load(&mut vm, "GD_SkipPI.Ctrl_InheritedSkip");
    let pawn_direct = load(&mut vm, "GD_SkipPI.Pawn_DirectSkip");
    let pawn_inherited = load(&mut vm, "GD_SkipPI.Pawn_InheritedSkip");
    let comp_direct = load(&mut vm, "GD_SkipPI.Comp_DirectSkip");
    let comp_inherited = load(&mut vm, "GD_SkipPI.Comp_InheritedSkip");

    for (label, obj) in [
        ("ctrl direct", ctrl_direct),
        ("ctrl inherited", ctrl_inherited),
        ("pawn direct", pawn_direct),
        ("pawn inherited", pawn_inherited),
        ("comp direct", comp_direct),
        ("comp inherited", comp_inherited),
    ] {
        let before = counters(&vm);
        let ro_err = query_read_only(&vm, obj, Some(io)).unwrap_err();
        assert!(
            matches!(ro_err, VmError::NotYet(ref n) if n.missing == Missing::NotRead),
            "read_only {label}: {ro_err:?}"
        );
        let ord_err = vm.query_interface(obj, io).unwrap_err();
        assert!(
            matches!(ord_err, VmError::NotYet(ref n) if n.missing == Missing::NotRead),
            "ordinary {label}: {ord_err:?}"
        );
        assert_eq!(counters(&vm), before, "{label}: 0 writes/loads");
    }

    // Undefined class stub refuses write-free with NotYet { NotRead } in field & component helpers.
    let stub_cls = vm.space.classes.declare("Test.UndefinedPIStub").unwrap();
    let p_cls = vm.find_class("Engine.Pawn").unwrap();
    let stub_obj = vm.space.alloc(p_cls, "StubObj", None, ow_object::heap::Origin::Runtime).unwrap();
    vm.space.heap.get_mut(stub_obj).unwrap().class = stub_cls;
    let before = counters(&vm);
    assert!(matches!(
        field(&vm, stub_obj, "Controller", "a pawn").unwrap_err(),
        VmError::NotYet(ref n) if n.missing == Missing::NotRead
    ));
    assert!(matches!(
        component_read_only(&vm, &mut InterfaceAsking::default(), stub_obj, io).unwrap_err(),
        VmError::NotYet(ref n) if n.missing == Missing::NotRead
    ));
    assert_eq!(counters(&vm), before);

    let _ = std::fs::remove_dir_all(&dir);
}

/// Regression for L6/L7 (`key`) `--slice-gate` (PR #934): `prepare(vm, &[])` resolves interface tables for
/// `SETUP_CLASSES` (including `WillowGame.WillowPlayerController` and its super chain) even when no root objects are
/// passed, while keeping the runtime load-free guard intact prior to `prepare`.
#[test]
fn prepare_resolves_willow_player_controller_interface_table_from_setup_classes() {
    let dir = std::env::temp_dir().join(format!(
        "ow-combat-pi-wpc-prepare-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);

    let eng = {
        let mut t = ScriptToy::new(&["Object"]);
        let object = real_class(&mut t, "Object", 0, 0, NATIVE, &[]);
        let actor = real_class(&mut t, "Actor", object, object, NATIVE, &[]);
        let _other = real_class(&mut t, "IOther", object, object, INTERFACE, &[]);
        let ctrl = real_class(&mut t, "Controller", actor, object, NATIVE, &[]);
        t.prop("Object", ctrl, "Pawn", 0, object);
        t.prop("Object", ctrl, "PlayerReplicationInfo", 0, object);
        real_class(&mut t, "PlayerController", ctrl, object, NATIVE, &[]);
        t.build()
    };
    let wg = {
        let mut t = ScriptToy::new(&["Object"]);
        let eng_pkg = t.p.add_import("Core", "Package", 0, "Engine");
        let object = t.p.add_import("Core", "Class", eng_pkg, "Object");
        let pc = t.p.add_import("Core", "Class", eng_pkg, "PlayerController");
        let other = t.p.add_import("Core", "Class", eng_pkg, "IOther");
        let wpc = real_class(&mut t, "WillowPlayerController", pc, object, NATIVE, &[other]);
        t.prop("Object", wpc, "MyWillowPawn", 0, object);
        t.build()
    };

    let defs = DefStore::from_synthetic(
        &dir,
        &[("Engine.upk", eng.as_slice()), ("WillowGame.upk", wg.as_slice())],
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
    crate::pawn_interface::register(&mut vm).unwrap();
    let io = vm.find_class("Engine.IOther").unwrap();
    let wpc_cls = vm.find_class("WillowGame.WillowPlayerController").unwrap();
    let wpc = vm.space.alloc(wpc_cls, "Wpc", None, ow_object::heap::Origin::Runtime).unwrap();

    // Before `prepare`: both read-only and ordinary QueryInterface refuse write-free (`NotPorted`).
    let before = counters(&vm);
    not_yet(query_read_only(&vm, wpc, Some(io)), Missing::NotPorted, &["not resolved at set-up"]);
    not_yet(vm.query_interface(wpc, io), Missing::NotPorted, &["not resolved at set-up"]);
    assert_eq!(counters(&vm), before, "refusal before prepare must be write-free and load-free");

    // `prepare` with empty roots resolves `SETUP_CLASSES`'s interface tables (including `WillowPlayerController`).
    let lines = prepare(&mut vm, &[]).unwrap();
    assert!(
        lines
            .iter()
            .any(|l| l.contains("interface tables of WillowGame.WillowPlayerController: 1 entries resolved")),
        "{lines:?}"
    );

    // After `prepare`: both paths answer `Some(wpc)` with zero runtime writes or loads.
    let before = counters(&vm);
    assert_eq!(query_read_only(&vm, wpc, Some(io)).unwrap(), Some(wpc));
    assert_eq!(vm.query_interface(wpc, io).unwrap(), Some(wpc));
    assert_eq!(counters(&vm), before, "no writes or loads after prepare");

    let _ = std::fs::remove_dir_all(&dir);
}

/// Read-only `WillowAIPawn.QueryInterface(IPlayerMaster)`: forwards `PlayerMaster` when exact `IPlayerMaster`,
/// returns `None` when unset or cyclic, does not consult `PlayerMaster` for other interfaces, and writes/loads nothing.
#[test]
fn willow_ai_pawn_read_only_player_master_and_cycle() {
    let mut e = Env::new_with(ParityMode::Off, true);
    let mind = e.make("WillowGame.WillowMind");
    let ai_pawn = e.make("WillowGame.WillowAIPawn");
    let player = e.make("WillowGame.WillowPlayerController");
    e.link(mind, "MyWillowPawn", ai_pawn);

    assert_eq!(e.ask(mind, "WillowGame.IPlayerMaster").unwrap(), None, "PlayerMaster = None -> None");

    e.link(ai_pawn, "PlayerMaster", player);
    assert_eq!(e.ask(mind, "WillowGame.IPlayerMaster").unwrap(), Some(player), "forwards to PlayerMaster");
    assert_eq!(e.ask(mind, "Engine.IToyThing").unwrap(), None, "other interface does not consult PlayerMaster");

    // Self-cycle on PlayerMaster breaks cleanly under read-only guard with zero state changes.
    e.link(ai_pawn, "PlayerMaster", ai_pawn);
    assert_eq!(e.ask(mind, "WillowGame.IPlayerMaster").unwrap(), None, "self-cycle returns None");
}

