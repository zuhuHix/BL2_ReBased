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
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::PropAddr;
use ow_package::testkit::ints;
use ow_package::testkit::reflect::{toy_array_of, toy_struct};
use ow_package::testkit::script::{FunctionSpec, Param, ScriptToy};
use ow_vm::api::StubPolicy;

use super::*;

const NATIVE: u32 = 0x400 | 0x20000;
const STATIC_NATIVE: u32 = 0x2000 | NATIVE;
static NEXT: AtomicU32 = AtomicU32::new(0);

const IMPORTS: [&str; 11] = [
    "Class",
    "Function",
    "ScriptStruct",
    "ObjectProperty",
    "IntProperty",
    "ByteProperty",
    "StructProperty",
    "ArrayProperty",
    "BoolProperty",
    "StrProperty",
    "NameProperty",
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
    let nb_path = toy_struct(&mut t, master, "NameBasedObjectPath", None);
    t.prop("Name", nb_path, "PathComponentNames", 0, 0);
    let rem_actor = toy_struct(&mut t, master, "RemovedPopulationActor", None);
    t.prop("Bool", rem_actor, "bReuseActor", 0, 0);
    t.prop("Int", rem_actor, "CreationFlags", 0, 0);
    t.prop("Struct", rem_actor, "FactoryPath", 0, nb_path);
    let sa = toy_struct(&mut t, master, "SpawnedPopulationActor", None);
    t.prop("Object", sa, "SpawnedActor", 0, object);
    t.prop("Bool", sa, "bIsDead", 0, 0);
    t.prop("Bool", sa, "bShouldRemove", 0, 0);
    t.prop("Int", sa, "SpawnCost", 0, 0);
    t.prop("Int", sa, "CreationFlags", 0, 0);
    t.prop("Bool", sa, "Reuse", 0, 0);
    t.prop("Object", sa, "SpawnFactory", 0, object);
    let tracker = toy_struct(&mut t, master, "PopulationOpportunityTracker", None);
    toy_array_of(&mut t, tracker, "SpawnedActors", "Struct", sa);
    t.prop("Object", tracker, "LoadedOpportunity", 0, object);
    t.prop("Name", tracker, "OpportunityOutermostName", 0, 0);
    toy_array_of(&mut t, tracker, "ActorsRemovedWhileUnloaded", "Struct", rem_actor);
    t.prop("Int", master, "ActiveActorCost", 0, 0);
    toy_array_of(&mut t, master, "OpportunityList", "Struct", tracker);
    native(
        &mut t,
        master,
        "RemoveSpawnedActor",
        NATIVE,
        &[
            Param { type_ref: object, ..Param::new("Object", "TheActor") },
            Param { flags: 0x10, ..Param::new("Bool", "bKeepBody") },
            Param { flags: 0x10, ..Param::new("Bool", "bActorDied") },
        ],
        None,
    );
    let opp = t.class("PopulationOpportunity", object);
    t.prop("Object", opp, "Aspect", 0, object);
    toy_array_of(&mut t, opp, "Aspects", "Object", object);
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
    let pop_master = t.p.add_import("Core", "Class", gbx, "PopulationMaster");
    let pickup = t.class("WillowPickup", object);
    let globals = t.class("WillowGlobals", gearbox_globals);
    toy_array_of(&mut t, globals, "PickupList", "Object", pickup);
    t.prop("Str", globals, "DefaultGlobalsDefinitionName", 0, 0);
    native(&mut t, globals, "GetWillowGlobals", STATIC_NATIVE, &[], Some(("Object", globals)));
    native(&mut t, globals, "AddPickup", NATIVE, &[Param { type_ref: pickup, ..Param::new("Object", "Pickup") }], None);
    native(&mut t, globals, "GetGlobalsDefinition", NATIVE, &[], Some(("Object", object)));
    let ch_def = t.class("ChallengeDefinition", object);
    t.prop("Byte", ch_def, "ChallengeType", 0, 0);
    t.prop("Object", ch_def, "DlcExpansion", 0, object);
    t.prop("Byte", ch_def, "LevelChallengeObjectGroupIdx", 0, 0);
    t.prop("Int", ch_def, "LevelChallengeOneOffIdx", 0, 0);
    let ch_list = t.class("PlayerChallengeListDefinition", object);
    toy_array_of(&mut t, ch_list, "PlayerChallenges", "Object", ch_def);
    let gd = t.class("GlobalsDefinition", gearbox_definition);
    let band = toy_struct(&mut t, gd, "RarityLevelColor", None);
    t.prop("Int", band, "MinLevel", 0, 0);
    t.prop("Int", band, "MaxLevel", 0, 0);
    t.prop("Byte", band, "DropLifeSpanType", 0, 0);
    toy_array_of(&mut t, gd, "RarityLevelColors", "Struct", band);
    t.prop("Object", gd, "ChallengeList", 0, ch_list);
    native(&mut t, gd, "GetDropLifeSpanType", NATIVE, &[Param::new("Int", "RarityLevel")], Some(("Byte", 0)));
    // Synthetic GlobalsDefinition export for testing GetGlobalsDefinition first-load via DefStore::find.
    let mut gd_body = ints(&[0]);
    gd_body.extend_from_slice(&t.none);
    t.p.add_export(gd, "ToyFirstLoadGD", gd_body);
    // WillowPopulationMaster subclass with RemoveSpawnedActor native declaration.
    let wpm = t.class("WillowPopulationMaster", pop_master);
    native(
        &mut t,
        wpm,
        "RemoveSpawnedActor",
        NATIVE,
        &[
            Param { type_ref: object, ..Param::new("Object", "TheActor") },
            Param { flags: 0x10, ..Param::new("Bool", "bKeepBody") },
            Param { flags: 0x10, ..Param::new("Bool", "bActorDied") },
        ],
        None,
    );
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

/// `GetGlobalsDefinition` returns `TheGlobalsDefinition` with zero writes when it already holds a `GlobalsDefinition`;
/// otherwise executes the first-load path (§2.2): empty `DefaultGlobalsDefinitionName` clears `TheGlobalsDefinition` to
/// `None` and returns `None`, unloadable package refuses `NotPorted`, and a loadable `GlobalsDefinition` export is
/// stored and numbered.
#[test]
fn the_globals_definition_is_a_read_or_first_load() {
    let mut x = fx(ParityMode::Off);
    let g = Some(x.globals);
    // Empty DefaultGlobalsDefinitionName: first-load clears None and returns None.
    assert_eq!(x.call(GET_GLOBALS_DEFINITION, g, vec![]).unwrap(), Value::Object(None));
    // Non-GlobalsDefinition is overwritten by first-load (empty name -> None).
    let other = make(&mut x.vm, "GearboxFramework.GearboxGlobalsDefinition");
    x.set(x.globals, "TheGlobalsDefinition", Value::Object(Some(other)));
    assert_eq!(x.call(GET_GLOBALS_DEFINITION, g, vec![]).unwrap(), Value::Object(None));
    assert_eq!(
        required(&x.vm, x.globals, "TheGlobalsDefinition", "test").unwrap(),
        Value::Object(None),
        "non-GlobalsDefinition overwritten"
    );
    // Missing package refuses with NotPorted.
    x.set(x.globals, "DefaultGlobalsDefinitionName", Value::Str("NoSuchPkg.MissingGD".into()));
    assert_eq!(missing(x.call(GET_GLOBALS_DEFINITION, g, vec![])), Missing::NotPorted);
    // Already holding a GlobalsDefinition returns it with zero writes.
    x.set(x.globals, "TheGlobalsDefinition", Value::Object(Some(x.gd)));
    let before = x.vm.space.heap.committed_writes();
    assert_eq!(x.call(GET_GLOBALS_DEFINITION, g, vec![]).unwrap(), Value::Object(Some(x.gd)));
    assert_eq!(x.vm.space.heap.committed_writes(), before, "already loaded is zero-write");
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

/// `GetPopulationMaster` answers the field as it is, None included; `RemoveSpawnedActor` on an untracked actor is an
/// exact write-free no-op (§2.3).
#[test]
fn the_population_master_is_the_field_as_it_is() {
    let mut x = fx(ParityMode::Off);
    let g = Some(x.globals);
    assert_eq!(x.call(GET_POPULATION_MASTER, g, vec![]).unwrap(), Value::Object(None));
    let master = make(&mut x.vm, "GearboxFramework.PopulationMaster");
    x.set(x.globals, "ThePopulationMaster", Value::Object(Some(master)));
    let f = x.vm.find_function(REMOVE_SPAWNED_ACTOR[0]).unwrap();
    let before = x.vm.space.heap.committed_writes();
    assert_eq!(x.vm.call(f, Some(master), vec![Value::Object(None)]).unwrap().ret, Value::None);
    assert_eq!(x.vm.space.heap.committed_writes(), before, "untracked actor is a write-free no-op");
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
            assert_eq!(n.missing, Missing::NotPorted);
            assert!(n.what.contains("the class WillowGame.GlobalsDefinition, not loaded"), "{n}");
        }
        e => panic!("{e}"),
    }
    assert_eq!(caches(&vm), before, "nothing opened, loaded or indexed");
    let _ = std::fs::remove_dir_all(&dir);
}

/// NATIVE_INVENTORY_GLOBALS_AND_MATERIAL_INSTANCES_GAPS.md §2.2: first-load via `DefStore::find` numbers
/// `ChallengeList.PlayerChallenges`: `ECT_LevelObject` skips index 20 (-> 21), skips base-game `"Fyrestone_FindChest"`
/// (`DlcExpansion == None`) while numbering a DLC copy, halts immediately after writing 127 (incremented > 127), and
/// `ECT_DesignerTriggered` numbers `LevelChallengeOneOffIdx` from 0 while `ECT_Stat` / `None` entries are skipped.
#[test]
fn get_globals_definition_first_load_numbers_challenges_with_exceptions_and_cap() {
    let mut x = fx(ParityMode::Off);
    let ch_cls = x.vm.find_class("WillowGame.ChallengeDefinition").unwrap();
    let cl_cls = x.vm.find_class("WillowGame.PlayerChallengeListDefinition").unwrap();
    let dlc_obj = make(&mut x.vm, "Engine.Object");
    let gd_path = ObjectPath::parse("WillowGame.ToyFirstLoadGD").unwrap();
    let gd_export = x.vm.defs.find(&mut x.vm.space, &gd_path).unwrap().unwrap();
    let cl = ow_vm::interp::instantiate_from_defaults(&mut x.vm, cl_cls).unwrap();

    let mut mk_ch = |name: &str, ctype: u8, dlc: Option<ObjRef>| -> ObjRef {
        let o = x.vm.space.alloc(ch_cls, name, None, Origin::Runtime).unwrap();
        x.set(o, "ChallengeType", Value::Byte(ctype));
        x.set(o, "DlcExpansion", Value::Object(dlc));
        x.set(o, "LevelChallengeObjectGroupIdx", Value::Byte(255));
        x.set(o, "LevelChallengeOneOffIdx", Value::Int(-99));
        o
    };

    let mut list: Vec<Value> = Vec::new();
    let stat_ch = mk_ch("StatChallenge", 0, None);
    let one_off_0 = mk_ch("OneOff0", 2, None);
    let fyrestone_base = mk_ch("Fyrestone_FindChest", 1, None);
    let fyrestone_dlc = mk_ch("Fyrestone_FindChest", 1, Some(dlc_obj));
    list.push(Value::Object(None));
    list.push(Value::Object(Some(stat_ch)));
    list.push(Value::Object(Some(one_off_0)));
    // 19 normal level-object challenges (indices 0..=18), then DLC Fyrestone (index 19), then base Fyrestone (skipped),
    // then next normal (skips 20 -> gets 21!).
    let mut group_objs: Vec<ObjRef> = Vec::new();
    for i in 0..19 {
        let o = mk_ch(&format!("LvlObj_{i}"), 1, None);
        group_objs.push(o);
        list.push(Value::Object(Some(o)));
    }
    list.push(Value::Object(Some(fyrestone_dlc)));
    list.push(Value::Object(Some(fyrestone_base)));
    let after_skip_20 = mk_ch("LvlObj_After20", 1, None);
    list.push(Value::Object(Some(after_skip_20)));
    let one_off_1 = mk_ch("OneOff1", 2, None);
    list.push(Value::Object(Some(one_off_1)));
    // Fill up through group_idx == 127 (indices 22..=127 => 106 more entries), then add trailing entries past cap.
    let mut last_numbered = after_skip_20;
    for i in 22..=127 {
        let o = mk_ch(&format!("LvlObj_{i}"), 1, None);
        last_numbered = o;
        list.push(Value::Object(Some(o)));
    }
    let after_cap_one_off = mk_ch("OneOff_AfterCap", 2, None);
    let after_cap_lvl = mk_ch("LvlObj_AfterCap", 1, None);
    list.push(Value::Object(Some(after_cap_one_off)));
    list.push(Value::Object(Some(after_cap_lvl)));

    x.set(cl, "PlayerChallenges", Value::array(list));
    x.set(gd_export, "ChallengeList", Value::Object(Some(cl)));
    x.set(x.globals, "DefaultGlobalsDefinitionName", Value::Str("WillowGame.ToyFirstLoadGD".into()));

    let g = Some(x.globals);
    assert_eq!(x.call(GET_GLOBALS_DEFINITION, g, vec![]).unwrap(), Value::Object(Some(gd_export)));
    assert_eq!(required(&x.vm, x.globals, "TheGlobalsDefinition", "test").unwrap(), Value::Object(Some(gd_export)));

    let grp = |vm: &Vm, o: ObjRef| match required(vm, o, "LevelChallengeObjectGroupIdx", "t").unwrap() {
        Value::Byte(b) => b,
        v => panic!("{v:?}"),
    };
    let one = |vm: &Vm, o: ObjRef| match required(vm, o, "LevelChallengeOneOffIdx", "t").unwrap() {
        Value::Int(i) => i,
        v => panic!("{v:?}"),
    };
    assert_eq!(grp(&x.vm, stat_ch), 255, "ECT_Stat untouched");
    assert_eq!(one(&x.vm, stat_ch), -99);
    assert_eq!(one(&x.vm, one_off_0), 0);
    assert_eq!(one(&x.vm, one_off_1), 1);
    assert_eq!(grp(&x.vm, group_objs[0]), 0);
    assert_eq!(grp(&x.vm, group_objs[18]), 18);
    assert_eq!(grp(&x.vm, fyrestone_dlc), 19, "DLC Fyrestone_FindChest IS numbered");
    assert_eq!(grp(&x.vm, fyrestone_base), 255, "base-game Fyrestone_FindChest skipped");
    assert_eq!(grp(&x.vm, after_skip_20), 21, "index 20 skipped -> 21");
    assert_eq!(grp(&x.vm, last_numbered), 127, "127 is the final numbered index");
    assert_eq!(one(&x.vm, after_cap_one_off), -99, "loop halted after 127");
    assert_eq!(grp(&x.vm, after_cap_lvl), 255, "loop halted after 127");
}

/// NATIVE_INVENTORY_GLOBALS_AND_MATERIAL_INSTANCES_GAPS.md §2.3: `PopulationMaster.RemoveSpawnedActor` updates
/// `ActiveActorCost`, `ActorsRemovedWhileUnloaded`, `bIsDead`, `bShouldRemove`, and outermost deferred compaction,
/// and refuses live-opportunity callbacks write-free with `NotPorted`.
#[test]
fn population_master_remove_spawned_actor_accounting_compaction_and_callbacks() {
    let mut x = fx(ParityMode::Off);
    let master = make(&mut x.vm, "GearboxFramework.PopulationMaster");
    let actor_a = make(&mut x.vm, "Engine.Object");
    let actor_b = make(&mut x.vm, "Engine.Object");
    let factory = make(&mut x.vm, "Engine.Object");
    let opp_obj = make(&mut x.vm, "GearboxFramework.PopulationOpportunity");
    let aspect_obj = make(&mut x.vm, "Engine.Object");

    let m_cls = x.vm.space.heap.get(master).unwrap().class;
    let opp_prop = x.vm.space.prop(m_cls, "OpportunityList").unwrap();
    let PropKind::Array(inner) = &x.vm.space.classes.decl(opp_prop).unwrap().kind else { panic!() };
    let PropKind::Struct(tracker_ty) = **inner else { panic!() };
    let sa_ty = {
        let (_, k) = struct_scalar_field(&x.vm, tracker_ty, "SpawnedActors", "arr", |_| true, "t").unwrap();
        let PropKind::Array(i) = k else { panic!() };
        let PropKind::Struct(t) = *i else { panic!() };
        t
    };

    let set_sf = |vm: &Vm, v: &mut Value, ty: StructId, name: &str, fv: Value| {
        let (idx, _) = struct_scalar_field(vm, ty, name, "any", |_| true, "t").unwrap();
        v.struct_mut().unwrap().fields[idx] = fv;
    };
    let get_sf = |vm: &Vm, v: &Value, ty: StructId, name: &str| -> Value {
        let (idx, _) = struct_scalar_field(vm, ty, name, "any", |_| true, "t").unwrap();
        v.as_struct().unwrap().fields[idx].clone()
    };

    let mk_sa = |vm: &Vm, actor: Option<ObjRef>, cost: i32, cflags: i32, reuse: bool| -> Value {
        let mut v = vm.space.classes.zero_value(&PropKind::Struct(sa_ty));
        set_sf(vm, &mut v, sa_ty, "SpawnedActor", Value::Object(actor));
        set_sf(vm, &mut v, sa_ty, "SpawnCost", Value::Int(cost));
        set_sf(vm, &mut v, sa_ty, "CreationFlags", Value::Int(cflags));
        set_sf(vm, &mut v, sa_ty, "Reuse", Value::Bool(reuse));
        set_sf(vm, &mut v, sa_ty, "SpawnFactory", Value::Object(Some(factory)));
        v
    };

    let map_name = x.vm.space.names.intern("Sanctuary_P");
    let mut tracker = x.vm.space.classes.zero_value(&PropKind::Struct(tracker_ty));
    set_sf(&x.vm, &mut tracker, tracker_ty, "OpportunityOutermostName", Value::Name(map_name));
    set_sf(
        &x.vm,
        &mut tracker,
        tracker_ty,
        "SpawnedActors",
        Value::array(vec![mk_sa(&x.vm, Some(actor_a), 5, 42, true), mk_sa(&x.vm, Some(actor_b), 3, 7, false)]),
    );
    x.set(master, "ActiveActorCost", Value::Int(10));
    x.set(master, "OpportunityList", Value::array(vec![tracker]));

    let f = x.vm.find_function(REMOVE_SPAWNED_ACTOR[0]).unwrap();
    // 1. bKeepBody = true on actor_a (LoadedOpportunity == None): decrements cost 10 -> 5, sets bIsDead = true,
    // keeps entry in SpawnedActors, appends RemovedPopulationActor to ActorsRemovedWhileUnloaded.
    x.vm.call(f, Some(master), vec![Value::Object(Some(actor_a)), Value::Bool(true), Value::Bool(true)])
        .unwrap();
    assert_eq!(required(&x.vm, master, "ActiveActorCost", "t").unwrap(), Value::Int(5));
    let opps = match required(&x.vm, master, "OpportunityList", "t").unwrap() {
        Value::Array(a) => a,
        v => panic!("{v:?}"),
    };
    let sa_list = match get_sf(&x.vm, &opps[0], tracker_ty, "SpawnedActors") {
        Value::Array(a) => a,
        v => panic!("{v:?}"),
    };
    assert_eq!(sa_list.len(), 2, "bKeepBody=true keeps entry");
    assert_eq!(get_sf(&x.vm, &sa_list[0], sa_ty, "bIsDead"), Value::Bool(true));
    let rem_list = match get_sf(&x.vm, &opps[0], tracker_ty, "ActorsRemovedWhileUnloaded") {
        Value::Array(a) => a,
        v => panic!("{v:?}"),
    };
    assert_eq!(rem_list.len(), 1, "unloaded opportunity recorded RemovedPopulationActor");

    // 2. Second call on actor_a with bKeepBody = false: does NOT decrement cost again, compacts actor_a out!
    x.vm.call(f, Some(master), vec![Value::Object(Some(actor_a)), Value::Bool(false), Value::Bool(false)])
        .unwrap();
    assert_eq!(required(&x.vm, master, "ActiveActorCost", "t").unwrap(), Value::Int(5), "no double cost decrement");
    let opps = match required(&x.vm, master, "OpportunityList", "t").unwrap() {
        Value::Array(a) => a,
        v => panic!("{v:?}"),
    };
    let sa_list = match get_sf(&x.vm, &opps[0], tracker_ty, "SpawnedActors") {
        Value::Array(a) => a,
        v => panic!("{v:?}"),
    };
    assert_eq!(sa_list.len(), 1, "actor_a compacted out");
    assert_eq!(get_sf(&x.vm, &sa_list[0], sa_ty, "SpawnedActor"), Value::Object(Some(actor_b)));

    // 3. LoadedOpportunity with non-null Aspect + bActorDied = true refuses write-free with NotPorted!
    x.set(opp_obj, "Aspect", Value::Object(Some(aspect_obj)));
    let mut tracker_live = opps[0].clone();
    set_sf(&x.vm, &mut tracker_live, tracker_ty, "LoadedOpportunity", Value::Object(Some(opp_obj)));
    x.set(master, "OpportunityList", Value::array(vec![tracker_live]));
    let before = x.vm.space.heap.committed_writes();
    assert_eq!(
        missing(
            x.vm.call(f, Some(master), vec![Value::Object(Some(actor_b)), Value::Bool(false), Value::Bool(true)])
                .map(|r| r.ret)
        ),
        Missing::NotPorted
    );
    assert_eq!(x.vm.space.heap.committed_writes(), before, "OnActorDeath refusal is write-free");
    // Even with bActorDied = false, non-null LoadedOpportunity + non-None OpportunityOutermostName refuses NotPorted.
    assert_eq!(
        missing(
            x.vm.call(f, Some(master), vec![Value::Object(Some(actor_b)), Value::Bool(false), Value::Bool(false)])
                .map(|r| r.ret)
        ),
        Missing::NotPorted
    );
    assert_eq!(x.vm.space.heap.committed_writes(), before, "loaded opportunity hook refusal is write-free");
}

/// NATIVE_INVENTORY_GLOBALS_AND_MATERIAL_INSTANCES_GAPS.md §2.3: `WillowPopulationMaster.RemoveSpawnedActor` removes
/// the first matching vehicle from `VehicleSpawnStationSlots[0..2].PooledVehicles`, adjusts `PooledVehicleIndex`, and
/// syncs `WorldInfo.GRI.PlayerSpawnedVehicles[0..2]` + `bNetDirty` on `ROLE_Authority`.
#[test]
fn willow_population_master_remove_spawned_actor_syncs_vehicle_pool_and_gri() {
    use ow_object::layout::PropertyDecl;
    let mut x = fx(ParityMode::Off);
    let obj_cls = x.vm.space.classes.by_path("Engine.Object").unwrap();
    let o_kind = PropKind::Object { class: obj_cls };
    let d = |vm: &mut Vm, n: &str, k: PropKind| PropertyDecl::new(vm.space.names.intern(n), k);

    let pv_fields = vec![d(&mut x.vm, "SpawnedVehicle", o_kind.clone())];
    let pv_ty = x.vm.space.classes.define_struct("WillowGame.VehicleSpawnStationPooledVehicle", None, pv_fields).unwrap();
    let slot_fields = vec![
        d(&mut x.vm, "PooledVehicles", PropKind::Array(Box::new(PropKind::Struct(pv_ty)))),
        d(&mut x.vm, "PooledVehicleIndex", PropKind::Int),
    ];
    let slot_ty = x.vm.space.classes.define_struct("WillowGame.VehicleSpawnStationSlot", None, slot_fields).unwrap();
    let mut slots_decl = d(&mut x.vm, "VehicleSpawnStationSlots", PropKind::Struct(slot_ty));
    slots_decl.array_dim = 2;

    let wpm_cls = x.vm.find_class("WillowGame.WillowPopulationMaster").unwrap();
    let sub_wpm = x.vm.space.classes.define("Test.FullWillowPopMaster", Some(wpm_cls), vec![slots_decl]).unwrap();
    let mut psv_decl = d(&mut x.vm, "PlayerSpawnedVehicles", o_kind.clone());
    psv_decl.array_dim = 2;
    let gri_fields = vec![
        d(&mut x.vm, "Role", PropKind::Byte { enum_: None }),
        psv_decl,
        d(&mut x.vm, "bNetDirty", PropKind::Bool),
    ];
    let wgri_cls = x
        .vm
        .space
        .classes
        .define("WillowGame.WillowGameReplicationInfo", Some(obj_cls), gri_fields)
        .unwrap();
    let wi_fields = vec![d(&mut x.vm, "GRI", o_kind)];
    let wi_cls = x.vm.space.classes.define("Engine.WorldInfo", Some(obj_cls), wi_fields).unwrap();

    x.vm.add_service(ow_world::actors::Actors::new(obj_cls)).unwrap();
    let wi = x.vm.space.alloc(wi_cls, "WorldInfo", None, Origin::Runtime).unwrap();
    let gri = x.vm.space.alloc(wgri_cls, "WGRI", None, Origin::Runtime).unwrap();
    let veh0 = make(&mut x.vm, "Engine.Object");
    let veh1 = make(&mut x.vm, "Engine.Object");
    x.set(gri, "Role", Value::Byte(3)); // ROLE_Authority
    let p_psv = x.vm.space.prop(wgri_cls, "PlayerSpawnedVehicles").unwrap();
    x.vm.space.write(gri, PropAddr { prop: p_psv, index: 0 }, Value::Object(Some(veh1))).unwrap();
    x.set(wi, "GRI", Value::Object(Some(gri)));
    ow_world::actors::actors_of(&x.vm).unwrap().borrow_mut().place_world_info(wi).unwrap();

    let wpm = x.vm.space.alloc(sub_wpm, "WPM", None, Origin::Runtime).unwrap();
    let p_slots = x.vm.space.prop(sub_wpm, "VehicleSpawnStationSlots").unwrap();
    let slot0 = Value::structure(
        slot_ty,
        vec![
            Value::array(vec![
                Value::structure(pv_ty, vec![Value::Object(Some(veh0))]),
                Value::structure(pv_ty, vec![Value::Object(Some(veh1))]),
            ]),
            Value::Int(1), // points at veh1; removing veh0 (idx 0 < 1) decrements index 1 -> 0 (still veh1!)
        ],
    );
    x.vm.space.write(wpm, PropAddr { prop: p_slots, index: 0 }, slot0).unwrap();

    let f = x.vm.find_function(REMOVE_SPAWNED_ACTOR[1]).unwrap();
    // Removing veh0: index 1 -> 0, current vehicle is still veh1, so GRI.PlayerSpawnedVehicles[0] unchanged -> bNetDirty = false.
    // First, verify a live mutable borrow on Actors surfaces ServiceBorrowed("Actors") directly instead of skipping GRI sync.
    let actors_svc = ow_world::actors::actors_of(&x.vm).unwrap();
    {
        let _held = actors_svc.borrow_mut();
        let err = world_info_from_actors(&x.vm).unwrap_err();
        assert!(
            matches!(err, VmError::ServiceBorrowed("Actors")),
            "expected ServiceBorrowed(\"Actors\"), got {err:?}"
        );
    }
    assert_eq!(world_info_from_actors(&x.vm).unwrap(), Some(wi));
    x.vm.call(f, Some(wpm), vec![Value::Object(Some(veh0))]).unwrap();
    let s0 = x.vm.space.read(wpm, PropAddr { prop: p_slots, index: 0 }).unwrap();
    assert_eq!(s0.as_struct().unwrap().fields[1], Value::Int(0), "PooledVehicleIndex decremented 1 -> 0");
    assert_eq!(required(&x.vm, gri, "bNetDirty", "t").unwrap(), Value::Bool(false), "no GRI slot changed");

    // Removing veh1 (now at index 0 == PooledVehicleIndex): index -> -1, GRI.PlayerSpawnedVehicles[0] -> None, bNetDirty = true!
    x.vm.call(f, Some(wpm), vec![Value::Object(Some(veh1))]).unwrap();
    let s0 = x.vm.space.read(wpm, PropAddr { prop: p_slots, index: 0 }).unwrap();
    assert_eq!(s0.as_struct().unwrap().fields[1], Value::Int(-1), "PooledVehicleIndex reset to -1");
    assert_eq!(x.vm.space.read(gri, PropAddr { prop: p_psv, index: 0 }).unwrap(), &Value::Object(None));
    assert_eq!(required(&x.vm, gri, "bNetDirty", "t").unwrap(), Value::Bool(true), "GRI slot changed -> bNetDirty=true");
}

#[test]
fn declared_only_name_based_object_path_returns_script_error_not_panic() {
    let mut x = fx(ParityMode::Off);
    let ty = x.vm.space.classes.declare_struct("Test.DeclaredOnlyPath").unwrap();
    match build_name_based_object_path(&x.vm, ty, None, "t") {
        Err(VmError::Script { message, .. }) => assert!(message.contains("has no layout"), "{message}"),
        other => panic!("expected VmError::Script, got {other:?}"),
    }
}

#[test]
fn remove_spawned_actor_rejects_mismatched_or_truncated_structs_write_free() {
    use ow_object::layout::PropertyDecl;
    let mut x = fx(ParityMode::Off);
    let obj_cls = x.vm.space.classes.by_path("Engine.Object").unwrap();
    let o_kind = PropKind::Object { class: obj_cls };
    let d = |vm: &mut Vm, n: &str, k: PropKind| PropertyDecl::new(vm.space.names.intern(n), k);

    // 1. Mismatched / truncated VehicleSpawnStationSlot on WillowPopulationMaster.
    let pv_fields = vec![d(&mut x.vm, "SpawnedVehicle", o_kind.clone())];
    let pv_ty = x
        .vm
        .space
        .classes
        .define_struct("WillowGame.VehicleSpawnStationPooledVehicle", None, pv_fields)
        .unwrap();
    let slot_fields = vec![
        d(&mut x.vm, "PooledVehicles", PropKind::Array(Box::new(PropKind::Struct(pv_ty)))),
        d(&mut x.vm, "PooledVehicleIndex", PropKind::Int),
    ];
    let slot_ty = x
        .vm
        .space
        .classes
        .define_struct("WillowGame.VehicleSpawnStationSlot", None, slot_fields)
        .unwrap();
    let wrong_fields = vec![d(&mut x.vm, "X", PropKind::Int)];
    let wrong_ty = x
        .vm
        .space
        .classes
        .define_struct("Test.WrongSlot", None, wrong_fields)
        .unwrap();
    let mut slots_decl = d(&mut x.vm, "VehicleSpawnStationSlots", PropKind::Struct(slot_ty));
    slots_decl.array_dim = 2;
    let wpm_cls = x.vm.find_class("WillowGame.WillowPopulationMaster").unwrap();
    let sub_wpm = x.vm.space.classes.define("Test.BadSlotWPM", Some(wpm_cls), vec![slots_decl]).unwrap();
    let wpm = x.vm.space.alloc(sub_wpm, "BadWPM", None, Origin::Runtime).unwrap();
    let veh = make(&mut x.vm, "Engine.Object");
    let p_slots = x.vm.space.prop(sub_wpm, "VehicleSpawnStationSlots").unwrap();

    // Truncated slot: holds PooledVehicles at slot 0 (matches veh) but omits PooledVehicleIndex at slot 1!
    let slot_idx = x.vm.space.classes.resolve(sub_wpm, PropAddr { prop: p_slots, index: 0 }).unwrap();
    x.vm.space.heap.get_mut(wpm).unwrap().slots[slot_idx] = Value::structure(
        slot_ty,
        vec![Value::array(vec![Value::structure(pv_ty, vec![Value::Object(Some(veh))])])],
    );
    let f_wpm = x.vm.find_function(REMOVE_SPAWNED_ACTOR[1]).unwrap();
    let before = x.vm.space.heap.committed_writes();
    match x.vm.call(f_wpm, Some(wpm), vec![Value::Object(Some(veh))]) {
        Err(VmError::Script { message, .. }) => assert!(message.contains("PooledVehicleIndex"), "{message}"),
        other => panic!("expected VmError::Script for truncated slot, got {other:?}"),
    }
    assert_eq!(x.vm.space.heap.committed_writes(), before, "truncated slot error must be write-free");

    // Mismatched struct type in VehicleSpawnStationSlots[0].
    x.vm.space.heap.get_mut(wpm).unwrap().slots[slot_idx] = Value::structure(wrong_ty, vec![Value::Int(0)]);
    let before = x.vm.space.heap.committed_writes();
    match x.vm.call(f_wpm, Some(wpm), vec![Value::Object(Some(veh))]) {
        Err(VmError::Script { message, .. }) => assert!(message.contains("unexpected struct type"), "{message}"),
        other => panic!("expected VmError::Script for mismatched slot type, got {other:?}"),
    }
    assert_eq!(x.vm.space.heap.committed_writes(), before, "mismatched slot type error must be write-free");

    // 2. Truncated SpawnedActors entry inside OpportunityList (holds only up to SpawnedActor, missing later fields).
    let pm = make(&mut x.vm, "GearboxFramework.PopulationMaster");
    let pm_cls = x.vm.space.heap.get(pm).unwrap().class;
    let p_opp = x.vm.space.prop(pm_cls, "OpportunityList").unwrap();
    let PropKind::Array(inner) = &x.vm.space.classes.decl(p_opp).unwrap().kind else { panic!() };
    let PropKind::Struct(tr_ty) = **inner else { panic!() };
    let (sa_arr_idx, sa_ty) = {
        let (i, k) = struct_scalar_field(&x.vm, tr_ty, "SpawnedActors", "arr", |_| true, "t").unwrap();
        let PropKind::Array(inner_sa) = k else { panic!() };
        let PropKind::Struct(t) = *inner_sa else { panic!() };
        (i, t)
    };
    let (sa_actor_idx, _) = struct_scalar_field(&x.vm, sa_ty, "SpawnedActor", "obj", |_| true, "t").unwrap();
    let actor = make(&mut x.vm, "Engine.Object");
    let opp_slot = x.vm.space.classes.resolve(pm_cls, PropAddr::scalar(p_opp)).unwrap();

    // Build a truncated tracker containing only slots 0..=sa_arr_idx and a truncated entry containing only 0..=sa_actor_idx.
    let mut trunc_entry_fields = vec![Value::None; sa_actor_idx + 1];
    trunc_entry_fields[sa_actor_idx] = Value::Object(Some(actor));
    let trunc_entry = Value::structure(sa_ty, trunc_entry_fields);
    let mut trunc_tracker_fields = vec![Value::None; sa_arr_idx + 1];
    trunc_tracker_fields[sa_arr_idx] = Value::array(vec![trunc_entry]);
    let trunc_tracker = Value::structure(tr_ty, trunc_tracker_fields);
    x.vm.space.heap.get_mut(pm).unwrap().slots[opp_slot] = Value::array(vec![trunc_tracker]);

    let f_pm = x.vm.find_function(REMOVE_SPAWNED_ACTOR[0]).unwrap();
    let before = x.vm.space.heap.committed_writes();
    match x.vm.call(f_pm, Some(pm), vec![Value::Object(Some(actor))]) {
        Err(VmError::Script { message, .. }) => assert!(message.contains("field missing") || message.contains("is not"), "{message}"),
        other => panic!("expected VmError::Script for truncated tracker/entry, got {other:?}"),
    }
    assert_eq!(x.vm.space.heap.committed_writes(), before, "truncated tracker error must be write-free");

    // Mismatched struct type inside OpportunityList.
    x.vm.space.heap.get_mut(pm).unwrap().slots[opp_slot] = Value::array(vec![Value::structure(wrong_ty, vec![Value::Int(0)])]);
    let before = x.vm.space.heap.committed_writes();
    match x.vm.call(f_pm, Some(pm), vec![Value::Object(Some(actor))]) {
        Err(VmError::Script { message, .. }) => assert!(message.contains("unexpected struct type"), "{message}"),
        other => panic!("expected VmError::Script for mismatched tracker type, got {other:?}"),
    }
    assert_eq!(x.vm.space.heap.committed_writes(), before, "mismatched tracker error must be write-free");
}

#[test]
fn willow_population_master_remove_spawned_actor_without_actors_service_succeeds() {
    use ow_object::layout::PropertyDecl;
    let mut x = fx(ParityMode::Off);
    assert!(x.vm.service::<ow_world::actors::Actors>().is_none());
    let obj_cls = x.vm.space.classes.by_path("Engine.Object").unwrap();
    let o_kind = PropKind::Object { class: obj_cls };
    let d = |vm: &mut Vm, n: &str, k: PropKind| PropertyDecl::new(vm.space.names.intern(n), k);

    let pv_fields = vec![d(&mut x.vm, "SpawnedVehicle", o_kind)];
    let pv_ty = x
        .vm
        .space
        .classes
        .define_struct("WillowGame.VehicleSpawnStationPooledVehicle", None, pv_fields)
        .unwrap();
    let slot_fields = vec![
        d(&mut x.vm, "PooledVehicles", PropKind::Array(Box::new(PropKind::Struct(pv_ty)))),
        d(&mut x.vm, "PooledVehicleIndex", PropKind::Int),
    ];
    let slot_ty = x
        .vm
        .space
        .classes
        .define_struct("WillowGame.VehicleSpawnStationSlot", None, slot_fields)
        .unwrap();
    let mut slots_decl = d(&mut x.vm, "VehicleSpawnStationSlots", PropKind::Struct(slot_ty));
    slots_decl.array_dim = 2;
    let wpm_cls = x.vm.find_class("WillowGame.WillowPopulationMaster").unwrap();
    let sub_wpm = x.vm.space.classes.define("Test.NoActorsWPM", Some(wpm_cls), vec![slots_decl]).unwrap();
    let wpm = x.vm.space.alloc(sub_wpm, "WPM", None, Origin::Runtime).unwrap();
    let veh = make(&mut x.vm, "Engine.Object");
    let p_slots = x.vm.space.prop(sub_wpm, "VehicleSpawnStationSlots").unwrap();
    let slot0 = Value::structure(
        slot_ty,
        vec![
            Value::array(vec![Value::structure(pv_ty, vec![Value::Object(Some(veh))])]),
            Value::Int(0),
        ],
    );
    x.vm.space.write(wpm, PropAddr { prop: p_slots, index: 0 }, slot0).unwrap();

    let f = x.vm.find_function(REMOVE_SPAWNED_ACTOR[1]).unwrap();
    x.vm.call(f, Some(wpm), vec![Value::Object(Some(veh))]).unwrap();
    let s0 = x.vm.space.read(wpm, PropAddr { prop: p_slots, index: 0 }).unwrap();
    assert_eq!(s0.as_struct().unwrap().fields[1], Value::Int(-1));
}

#[test]
fn get_globals_definition_overwrites_slotless_non_globals_definition_via_first_load() {
    let mut x = fx(ParityMode::Off);
    // Store an unready/slotless GearboxGlobalsDefinition (NOT a WillowGame.GlobalsDefinition) in TheGlobalsDefinition
    // with an empty DefaultGlobalsDefinitionName: §2.2 step 1 must enter the first-load branch and overwrite it with
    // None rather than failing `lazy_definition()`.
    let gbx_cls = x.vm.find_class(GEARBOX_GLOBALS_DEFINITION).unwrap();
    let slotless_non_gd = x
        .vm
        .space
        .alloc_stand_in(gbx_cls, "SlotlessNonGD", Origin::Default { class: gbx_cls })
        .unwrap();
    let p_def = x.vm.space.prop(x.vm.space.heap.get(x.globals).unwrap().class, "TheGlobalsDefinition").unwrap();
    let p_name = x
        .vm
        .space
        .prop(x.vm.space.heap.get(x.globals).unwrap().class, "DefaultGlobalsDefinitionName")
        .unwrap();
    x.vm.space.write(x.globals, PropAddr::scalar(p_def), Value::Object(Some(slotless_non_gd))).unwrap();
    x.vm.space.write(x.globals, PropAddr::scalar(p_name), Value::Str(String::new().into())).unwrap();

    let f = x.vm.find_function(GET_GLOBALS_DEFINITION).unwrap();
    assert_eq!(x.vm.call(f, Some(x.globals), vec![]).unwrap().ret, Value::Object(None));
    assert_eq!(x.vm.space.read(x.globals, PropAddr::scalar(p_def)).unwrap(), &Value::Object(None));
}

#[test]
fn willow_population_master_skips_slotless_non_wgri_worldinfo_gri() {
    use ow_object::layout::PropertyDecl;
    let mut x = fx(ParityMode::Off);
    let obj_cls = x.vm.space.classes.by_path("Engine.Object").unwrap();
    let o_kind = PropKind::Object { class: obj_cls };
    let d = |vm: &mut Vm, n: &str, k: PropKind| PropertyDecl::new(vm.space.names.intern(n), k);

    // Install WorldInfo whose GRI is a slotless non-WillowGameReplicationInfo object (never dereferenced).
    let wi_fields = vec![d(&mut x.vm, "GRI", o_kind.clone())];
    let wi_cls = x
        .vm
        .space
        .classes
        .define("Test.SlotlessGriWorldInfo", Some(obj_cls), wi_fields)
        .unwrap();
    let other_fields = vec![d(&mut x.vm, "Role", PropKind::Byte { enum_: None })];
    let non_wgri_cls = x
        .vm
        .space
        .classes
        .define("Test.OtherGRI", Some(obj_cls), other_fields)
        .unwrap();
    let slotless_gri = x
        .vm
        .space
        .alloc_stand_in(non_wgri_cls, "SlotlessOtherGRI", Origin::Default { class: non_wgri_cls })
        .unwrap();
    let wi = x.vm.space.alloc(wi_cls, "WI", None, Origin::Runtime).unwrap();
    let p_gri = x.vm.space.prop(wi_cls, "GRI").unwrap();
    x.vm.space.write(wi, PropAddr::scalar(p_gri), Value::Object(Some(slotless_gri))).unwrap();
    let mut actors = ow_world::actors::Actors::new(obj_cls);
    actors.place_world_info(wi).unwrap();
    x.vm.add_service(actors).unwrap();

    let pv_fields = vec![d(&mut x.vm, "SpawnedVehicle", o_kind)];
    let pv_ty = x
        .vm
        .space
        .classes
        .define_struct("WillowGame.VehicleSpawnStationPooledVehicle", None, pv_fields)
        .unwrap();
    let slot_fields = vec![
        d(&mut x.vm, "PooledVehicles", PropKind::Array(Box::new(PropKind::Struct(pv_ty)))),
        d(&mut x.vm, "PooledVehicleIndex", PropKind::Int),
    ];
    let slot_ty = x
        .vm
        .space
        .classes
        .define_struct("WillowGame.VehicleSpawnStationSlot", None, slot_fields)
        .unwrap();
    let mut slots_decl = d(&mut x.vm, "VehicleSpawnStationSlots", PropKind::Struct(slot_ty));
    slots_decl.array_dim = 2;
    let wpm_cls = x.vm.find_class("WillowGame.WillowPopulationMaster").unwrap();
    let sub_wpm = x.vm.space.classes.define("Test.NonWgriWPM", Some(wpm_cls), vec![slots_decl]).unwrap();
    let wpm = x.vm.space.alloc(sub_wpm, "WPM", None, Origin::Runtime).unwrap();
    let veh = make(&mut x.vm, "Engine.Object");
    let p_slots = x.vm.space.prop(sub_wpm, "VehicleSpawnStationSlots").unwrap();
    let slot0 = Value::structure(
        slot_ty,
        vec![
            Value::array(vec![Value::structure(pv_ty, vec![Value::Object(Some(veh))])]),
            Value::Int(0),
        ],
    );
    x.vm.space.write(wpm, PropAddr { prop: p_slots, index: 0 }, slot0).unwrap();

    let f = x.vm.find_function(REMOVE_SPAWNED_ACTOR[1]).unwrap();
    x.vm.call(f, Some(wpm), vec![Value::Object(Some(veh))]).unwrap();
    let s0 = x.vm.space.read(wpm, PropAddr { prop: p_slots, index: 0 }).unwrap();
    assert_eq!(s0.as_struct().unwrap().fields[1], Value::Int(-1));
}

#[test]
fn off_skipped_globals_properties_and_undefined_stub_refuse_cleanly() {
    use ow_package::testkit::Export;
    use ow_package::testkit::reflect::Declarations;

    // 1. Direct and inherited skipped-decode tags on TheGlobalsDefinition refuse with typed NotRead,
    // while a clean whole-slot child override succeeds.
    let dir = std::env::temp_dir().join(format!(
        "ow-inventory-globals-skipped-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let gearbox_pkg = {
        let mut d = Declarations::new(&["Object", "Int"]);
        let object = d.cls("Object", 0);
        let gdef = d.cls("GearboxGlobalsDefinition", object);
        let gglobals = d.cls("GearboxGlobals", object);
        d.prop("Object", gglobals, "TheGlobalsDefinition", gdef);
        d.p.build()
    };
    let willow_pkg = {
        let mut d = Declarations::new(&["Object", "Int", "Str"]);
        let gf = d.p.add_import("Core", "Package", 0, "GearboxFramework");
        let gdef = d.p.add_import("Core", "Class", gf, "GearboxGlobalsDefinition");
        let gglobals = d.p.add_import("Core", "Class", gf, "GearboxGlobals");
        let wdef = d.cls("GlobalsDefinition", gdef);
        d.prop("Int", wdef, "Marker", 0);
        let wglobals = d.cls("WillowGlobals", gglobals);
        d.prop("Str", wglobals, "DefaultGlobalsDefinitionName", 0);

        let def_body = {
            let mut b = 0i32.to_le_bytes().to_vec();
            b.extend_from_slice(&d.none);
            b
        };
        let def_id = d.p.add_export(wdef, "LiveGlobalsDef", def_body);

        // CDO with skipped-decode tag on TheGlobalsDefinition (IntProperty vs ObjectProperty).
        let mut bad_cdo = 0i32.to_le_bytes().to_vec();
        bad_cdo.extend_from_slice(&d.p.tag("TheGlobalsDefinition", "IntProperty", &1i32.to_le_bytes()));
        bad_cdo.extend_from_slice(&d.none);
        let bad_cdo_id = d.p.add_export(wglobals, "Default__WillowGlobals", bad_cdo);

        // Child inheriting bad_cdo without overriding TheGlobalsDefinition.
        let mut inh_body = 0i32.to_le_bytes().to_vec();
        inh_body.extend_from_slice(&d.none);
        let mut inh_exp = Export::new(wglobals, "Globals_Inherited", inh_body);
        inh_exp.archetype = bad_cdo_id;
        d.p.add_export_with(inh_exp);

        // Child inheriting bad_cdo with a clean whole-slot ObjectProperty override on TheGlobalsDefinition.
        let mut clean_body = 0i32.to_le_bytes().to_vec();
        clean_body.extend_from_slice(&d.p.tag("TheGlobalsDefinition", "ObjectProperty", &def_id.to_le_bytes()));
        clean_body.extend_from_slice(&d.none);
        let mut clean_exp = Export::new(wglobals, "Globals_CleanOverride", clean_body);
        clean_exp.archetype = bad_cdo_id;
        d.p.add_export_with(clean_exp);

        d.p.build()
    };
    let defs = DefStore::from_synthetic(
        &dir,
        &[
            ("GearboxFramework.upk", gearbox_pkg.as_slice()),
            ("WillowGame.upk", willow_pkg.as_slice()),
        ],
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
    let _ = vm.find_class(GEARBOX_GLOBALS_DEFINITION).unwrap();
    let _ = vm.find_class(GLOBALS_DEFINITION_CLASS).unwrap();
    let cdo = vm
        .defs
        .find(&mut vm.space, &ObjectPath::parse("WillowGame.Default__WillowGlobals").unwrap())
        .unwrap()
        .unwrap();
    let inh = vm
        .defs
        .find(&mut vm.space, &ObjectPath::parse("WillowGame.Globals_Inherited").unwrap())
        .unwrap()
        .unwrap();
    let clean = vm
        .defs
        .find(&mut vm.space, &ObjectPath::parse("WillowGame.Globals_CleanOverride").unwrap())
        .unwrap()
        .unwrap();
    let live_def = vm
        .defs
        .find(&mut vm.space, &ObjectPath::parse("WillowGame.LiveGlobalsDef").unwrap())
        .unwrap()
        .unwrap();
    let _ = vm.defs.ensure_loaded(&mut vm.space, live_def).unwrap();

    let err_cdo = globals_definition(&mut vm, cdo, "test").unwrap_err();
    assert!(matches!(&err_cdo, VmError::NotYet(n) if n.missing == Missing::NotRead), "{err_cdo:?}");
    let err_inh = globals_definition(&mut vm, inh, "test").unwrap_err();
    assert!(matches!(&err_inh, VmError::NotYet(n) if n.missing == Missing::NotRead), "{err_inh:?}");
    assert_eq!(globals_definition(&mut vm, clean, "test").unwrap(), live_def);

    // 2. A slotless stand-in GlobalsDefinition is rejected as unready (NotPorted) rather than returned.
    let gd_cls = vm.find_class(GLOBALS_DEFINITION_CLASS).unwrap();
    let cold_gd = vm
        .space
        .alloc_stand_in(gd_cls, "ColdGD_0", Origin::Default { class: gd_cls })
        .unwrap();
    assert!(is_unready(&vm, cold_gd));
    let p_gd = vm.space.prop(vm.space.heap.get(clean).unwrap().class, "TheGlobalsDefinition").unwrap();
    vm.space.write(clean, PropAddr::scalar(p_gd), Value::Object(Some(cold_gd))).unwrap();
    let err_cold = globals_definition(&mut vm, clean, "test").unwrap_err();
    assert!(matches!(&err_cold, VmError::NotYet(n) if n.missing == Missing::NotPorted), "{err_cold:?}");

    drop(vm);
    let _ = std::fs::remove_dir_all(&dir);
}
