//! Tests of the pickup natives (NATIVE_PICKUP.md; lane IMPL-PICKUP, decision 2026-11-19-68) on two invented packages
//! built with `ow_package::testkit` (AGENTS.md rule 9): `Engine` (`Actor`, `Pawn`, `Vehicle`, `Controller`,
//! `DroppedPickup` with its native `AddToNavigation`) and `WillowGame` (`WillowPlayerController` with
//! `GetInventoryPawn`, `WillowGlobals` with `RemovePickup`, `WillowPickup`). Every native is reached through the VM.

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};

use ow_attr::AttributeSystem;
use ow_core::{Missing, ParityMode};
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_object::heap::ObjectSpace;
use ow_object::ids::{ObjRef, PropAddr};
use ow_object::value::Value;
use ow_package::testkit::script::{FunctionSpec, Param, ScriptToy};
use ow_vm::api::{StubPolicy, Vm};
use ow_vm::error::VmError;

use super::*;

const NATIVE: u32 = 0x400 | 0x20000;
const SCRIPT: u32 = 0x1 | 0x2 | 0x20000;
static NEXT: AtomicU32 = AtomicU32::new(0);

const IMPORTS: [&str; 8] = [
    "Class",
    "Function",
    "ScriptStruct",
    "ObjectProperty",
    "BoolProperty",
    "IntProperty",
    "StructProperty",
    "FloatProperty",
];

fn native(t: &mut ScriptToy, owner: i32, name: &str, params: &[Param], result: Option<(&str, i32)>) {
    t.function(owner, name, params, result, &[], &FunctionSpec::new(NATIVE, name), |_| None);
}

fn engine() -> Vec<u8> {
    let mut t = ScriptToy::with_imports(&IMPORTS);
    let object = t.class("Object", 0);
    let vector = ow_package::testkit::reflect::toy_struct(&mut t, object, "Vector", None);
    for f in ["X", "Y", "Z"] {
        t.prop("Float", vector, f, 0, 0);
    }
    let actor = t.class("Actor", object);
    let pawn = t.class("Pawn", actor);
    t.prop("Object", pawn, "InvManager", 0, actor);
    let vehicle = t.class("Vehicle", pawn);
    t.prop("Object", vehicle, "Driver", 0, pawn);
    let controller = t.class("Controller", actor);
    t.prop("Object", controller, "Pawn", 0, pawn);
    let dropped = t.class("DroppedPickup", actor);
    t.prop("Object", dropped, "Inventory", 0, actor);
    native(&mut t, dropped, "AddToNavigation", &[], None);
    let at = |name: &str| Param { type_ref: vector, ..Param::new("Struct", name) };
    native(&mut t, dropped, "TouchPickupTrace", &[at("StartLoc"), at("EndLoc")], Some(("Bool", 0)));
    native(&mut t, dropped, "GetPickupableInventory", &[], Some(("Object", actor)));
    native(&mut t, dropped, "GetPickupableInventoryDefinition", &[], Some(("Object", object)));
    native(&mut t, dropped, "Pickupable_IsEnabled", &[], Some(("Bool", 0)));
    t.class("ToyDroppedPickupSubclass", dropped);
    // The packages' WillowInventory is an Engine class (lane IMPL-PICKUP found `definition` binding WillowGame paths).
    let inventory = t.class("WillowInventory", actor);
    native(&mut t, inventory, "GetManufacturer", &[], Some(("Object", object)));
    native(&mut t, inventory, "ComputeMonetaryValue", &[], Some(("Int", 0)));
    native(&mut t, inventory, "GenerateUniqueID", &[], Some(("Int", 0)));
    native(&mut t, inventory, "GetInventoryDefinition", &[], Some(("Object", object)));
    t.class("Weapon", inventory);
    // Invented: a subclass that inherits the native query, and one that overrides it in script (review r1 of #487).
    t.class("ToyInheritingInventory", inventory);
    let scripted = t.class("ToyScriptedInventory", inventory);
    t.function(scripted, "GetInventoryDefinition", &[], Some(("Object", object)), &[], &FunctionSpec::new(SCRIPT, "GetInventoryDefinition"), |_| {
        let mut a = ow_package::testkit::script::Asm::new();
        a.stmt().return_nothing();
        a.end();
        Some(a)
    });
    t.build()
}

/// `WillowGame` with `WillowPickup`'s `bPickupable` declared of kind `field`, or not at all for `None` (invented, for
/// the declaration checks of review of #765, item 1).
fn willow_game_with(field: Option<&str>) -> Vec<u8> {
    let mut t = ScriptToy::with_imports(&IMPORTS);
    let engine = t.p.add_import("Core", "Package", 0, "Engine");
    let object = t.p.add_import("Core", "Class", engine, "Object");
    let controller = t.p.add_import("Core", "Class", engine, "Controller");
    let pawn = t.p.add_import("Core", "Class", engine, "Pawn");
    let vehicle = t.p.add_import("Core", "Class", engine, "Vehicle");
    let dropped = t.p.add_import("Core", "Class", engine, "DroppedPickup");
    // `WillowPawn` between, as in the game (review of #778: the on-foot rule's other class).
    let willow_pawn = t.class("WillowPawn", pawn);
    t.class("WillowAIPawn", willow_pawn);
    let player = t.class("WillowPlayerPawn", willow_pawn);
    t.class("ToyPlayerPawnSubclass", player);
    let willow_vehicle = t.class("WillowVehicle", vehicle);
    t.class("WillowVehicle_WheeledVehicle", willow_vehicle);
    t.class("WillowWeaponPawn", vehicle);
    let player = t.class("WillowPlayerController", controller);
    native(&mut t, player, "GetInventoryPawn", &[], Some(("Object", pawn)));
    native(&mut t, player, "GetPawnInventoryManager", &[], Some(("Object", object)));
    // GetPawnInventoryManager's answer class (invented here as a plain class of the package).
    let actor = t.p.add_import("Core", "Class", engine, "Actor");
    let manager = t.class("WillowInventoryManager", actor);
    // One invented field, so a manager the store has not built (slots empty) is told from a built one (review of #778).
    t.prop("Object", manager, "ToyField", 0, object);
    let globals = t.class("WillowGlobals", object);
    native(&mut t, globals, "RemovePickup", &[Param { type_ref: object, ..Param::new("Object", "inPickup") }], None);
    let pickup = t.class("WillowPickup", dropped);
    if let Some(kind) = field {
        t.prop(kind, pickup, "bPickupable", 0, 0);
    }
    native(&mut t, pickup, "Pickupable_IsEnabled", &[], Some(("Bool", 0)));
    // Invented: a subclass with no field of its own (NATIVE_TOUCH_COMPONENT_TEMPLATE.md section 5's third test).
    t.class("ToyWillowPickupSubclass", pickup);
    t.build()
}

struct Fx {
    vm: Vm,
    dir: PathBuf,
}

impl Drop for Fx {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn fx(mode: ParityMode) -> Fx {
    fx_with(mode, Some("Bool"))
}

fn fx_with(mode: ParityMode, field: Option<&str>) -> Fx {
    let dir = std::env::temp_dir().join(format!(
        "ow-inventory-pickup-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let (e, w) = (engine(), willow_game_with(field));
    let defs = DefStore::from_synthetic(
        &dir,
        &[("Engine.upk", e.as_slice()), ("WillowGame.upk", w.as_slice())],
        IdentityPolicy::FirstInScanOrder,
        mode,
    )
    .unwrap();
    let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), mode)
        .with_stub_policy(StubPolicy::refuse_all());
    // The classes' code is loaded before the keys are registered (the VM resolves a native by its key at the call).
    for c in ["WillowGame.WillowPlayerController", "WillowGame.WillowGlobals", "WillowGame.WillowPickup"] {
        vm.find_class(c).unwrap();
    }
    register(&mut vm).unwrap();
    Fx { vm, dir }
}

impl Fx {
    fn obj(&mut self, class: &str) -> ObjRef {
        let c = self.vm.find_class(class).unwrap();
        ow_vm::interp::instantiate_from_defaults(&mut self.vm, c).unwrap()
    }

    fn set(&mut self, o: ObjRef, name: &str, v: Value) {
        let class = self.vm.space.heap.get(o).unwrap().class;
        let p = self.vm.space.prop(class, name).unwrap();
        self.vm.space.write(o, PropAddr::scalar(p), v).unwrap();
    }

    fn call(&mut self, path: &str, me: ObjRef, args: Vec<Value>) -> Result<Value, VmError> {
        let f = self.vm.find_function(path)?;
        Ok(self.vm.call(f, Some(me), args)?.ret)
    }
}

/// `GetInventoryPawn` (NATIVE_INVENTORY_PICKUP_GAPS.md section 1.1, UNVERIFIED):
/// - no pawn -> `None`;
/// - non-vehicle `Pawn` classes (`WillowPlayerPawn`, `WillowPawn`, `WillowAIPawn`, `Engine.Pawn`, subclasses) -> `Pawn`;
/// - `Engine.Vehicle` and subclasses (`WillowVehicle`, `WillowWeaponPawn`, `WillowVehicle_WheeledVehicle`) -> `Driver`
///   (`None` when `Driver == None`);
/// - an unloaded pawn -> `NotRead` (`INVENTORY_PAWN_UNLOADED`).
#[test]
fn get_inventory_pawn_resolves_on_foot_and_vehicle_pawns() {
    let mut x = fx(ParityMode::Off);
    let controller = x.obj("WillowGame.WillowPlayerController");
    let path = "WillowGame.WillowPlayerController.GetInventoryPawn";
    assert_eq!(x.call(path, controller, vec![]).unwrap(), Value::Object(None));
    for class in [
        "WillowGame.WillowPlayerPawn",
        "WillowGame.WillowPawn",
        "WillowGame.WillowAIPawn",
        "Engine.Pawn",
        "WillowGame.ToyPlayerPawnSubclass",
    ] {
        let on_foot = x.obj(class);
        x.set(controller, "Pawn", Value::Object(Some(on_foot)));
        let before = marks(&x.vm);
        assert_eq!(x.call(path, controller, vec![]).unwrap(), Value::Object(Some(on_foot)), "{class}");
        assert_eq!(marks(&x.vm), before, "{class}: no writes/loads");
    }
    let driver = x.obj("WillowGame.WillowPlayerPawn");
    for vclass in [
        "Engine.Vehicle",
        "WillowGame.WillowVehicle",
        "WillowGame.WillowWeaponPawn",
        "WillowGame.WillowVehicle_WheeledVehicle",
    ] {
        let car = x.obj(vclass);
        x.set(controller, "Pawn", Value::Object(Some(car)));
        assert_eq!(x.call(path, controller, vec![]).unwrap(), Value::Object(None), "{vclass} driverless");
        x.set(car, "Driver", Value::Object(Some(driver)));
        let before = marks(&x.vm);
        assert_eq!(x.call(path, controller, vec![]).unwrap(), Value::Object(Some(driver)), "{vclass} driven");
        assert_eq!(marks(&x.vm), before, "{vclass}: no writes/loads");
    }
    let pawn_cls = x.vm.find_class("WillowGame.WillowPlayerPawn").unwrap();
    let lazy_pawn = x
        .vm
        .space
        .alloc_stand_in(pawn_cls, "LazyPawn", ow_object::heap::Origin::Default { class: pawn_cls })
        .unwrap();
    x.set(controller, "Pawn", Value::Object(Some(lazy_pawn)));
    let before = marks(&x.vm);
    match x.call(path, controller, vec![]) {
        Err(VmError::NotYet(n)) => {
            assert_eq!((n.missing, n.record), (Missing::NotRead, RECORD_GAPS), "{n}");
            assert_eq!(n.what.as_ref(), INVENTORY_PAWN_UNLOADED);
        }
        other => panic!("expected NotYet, got {other:?}"),
    }
    assert_eq!(marks(&x.vm), before, "unloaded pawn: read-only");
}

/// `TouchPickupTrace` in a world with no collision service (lane IMPL-TOUCH-PICKUP-TRACE; the full cases are in
/// `pickup_touch_tests.rs`): the note's `LayerAbsent`, never "clear".
#[test]
fn the_touch_trace_without_a_collision_service_is_layer_absent() {
    let mut x = fx(ParityMode::Off);
    let pickup = x.obj("WillowGame.WillowPickup");
    let f = x.vm.find_function("Engine.DroppedPickup.TouchPickupTrace").unwrap();
    let args: Vec<Value> = x.vm.function(f).unwrap().params.iter().map(|p| x.vm.space.classes.default_value(&p.kind).unwrap()).collect();
    match x.vm.call(f, Some(pickup), args).map(|r| r.ret) {
        Err(VmError::NotYet(n)) => {
            assert!(matches!(n.missing, Missing::LayerAbsent(_)), "{n}");
            assert_eq!(n.what.as_ref(), ow_world::touch_trace::TOUCH_TRACE);
        }
        other => panic!("{other:?}"),
    }
}

/// `AddToNavigation` does nothing. `RemovePickup` is bound since IMPL-LINK6-AFTER-TAKE (decision 2026-11-26-57; its
/// removal is tested in `link6_tests.rs`); this fixture's globals declare no `PickupList`, so it is a `Script` error
/// before it changes anything (the pickup keeps its inventory).
#[test]
fn add_to_navigation_is_a_no_op_and_remove_pickup_checks_the_list_first() {
    let mut x = fx(ParityMode::Off);
    let pickup = x.obj("WillowGame.WillowPickup");
    let thing = x.obj("Engine.Actor");
    x.set(pickup, "Inventory", Value::Object(Some(thing)));
    assert_eq!(x.call("Engine.DroppedPickup.AddToNavigation", pickup, vec![]).unwrap(), Value::None);
    let globals = x.obj("WillowGame.WillowGlobals");
    match x.call("WillowGame.WillowGlobals.RemovePickup", globals, vec![Value::Object(Some(pickup))]).unwrap_err() {
        VmError::Script { message, .. } => assert!(message.contains("PickupList"), "{message}"),
        e => panic!("expected a Script error, got {e}"),
    }
    let class = x.vm.space.heap.get(pickup).unwrap().class;
    let p = x.vm.space.prop(class, "Inventory").unwrap();
    assert_eq!(x.vm.space.read(pickup, PropAddr::scalar(p)).unwrap(), &Value::Object(Some(thing)));
}

/// The two pickup accessors (decision 2026-11-19-40, assigned -103): the pickup's `Inventory`, and that inventory's own
/// native `GetInventoryDefinition()` through the VM (a subclass that inherits it included). A pickup with no inventory
/// and an inventory class without the query are named `NotRead`s. Nothing is written.
#[test]
fn the_pickup_accessors_read_the_inventory_and_ask_its_definition() {
    let mut x = fx(ParityMode::Off);
    let definition = x.obj("Engine.Object");
    let key = "WillowInventory.GetInventoryDefinition()";
    x.vm
        .register_native(key, Rc::new(move |_c: &mut ow_vm::api::NativeCall<'_>| Ok(Value::Object(Some(definition)))))
        .unwrap();
    let pickup = x.obj("WillowGame.WillowPickup");
    assert_eq!(x.call(INVENTORY_OF, pickup, vec![]).unwrap(), Value::Object(None));
    // NATIVE_INVENTORY_PICKUP_GAPS.md section 1.2: `Inventory == None` returns `None` directly.
    assert_eq!(x.call(DEFINITION_OF, pickup, vec![]).unwrap(), Value::Object(None));
    for class in ["Engine.WillowInventory", "Engine.ToyInheritingInventory"] {
        let item = x.obj(class);
        x.set(pickup, "Inventory", Value::Object(Some(item)));
        assert_eq!(x.call(INVENTORY_OF, pickup, vec![]).unwrap(), Value::Object(Some(item)), "{class}");
        assert_eq!(x.call(DEFINITION_OF, pickup, vec![]).unwrap(), Value::Object(Some(definition)), "{class}");
    }
    let plain = x.obj("Engine.Actor");
    x.set(pickup, "Inventory", Value::Object(Some(plain)));
    expect_not_read(x.call(DEFINITION_OF, pickup, vec![]), NO_DEFINITION_QUERY);
    assert_eq!(inventory_of(&x, pickup), Some(plain), "nothing written");
}

/// `DroppedPickup.GetPickupableInventoryDefinition` with real `crate::definition` bound: `Engine.Weapon` and
/// `Engine.WillowInventory` both answer `None` (completing all 15 `WillowInventory` classes;
/// NATIVE_INVENTORY_PICKUP_GAPS.md section 1.2, UNVERIFIED).
#[test]
fn pickup_definition_on_engine_weapon_answers_none() {
    let mut x = fx(ParityMode::Off);
    x.vm.find_class("Engine.WillowInventory").unwrap();
    crate::definition::register(&mut x.vm).unwrap();
    let pickup = x.obj("WillowGame.WillowPickup");
    for class in ["Engine.WillowInventory", "Engine.Weapon"] {
        let item = x.obj(class);
        x.set(pickup, "Inventory", Value::Object(Some(item)));
        let before = marks(&x.vm);
        assert_eq!(x.call(DEFINITION_OF, pickup, vec![]).unwrap(), Value::Object(None), "{class}");
        assert_eq!(marks(&x.vm), before, "{class}: read-only");
    }
}

/// Review r1 of #487, item 1: with nothing registered under the native's key, a subclass that inherits it is the
/// callee's own `UnboundNative`, unchanged.
#[test]
fn an_inherited_unbound_definition_query_is_unbound_native() {
    let mut x = fx(ParityMode::Off);
    let pickup = x.obj("WillowGame.WillowPickup");
    let item = x.obj("Engine.ToyInheritingInventory");
    x.set(pickup, "Inventory", Value::Object(Some(item)));
    match x.call(DEFINITION_OF, pickup, vec![]) {
        Err(VmError::UnboundNative(k)) => assert!(k.contains("GetInventoryDefinition"), "{k}"),
        other => panic!("{other:?}"),
    }
}

/// Review r1 of #487, item 2: a subclass that overrides the query in script gets the named `NotRead` before anything
/// runs, and nothing is written.
#[test]
fn a_script_override_of_the_definition_query_is_not_read() {
    let mut x = fx(ParityMode::Off);
    let pickup = x.obj("WillowGame.WillowPickup");
    let item = x.obj("Engine.ToyScriptedInventory");
    x.set(pickup, "Inventory", Value::Object(Some(item)));
    expect_not_read(x.call(DEFINITION_OF, pickup, vec![]), NO_NATIVE_DEFINITION_QUERY);
    assert_eq!(inventory_of(&x, pickup), Some(item), "nothing written");
}

const INVENTORY_OF: &str = "Engine.DroppedPickup.GetPickupableInventory";
const DEFINITION_OF: &str = "Engine.DroppedPickup.GetPickupableInventoryDefinition";

fn expect_not_read(r: Result<Value, VmError>, what: &str) {
    match r {
        Err(VmError::NotYet(n)) => assert!(n.missing == Missing::NotRead && n.what == what && n.record == RECORD_EQUIP, "{n}"),
        other => panic!("expected the NotRead {what:?}, got {other:?}"),
    }
}

fn inventory_of(x: &Fx, pickup: ObjRef) -> Option<ObjRef> {
    let class = x.vm.space.heap.get(pickup).unwrap().class;
    let p = x.vm.space.prop(class, "Inventory").unwrap();
    match x.vm.space.read(pickup, PropAddr::scalar(p)).unwrap() {
        Value::Object(o) => *o,
        other => panic!("{other:?}"),
    }
}

/// Reference binds none of them (no C++ stand-in).
#[test]
fn reference_binds_nothing() {
    let x = fx(ParityMode::Reference);
    for key in [
        GET_INVENTORY_PAWN,
        ADD_TO_NAVIGATION,
        REMOVE_PICKUP,
        TOUCH_PICKUP_TRACE,
        GET_PICKUPABLE_INVENTORY,
        GET_PICKUPABLE_INVENTORY_DEFINITION,
        GET_PAWN_INVENTORY_MANAGER,
        PICKUPABLE_IS_ENABLED[0],
        PICKUPABLE_IS_ENABLED[1],
    ] {
        assert!(!x.vm.has_native(key), "{key}");
    }
}

/// `crate::definition` binds its three natives on an `Engine.WillowInventory`, the class's package in the game's data
/// (before lane IMPL-PICKUP its `WillowGame.` paths bound nothing there).
#[test]
fn the_definition_natives_bind_on_the_engine_class() {
    let mut x = fx(ParityMode::Off);
    x.vm.find_class("Engine.WillowInventory").unwrap();
    crate::definition::register(&mut x.vm).unwrap();
    for key in ["WillowInventory.GetManufacturer()", "WillowInventory.ComputeMonetaryValue()", "WillowInventory.GenerateUniqueID()"] {
        assert!(x.vm.has_native(key), "{key}");
    }
}

// ---- COLD-CLASS-AUDIT (lane COLD-CLASS-AUDIT-WORLD-INVENTORY) ---------------------------------------------------------

/// An object of the class at `path`, its layout defined through the code index and its code NOT loaded.
fn cold(x: &mut Fx, path: &str) -> (ObjRef, ow_object::ids::ClassId) {
    let vm = &mut x.vm;
    let (code, store) = vm.defs.code_mut();
    let key = code.find_class(store, path).unwrap();
    let c = code.define_layout(store, &mut vm.space.names, &mut vm.space.classes, key).unwrap();
    assert!(!vm.class_code_loaded(c), "{path} starts cold");
    (vm.space.alloc(c, "Cold", None, ow_object::heap::Origin::Runtime).unwrap(), c)
}

/// Code loads, #518's three counters and the name table.
fn marks(vm: &Vm) -> (u64, u64, u64, u64, usize) {
    (vm.class_code_loads(), vm.space.heap.committed_writes(), vm.rng.draws(), vm.defs.load_transitions(), vm.space.names.len())
}

/// `GetInventoryPawn` with a pawn whose class's code is cold (and `WillowPlayerPawn` not warmed): answers the
/// on-foot pawn directly via the class table, loading no class code and writing/interning nothing.
#[test]
fn get_inventory_pawn_on_a_cold_pawn_loads_no_code() {
    let mut x = fx(ParityMode::Off);
    let controller = x.obj("WillowGame.WillowPlayerController");
    let (pawn, _) = cold(&mut x, "WillowGame.ToyPlayerPawnSubclass");
    x.set(controller, "Pawn", Value::Object(Some(pawn)));
    let before = marks(&x.vm);
    let r = x.call("WillowGame.WillowPlayerController.GetInventoryPawn", controller, vec![]).unwrap();
    assert_eq!(r, Value::Object(Some(pawn)));
    assert_eq!(marks(&x.vm), before, "no code load, write, draw, store load or name");
}

/// `GetPickupableInventoryDefinition` with an inventory whose class's code is cold: the query cannot be resolved
/// without a load (lane COLD-LOAD-FIXES, `find_loaded_method`), so it is the named `NotRead` for that class, with no
/// code load, write, draw, store load or name. The warm sibling answers the inherited query's `UnboundNative`.
#[test]
fn the_definition_query_on_a_cold_inventory_loads_no_code() {
    let mut x = fx(ParityMode::Off);
    let pickup = x.obj("WillowGame.WillowPickup");
    let (item, _) = cold(&mut x, "Engine.ToyInheritingInventory");
    x.set(pickup, "Inventory", Value::Object(Some(item)));
    let before = marks(&x.vm);
    match x.call(DEFINITION_OF, pickup, vec![]) {
        Err(VmError::NotYet(n)) => {
            assert_eq!((n.missing.clone(), n.record), (Missing::NotRead, crate::pickup::RECORD_EQUIP), "{n}");
            assert!(n.what.contains("the class Engine.ToyInheritingInventory, not loaded (a class load is a write)"), "{n}");
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(marks(&x.vm), before, "no code load, write, draw, store load or name");
}

// ---- Pickupable_IsEnabled (lane IMPL-PICKUPABLE-ISENABLED, NATIVE_TOUCH_COMPONENT_TEMPLATE.md section 5) ------------

const ENABLED_WILLOW: &str = "WillowGame.WillowPickup.Pickupable_IsEnabled";
const ENABLED_DROPPED: &str = "Engine.DroppedPickup.Pickupable_IsEnabled";

fn enabled_not_read(r: Result<Value, VmError>) -> String {
    match r {
        Err(VmError::NotYet(n)) => {
            assert_eq!((n.missing, n.record), (Missing::NotRead, RECORD_ENABLED), "{n}");
            n.what.to_string()
        }
        other => panic!("expected NotYet, got {other:?}"),
    }
}

/// Section 5's first test: a toy `WillowPickup` with `bPickupable` set answers true, and cleared answers false, by
/// either key. No write, draw, load or name is counted.
#[test]
fn a_willow_pickup_answers_its_b_pickupable() {
    let mut x = fx(ParityMode::Off);
    let pickup = x.obj("WillowGame.WillowPickup");
    for enabled in [true, false] {
        x.set(pickup, "bPickupable", Value::Bool(enabled));
        let before = marks(&x.vm);
        for path in [ENABLED_WILLOW, ENABLED_DROPPED] {
            assert_eq!(x.call(path, pickup, vec![]).unwrap(), Value::Bool(enabled), "{path}");
        }
        assert_eq!(marks(&x.vm), before, "no code load, write, draw, store load or name");
    }
}

/// `Engine.DroppedPickup.Pickupable_IsEnabled()` returns `true` unconditionally (NATIVE_INVENTORY_PICKUP_GAPS.md
/// section 1.3, UNVERIFIED); a synthetic non-`WillowPickup` subclass of `DroppedPickup` stays `PICKUPABLE_OTHER`.
#[test]
fn a_dropped_pickup_is_enabled_and_unknown_subclass_is_not_read() {
    let mut x = fx(ParityMode::Off);
    let dropped = x.obj("Engine.DroppedPickup");
    let before = marks(&x.vm);
    assert_eq!(x.call(ENABLED_DROPPED, dropped, vec![]).unwrap(), Value::Bool(true));
    assert_eq!(marks(&x.vm), before);
    let other = x.obj("Engine.ToyDroppedPickupSubclass");
    let before = marks(&x.vm);
    let what = enabled_not_read(x.call(ENABLED_DROPPED, other, vec![]));
    assert_eq!(what, format!("{PICKUPABLE_OTHER} Engine.ToyDroppedPickupSubclass: its own answer is not read"));
    assert_eq!(marks(&x.vm), before);
}

/// Section 5's third test: a subclass of `WillowPickup` with no field of its own reads the inherited `bPickupable`.
#[test]
fn a_willow_pickup_subclass_reads_the_inherited_field() {
    let mut x = fx(ParityMode::Off);
    let pickup = x.obj("WillowGame.ToyWillowPickupSubclass");
    x.set(pickup, "bPickupable", Value::Bool(true));
    assert_eq!(x.call(ENABLED_WILLOW, pickup, vec![]).unwrap(), Value::Bool(true));
    x.set(pickup, "bPickupable", Value::Bool(false));
    assert_eq!(x.call(ENABLED_WILLOW, pickup, vec![]).unwrap(), Value::Bool(false));
}

/// Where the note is silent: a `WillowPickup` the store has not loaded (here a slotless stand-in) is the `NotRead`,
/// its slots not being the package's values; nothing is counted.
#[test]
fn an_unloaded_willow_pickup_is_not_read() {
    let mut x = fx(ParityMode::Off);
    let pickup = x.obj("WillowGame.WillowPickup");
    x.vm.space.heap.get_mut(pickup).unwrap().slots.clear();
    let before = marks(&x.vm);
    assert_eq!(enabled_not_read(x.call(ENABLED_WILLOW, pickup, vec![])), PICKUPABLE_UNLOADED);
    assert_eq!(marks(&x.vm), before);
}

fn enabled_script(r: Result<Value, VmError>) -> String {
    match r {
        Err(VmError::Script { function, message }) => {
            assert_eq!(function, "Pickupable_IsEnabled");
            message
        }
        other => panic!("expected VmError::Script, got {other:?}"),
    }
}

/// Review of #765, item 1: a `WillowPickup` class that declares no `bPickupable` is the data error, by either key, and
/// it is found before the loaded check: an unloaded receiver of that class is the data error too, not the `NotRead`.
/// Nothing is counted.
#[test]
fn a_willow_pickup_class_without_b_pickupable_is_a_script_error() {
    let mut x = fx_with(ParityMode::Off, None);
    let pickup = x.obj("WillowGame.WillowPickup");
    let before = marks(&x.vm);
    for path in [ENABLED_WILLOW, ENABLED_DROPPED] {
        let message = enabled_script(x.call(path, pickup, vec![]));
        assert!(message.contains("declares no bPickupable"), "{path}: {message}");
    }
    x.vm.space.heap.get_mut(pickup).unwrap().slots.clear();
    let message = enabled_script(x.call(ENABLED_WILLOW, pickup, vec![]));
    assert!(message.contains("declares no bPickupable"), "{message}");
    assert_eq!(marks(&x.vm), before);
}

/// Review of #765, item 1: a `bPickupable` declared as an int is the data error, before the loaded check too.
#[test]
fn a_non_bool_b_pickupable_is_a_script_error() {
    let mut x = fx_with(ParityMode::Off, Some("Int"));
    let pickup = x.obj("WillowGame.ToyWillowPickupSubclass");
    let before = marks(&x.vm);
    let message = enabled_script(x.call(ENABLED_WILLOW, pickup, vec![]));
    assert!(message.contains("not a bool"), "{message}");
    x.vm.space.heap.get_mut(pickup).unwrap().slots.clear();
    let message = enabled_script(x.call(ENABLED_WILLOW, pickup, vec![]));
    assert!(message.contains("not a bool"), "{message}");
    assert_eq!(marks(&x.vm), before);
}

// ---- GetPawnInventoryManager (lane IMPL-GETPAWNINVENTORYMANAGER, NATIVE_CONTROLLER_HELPERS.md) ----------------------

const PAWN_MANAGER: &str = "WillowGame.WillowPlayerController.GetPawnInventoryManager";

/// The rule for an on-foot pawn: no pawn, None; the pawn's `InvManager` when it is a `WillowInventoryManager`, else
/// None (an empty slot, or another class). Nothing is written, drawn, loaded or interned.
#[test]
fn get_pawn_inventory_manager_answers_an_on_foot_pawn_s_manager() {
    let mut x = fx(ParityMode::Off);
    let controller = x.obj("WillowGame.WillowPlayerController");
    let maya = x.obj("WillowGame.WillowPlayerPawn");
    let manager = x.obj("WillowGame.WillowInventoryManager");
    let other = x.obj("Engine.Actor");
    let ask = |x: &mut Fx| {
        let before = marks(&x.vm);
        let r = x.call(PAWN_MANAGER, controller, vec![]).unwrap();
        assert_eq!(marks(&x.vm), before, "nothing written, drawn, loaded or interned");
        r
    };
    assert_eq!(ask(&mut x), Value::Object(None), "no pawn");
    x.set(controller, "Pawn", Value::Object(Some(maya)));
    assert_eq!(ask(&mut x), Value::Object(None), "no manager");
    x.set(maya, "InvManager", Value::Object(Some(manager)));
    assert_eq!(ask(&mut x), Value::Object(Some(manager)));
    x.set(maya, "InvManager", Value::Object(Some(other)));
    assert_eq!(ask(&mut x), Value::Object(None), "not a WillowInventoryManager");
}

/// Review of #778: the rule's other on-foot class, a `WillowPawn` that is not a player pawn, answers its manager the
/// same way.
#[test]
fn get_pawn_inventory_manager_answers_a_willow_pawn_s_manager() {
    let mut x = fx(ParityMode::Off);
    let controller = x.obj("WillowGame.WillowPlayerController");
    let pawn = x.obj("WillowGame.WillowPawn");
    let manager = x.obj("WillowGame.WillowInventoryManager");
    x.set(controller, "Pawn", Value::Object(Some(pawn)));
    x.set(pawn, "InvManager", Value::Object(Some(manager)));
    let before = marks(&x.vm);
    assert_eq!(x.call(PAWN_MANAGER, controller, vec![]).unwrap(), Value::Object(Some(manager)));
    assert_eq!(marks(&x.vm), before, "nothing written, drawn, loaded or interned");
}

/// `NATIVE_INVENTORY_PICKUP_GAPS.md` §1.5: no fields of `InvManager` are read, so a cold `WillowInventoryManager`
/// handle is returned without loading.
#[test]
fn get_pawn_inventory_manager_returns_cold_willow_manager_without_loading() {
    let mut x = fx(ParityMode::Off);
    let controller = x.obj("WillowGame.WillowPlayerController");
    let maya = x.obj("WillowGame.WillowPlayerPawn");
    let (manager, _) = cold(&mut x, "WillowGame.WillowInventoryManager");
    x.vm.space.heap.get_mut(manager).unwrap().slots.clear();
    x.set(controller, "Pawn", Value::Object(Some(maya)));
    x.set(maya, "InvManager", Value::Object(Some(manager)));
    let before = marks(&x.vm);
    assert_eq!(
        x.call(PAWN_MANAGER, controller, vec![]).unwrap(),
        Value::Object(Some(manager)),
        "no fields on InvManager are read; residency is not required (NATIVE_INVENTORY_PICKUP_GAPS.md §1.5)"
    );
    assert_eq!(marks(&x.vm), before);
}

/// Vehicles (`Engine.Vehicle`, `WillowVehicle`, `WillowWeaponPawn`, `WillowVehicle_WheeledVehicle`) resolve via
/// `Vehicle.Driver.InvManager` cast to `WillowInventoryManager` (NATIVE_INVENTORY_PICKUP_GAPS.md section 1.1,
/// UNVERIFIED); a non-`Pawn` class stays `INVENTORY_MANAGER_OTHER` and a cold/unloaded pawn stays
/// `INVENTORY_MANAGER_UNLOADED`. Nothing is written, drawn, loaded or interned.
#[test]
fn get_pawn_inventory_manager_handles_vehicles_and_refuses_cold_or_non_pawn() {
    let mut x = fx(ParityMode::Off);
    let controller = x.obj("WillowGame.WillowPlayerController");
    let driver = x.obj("WillowGame.WillowPlayerPawn");
    let manager = x.obj("WillowGame.WillowInventoryManager");
    let plain_mgr = x.obj("Engine.Actor");
    for vclass in [
        "Engine.Vehicle",
        "WillowGame.WillowVehicle",
        "WillowGame.WillowWeaponPawn",
        "WillowGame.WillowVehicle_WheeledVehicle",
    ] {
        let car = x.obj(vclass);
        x.set(controller, "Pawn", Value::Object(Some(car)));
        assert_eq!(x.call(PAWN_MANAGER, controller, vec![]).unwrap(), Value::Object(None), "{vclass} no driver");
        x.set(car, "Driver", Value::Object(Some(driver)));
        x.set(driver, "InvManager", Value::Object(Some(plain_mgr)));
        assert_eq!(x.call(PAWN_MANAGER, controller, vec![]).unwrap(), Value::Object(None), "{vclass} non-WillowInvMgr");
        x.set(driver, "InvManager", Value::Object(Some(manager)));
        let before = marks(&x.vm);
        assert_eq!(x.call(PAWN_MANAGER, controller, vec![]).unwrap(), Value::Object(Some(manager)), "{vclass} driven");
        assert_eq!(marks(&x.vm), before, "{vclass}: read-only");
    }
    let pawn_cls = x.vm.find_class("WillowGame.WillowPlayerPawn").unwrap();
    let lazy_driver = x
        .vm
        .space
        .alloc_stand_in(pawn_cls, "LazyDriver", ow_object::heap::Origin::Default { class: pawn_cls })
        .unwrap();
    let car = x.obj("WillowGame.WillowVehicle");
    x.set(car, "Driver", Value::Object(Some(lazy_driver)));
    x.set(controller, "Pawn", Value::Object(Some(car)));
    let before = marks(&x.vm);
    match x.call(PAWN_MANAGER, controller, vec![]) {
        Err(VmError::NotYet(n)) => {
            assert_eq!(marks(&x.vm), before);
            assert_eq!((n.missing, n.record), (Missing::NotRead, RECORD_HELPERS), "{n}");
            assert_eq!(n.what.as_ref(), INVENTORY_MANAGER_UNLOADED);
        }
        other => panic!("{other:?}"),
    }
    let lazy_pawn = x
        .vm
        .space
        .alloc_stand_in(pawn_cls, "LazyPawn", ow_object::heap::Origin::Default { class: pawn_cls })
        .unwrap();
    x.set(controller, "Pawn", Value::Object(Some(lazy_pawn)));
    let before_cold = marks(&x.vm);
    match x.call(PAWN_MANAGER, controller, vec![]) {
        Err(VmError::NotYet(n)) => assert_eq!(n.what.as_ref(), INVENTORY_MANAGER_UNLOADED),
        other => panic!("{other:?}"),
    }
    assert_eq!(marks(&x.vm), before_cold);
}

/// Lane IMPL-COMBAT-GET-INVENTORY-PAWN: `register_get_inventory_pawn` is idempotent with `pickup::register` in both
/// orders with zero shadow-audit records, still refuses an external duplicate binding, and binds nothing in Reference.
#[test]
fn register_get_inventory_pawn_is_idempotent_in_both_orders_and_reference_invariant() {
    let bare = |mode: ParityMode| -> Fx {
        let dir = std::env::temp_dir().join(format!(
            "ow-inventory-get-inv-pawn-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let (e, w) = (engine(), willow_game_with(Some("Bool")));
        let defs = DefStore::from_synthetic(
            &dir,
            &[("Engine.upk", e.as_slice()), ("WillowGame.upk", w.as_slice())],
            IdentityPolicy::FirstInScanOrder,
            mode,
        )
        .unwrap();
        let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), mode)
            .with_stub_policy(StubPolicy::refuse_all());
        vm.audit_native_shadows();
        vm.find_class("WillowGame.WillowPlayerController").unwrap();
        Fx { vm, dir }
    };

    // Order A: register_get_inventory_pawn first (as combat::world does), then pickup::register (as manager::Pack does).
    {
        let mut x = bare(ParityMode::Off);
        register_get_inventory_pawn(&mut x.vm).unwrap();
        register_get_inventory_pawn(&mut x.vm).unwrap();
        register(&mut x.vm).unwrap();
        assert!(x.vm.native_shadows().is_empty(), "expected 0 shadows: {:#?}", x.vm.native_shadows());
        assert!(x.vm.has_native(GET_INVENTORY_PAWN));
        let controller = x.obj("WillowGame.WillowPlayerController");
        let pawn = x.obj("WillowGame.WillowPlayerPawn");
        x.set(controller, "Pawn", Value::Object(Some(pawn)));
        assert_eq!(x.call("WillowGame.WillowPlayerController.GetInventoryPawn", controller, vec![]).unwrap(), Value::Object(Some(pawn)));
    }

    // Order B: pickup::register first, then register_get_inventory_pawn.
    {
        let mut x = bare(ParityMode::Off);
        register(&mut x.vm).unwrap();
        register_get_inventory_pawn(&mut x.vm).unwrap();
        assert!(x.vm.native_shadows().is_empty(), "expected 0 shadows: {:#?}", x.vm.native_shadows());
        assert!(x.vm.has_native(GET_INVENTORY_PAWN));
        let controller = x.obj("WillowGame.WillowPlayerController");
        assert_eq!(x.call("WillowGame.WillowPlayerController.GetInventoryPawn", controller, vec![]).unwrap(), Value::Object(None));
    }

    // External duplicate binding is refused rather than silently shadowed.
    {
        let mut x = bare(ParityMode::Off);
        x.vm.register_native(GET_INVENTORY_PAWN, Rc::new(|_: &mut NativeCall<'_>| Ok(Value::None))).unwrap();
        let err = register_get_inventory_pawn(&mut x.vm).unwrap_err();
        assert!(
            matches!(err, VmError::Registration { reason: "duplicate native registration", .. }),
            "expected duplicate native registration, got {err:?}"
        );
    }

    // ParityMode::Reference: binds nothing and writes/loads nothing.
    {
        let mut x = bare(ParityMode::Reference);
        let before = marks(&x.vm);
        register_get_inventory_pawn(&mut x.vm).unwrap();
        assert!(!x.vm.has_native(GET_INVENTORY_PAWN));
        assert!(x.vm.native_shadows().is_empty());
        assert_eq!(marks(&x.vm), before);
    }
}

#[test]
fn pickupable_is_enabled_rejects_fixed_array_b_pickupable() {
    let mut x = fx(ParityMode::Off);
    let base_cls = x.vm.find_class(WILLOW_PICKUP).unwrap();
    let p_bad = ow_object::layout::PropertyDecl::new(
        x.vm.space.names.intern("bPickupable"),
        ow_object::layout::PropKind::Bool,
    )
    .with_array_dim(2);
    let bad_cls = x
        .vm
        .space
        .classes
        .define("Test.BadArrayPickup", Some(base_cls), vec![p_bad])
        .unwrap();
    let pickup = x
        .vm
        .space
        .alloc(bad_cls, "BadPickup", None, ow_object::heap::Origin::Runtime)
        .unwrap();
    let before = marks(&x.vm);
    let err = x.call(PICKUPABLE_IS_ENABLED[0], pickup, vec![]).unwrap_err();
    assert!(matches!(err, VmError::Script { .. }), "expected Script error for array_dim=2 bPickupable, got {err:?}");
    assert_eq!(marks(&x.vm), before);
}

#[test]
fn decode_skipped_pickup_and_globals_properties_refuse_write_free() {
    use ow_core::ObjectPath;
    use ow_defs::identity::IdentityPolicy;
    use ow_object::layout::{PropKind, PropertyDecl};
    use ow_package::testkit::script::ScriptToy;
    use ow_package::testkit::{Export, ints};
    use ow_vm::api::FunctionDecl;

    let mut t = ScriptToy::with_imports(&[
        "Class",
        "BoolProperty",
        "ByteProperty",
        "IntProperty",
        "StrProperty",
        "ObjectProperty",
    ]);
    let object = t.class("Object", 0);
    let actor = t.class("Actor", object);
    let pawn = t.class("Pawn", actor);
    let ctrl = t.class("WillowPlayerController", actor);
    t.prop("Object", ctrl, "Pawn", 0, pawn);
    let dropped = t.class("DroppedPickup", actor);
    t.prop("Object", dropped, "Inventory", 0, object);
    let wp = t.class("WillowPickup", dropped);
    t.prop("Bool", wp, "bPickupable", 0, 0);
    t.prop("Bool", wp, "bCostsToPickUp", 0, 0);
    t.prop("Byte", wp, "CostsToPickUpType", 0, 0);
    t.prop("Int", wp, "CostsToPickUpAmount", 0, 0);
    let gd = t.class("GlobalsDefinition", object);
    let globals = t.class("WillowGlobals", object);
    t.prop("Object", globals, "TheGlobalsDefinition", 0, gd);
    t.prop("Str", globals, "DefaultGlobalsDefinitionName", 0, 0);

    // Direct + cooked-archetype-inherited skipped `bPickupable` & `bCostsToPickUp` on WillowPickup.
    let mut bad_wp = ints(&[0]);
    bad_wp.extend_from_slice(&t.p.str_tag("bPickupable", "bad-type"));
    bad_wp.extend_from_slice(&t.p.str_tag("bCostsToPickUp", "bad-type"));
    bad_wp.extend_from_slice(&t.none);
    let skipped_wp = t.p.add_export(wp, "SkippedWP", bad_wp);
    let mut inh_wp_pl = ints(&[0]);
    inh_wp_pl.extend_from_slice(&t.none);
    let mut inh_wp = Export::new(wp, "InheritedSkippedWP", inh_wp_pl);
    inh_wp.archetype = skipped_wp;
    t.p.add_export_with(inh_wp);
    let mut clean_ov_pl = ints(&[0]);
    clean_ov_pl.extend_from_slice(&t.p.bool_tag("bPickupable", true));
    clean_ov_pl.extend_from_slice(&t.p.bool_tag("bCostsToPickUp", false));
    clean_ov_pl.extend_from_slice(&t.none);
    let mut clean_ov_wp = Export::new(wp, "CleanOverrideWP", clean_ov_pl);
    clean_ov_wp.archetype = skipped_wp;
    t.p.add_export_with(clean_ov_wp);

    // Direct + cooked-archetype-inherited skipped `Pawn` on WillowPlayerController.
    let mut bad_ctrl = ints(&[0]);
    bad_ctrl.extend_from_slice(&t.p.str_tag("Pawn", "bad-type"));
    bad_ctrl.extend_from_slice(&t.none);
    let skipped_ctrl = t.p.add_export(ctrl, "SkippedCtrl", bad_ctrl);
    let mut inh_ctrl_pl = ints(&[0]);
    inh_ctrl_pl.extend_from_slice(&t.none);
    let mut inh_ctrl = Export::new(ctrl, "InheritedSkippedCtrl", inh_ctrl_pl);
    inh_ctrl.archetype = skipped_ctrl;
    t.p.add_export_with(inh_ctrl);

    // Direct + cooked-archetype-inherited skipped `DefaultGlobalsDefinitionName` on WillowGlobals.
    let mut bad_g = ints(&[0]);
    bad_g.extend_from_slice(&t.p.int_tag("DefaultGlobalsDefinitionName", 42));
    bad_g.extend_from_slice(&t.none);
    let skipped_g = t.p.add_export(globals, "SkippedGlobals", bad_g);
    let mut inh_g_pl = ints(&[0]);
    inh_g_pl.extend_from_slice(&t.none);
    let mut inh_g = Export::new(globals, "InheritedSkippedGlobals", inh_g_pl);
    inh_g.archetype = skipped_g;
    t.p.add_export_with(inh_g);

    let bytes = t.build();
    let dir = std::env::temp_dir().join(format!("ow-inv-pickup-skip-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let defs = DefStore::from_synthetic(&dir, &[("WillowGame.upk", &bytes)], IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
    let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), ParityMode::Off);
    register(&mut vm).unwrap();
    let obj_cls = vm.find_class("WillowGame.Object").unwrap();
    let pawn_cls = vm.find_class("WillowGame.Pawn").unwrap();
    let wp_cls = vm.find_class("WillowGame.WillowPickup").unwrap();
    let ctrl_cls = vm.find_class("WillowGame.WillowPlayerController").unwrap();
    let _ = vm.find_class("WillowGame.GlobalsDefinition").unwrap();
    let _ = vm.find_class("WillowGame.WillowGlobals").unwrap();

    let ret_name = vm.space.names.intern("ReturnValue");
    let p_name = vm.space.names.intern("Pickupable");
    let f_en = vm
        .declare_function(
            FunctionDecl::native(
                ObjectPath::parse("WillowGame.WillowPickup.Pickupable_IsEnabled").unwrap(),
                PICKUPABLE_IS_ENABLED[0],
            )
            .with_owner(wp_cls)
            .with_result(PropertyDecl::new(ret_name, PropKind::Bool)),
        )
        .unwrap();
    let f_pawn = vm
        .declare_function(
            FunctionDecl::native(
                ObjectPath::parse("WillowGame.WillowPlayerController.GetInventoryPawn").unwrap(),
                GET_INVENTORY_PAWN,
            )
            .with_owner(ctrl_cls)
            .with_result(PropertyDecl::new(ret_name, PropKind::Object { class: pawn_cls })),
        )
        .unwrap();
    let f_aff = vm
        .declare_function(
            FunctionDecl::native(
                ObjectPath::parse("WillowGame.WillowPlayerController.CanAffordToPickUpPickupable").unwrap(),
                crate::pickup_cost::CAN_AFFORD,
            )
            .with_owner(ctrl_cls)
            .with_params(vec![
                PropertyDecl::new(p_name, PropKind::Interface { class: obj_cls }).with_flags(PropertyDecl::PARAM),
            ])
            .with_result(PropertyDecl::new(ret_name, PropKind::Bool)),
        )
        .unwrap();

    let wp_d = vm.defs.find(&mut vm.space, &ObjectPath::parse("WillowGame.SkippedWP").unwrap()).unwrap().unwrap();
    let wp_i = vm.defs.find(&mut vm.space, &ObjectPath::parse("WillowGame.InheritedSkippedWP").unwrap()).unwrap().unwrap();
    let wp_ov = vm.defs.find(&mut vm.space, &ObjectPath::parse("WillowGame.CleanOverrideWP").unwrap()).unwrap().unwrap();
    let clean_ctrl = vm.instantiate(ctrl_cls, "CleanCtrl").unwrap();
    for p in [wp_d, wp_i] {
        let before = marks(&vm);
        match vm.call(f_en, Some(p), vec![]).unwrap_err() {
            VmError::NotYet(ny) => {
                assert_eq!(ny.missing, Missing::NotRead);
                assert!(ny.what.contains("bPickupable"), "{ny:?}");
            }
            other => panic!("expected NotRead on skipped bPickupable, got {other:?}"),
        }
        match vm.call(f_aff, Some(clean_ctrl), vec![Value::Interface(Some(p))]).unwrap_err() {
            VmError::NotYet(ny) => {
                assert_eq!(ny.missing, Missing::NotRead);
                assert!(ny.what.contains("bCostsToPickUp"), "{ny:?}");
            }
            other => panic!("expected NotRead on skipped bCostsToPickUp, got {other:?}"),
        }
        assert_eq!(marks(&vm), before);
    }
    // A derived export with clean whole-slot overrides clears ancestor taint and must NOT be falsely rejected.
    assert_eq!(vm.call(f_en, Some(wp_ov), vec![]).unwrap().ret, Value::Bool(true));
    assert_eq!(
        vm.call(f_aff, Some(clean_ctrl), vec![Value::Interface(Some(wp_ov))]).unwrap().ret,
        Value::Bool(true)
    );

    let c_d = vm.defs.find(&mut vm.space, &ObjectPath::parse("WillowGame.SkippedCtrl").unwrap()).unwrap().unwrap();
    let c_i = vm.defs.find(&mut vm.space, &ObjectPath::parse("WillowGame.InheritedSkippedCtrl").unwrap()).unwrap().unwrap();
    for c in [c_d, c_i] {
        let before = marks(&vm);
        match vm.call(f_pawn, Some(c), vec![]).unwrap_err() {
            VmError::NotYet(ny) => {
                assert_eq!(ny.missing, Missing::NotRead);
                assert!(ny.what.contains("Pawn"), "{ny:?}");
            }
            other => panic!("expected NotRead on skipped Pawn, got {other:?}"),
        }
        assert_eq!(marks(&vm), before);
    }

    let g_d = vm.defs.find(&mut vm.space, &ObjectPath::parse("WillowGame.SkippedGlobals").unwrap()).unwrap().unwrap();
    let g_i = vm.defs.find(&mut vm.space, &ObjectPath::parse("WillowGame.InheritedSkippedGlobals").unwrap()).unwrap().unwrap();
    for g in [g_d, g_i] {
        let before = marks(&vm);
        match crate::pickup_targeting::load_globals_definition(&mut vm, g).unwrap_err() {
            VmError::NotYet(ny) => {
                assert_eq!(ny.missing, Missing::NotRead);
                assert!(ny.what.contains("DefaultGlobalsDefinitionName"), "{ny:?}");
            }
            other => panic!("expected NotRead on skipped DefaultGlobalsDefinitionName, got {other:?}"),
        }
        assert_eq!(marks(&vm), before);
    }
    let _ = std::fs::remove_dir_all(&dir);
}
