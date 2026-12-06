//! `balance_refresh` on invented classes and structs (AGENTS.md rule 9: invented values; the class, struct and field
//! names are the packages'), with a small invented package for unloaded handles. AI-assisted (Claude Code).

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};

use ow_attr::AttributeSystem;
use ow_core::ParityMode;
use ow_core::notyet::Missing;
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{ClassId, ObjRef, PropAddr, StructId};
use ow_object::layout::{PropKind, PropertyDecl};
use ow_object::value::Value;
use ow_package::testkit::script::ScriptToy;
use ow_vm::api::Vm;
use ow_vm::error::VmError;

use super::*;

static NEXT: AtomicU32 = AtomicU32::new(0);

struct Env {
    vm: Vm,
    dir: PathBuf,
    controller: ClassId,
    sub: ClassId,
    mission: ClassId,
    expansion: ClassId,
    globals: ClassId,
    balance: ClassId,
    region: ClassId,
    stage: StructId,
    playthrough: StructId,
    by_region: StructId,
    adjustment: StructId,
}

impl Drop for Env {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn decl(vm: &mut Vm, name: &str, kind: PropKind) -> PropertyDecl {
    PropertyDecl::new(vm.space.names.intern(name), kind)
}

/// `Core.upk` (the object class), `ToyLazy.upk` (a holder class with two object fields) and `GD_ToyBalance.upk` (a
/// holder naming two exports the store keeps unloaded: `Balance_Lazy` and `M_Lazy`).
fn packages() -> Vec<(&'static str, Vec<u8>)> {
    let core = {
        let mut t = ScriptToy::new(&[]);
        t.class("Object", 0);
        t.build()
    };
    let lazy = {
        let mut t = ScriptToy::with_imports(&["Class", "ObjectProperty"]);
        let core = t.p.add_import("Core", "Package", 0, "Core");
        let object = t.p.add_import("Core", "Class", core, "Object");
        t.class("ToyThing", object);
        let holder = t.class("ToyHolder", object);
        t.prop("Object", holder, "Balance", 0, object);
        t.prop("Object", holder, "Mission", 0, object);
        t.build()
    };
    let gd = {
        let mut t = ScriptToy::with_imports(&["Class"]);
        let package = t.p.add_import("Core", "Package", 0, "ToyLazy");
        let thing = t.p.add_import("Core", "Class", package, "ToyThing");
        let holder = t.p.add_import("Core", "Class", package, "ToyHolder");
        let mut empty = ow_package::testkit::ints(&[0]);
        empty.extend_from_slice(&t.none);
        let b = t.p.add_export(thing, "Balance_Lazy", empty.clone());
        let m = t.p.add_export(thing, "M_Lazy", empty);
        let mut payload = ow_package::testkit::ints(&[0]);
        payload.extend(t.p.object_tag("Balance", b));
        payload.extend(t.p.object_tag("Mission", m));
        payload.extend_from_slice(&t.none);
        t.p.add_export(holder, "Holder", payload);
        t.build()
    };
    vec![("Core.upk", core), ("ToyLazy.upk", lazy), ("GD_ToyBalance.upk", gd)]
}

fn env() -> Env {
    let dir = std::env::temp_dir().join(format!("ow-mission-balance-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
    let _ = std::fs::remove_dir_all(&dir);
    let files = packages();
    let borrowed: Vec<(&str, &[u8])> = files.iter().map(|(n, b)| (*n, b.as_slice())).collect();
    let defs = DefStore::from_synthetic(&dir, &borrowed, IdentityPolicy::FirstInScanOrder, ParityMode::Off).expect("store");
    let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), ParityMode::Off);
    let object = vm.find_class("Core.Object").unwrap();
    let o = PropKind::Object { class: object };
    let objects = PropKind::Array(Box::new(o.clone()));
    let props = vec![decl(&mut vm, "RegionDef", o.clone()), decl(&mut vm, "GameStage", PropKind::Int), decl(&mut vm, "PlaythroughIdx", PropKind::Int)];
    let stage = vm.space.classes.define_struct("WillowGame.PlayerSaveGame.RegionGameStageData", None, props).unwrap();
    let props = vec![decl(&mut vm, "RegionGameStages", PropKind::Array(Box::new(PropKind::Struct(stage))))];
    let controller = vm.space.classes.define(CONTROLLER_CLASS, Some(object), props).unwrap();
    let sub = vm.space.classes.define("WillowGame.ToySubPlayerController", Some(controller), Vec::new()).unwrap();
    let props = vec![decl(&mut vm, "PlayThroughNumber", PropKind::Int), decl(&mut vm, "BalanceDefinitions", objects)];
    let playthrough = vm.space.classes.define_struct("WillowGame.GlobalsDefinition.PlayThroughData", None, props).unwrap();
    let table = || PropKind::Array(Box::new(PropKind::Struct(playthrough)));
    let props = vec![decl(&mut vm, "RegionBalanceData", table())];
    let expansion = vm.space.classes.define("WillowGame.DownloadableExpansionDefinition", Some(object), props).unwrap();
    let props = vec![decl(&mut vm, "RegionBalanceData", table())];
    let globals = vm.space.classes.define("WillowGame.GlobalsDefinition", Some(object), props).unwrap();
    let props = vec![decl(&mut vm, "DlcExpansion", o.clone())];
    let mission = vm.space.classes.define(MISSION_CLASS, Some(object), props).unwrap();
    let region = vm.space.classes.define("WillowGame.RegionDefinition", Some(object), Vec::new()).unwrap();
    let props = vec![decl(&mut vm, "Mission", o.clone())];
    let adjustment = vm.space.classes.define_struct("WillowGame.GameBalanceDefinition.MissionStateBalanceAdjustment", None, props).unwrap();
    let props = vec![decl(&mut vm, "Region", o), decl(&mut vm, "MissionOverrides", PropKind::Array(Box::new(PropKind::Struct(adjustment))))];
    let by_region = vm.space.classes.define_struct("WillowGame.GameBalanceDefinition.RegionBalanceData", None, props).unwrap();
    let props = vec![decl(&mut vm, "BalanceByRegion", PropKind::Array(Box::new(PropKind::Struct(by_region))))];
    let balance = vm.space.classes.define("WillowGame.GameBalanceDefinition", Some(object), props).unwrap();
    Env { vm, dir, controller, sub, mission, expansion, globals, balance, region, stage, playthrough, by_region, adjustment }
}

fn make(e: &mut Env, class: ClassId, name: &str) -> ObjRef {
    e.vm.space.alloc(class, name, None, Origin::Runtime).unwrap()
}

fn put(e: &mut Env, o: ObjRef, name: &str, v: Value) {
    let class = e.vm.space.heap.get(o).unwrap().class;
    let p = e.vm.space.prop(class, name).unwrap();
    e.vm.space.write(o, PropAddr::scalar(p), v).unwrap();
}

fn get(e: &Env, o: ObjRef, name: &str) -> Value {
    let class = e.vm.space.heap.get(o).unwrap().class;
    let p = e.vm.space.prop(class, name).unwrap();
    e.vm.space.read(o, PropAddr::scalar(p)).unwrap().clone()
}

fn strukt(e: &Env, s: StructId, fields: Vec<(&str, Value)>) -> Value {
    let mut v = e.vm.space.classes.struct_defaults(s).unwrap();
    for (n, x) in fields {
        let id = e.vm.space.names.find(n).unwrap();
        let (i, _) = e.vm.space.classes.struct_layout(s).unwrap().field(id).unwrap();
        v.struct_mut().unwrap().fields[i as usize] = x;
    }
    v
}

/// A balance definition with one region record per `(region, missions named by its overrides)`.
fn balance(e: &mut Env, name: &str, regions: &[(ObjRef, &[ObjRef])]) -> ObjRef {
    let records: Vec<Value> = regions
        .iter()
        .map(|&(r, ms)| {
            let overrides = ms.iter().map(|&m| strukt(e, e.adjustment, vec![("Mission", Value::Object(Some(m)))])).collect();
            strukt(e, e.by_region, vec![("Region", Value::Object(Some(r))), ("MissionOverrides", Value::array(overrides))])
        })
        .collect();
    let b = make(e, e.balance, name);
    put(e, b, "BalanceByRegion", Value::array(records));
    b
}

/// `owner`'s `RegionBalanceData`: one entry per balance-definition list, with `PlayThroughNumber` `number`.
fn table(e: &mut Env, owner: ObjRef, entries: &[(i32, &[Option<ObjRef>])]) {
    let v: Vec<Value> = entries
        .iter()
        .map(|&(n, bs)| {
            let list = bs.iter().map(|&b| Value::Object(b)).collect();
            strukt(e, e.playthrough, vec![("PlayThroughNumber", Value::Int(n)), ("BalanceDefinitions", Value::array(list))])
        })
        .collect();
    put(e, owner, "RegionBalanceData", Value::array(v));
}

/// A controller whose `RegionGameStages` holds `(region, stage, playthrough)` records.
fn controller(e: &mut Env, records: &[(ObjRef, i32, i32)]) -> ObjRef {
    let v: Vec<Value> = records
        .iter()
        .map(|&(r, s, p)| {
            strukt(e, e.stage, vec![("RegionDef", Value::Object(Some(r))), ("GameStage", Value::Int(s)), ("PlaythroughIdx", Value::Int(p))])
        })
        .collect();
    let c = make(e, e.controller, "PC");
    put(e, c, "RegionGameStages", Value::array(v));
    c
}

/// The `(region, stage)` pairs of a `RegionGameStages` value.
fn stages(_e: &Env, v: &Value) -> Vec<(ObjRef, i32)> {
    v.elements()
        .unwrap()
        .iter()
        .map(|r| {
            let s = r.as_struct().unwrap();
            let Value::Object(Some(region)) = s.fields[0] else { panic!() };
            let Value::Int(stage) = s.fields[1] else { panic!() };
            (region, stage)
        })
        .collect()
}

struct World {
    pc: ObjRef,
    mission: ObjRef,
    other: ObjRef,
    definition: ObjRef,
    zone: ObjRef,
    elsewhere: ObjRef,
}

/// The slice's shape: a globals definition whose playthrough entry 0 names one balance definition with two regions;
/// `zone`'s overrides name `other` (not the mission), `elsewhere`'s name nobody.
fn world(e: &mut Env) -> World {
    let mission = make(e, e.mission, "M_Fire");
    let other = make(e, e.mission, "M_Other");
    let (zone, elsewhere) = (make(e, e.region, "Zone"), make(e, e.region, "Elsewhere"));
    let b = balance(e, "Balance_P1", &[(zone, &[other]), (elsewhere, &[])]);
    let definition = make(e, e.globals, "Globals");
    table(e, definition, &[(1, &[Some(b)])]);
    let pc = controller(e, &[(zone, 7, 0), (elsewhere, 3, 0)]);
    World { pc, mission, other, definition, zone, elsewhere }
}

/// The slice's case (note section 4): no override names the mission, so false and no write.
#[test]
fn no_override_naming_the_mission_is_false_with_no_write() {
    let mut e = env();
    let w = world(&mut e);
    let out = plan(&e.vm, w.pc, &Value::Object(Some(w.mission)), Some(w.definition), 0).unwrap();
    assert_eq!(out, Outcome { matched: false, stages: None });
}

/// A matching override: true, and the first record of its region for the current playthrough is removed; a record of
/// that region for another playthrough is passed over; other regions are kept.
#[test]
fn a_matching_override_removes_the_regions_record_for_the_playthrough() {
    let mut e = env();
    let w = world(&mut e);
    let pc = controller(&mut e, &[(w.zone, 9, 1), (w.zone, 7, 0), (w.elsewhere, 3, 0), (w.zone, 5, 0)]);
    let out = plan(&e.vm, pc, &Value::Object(Some(w.other)), Some(w.definition), 0).unwrap();
    assert!(out.matched);
    assert_eq!(stages(&e, out.stages.as_ref().unwrap()), vec![(w.zone, 9), (w.elsewhere, 3), (w.zone, 5)]);
    // No record of the region for the playthrough: true, nothing to write.
    let pc = controller(&mut e, &[(w.zone, 9, 1)]);
    assert_eq!(plan(&e.vm, pc, &Value::Object(Some(w.other)), Some(w.definition), 0).unwrap(), Outcome { matched: true, stages: None });
}

/// One reset per matching override, duplicates included (the hub's heads-up on #559): two overrides naming the mission
/// in the same region remove two records, each against the array the first left.
#[test]
fn every_matching_override_resets_once() {
    let mut e = env();
    let w = world(&mut e);
    let b = balance(&mut e, "Balance_Dup", &[(w.zone, &[w.mission, w.mission])]);
    table(&mut e, w.definition, &[(1, &[Some(b)])]);
    let pc = controller(&mut e, &[(w.zone, 7, 0), (w.zone, 5, 0), (w.zone, 4, 0)]);
    let out = plan(&e.vm, pc, &Value::Object(Some(w.mission)), Some(w.definition), 0).unwrap();
    assert_eq!(stages(&e, out.stages.as_ref().unwrap()), vec![(w.zone, 4)]);
}

/// The table: the expansion's when the mission names one; the entry by position, `PlayThroughNumber` not compared; an
/// index past the table is false, with no clamp to the last entry.
#[test]
fn the_table_and_its_entry_by_position() {
    let mut e = env();
    let w = world(&mut e);
    let b = balance(&mut e, "Balance_Dlc", &[(w.zone, &[w.mission])]);
    let xc = e.expansion;
    let x = make(&mut e, xc, "Dlc");
    table(&mut e, x, &[(42, &[Some(b)])]);
    put(&mut e, w.mission, "DlcExpansion", Value::Object(Some(x)));
    let out = plan(&e.vm, w.pc, &Value::Object(Some(w.mission)), Some(w.definition), 0).unwrap();
    assert!(out.matched, "the expansion's table, its entry 0 whatever its PlayThroughNumber");
    assert_eq!(stages(&e, out.stages.as_ref().unwrap()), vec![(w.elsewhere, 3)]);
    assert_eq!(plan(&e.vm, w.pc, &Value::Object(Some(w.mission)), Some(w.definition), 1).unwrap(), Outcome { matched: false, stages: None });
}

/// The refusals and the plain answers of the preflight.
#[test]
fn the_preflight_checks() {
    let mut e = env();
    let w = world(&mut e);
    let m = Value::Object(Some(w.mission));
    // The receiver: WillowPlayerController subclasses inherit the exact same playthrough getter (section 2.1).
    assert!(matches!(plan(&e.vm, w.mission, &m, Some(w.definition), 0), Err(VmError::Script { .. })));
    let sub = e.sub;
    let s = make(&mut e, sub, "SubPC");
    let st_rec = strukt(&e, e.stage, vec![("RegionDef", Value::Object(Some(w.zone))), ("PlaythroughIdx", Value::Int(0))]);
    put(&mut e, s, "RegionGameStages", Value::array(vec![st_rec]));
    let out_sub = plan(&e.vm, s, &Value::Object(Some(w.other)), Some(w.definition), 0).unwrap();
    assert!(out_sub.matched, "subclass controller runs the exact same refresh rule");
    assert_eq!(stages(&e, out_sub.stages.as_ref().unwrap()), vec![]);
    // Negative playthrough index triggers native fatal dynamic-array bounds check -> VmError::Script (section 2.2).
    match plan(&e.vm, w.pc, &m, Some(w.definition), -1).unwrap_err() {
        VmError::Script { message, .. } => assert!(message.contains(NEGATIVE), "{message}"),
        other => panic!("{other:?}"),
    }
    // The mission.
    assert!(matches!(plan(&e.vm, w.pc, &Value::Object(None), Some(w.definition), 0), Err(VmError::Script { .. })));
    assert!(matches!(plan(&e.vm, w.pc, &Value::Object(Some(w.zone)), Some(w.definition), 0), Err(VmError::Script { .. })));
    assert!(matches!(plan(&e.vm, w.pc, &Value::Int(1), Some(w.definition), 0), Err(VmError::Script { .. })));
    // No globals definition: false.
    assert_eq!(plan(&e.vm, w.pc, &m, None, 0).unwrap(), Outcome { matched: false, stages: None });
    // A None BalanceDefinitions entry.
    table(&mut e, w.definition, &[(1, &[None])]);
    assert!(matches!(plan(&e.vm, w.pc, &m, Some(w.definition), 0), Err(VmError::Script { .. })));
    // A RegionGameStages record of another shape, reached by a reset.
    let b = balance(&mut e, "Balance_M", &[(w.zone, &[w.mission])]);
    table(&mut e, w.definition, &[(1, &[Some(b)])]);
    let bad = strukt(&e, e.adjustment, vec![("Mission", Value::Object(None))]);
    let pc = e.controller;
    let pc = make(&mut e, pc, "BadPC");
    let class = e.vm.space.heap.get(pc).unwrap().class;
    let p = e.vm.space.prop(class, "RegionGameStages").unwrap();
    *e.vm.space.slot_mut(pc, PropAddr::scalar(p)).unwrap() = Value::array(vec![bad]);
    assert!(matches!(plan(&e.vm, pc, &m, Some(w.definition), 0), Err(VmError::Script { .. })));
    let _ = get(&e, w.pc, "RegionGameStages");
}

/// An unloaded balance definition is the named `LayerAbsent` and nothing is loaded; an override naming an unloaded
/// mission handle is compared by identity and never resolved.
#[test]
fn unloaded_handles_load_nothing() {
    let mut e = env();
    let w = world(&mut e);
    let path = ow_core::ObjectPath::parse("GD_ToyBalance.Holder").unwrap();
    let holder = e.vm.defs.find(&mut e.vm.space, &path).unwrap().unwrap();
    let Value::Object(Some(lazy_balance)) = get(&e, holder, "Balance") else { panic!() };
    let Value::Object(Some(lazy_mission)) = get(&e, holder, "Mission") else { panic!() };
    assert!(e.vm.defs.is_unloaded(&e.vm.space, lazy_balance) && e.vm.defs.is_unloaded(&e.vm.space, lazy_mission));
    // An override naming the unloaded mission, beside one naming the completed mission.
    let b = balance(&mut e, "Balance_L", &[(w.zone, &[lazy_mission]), (w.elsewhere, &[w.mission])]);
    table(&mut e, w.definition, &[(1, &[Some(b)])]);
    let heap = format!("{:?}", e.vm.space.heap);
    let out = plan(&e.vm, w.pc, &Value::Object(Some(w.mission)), Some(w.definition), 0).unwrap();
    assert_eq!(stages(&e, out.stages.as_ref().unwrap()), vec![(w.zone, 7)], "only the identity match resets");
    assert!(e.vm.defs.is_unloaded(&e.vm.space, lazy_mission), "never resolved");
    // The unloaded balance definition.
    table(&mut e, w.definition, &[(1, &[Some(b), Some(lazy_balance)])]);
    let heap_before = format!("{:?}", e.vm.space.heap);
    match plan(&e.vm, w.pc, &Value::Object(Some(w.mission)), Some(w.definition), 0).unwrap_err() {
        VmError::NotYet(n) => {
            assert!(matches!(&n.missing, Missing::LayerAbsent(l) if *l == BALANCE_LAYER), "{n}");
            assert_eq!(n.what, unloaded_balance("GD_ToyBalance.Balance_Lazy"));
        }
        other => panic!("{other:?}"),
    }
    assert!(e.vm.defs.is_unloaded(&e.vm.space, lazy_balance), "nothing loaded");
    assert_eq!(format!("{:?}", e.vm.space.heap), heap_before, "the heap unchanged");
    let _ = (heap, w.other);
}

/// Skip-guard hardening (#981): direct, cooked-archetype-inherited, and runtime-archetype-inherited decode skips
/// refuse write-free with `Missing::NotRead` in `balance_refresh::plan` (`BalanceByRegion`) and `mission_list::build`
/// (`Dependencies`).
#[test]
fn decode_skipped_balance_and_mission_properties_refuse_write_free() {
    use ow_defs::identity::IdentityPolicy;
    use ow_package::testkit::script::ScriptToy;
    use ow_package::testkit::{Export, ints};

    let mut t = ScriptToy::with_imports(&[
        "Class",
        "ScriptStruct",
        "BoolProperty",
        "IntProperty",
        "ObjectProperty",
        "ArrayProperty",
        "StructProperty",
    ]);
    let object = t.class("Object", 0);
    let pc = t.class("WillowPlayerController", object);
    let rgs_elem = t.prop("Int", 0, "RgsElem", 0, 0);
    t.prop("Array", pc, "RegionGameStages", 0, rgs_elem);
    let mdef = t.class("MissionDefinition", object);
    let dep_elem = t.prop("Object", 0, "DepElem", 0, mdef);
    t.prop("Array", mdef, "Dependencies", 0, dep_elem);
    t.prop("Object", mdef, "NextMissionInChain", 0, mdef);
    t.prop("Bool", mdef, "bPlotCritical", 0, 0);
    t.prop("Object", mdef, "DlcExpansion", 0, object);
    t.prop("Bool", mdef, "bGameStageLocked", 0, 0);
    t.prop("Int", mdef, "MissionNumber", 0, 0);
    t.prop("Int", mdef, "GameStage", 0, 0);

    let rbd = t.class("RegionBalanceDefinition", object);
    let bal_elem = t.prop("Int", 0, "BalElem", 0, 0);
    t.prop("Array", rbd, "BalanceByRegion", 0, bal_elem);
    let gd = t.class("GlobalsDefinition", object);
    let pt_s = ow_package::testkit::reflect::toy_struct(&mut t, gd, "PlaythroughData", None);
    let bdefs_elem = t.prop("Object", 0, "BDefsElem", 0, rbd);
    t.prop("Array", pt_s, "BalanceDefinitions", 0, bdefs_elem);
    t.prop("Int", pt_s, "PlaythroughNumber", 0, 0);
    let pt_elem = t.prop("Struct", 0, "PtElem", 0, pt_s);
    t.prop("Array", gd, "RegionBalanceData", 0, pt_elem);

    // Direct + cooked-archetype-inherited skipped `BalanceByRegion` on RegionBalanceDefinition.
    let mut bad_rbd = ints(&[0]);
    bad_rbd.extend_from_slice(&t.p.str_tag("BalanceByRegion", "bad-type"));
    bad_rbd.extend_from_slice(&t.none);
    let skipped_rbd = t.p.add_export(rbd, "SkippedRBD", bad_rbd);
    let mut inh_rbd_pl = ints(&[0]);
    inh_rbd_pl.extend_from_slice(&t.none);
    let mut inh_rbd = Export::new(rbd, "InheritedSkippedRBD", inh_rbd_pl);
    inh_rbd.archetype = skipped_rbd;
    t.p.add_export_with(inh_rbd);
    let mut clean_rbd_pl = ints(&[0]);
    clean_rbd_pl.extend_from_slice(&t.p.tag("BalanceByRegion", "ArrayProperty", &0u32.to_le_bytes()));
    clean_rbd_pl.extend_from_slice(&t.none);
    let mut clean_rbd = Export::new(rbd, "CleanOverrideRBD", clean_rbd_pl);
    clean_rbd.archetype = skipped_rbd;
    t.p.add_export_with(clean_rbd);

    // Direct skipped `Dependencies` on MissionDefinition.
    let mut bad_m = ints(&[0]);
    bad_m.extend_from_slice(&t.p.str_tag("Dependencies", "bad-type"));
    bad_m.extend_from_slice(&t.none);
    t.p.add_export(mdef, "SkippedMission", bad_m);

    // Minimal MissionTracker with MissionList.
    let mrec = ow_package::testkit::reflect::toy_struct(&mut t, object, "MissionStatusPlayerData", None);
    t.prop("Object", mrec, "MissionDef", 0, mdef);
    let tracker = t.class("MissionTracker", object);
    let mrec_elem = t.prop("Struct", 0, "MRecElem", 0, mrec);
    t.prop("Array", tracker, "MissionList", 0, mrec_elem);

    let bytes = t.build();
    let dir = std::env::temp_dir().join(format!("ow-mission-skip-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let defs = DefStore::from_synthetic(&dir, &[("WillowGame.upk", &bytes)], IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
    let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), ParityMode::Off);
    let pc_cls = vm.find_class("WillowGame.WillowPlayerController").unwrap();
    let mdef_cls = vm.find_class("WillowGame.MissionDefinition").unwrap();
    let _rbd_cls = vm.find_class("WillowGame.RegionBalanceDefinition").unwrap();
    let gd_cls = vm.find_class("WillowGame.GlobalsDefinition").unwrap();
    let tr_cls = vm.find_class("WillowGame.MissionTracker").unwrap();
    let pt_ty = vm.space.classes.struct_by_path("WillowGame.GlobalsDefinition.PlaythroughData").unwrap();

    let pc_obj = vm.instantiate(pc_cls, "PC").unwrap();
    let m_obj = vm.instantiate(mdef_cls, "M0").unwrap();
    let gd_obj = vm.instantiate(gd_cls, "GD").unwrap();
    let rbd_d = vm.defs.find(&mut vm.space, &ow_core::ObjectPath::parse("WillowGame.SkippedRBD").unwrap()).unwrap().unwrap();
    let rbd_i = vm.defs.find(&mut vm.space, &ow_core::ObjectPath::parse("WillowGame.InheritedSkippedRBD").unwrap()).unwrap().unwrap();
    let rbd_clean = vm.defs.find(&mut vm.space, &ow_core::ObjectPath::parse("WillowGame.CleanOverrideRBD").unwrap()).unwrap().unwrap();
    let gd_p = vm.space.prop(gd_cls, "RegionBalanceData").unwrap();

    for r in [rbd_d, rbd_i] {
        let mut pt = vm.space.classes.struct_layout(pt_ty).unwrap().zero().clone();
        let bd_idx = vm.space.classes.struct_layout(pt_ty).unwrap().field(vm.space.names.find("BalanceDefinitions").unwrap()).unwrap().0 as usize;
        pt.struct_mut().unwrap().fields[bd_idx] = Value::array(vec![Value::Object(Some(r))]);
        vm.space.write(gd_obj, PropAddr::scalar(gd_p), Value::array(vec![pt])).unwrap();
        let before = vm.space.heap.committed_writes();
        match plan(&vm, pc_obj, &Value::Object(Some(m_obj)), Some(gd_obj), 0).unwrap_err() {
            VmError::NotYet(ny) => {
                assert_eq!(ny.missing, Missing::NotRead);
                assert!(ny.what.contains("BalanceByRegion"), "{ny:?}");
            }
            other => panic!("expected NotRead on skipped BalanceByRegion, got {other:?}"),
        }
        assert_eq!(vm.space.heap.committed_writes(), before);
    }
    // Clean whole-slot override clears ancestor taint (delegating directly to DefStore::is_skipped_or_inherited).
    {
        let mut pt = vm.space.classes.struct_layout(pt_ty).unwrap().zero().clone();
        let bd_idx = vm.space.classes.struct_layout(pt_ty).unwrap().field(vm.space.names.find("BalanceDefinitions").unwrap()).unwrap().0 as usize;
        pt.struct_mut().unwrap().fields[bd_idx] = Value::array(vec![Value::Object(Some(rbd_clean))]);
        vm.space.write(gd_obj, PropAddr::scalar(gd_p), Value::array(vec![pt])).unwrap();
        assert!(plan(&vm, pc_obj, &Value::Object(Some(m_obj)), Some(gd_obj), 0).is_ok());
    }

    // Skipped `Dependencies` on MissionDefinition refuses with NotRead in `mission_list::build`.
    let tr_obj = vm.instantiate(tr_cls, "Tracker").unwrap();
    let mut ran = false;
    match crate::mission_list::build(&mut vm, tr_obj, &mut ran).unwrap_err() {
        VmError::NotYet(ny) => {
            assert_eq!(ny.missing, Missing::NotRead);
            assert!(ny.what.contains("Dependencies"), "{ny:?}");
        }
        other => panic!("expected NotRead on skipped Dependencies, got {other:?}"),
    }
    let _ = std::fs::remove_dir_all(&dir);
}
