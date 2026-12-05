//! Tests of the globals natives (NATIVE_WILLOW_GLOBALS.md; lane IMPL-WILLOW-GLOBALS, decision 2026-11-19-94) on three
//! invented packages built with `ow_package::testkit` (AGENTS.md rule 9). `Engine` has `Object`; `GearboxFramework`
//! has `GearboxGlobals` with its definition and population master fields and its two natives; `WillowGame` has
//! `WillowGlobals` with `PickupList` and its three natives, `GlobalsDefinition` with `RarityLevelColors`, `WillowPickup`,
//! and `ToyBadGlobals` / `ToyBadDefinition` with the wrong declared schemas. Every native is reached through the VM.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

use ow_attr::AttributeSystem;
use ow_core::Missing;
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_object::heap::ObjectSpace;
use ow_package::testkit::reflect::{toy_array_of, toy_struct};
use ow_package::testkit::script::{FunctionSpec, Param, ScriptToy};
use ow_vm::api::StubPolicy;

use super::*;

const NATIVE: u32 = 0x400 | 0x20000;
const STATIC_NATIVE: u32 = 0x2000 | NATIVE;
static NEXT: AtomicU32 = AtomicU32::new(0);

const IMPORTS: [&str; 9] = [
    "Class",
    "Function",
    "ScriptStruct",
    "ObjectProperty",
    "IntProperty",
    "ByteProperty",
    "StructProperty",
    "ArrayProperty",
    "BoolProperty",
];

fn native(t: &mut ScriptToy, owner: i32, name: &str, flags: u32, params: &[Param], result: Option<(&str, i32)>) {
    t.function(owner, name, params, result, &[], &FunctionSpec::new(flags, name), |_| None);
}

fn engine() -> Vec<u8> {
    let mut t = ScriptToy::with_imports(&IMPORTS);
    let object = t.class("Object", 0);
    let eng_globals = t.class("GearboxEngineGlobals", object);
    native(&mut t, eng_globals, "GetGearboxEngineGlobals", STATIC_NATIVE, &[], Some(("Object", eng_globals)));
    t.build()
}

fn gearbox() -> Vec<u8> {
    let mut t = ScriptToy::with_imports(&IMPORTS);
    let engine = t.p.add_import("Core", "Package", 0, "Engine");
    let object = t.p.add_import("Core", "Class", engine, "Object");
    let definition = t.class("GearboxGlobalsDefinition", object);
    let master = t.class("PopulationMaster", object);
    native(&mut t, master, "RemoveSpawnedActor", NATIVE, &[Param { type_ref: object, ..Param::new("Object", "Actor") }], None);
    let globals = t.class("GearboxGlobals", object);
    t.prop("Object", globals, "TheGlobalsDefinition", 0, definition);
    t.prop("Object", globals, "ThePopulationMaster", 0, master);
    native(&mut t, globals, "GetGearboxGlobals", STATIC_NATIVE, &[], Some(("Object", globals)));
    native(&mut t, globals, "GetPopulationMaster", NATIVE, &[], Some(("Object", object)));
    t.build()
}

fn willow_game() -> Vec<u8> {
    let mut t = ScriptToy::with_imports(&IMPORTS);
    let engine = t.p.add_import("Core", "Package", 0, "Engine");
    let object = t.p.add_import("Core", "Class", engine, "Object");
    let gbx = t.p.add_import("Core", "Package", 0, "GearboxFramework");
    let gearbox_globals = t.p.add_import("Core", "Class", gbx, "GearboxGlobals");
    let gearbox_definition = t.p.add_import("Core", "Class", gbx, "GearboxGlobalsDefinition");
    let pickup = t.class("WillowPickup", object);
    let globals = t.class("WillowGlobals", gearbox_globals);
    toy_array_of(&mut t, globals, "PickupList", "Object", pickup);
    native(&mut t, globals, "GetWillowGlobals", STATIC_NATIVE, &[], Some(("Object", globals)));
    native(&mut t, globals, "AddPickup", NATIVE, &[Param { type_ref: pickup, ..Param::new("Object", "Pickup") }], None);
    native(&mut t, globals, "GetGlobalsDefinition", NATIVE, &[], Some(("Object", object)));
    let gd = t.class("GlobalsDefinition", gearbox_definition);
    let band = toy_struct(&mut t, gd, "RarityLevelColor", None);
    t.prop("Int", band, "MinLevel", 0, 0);
    t.prop("Int", band, "MaxLevel", 0, 0);
    t.prop("Byte", band, "DropLifeSpanType", 0, 0);
    toy_array_of(&mut t, gd, "RarityLevelColors", "Struct", band);
    native(&mut t, gd, "GetDropLifeSpanType", NATIVE, &[Param::new("Int", "RarityLevel")], Some(("Byte", 0)));
    let bad = t.class("ToyBadGlobals", object);
    toy_array_of(&mut t, bad, "PickupList", "Int", 0);
    // The right shapes with the wrong reference types: elements of Object, a definition field of Object.
    let wrong = t.class("ToyWrongGlobals", object);
    toy_array_of(&mut t, wrong, "PickupList", "Object", object);
    t.prop("Object", wrong, "TheGlobalsDefinition", 0, object);
    t.prop("Object", wrong, "ThePopulationMaster", 0, object);
    let bad_definition = t.class("ToyBadDefinition", object);
    toy_array_of(&mut t, bad_definition, "RarityLevelColors", "Int", 0);
    // The same three field names in a struct that is not the declared RarityLevelColor.
    let other_definition = t.class("ToyOtherBandDefinition", object);
    let other_band = toy_struct(&mut t, other_definition, "ToyBand", None);
    t.prop("Int", other_band, "MinLevel", 0, 0);
    t.prop("Int", other_band, "MaxLevel", 0, 0);
    t.prop("Byte", other_band, "DropLifeSpanType", 0, 0);
    toy_array_of(&mut t, other_definition, "RarityLevelColors", "Struct", other_band);
    // An AddPickup receiver whose PickupList is declared with another element class.
    let wrong_list = t.class("ToyWrongListGlobals", object);
    toy_array_of(&mut t, wrong_list, "PickupList", "Object", object);
    native(&mut t, wrong_list, "AddPickup", NATIVE, &[Param { type_ref: object, ..Param::new("Object", "Pickup") }], None);
    // A holder declaring a reference to a class nothing looks up (#625 r1, item 4).
    let cold_target = t.class("ToyColdTarget", object);
    let cold_holder = t.class("ToyColdHolder", object);
    t.prop("Object", cold_holder, "Target", 0, cold_target);
    t.build()
}

struct Fx {
    vm: Vm,
    dir: PathBuf,
    globals: ObjRef,
    gd: ObjRef,
    query: std::rc::Rc<std::cell::RefCell<ow_world::query::WorldQuery>>,
}

impl Drop for Fx {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn fx(mode: ParityMode) -> Fx {
    let dir = std::env::temp_dir().join(format!(
        "ow-inventory-globals-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let (e, g, w) = (engine(), gearbox(), willow_game());
    let defs = DefStore::from_synthetic(
        &dir,
        &[("Engine.upk", e.as_slice()), ("GearboxFramework.upk", g.as_slice()), ("WillowGame.upk", w.as_slice())],
        IdentityPolicy::FirstInScanOrder,
        mode,
    )
    .unwrap();
    let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), mode)
        .with_stub_policy(StubPolicy::refuse_all());
    for c in ["WillowGame.WillowGlobals", "WillowGame.GlobalsDefinition", "GearboxFramework.GearboxGlobals"] {
        vm.find_class(c).unwrap();
    }
    let query = ow_world::query::install(&mut vm).unwrap();
    register(&mut vm).unwrap();
    let globals = make(&mut vm, "WillowGame.WillowGlobals");
    let gd = make(&mut vm, "WillowGame.GlobalsDefinition");
    Fx { vm, dir, globals, gd, query }
}

fn make(vm: &mut Vm, class: &str) -> ObjRef {
    let c = vm.find_class(class).unwrap();
    ow_vm::interp::instantiate_from_defaults(vm, c).unwrap()
}

impl Fx {
    fn set(&mut self, o: ObjRef, name: &str, v: Value) {
        let class = self.vm.space.heap.get(o).unwrap().class;
        let p = self.vm.space.prop(class, name).unwrap();
        self.vm.space.write(o, PropAddr::scalar(p), v).unwrap();
    }

    fn call(&mut self, path: &str, me: Option<ObjRef>, args: Vec<Value>) -> Result<Value, VmError> {
        let f = self.vm.find_function(path)?;
        Ok(self.vm.call(f, me, args)?.ret)
    }

    fn list(&self) -> Vec<Value> {
        pickup_list(&self.vm, self.globals, "test").unwrap()
    }

    /// `RarityLevelColors` set to `bands`, each field by name.
    fn set_bands(&mut self, bands: &[(i32, i32, u8)]) {
        let class = self.vm.space.heap.get(self.gd).unwrap().class;
        let p = self.vm.space.prop(class, "RarityLevelColors").unwrap();
        let ty = match &self.vm.space.classes.decl(p).unwrap().kind {
            PropKind::Array(inner) => match **inner {
                PropKind::Struct(ty) => ty,
                ref k => panic!("{k:?}"),
            },
            k => panic!("{k:?}"),
        };
        let layout = self.vm.space.classes.struct_layout(ty).unwrap();
        let mut entries = Vec::new();
        for &(min, max, kind) in bands {
            let mut fields = vec![Value::None; 3];
            for (name, v) in [("MinLevel", Value::Int(min)), ("MaxLevel", Value::Int(max)), ("DropLifeSpanType", Value::Byte(kind))] {
                let (index, _) = layout.field(self.vm.space.names.find(name).unwrap()).unwrap();
                fields[usize::try_from(index).unwrap()] = v;
            }
            entries.push(Value::structure(ty, fields));
        }
        self.vm.space.write(self.gd, PropAddr::scalar(p), Value::array(entries)).unwrap();
    }
}

fn missing(r: Result<Value, VmError>) -> Missing {
    match r {
        Err(VmError::NotYet(n)) => n.missing,
        other => panic!("expected NotYet, got {other:?}"),
    }
}

/// The three getters answer the world's one globals object; a world without one is a `NotYet { LayerAbsent }`, not None.
#[test]
fn the_getters_answer_the_worlds_one_globals_object() {
    let mut x = fx(ParityMode::Off);
    assert!(matches!(missing(x.call(GET_WILLOW_GLOBALS, None, vec![])), Missing::LayerAbsent(_)));
    assert!(matches!(missing(x.call(GET_GEARBOX_ENGINE_GLOBALS, None, vec![])), Missing::LayerAbsent(_)));
    x.query.borrow_mut().set_globals(x.globals);
    for path in [GET_WILLOW_GLOBALS, GET_GEARBOX_GLOBALS, GET_GEARBOX_ENGINE_GLOBALS] {
        assert_eq!(x.call(path, None, vec![]).unwrap(), Value::Object(Some(x.globals)), "{path}");
        assert_eq!(x.call(path, None, vec![]).unwrap(), Value::Object(Some(x.globals)), "the same on every call");
    }
    // Reference binds none of the globals getters.
    let mut r = fx(ParityMode::Reference);
    let f = r.vm.find_function(GET_GEARBOX_ENGINE_GLOBALS).unwrap();
    assert!(!r.vm.is_bound(f), "Reference leaves GetGearboxEngineGlobals unbound");
}

/// `AddPickup` appends as given, a pickup already listed again and None too, with nothing else read.
#[test]
fn add_pickup_appends_with_no_duplicate_check() {
    let mut x = fx(ParityMode::Off);
    let (a, b) = (make(&mut x.vm, "WillowGame.WillowPickup"), make(&mut x.vm, "WillowGame.WillowPickup"));
    let g = Some(x.globals);
    for p in [Some(a), Some(b), Some(a), None] {
        x.call(ADD_PICKUP, g, vec![Value::Object(p)]).unwrap();
    }
    let want: Vec<Value> = [Some(a), Some(b), Some(a), None].into_iter().map(Value::Object).collect();
    assert_eq!(x.list(), want);
}

/// A `PickupList` or `RarityLevelColors` declared with the wrong shape is a data error, before anything is written.
#[test]
fn the_declared_schemas_are_checked() {
    let mut x = fx(ParityMode::Off);
    let bad = make(&mut x.vm, "WillowGame.ToyBadGlobals");
    assert!(matches!(pickup_list(&x.vm, bad, "test"), Err(VmError::Script { message, .. }) if message.contains("PickupList")));
    let bad = make(&mut x.vm, "WillowGame.ToyBadDefinition");
    assert!(matches!(rarity_bands(&x.vm, bad, "test"), Err(VmError::Script { message, .. }) if message.contains("RarityLevelColors")));
}

/// `GetGlobalsDefinition` answers `TheGlobalsDefinition` when it holds a `GlobalsDefinition`; otherwise the named
/// `NotYet { NotRead }` (the first load is not run).
#[test]
fn the_globals_definition_is_a_read_or_not_yet() {
    let mut x = fx(ParityMode::Off);
    let g = Some(x.globals);
    assert_eq!(missing(x.call(GET_GLOBALS_DEFINITION, g, vec![])), Missing::NotRead);
    let other = make(&mut x.vm, "GearboxFramework.GearboxGlobalsDefinition");
    x.set(x.globals, "TheGlobalsDefinition", Value::Object(Some(other)));
    assert_eq!(missing(x.call(GET_GLOBALS_DEFINITION, g, vec![])), Missing::NotRead, "not a GlobalsDefinition");
    x.set(x.globals, "TheGlobalsDefinition", Value::Object(Some(x.gd)));
    assert_eq!(x.call(GET_GLOBALS_DEFINITION, g, vec![]).unwrap(), Value::Object(Some(x.gd)));
}

/// `GetDropLifeSpanType`: the first band holding the level, both ends included; 3 outside every band and with none.
#[test]
fn the_drop_life_span_type_is_the_first_band_holding_the_level() {
    let mut x = fx(ParityMode::Off);
    let d = Some(x.gd);
    assert_eq!(x.call(GET_DROP_LIFE_SPAN_TYPE, d, vec![Value::Int(1)]).unwrap(), Value::Byte(3), "no bands");
    x.set_bands(&[(0, 2, 1), (3, 5, 2), (4, 9, 0)]);
    for (level, kind) in [(0, 1), (2, 1), (3, 2), (5, 2), (4, 2), (6, 0), (9, 0), (10, 3), (-1, 3)] {
        assert_eq!(x.call(GET_DROP_LIFE_SPAN_TYPE, d, vec![Value::Int(level)]).unwrap(), Value::Byte(kind), "level {level}");
    }
}

/// `GetPopulationMaster` answers the field as it is, None included.
#[test]
fn the_population_master_is_the_field_as_it_is() {
    let mut x = fx(ParityMode::Off);
    let g = Some(x.globals);
    assert_eq!(x.call(GET_POPULATION_MASTER, g, vec![]).unwrap(), Value::Object(None));
    let master = make(&mut x.vm, "GearboxFramework.PopulationMaster");
    x.set(x.globals, "ThePopulationMaster", Value::Object(Some(master)));
    let f = x.vm.find_function(REMOVE_SPAWNED_ACTOR[0]).unwrap();
    match x.vm.call(f, Some(master), vec![Value::Object(None)]).unwrap_err() {
        VmError::NotYet(n) => assert!(n.missing == Missing::NotRead && n.what.contains("RemoveSpawnedActor"), "{n}"),
        e => panic!("{e}"),
    }
    assert_eq!(x.call(GET_POPULATION_MASTER, g, vec![]).unwrap(), Value::Object(Some(master)));
}

/// Reference binds none of them; a key already bound is kept (the mission bridge's own getters).
#[test]
fn reference_binds_nothing_and_a_bound_key_is_kept() {
    let mut x = fx(ParityMode::Reference);
    for path in PATHS {
        let f = x.vm.find_function(path).unwrap();
        let key = x.vm.function(f).unwrap().native_key.clone().unwrap();
        assert!(!x.vm.has_native(&key), "{key}");
    }
    let mut y = fx(ParityMode::Off);
    assert!(register(&mut y.vm).is_ok(), "registering again keeps the bound keys");
    drop(x);
}

/// The preflight's schemas (section 6.2 step 4, and the note's last round): the declared reference types, each mismatch
/// a data error raised before any value is read. The toy globals pass; the wrong reference types fail.
#[test]
fn the_declared_reference_types_are_checked() {
    let mut x = fx(ParityMode::Off);
    let g = x.globals;
    globals_schemas(&x.vm, g, "test").unwrap();
    let wrong = make(&mut x.vm, "WillowGame.ToyWrongGlobals");
    match globals_schemas(&x.vm, wrong, "test").unwrap_err() {
        VmError::Script { message, .. } => assert!(message.contains("TheGlobalsDefinition"), "{message}"),
        e => panic!("{e}"),
    }
    declared_reference(&x.vm, wrong, "ThePopulationMaster", None, "test").unwrap();
    match pickup_list_declared(&x.vm, wrong, "test").unwrap_err() {
        VmError::Script { message, .. } => assert!(message.contains("WillowPickup"), "{message}"),
        e => panic!("{e}"),
    }
}

/// With no globals object the getters answer the note's own *layer absent*, "the world's globals object".
#[test]
fn a_world_without_globals_names_them() {
    let mut x = fx(ParityMode::Off);
    match x.call(GET_GEARBOX_GLOBALS, None, vec![]).unwrap_err() {
        VmError::NotYet(n) => assert!(n.what == "the world's globals object" && n.record == RECORD, "{n}"),
        e => panic!("{e}"),
    }
}

/// `AddPickup` checks the declared element class itself (review r1 of #476): a receiver whose `PickupList` holds
/// `Object` references, not `WillowPickup`, is a data error, and nothing is appended.
#[test]
fn add_pickup_refuses_a_list_of_another_element_class() {
    let mut x = fx(ParityMode::Off);
    let wrong = make(&mut x.vm, "WillowGame.ToyWrongListGlobals");
    let f = x.vm.find_function("WillowGame.ToyWrongListGlobals.AddPickup").unwrap();
    let key = x.vm.function(f).unwrap().native_key.clone().unwrap();
    // The toy's own AddPickup gets the same implementation, so the call reaches the check.
    let body: NativeFn = Rc::new(add_pickup);
    if !x.vm.has_native(&key) {
        x.vm.register_native(&key, body).unwrap();
    }
    match x.vm.call(f, Some(wrong), vec![Value::Object(None)]).unwrap_err() {
        VmError::Script { message, .. } => assert!(message.contains("WillowPickup"), "{message}"),
        e => panic!("{e}"),
    }
    assert_eq!(pickup_list(&x.vm, wrong, "test").unwrap(), Vec::<Value>::new());
}

/// The rarity schema checks the declared struct, not just its field names (review r1 of #476).
#[test]
fn the_rarity_schema_wants_the_declared_struct() {
    let mut x = fx(ParityMode::Off);
    let gd_class = x.vm.find_class(GLOBALS_DEFINITION_CLASS).unwrap();
    rarity_schema(&x.vm, gd_class, "test").unwrap();
    let other = x.vm.find_class("WillowGame.ToyOtherBandDefinition").unwrap();
    match rarity_schema(&x.vm, other, "test").unwrap_err() {
        VmError::Script { message, .. } => assert!(message.contains("RarityLevelColor"), "{message}"),
        e => panic!("{e}"),
    }
}

/// Lane FOLLOWUP-PICKUP-RB-VALIDATION, fix 2, with #625 r1 items 3 and 4: `declared_reference` checks the declaration
/// first and compares the declared class through the class table's read-only `by_path`, by id, so nothing is looked
/// up through the VM and nothing loads. Either path separator names the same class; a wanted class no package holds
/// is a plain mismatch (a data error). #518's three counters and the name table's length are asserted after each call.
#[test]
fn the_declared_reference_check_looks_nothing_up() {
    let mut x = fx(ParityMode::Off);
    let g = x.globals;
    let marks = |vm: &Vm| (vm.space.heap.committed_writes(), vm.rng.draws(), (vm.defs.load_transitions() + vm.class_code_loads()), vm.space.names.len());
    let start = marks(&x.vm);
    declared_reference(&x.vm, g, "TheGlobalsDefinition", Some(GEARBOX_GLOBALS_DEFINITION), "test").unwrap();
    assert_eq!(marks(&x.vm), start, "the passing check");
    declared_reference(&x.vm, g, "TheGlobalsDefinition", Some("GearboxFramework:GearboxGlobalsDefinition"), "test")
        .expect("the class table's separator equivalence");
    assert_eq!(marks(&x.vm), start, "the passing check with the other separator");
    match declared_reference(&x.vm, g, "TheGlobalsDefinition", Some("WillowGame.ToyNoSuchClass"), "test").unwrap_err() {
        VmError::Script { message, .. } => {
            assert!(message.contains("TheGlobalsDefinition") && message.contains("ToyNoSuchClass"), "{message}")
        }
        e => panic!("a data error, not a lookup: {e}"),
    }
    assert_eq!(marks(&x.vm), start, "the class no package holds");
    let wrong = make(&mut x.vm, "WillowGame.ToyWrongGlobals");
    let start = marks(&x.vm);
    assert!(matches!(globals_schemas(&x.vm, wrong, "test"), Err(VmError::Script { .. })));
    assert_eq!(marks(&x.vm), start, "globals_schemas' refusal");
    assert!(matches!(pickup_list_declared(&x.vm, wrong, "test"), Err(VmError::Script { .. })));
    assert_eq!(marks(&x.vm), start, "pickup_list_declared's refusal");
}

/// #625 r1, item 4: a declared-only target. `ToyColdHolder` declares `Target` as a reference to `ToyColdTarget`, and
/// both classes stay cold (the holder is made from the store's defaults, never through `Vm::find_class`). The check
/// leaves the target's layout and code as cold as they were, and #518's three counters and the name table's length
/// do not move.
#[test]
fn a_declared_only_target_stays_cold() {
    let mut x = fx(ParityMode::Off);
    let holder_class = x.vm.defs.class_id(&mut x.vm.space, "WillowGame.ToyColdHolder").unwrap();
    let holder = ow_vm::interp::instantiate_from_defaults(&mut x.vm, holder_class).unwrap();
    let target = x.vm.space.classes.by_path("WillowGame.ToyColdTarget").expect("declared by the store");
    let cold = |vm: &Vm| (vm.space.classes.get_layout(target).is_some_and(|l| l.is_defined()), vm.class_code_loaded(target));
    assert_eq!(cold(&x.vm), (false, false), "the target's layout starts undefined and its code cold");
    let marks = |vm: &Vm| (vm.space.heap.committed_writes(), vm.rng.draws(), (vm.defs.load_transitions() + vm.class_code_loads()), vm.space.names.len());
    let start = marks(&x.vm);
    declared_reference(&x.vm, holder, "Target", Some("WillowGame.ToyColdTarget"), "test")
        .expect("the declared class is the wanted one");
    assert_eq!(marks(&x.vm), start, "nothing moved");
    assert_eq!(cold(&x.vm), (false, false), "layout and code stay cold");
}

/// A VM over Engine, GearboxFramework and `willow` (no class warmed), with a `GearboxGlobals` object whose
/// `TheGlobalsDefinition` is None (lane COLD-LOAD-FIXES, review r1 of #708).
fn bare_gearbox_globals(willow: &[u8]) -> (Vm, PathBuf, ObjRef) {
    let dir = std::env::temp_dir().join(format!(
        "ow-inventory-globals-bare-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let (e, g) = (engine(), gearbox());
    let defs = DefStore::from_synthetic(
        &dir,
        &[("Engine.upk", e.as_slice()), ("GearboxFramework.upk", g.as_slice()), ("WillowGame.upk", willow)],
        IdentityPolicy::FirstInScanOrder,
        ParityMode::Off,
    )
    .unwrap();
    let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), ParityMode::Off);
    let globals = make(&mut vm, "GearboxFramework.GearboxGlobals");
    (vm, dir, globals)
}

/// Review r1 of #708: `globals_definition_resident` settles the definition class first, as `globals_definition`'s
/// `find_class` did. A package set with no `WillowGame.GlobalsDefinition` is the hard "class not found" error, ahead of
/// the None holder's first-load answer; a class the packages hold but the class table does not (cold) is the named
/// `NotYet { NotRead }`. Neither loads class code.
#[test]
fn the_resident_definition_lookup_keeps_the_missing_class_error() {
    let other = {
        let mut t = ScriptToy::with_imports(&IMPORTS);
        let engine = t.p.add_import("Core", "Package", 0, "Engine");
        let object = t.p.add_import("Core", "Class", engine, "Object");
        t.class("ToyOther", object);
        t.build()
    };
    // Review r2 of #810, item 2: read-only. With the package not open the lookup cannot tell, so it is the NotRead with
    // no package opened and no reflection entry made.
    let (mut vm, dir, globals) = bare_gearbox_globals(&other);
    let caches = |vm: &Vm| (vm.class_code_loads(), vm.defs.packages().loaded_count(), vm.defs.code().classes().count());
    let before = caches(&vm);
    match globals_definition_resident(&mut vm, globals, "test").unwrap_err() {
        VmError::NotYet(n) => assert!(n.what.contains("the class WillowGame.GlobalsDefinition, not loaded"), "{n}"),
        e => panic!("{e}"),
    }
    assert_eq!(caches(&vm), before, "nothing opened, loaded or indexed");
    // The package open (by the test) and its exports without the class: the hard "class not found".
    vm.defs.code_mut().1.load(&ow_core::PackageName::parse("WillowGame").unwrap()).unwrap();
    let before = caches(&vm);
    match globals_definition_resident(&mut vm, globals, "test").unwrap_err() {
        VmError::NotYet(n) => panic!("a missing class is not a NotYet: {n}"),
        e => assert!(e.to_string().contains("class not found: WillowGame.GlobalsDefinition"), "{e}"),
    }
    assert_eq!(caches(&vm), before, "nothing loaded or indexed");
    let _ = std::fs::remove_dir_all(&dir);

    let (mut vm, dir, globals) = bare_gearbox_globals(&willow_game());
    assert!(vm.space.classes.by_path(GLOBALS_DEFINITION_CLASS).is_none(), "GlobalsDefinition starts cold");
    let caches = |vm: &Vm| (vm.class_code_loads(), vm.defs.packages().loaded_count(), vm.defs.code().classes().count());
    let before = caches(&vm);
    match globals_definition_resident(&mut vm, globals, "test").unwrap_err() {
        VmError::NotYet(n) => {
            assert_eq!(n.missing, Missing::NotRead);
            assert!(n.what.contains("the class WillowGame.GlobalsDefinition, not loaded"), "{n}");
        }
        e => panic!("{e}"),
    }
    assert_eq!(caches(&vm), before, "nothing opened, loaded or indexed");
    let _ = std::fs::remove_dir_all(&dir);
}
