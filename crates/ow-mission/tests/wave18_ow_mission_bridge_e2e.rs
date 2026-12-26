//! Wave 18 #4 synthetic unit & E2E tests for `ow-mission` (`bridge.rs` and `balance_refresh.rs`):
//! bounded `ParityMode::Off` item-spawned telemetry ring/log capping, map-route `adopt` residency &
//! playthrough-preservation guards, adopted-world `RefreshBalanceDataFromMissionCompletion`,
//! `ARCHETYPE_NOT_LOADED` empty/skipped/failed guards, `balance_refresh::plan` strict `ParityMode::Reference`
//! enforcement, `balance_refresh::plan_bounded_off` bounded skip reporting, and `preload_balance_definitions`
//! deduplication. All fixtures are invented (AGENTS.md rule 9). AI-assisted (Antigravity / Gemini Helium).

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};

use ow_attr::AttributeSystem;
use ow_behavior::provider::BehaviorError;
use ow_core::{Missing, ObjectPath, PackageName, ParityMode};
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_mission::balance_refresh::{
    self, BALANCE_LAYER, CONTROLLER_CLASS, MAX_BOUNDED_ISSUES, MISSION_CLASS, NEGATIVE, Outcome, unloaded_balance,
};
use ow_mission::bridge::{
    ARCHETYPE_NOT_LOADED, GLOBALS_NATIVES, GLOBALS_UNLOADED, GLOBALS_UNSET, ITEM_SPAWNED_TELEMETRY_CAP_LINE,
    ITEM_SPAWNED_TELEMETRY_INPUT, ITEM_SPAWNED_TELEMETRY_LINE, MAX_ITEM_SPAWNED_TELEMETRY_EVENTS,
    MAX_ITEM_SPAWNED_TELEMETRY_LOG_LINES, MISSION_REWARD_TELEMETRY_SOURCE, MissionScript,
    enable_item_spawned_telemetry_no_op, item_spawned_telemetry_snapshot, record_item_spawned_telemetry, world,
};
use ow_mission::tracker::MissionSystem;
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{ClassId, ObjRef, PropAddr, StructId};
use ow_object::layout::{PropKind, PropertyDecl};
use ow_object::value::Value;
use ow_package::testkit::reflect::{toy_array_of, toy_struct};
use ow_package::testkit::script::{Asm, FunctionSpec, Param, ScriptToy};
use ow_package::testkit::{Export, PackageBuilder, ints};
use ow_vm::api::Vm;
use ow_vm::error::VmError;
use ow_world::world::World;
use ow_world::world::mapload::game_info::WriteMark;

static NEXT: AtomicU32 = AtomicU32::new(0);

const KINDS: [&str; 9] = ["Byte", "Object", "Bool", "Float", "Array", "Struct", "Name", "Int", "Str"];
const NATIVE: u32 = 0x400 | 0x20000;
const STATIC: u32 = 0x2000;
const SCRIPT: u32 = 0x1 | 0x2 | 0x20000;
const ROLES: [&str; 4] = ["ROLE_None", "ROLE_SimulatedProxy", "ROLE_AutonomousProxy", "ROLE_Authority"];

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "ow-mission-w18-{tag}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

fn object_import(p: &mut PackageBuilder) -> i32 {
    let core = p.add_import("Core", "Package", 0, "Core");
    p.add_import("Core", "Class", core, "Object")
}

fn param(kind: &str, name: &str, type_ref: i32) -> Param {
    let mut p = Param::new(kind, name);
    p.type_ref = type_ref;
    p
}

fn native(t: &mut ScriptToy, owner: i32, name: &str, params: &[Param], result: Option<(&str, i32)>, flags: u32) {
    t.function(owner, name, params, result, &[], &FunctionSpec::new(flags, name), |_| None);
}

fn empty_script(t: &mut ScriptToy, owner: i32, name: &str, params: &[Param]) {
    t.function(owner, name, params, None, &[], &FunctionSpec::new(SCRIPT, name), |_| {
        let mut a = Asm::new();
        a.stmt().return_nothing();
        a.end();
        Some(a)
    });
}

fn enum_export(t: &mut ScriptToy, outer: i32, name: &str, values: &[&str]) {
    let mut payload = 0i32.to_le_bytes().to_vec();
    payload.extend_from_slice(&t.none);
    payload.extend(0i32.to_le_bytes());
    payload.extend((values.len() as i32).to_le_bytes());
    for v in values {
        payload.extend(t.p.fname(v, 0));
    }
    let mut e = Export::new(t.import("Enum"), name, payload);
    e.outer = outer;
    t.p.add_export_with(e);
}

fn core_pkg() -> Vec<u8> {
    let mut t = ScriptToy::new(&[]);
    let object = t.class("Object", 0);
    t.class("Package", object);
    t.class("Component", object);
    t.build()
}

fn engine_pkg() -> Vec<u8> {
    let mut t = ScriptToy::new(&KINDS);
    let object = object_import(&mut t.p);
    let actor = t.class("Actor", object);
    t.prop("Byte", actor, "Role", 0, 0);
    t.prop("Object", actor, "WorldInfo", 0, object);
    t.prop("Object", actor, "Owner", 0, object);
    let vector = toy_struct(&mut t, object, "Vector", None);
    for f in ["X", "Y", "Z"] {
        t.prop("Float", vector, f, 0, 0);
    }
    let rotator = toy_struct(&mut t, object, "Rotator", None);
    for f in ["Pitch", "Yaw", "Roll"] {
        t.prop("Int", rotator, f, 0, 0);
    }
    t.prop("Struct", actor, "Location", 0, vector);
    t.prop("Struct", actor, "Rotation", 0, rotator);
    t.prop("Object", actor, "Instigator", 0, object);
    t.prop("Object", actor, "Base", 0, object);
    t.prop("Float", actor, "CreationTime", 0, 0);
    t.prop("Byte", actor, "Physics", 0, 0);
    for flag in ["bDeleteMe", "bPendingDelete", "bStatic", "bNoDelete", "bHardAttach", "bCollideWhenPlacing"] {
        t.prop("Bool", actor, flag, 0, 0);
    }
    let core_pkg_imp = t.p.add_import("Core", "Package", 0, "Core");
    let component = t.p.add_import("Core", "Class", core_pkg_imp, "Component");
    toy_array_of(&mut t, actor, "Components", "Object", component);
    toy_array_of(&mut t, actor, "AllComponents", "Object", component);
    t.prop("Object", actor, "CollisionComponent", 0, component);
    enum_export(&mut t, actor, "ENetRole", &ROLES);
    native(&mut t, actor, "IsPlayerOwned", &[], Some(("Bool", 0)), NATIVE);

    let world_info = t.class("WorldInfo", actor);
    t.prop("Object", world_info, "GRI", 0, object);
    t.prop("Byte", world_info, "NetMode", 0, 0);
    t.prop("Bool", world_info, "bIsMenuLevel", 0, 0);
    t.prop("Object", world_info, "ControllerList", 0, object);
    t.prop("Float", world_info, "TimeSeconds", 0, 0);
    t.prop("Bool", world_info, "bBegunPlay", 0, 0);
    t.prop("Bool", world_info, "bActorsInitialized", 0, 0);
    native(&mut t, world_info, "IsMenuLevel", &[], Some(("Bool", 0)), NATIVE);

    let gri = t.class("GameReplicationInfo", actor);
    toy_array_of(&mut t, gri, "PRIArray", "Object", object);

    let pri = t.class("PlayerReplicationInfo", actor);
    let pawn = t.class("Pawn", actor);
    t.prop("Object", pawn, "Controller", 0, object);

    let controller = t.class("Controller", actor);
    t.prop("Object", controller, "PlayerReplicationInfo", 0, pri);
    t.prop("Object", controller, "Pawn", 0, pawn);
    t.prop("Object", controller, "NextController", 0, controller);
    t.prop("Object", controller, "PlayerClass", 0, object);

    let pc = t.class("PlayerController", controller);
    native(&mut t, pc, "IsPrimaryPlayer", &[], Some(("Bool", 0)), NATIVE);

    let engine_globals = t.class("GearboxEngineGlobals", object);
    native(
        &mut t,
        engine_globals,
        "GetGearboxEngineGlobals",
        &[],
        Some(("Object", engine_globals)),
        NATIVE | STATIC,
    );
    t.build()
}

fn gearbox_pkg() -> Vec<u8> {
    let mut t = ScriptToy::new(&KINDS);
    let object = object_import(&mut t.p);
    let gglobals = t.class("GearboxGlobals", object);
    native(&mut t, gglobals, "GetGearboxGlobals", &[], Some(("Object", gglobals)), NATIVE | STATIC);
    native(&mut t, gglobals, "GetBehaviorKernel", &[], Some(("Object", object)), NATIVE);
    t.build()
}

fn willow_pkg() -> Vec<u8> {
    let mut t = ScriptToy::new(&KINDS);
    let object = object_import(&mut t.p);
    let eng_pkg = t.p.add_import("Core", "Package", 0, "Engine");
    let actor = t.p.add_import("Engine", "Class", eng_pkg, "Actor");
    let gri = t.p.add_import("Engine", "Class", eng_pkg, "GameReplicationInfo");
    let pri = t.p.add_import("Engine", "Class", eng_pkg, "PlayerReplicationInfo");
    let pawn = t.p.add_import("Engine", "Class", eng_pkg, "Pawn");
    let pc = t.p.add_import("Engine", "Class", eng_pkg, "PlayerController");
    let gbx_pkg = t.p.add_import("Core", "Package", 0, "GearboxFramework");
    let gglobals = t.p.add_import("GearboxFramework", "Class", gbx_pkg, "GearboxGlobals");

    let region = t.class("RegionDefinition", object);
    let expansion = t.class("DownloadableExpansionDefinition", object);
    let mission_def = t.class("MissionDefinition", object);
    t.prop("Object", mission_def, "DlcExpansion", 0, expansion);
    t.prop("Int", mission_def, "GameStage", 0, 0);
    t.prop("Int", mission_def, "MissionNumber", 0, 0);
    t.prop("Bool", mission_def, "bPlotCritical", 0, 0);
    t.prop("Bool", mission_def, "bGameStageLocked", 0, 0);
    t.prop("Object", mission_def, "NextMissionInChain", 0, mission_def);
    toy_array_of(&mut t, mission_def, "Dependencies", "Object", mission_def);
    native(&mut t, mission_def, "GetExperienceReward", &[param("Object", "PC", object), param("Bool", "bAlt", 0)], Some(("Int", 0)), NATIVE);
    native(&mut t, mission_def, "GetGameStage", &[], Some(("Int", 0)), NATIVE);
    native(&mut t, mission_def, "GetCurrencyRewardType", &[param("Bool", "bAlt", 0)], Some(("Byte", 0)), NATIVE);
    native(&mut t, mission_def, "GetCurrencyReward", &[param("Object", "PC", object), param("Bool", "bAlt", 0)], Some(("Int", 0)), NATIVE);
    native(&mut t, mission_def, "ShouldGrantAlternateReward", &[param("Array", "P", 0)], Some(("Bool", 0)), NATIVE);
    native(&mut t, mission_def, "GetItemRewardsForPlayer", &[param("Object", "PC", object), param("Struct", "R", 0)], None, NATIVE);

    let adjust = toy_struct(&mut t, 0, "MissionStateBalanceAdjustment", None);
    t.prop("Object", adjust, "Mission", 0, mission_def);

    let by_region = toy_struct(&mut t, 0, "RegionBalanceDataRec", None);
    t.prop("Object", by_region, "Region", 0, region);
    toy_array_of(&mut t, by_region, "MissionOverrides", "Struct", adjust);

    let balance = t.class("GameBalanceDefinition", object);
    toy_array_of(&mut t, balance, "BalanceByRegion", "Struct", by_region);

    let pt_data = toy_struct(&mut t, 0, "PlayThroughData", None);
    t.prop("Int", pt_data, "PlayThroughNumber", 0, 0);
    toy_array_of(&mut t, pt_data, "BalanceDefinitions", "Object", balance);
    toy_array_of(&mut t, expansion, "RegionBalanceData", "Struct", pt_data);

    let globals_def = t.class("GlobalsDefinition", object);
    toy_array_of(&mut t, globals_def, "RegionBalanceData", "Struct", pt_data);
    t.prop("Float", globals_def, "PlayerInteractionDistance", 0, 0);

    let wglobals = t.class("WillowGlobals", gglobals);
    t.prop("Object", wglobals, "TheGlobalsDefinition", 0, globals_def);
    t.prop("Object", wglobals, "TheBehaviorKernel", 0, object);
    native(&mut t, wglobals, "GetWillowGlobals", &[], Some(("Object", wglobals)), NATIVE | STATIC);
    native(&mut t, wglobals, "GetGlobalsDefinition", &[], Some(("Object", globals_def)), NATIVE | STATIC);

    let mstatus = toy_struct(&mut t, 0, "MissionStatusPlayerData", None);
    t.prop("Object", mstatus, "MissionDef", 0, mission_def);
    t.prop("Byte", mstatus, "Status", 0, 0);
    t.prop("Bool", mstatus, "bNeedsRewards", 0, 0);

    let mpt = toy_struct(&mut t, 0, "MissionPlaythroughData", None);
    toy_array_of(&mut t, mpt, "MissionList", "Struct", mstatus);

    let stage = toy_struct(&mut t, 0, "RegionGameStageData", None);
    t.prop("Object", stage, "RegionDef", 0, region);
    t.prop("Int", stage, "GameStage", 0, 0);
    t.prop("Int", stage, "PlaythroughIdx", 0, 0);

    let tracker = t.class("MissionTracker", actor);
    t.prop("Bool", tracker, "bDataValidated", 0, 0);
    toy_array_of(&mut t, tracker, "MissionList", "Struct", mstatus);
    native(&mut t, tracker, "ActivateMission", &[param("Object", "M", mission_def)], None, NATIVE);
    native(&mut t, tracker, "CompleteMission", &[param("Object", "M", mission_def)], None, NATIVE);
    native(&mut t, tracker, "PlayTurnIn", &[param("Object", "M", mission_def)], None, NATIVE);
    native(&mut t, tracker, "GetMissionStatus", &[param("Object", "M", mission_def)], Some(("Byte", 0)), NATIVE);
    native(&mut t, tracker, "CanStartMission", &[param("Object", "M", mission_def)], Some(("Bool", 0)), NATIVE);
    native(&mut t, tracker, "CanEndMission", &[param("Object", "M", mission_def)], Some(("Bool", 0)), NATIVE);
    native(&mut t, tracker, "GetCompletedBranch", &[param("Object", "M", mission_def)], Some(("Byte", 0)), NATIVE);
    native(&mut t, tracker, "IsDataValid", &[], Some(("Bool", 0)), NATIVE);
    native(&mut t, tracker, "ValidateData", &[], None, NATIVE);
    native(&mut t, tracker, "IsMissionObjectiveActive", &[param("Object", "O", object)], Some(("Bool", 0)), NATIVE);
    native(&mut t, tracker, "IsMissionObjectiveComplete", &[param("Object", "O", object)], Some(("Bool", 0)), NATIVE);
    native(&mut t, tracker, "IsObjectiveSetActive", &[param("Object", "S", object)], Some(("Bool", 0)), NATIVE);
    native(&mut t, tracker, "UpdateObjective", &[param("Object", "O", object), param("Int", "B", 0)], None, NATIVE);
    native(&mut t, tracker, "RegisterMissionObserver", &[param("Object", "O", object), param("Object", "M", mission_def)], None, NATIVE);
    native(&mut t, tracker, "GetObjectivesProgress", &[param("Object", "M", mission_def)], None, NATIVE);
    native(&mut t, tracker, "GetActivePrimaryObjectiveSet", &[param("Object", "M", mission_def)], Some(("Object", object)), NATIVE);
    native(&mut t, tracker, "GetAllMissions", &[], None, NATIVE);
    native(&mut t, tracker, "AllExpansionSideMissionsComplete", &[param("Object", "C", pc), param("Object", "E", expansion)], Some(("Bool", 0)), NATIVE);

    let wgri = t.class("WillowGameReplicationInfo", gri);
    t.prop("Object", wgri, "MissionTracker", 0, tracker);
    t.prop("Int", wgri, "CurrentPlaythrough", 0, 0);

    let wpri = t.class("WillowPlayerReplicationInfo", pri);
    t.prop("Int", wpri, "ExpLevel", 0, 0);
    t.prop("Int", wpri, "ExpPointsNextLevelAt", 0, 0);
    t.prop("Int", wpri, "GeneralSkillPoints", 0, 0);

    let char_class = t.class("WillowPlayerClassDefinition", object);
    t.prop("Str", char_class, "PawnArchetypePath", 0, 0);

    let wpawn = t.class("WillowPlayerPawn", pawn);
    t.prop("Int", wpawn, "ToyTag", 0, 0);

    let wpc = t.class("WillowPlayerController", pc);
    toy_array_of(&mut t, wpc, "MissionPlaythroughs", "Struct", mpt);
    toy_array_of(&mut t, wpc, "RegionGameStages", "Struct", stage);
    native(&mut t, wpc, "NativeGetMissionIndex", &[param("Object", "M", mission_def)], Some(("Int", 0)), NATIVE);
    native(&mut t, wpc, "GetCurrentPlaythrough", &[], Some(("Int", 0)), NATIVE);
    native(&mut t, wpc, "ExpEarn", &[param("Int", "A", 0), param("Int", "S", 0), param("Int", "T", 0)], None, NATIVE);
    native(&mut t, wpc, "GetMaxExpLevel", &[], Some(("Int", 0)), NATIVE);
    native(&mut t, wpc, "GetExpPointsRequiredForLevel", &[param("Int", "L", 0)], Some(("Int", 0)), NATIVE);
    native(&mut t, wpc, "GetHUDMovie", &[], Some(("Object", object)), NATIVE);
    native(&mut t, wpc, "UpdateLcdMissionStatus", &[], None, NATIVE);
    native(&mut t, wpc, "PlayUIAkEvent", &[], None, NATIVE);
    native(&mut t, wpc, "RefreshBalanceDataFromMissionCompletion", &[param("Object", "M", mission_def)], Some(("Bool", 0)), NATIVE);
    empty_script(&mut t, wpc, "ClientValidateMissionData", &[]);
    empty_script(&mut t, wpc, "UpdateMissionStatus", &[param("Object", "M", mission_def), param("Byte", "S", 0)]);
    empty_script(&mut t, wpc, "UpdateMissionObjective", &[param("Object", "O", object), param("Int", "B", 0)]);
    empty_script(&mut t, wpc, "IsMissionMoviePlaying", &[]);

    let leviathan = t.class("WillowLeviathanService", object);
    native(
        &mut t,
        leviathan,
        "RecordItemSpawnedEventForPlayer",
        &[
            param("Object", "ForPlayer", object),
            param("Byte", "Location", 0),
            param("Object", "Inv", object),
            param("Name", "SourceResponsible", 0),
            param("Name", "SourceDefinition", 0),
        ],
        None,
        NATIVE,
    );

    // Exports for archetype guard tests (empty, whitespace, decoded-skipped, valid).
    let mut empty_pl = ints(&[0]);
    empty_pl.extend_from_slice(&t.p.str_tag("PawnArchetypePath", ""));
    empty_pl.extend_from_slice(&t.none);
    t.p.add_export(char_class, "CharClass_EmptyPath", empty_pl);

    let mut ws_pl = ints(&[0]);
    ws_pl.extend_from_slice(&t.p.str_tag("PawnArchetypePath", "   \t  "));
    ws_pl.extend_from_slice(&t.none);
    t.p.add_export(char_class, "CharClass_WhitespacePath", ws_pl);

    let mut skipped_pl = ints(&[0]);
    // Write a wrong property type (IntProperty) for PawnArchetypePath (StrProperty) so decode skips it.
    skipped_pl.extend_from_slice(&t.p.tag("PawnArchetypePath", "IntProperty", &7i32.to_le_bytes()));
    skipped_pl.extend_from_slice(&t.none);
    t.p.add_export(char_class, "CharClass_SkippedPath", skipped_pl);

    let mut valid_cls_pl = ints(&[0]);
    valid_cls_pl.extend_from_slice(&t.p.str_tag("PawnArchetypePath", "WillowGame.Pawn_Valid"));
    valid_cls_pl.extend_from_slice(&t.none);
    t.p.add_export(char_class, "CharClass_Valid", valid_cls_pl);

    let mut pawn_pl = ints(&[0]);
    pawn_pl.extend_from_slice(&t.p.tag("ToyTag", "IntProperty", &42i32.to_le_bytes()));
    pawn_pl.extend_from_slice(&t.none);
    t.p.add_export(wpawn, "Pawn_Valid", pawn_pl);

    // Lazy GlobalsDefinition holder export so unloaded handles exist for preload/refresh tests.
    let mut lazy_gdef_pl = ints(&[0]);
    lazy_gdef_pl.extend_from_slice(&t.none);
    let lazy_gdef = t.p.add_export(globals_def, "Globals_Lazy", lazy_gdef_pl);
    let lazy_holder_cls = t.class("LazyGlobalsHolder", object);
    t.prop("Object", lazy_holder_cls, "Ref", 0, globals_def);
    let mut holder_pl = ints(&[0]);
    holder_pl.extend_from_slice(&t.p.object_tag("Ref", lazy_gdef));
    holder_pl.extend_from_slice(&t.none);
    t.p.add_export(lazy_holder_cls, "LazyHolder", holder_pl);

    t.build()
}

fn mission_pkg() -> Vec<u8> {
    let mut t = ScriptToy::new(&KINDS);
    let willow = t.p.add_import("Core", "Package", 0, "WillowGame");
    let mdef = t.p.add_import("WillowGame", "Class", willow, "MissionDefinition");
    let mut payload = ints(&[0]);
    payload.extend_from_slice(&t.none);
    t.p.add_export(mdef, "ToyMission", payload);
    t.build()
}

struct BridgeFixture {
    world: World,
    mission: MissionSystem,
    dir: PathBuf,
}

impl Drop for BridgeFixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn bridge_fixture(tag: &str, mode: ParityMode) -> BridgeFixture {
    let dir = temp_dir(tag);
    let files = [
        ("Core.upk", core_pkg()),
        ("Engine.upk", engine_pkg()),
        ("GearboxFramework.upk", gearbox_pkg()),
        ("WillowGame.upk", willow_pkg()),
        ("TestMission.upk", mission_pkg()),
    ];
    let borrowed: Vec<(&str, &[u8])> = files.iter().map(|(n, b)| (*n, b.as_slice())).collect();
    let defs = DefStore::from_synthetic(&dir, &borrowed, IdentityPolicy::FirstInScanOrder, mode).unwrap();
    let vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), mode);
    let mut w = world(vm).unwrap();
    ow_vm::natives_core::register(&mut w.vm).unwrap();
    let name = PackageName::parse("TestMission").unwrap();
    let mission = MissionSystem::new(&mut w.vm, &name, "ToyMission").unwrap();
    BridgeFixture { world: w, mission, dir }
}

fn new_obj(vm: &mut Vm, path: &str) -> ObjRef {
    let cls = vm.find_class(path).unwrap();
    ow_vm::interp::instantiate_from_defaults(vm, cls).unwrap()
}

fn put(vm: &mut Vm, o: ObjRef, name: &str, v: Value) {
    let cls = vm.space.heap.get(o).unwrap().class;
    let p = vm.space.prop(cls, name).unwrap();
    vm.space.write(o, PropAddr::scalar(p), v).unwrap();
}

fn get(vm: &Vm, o: ObjRef, name: &str) -> Value {
    let cls = vm.space.heap.get(o).unwrap().class;
    let p = vm.space.prop(cls, name).unwrap();
    vm.space.read(o, PropAddr::scalar(p)).unwrap().clone()
}

fn make_struct(vm: &Vm, path: &str, fields: Vec<(&str, Value)>) -> Value {
    let s = vm.space.classes.struct_by_path(path).unwrap();
    let mut v = vm.space.classes.struct_defaults(s).unwrap();
    for (n, x) in fields {
        let id = vm.space.names.find(n).unwrap();
        let (i, _) = vm.space.classes.struct_layout(s).unwrap().field(id).unwrap();
        v.struct_mut().unwrap().fields[i as usize] = x;
    }
    v
}

#[derive(Clone, Copy)]
struct MapObjs {
    gri: ObjRef,
    controller: ObjRef,
    globals: ObjRef,
}

fn setup_map_world(f: &mut BridgeFixture) -> MapObjs {
    ow_inventory::globals::register(&mut f.world.vm).unwrap();
    ow_behavior::kernel::natives::register_kernel_getter(&mut f.world.vm).unwrap();
    let vm = &mut f.world.vm;
    let globals = new_obj(vm, "WillowGame.WillowGlobals");
    let world_info = new_obj(vm, "Engine.WorldInfo");
    let gri = new_obj(vm, "WillowGame.WillowGameReplicationInfo");
    let tracker = new_obj(vm, "WillowGame.MissionTracker");
    let controller = new_obj(vm, "WillowGame.WillowPlayerController");
    let pri = new_obj(vm, "WillowGame.WillowPlayerReplicationInfo");
    put(vm, world_info, "GRI", Value::Object(Some(gri)));
    put(vm, gri, "MissionTracker", Value::Object(Some(tracker)));
    put(vm, controller, "PlayerReplicationInfo", Value::Object(Some(pri)));
    put(vm, controller, "WorldInfo", Value::Object(Some(world_info)));
    put(vm, controller, "Role", Value::Byte(3));
    f.world.actors().borrow_mut().place_world_info(world_info).unwrap();
    f.world.actors().borrow_mut().add_local_player(controller).unwrap();
    f.world.query().borrow_mut().set_globals(globals);
    MapObjs { gri, controller, globals }
}

// ---------------------------------------------------------------------------------------------------------------
// 1. Bounded Off item-spawned telemetry ring & log capping + strict Reference refusal
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn telemetry_bounded_ring_and_log_cap_in_off_and_strict_reference() {
    let mut off = bridge_fixture("tel-off", ParityMode::Off);
    let script = MissionScript::new(&mut off.world, &off.mission).unwrap();

    // Disabled in Off: NotYet { NotPorted }, snapshot Ok(None).
    assert_eq!(item_spawned_telemetry_snapshot(&off.world.vm).unwrap(), None);
    let err = record_item_spawned_telemetry(&mut off.world.vm, MISSION_REWARD_TELEMETRY_SOURCE).unwrap_err();
    assert!(matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotPorted), "{err:?}");

    // Enable once, verify input line, refuse duplicate.
    enable_item_spawned_telemetry_no_op(&mut off.world.vm).unwrap();
    assert_eq!(off.world.vm.log.last().map(String::as_str), Some(ITEM_SPAWNED_TELEMETRY_INPUT));
    assert!(matches!(
        enable_item_spawned_telemetry_no_op(&mut off.world.vm),
        Err(VmError::Registration { .. })
    ));

    // Bind explicit telemetry native cleanly with zero shadows.
    off.world.vm.audit_native_shadows();
    script.bind_record_item_spawned_telemetry(&mut off.world.vm).unwrap();
    assert!(off.world.vm.native_shadows().is_empty());

    let log_start = off.world.vm.log.len();
    let total = MAX_ITEM_SPAWNED_TELEMETRY_LOG_LINES + 11;
    let mut expected_recent = Vec::new();
    for i in 0..total {
        let src = match i % 3 {
            0 => MISSION_REWARD_TELEMETRY_SOURCE,
            1 => 1,
            _ => 7,
        };
        record_item_spawned_telemetry(&mut off.world.vm, src).unwrap();
        expected_recent.push(src);
    }
    let expected_dropped = (total - MAX_ITEM_SPAWNED_TELEMETRY_EVENTS) as u64;
    let tail = expected_recent[total - MAX_ITEM_SPAWNED_TELEMETRY_EVENTS..].to_vec();

    let snap = item_spawned_telemetry_snapshot(&off.world.vm).unwrap().unwrap();
    assert_eq!(snap.total_recorded, total as u64);
    assert_eq!(snap.dropped_oldest, expected_dropped);
    assert_eq!(snap.recent_sources, tail);
    assert!(snap.log_capped);
    let sum_counts: u64 = snap.per_source_counts.iter().map(|&(_, c)| c).sum();
    assert_eq!(sum_counts, total as u64);
    assert_eq!(snap.per_source_counts, vec![(1, 25), (3, 25), (7, 25)]);

    let new_lines = &off.world.vm.log[log_start..];
    assert_eq!(
        new_lines.len(),
        MAX_ITEM_SPAWNED_TELEMETRY_LOG_LINES + 1,
        "log output must stop at cap + 1 truncation notice"
    );
    assert_eq!(
        new_lines.iter().filter(|l| l.as_str() == ITEM_SPAWNED_TELEMETRY_CAP_LINE).count(),
        1
    );
    assert_eq!(new_lines[0], ITEM_SPAWNED_TELEMETRY_LINE);

    // Native binding validates Location byte and optional Name args strictly.
    let lev_cls = off.world.vm.find_class("WillowGame.WillowLeviathanService").unwrap();
    let lev = off.world.vm.space.alloc(lev_cls, "Lev", None, Origin::Runtime).unwrap();
    let f = off
        .world
        .vm
        .find_function("WillowGame.WillowLeviathanService.RecordItemSpawnedEventForPlayer")
        .unwrap();
    assert!(matches!(
        off.world.vm.call(f, Some(lev), vec![Value::Object(None), Value::Int(999), Value::Object(None)]),
        Err(VmError::Script { .. })
    ));
    assert!(matches!(
        off.world.vm.call(f, Some(lev), vec![Value::Object(None), Value::Byte(3), Value::Object(None), Value::Int(4)]),
        Err(VmError::Script { .. })
    ));

    // Reference mode strictly refuses enable, record, and snapshot, and leaves native unbound.
    let mut rf = bridge_fixture("tel-ref", ParityMode::Reference);
    let rscript = MissionScript::new(&mut rf.world, &rf.mission).unwrap();
    rscript.bind_record_item_spawned_telemetry(&mut rf.world.vm).unwrap();
    let rf_fn = rf
        .world
        .vm
        .find_function("WillowGame.WillowLeviathanService.RecordItemSpawnedEventForPlayer")
        .unwrap();
    assert!(!rf.world.vm.is_bound_unaudited(rf_fn));
    assert!(matches!(
        enable_item_spawned_telemetry_no_op(&mut rf.world.vm),
        Err(VmError::Registration { .. })
    ));
    assert!(matches!(
        record_item_spawned_telemetry(&mut rf.world.vm, MISSION_REWARD_TELEMETRY_SOURCE),
        Err(VmError::Registration { .. })
    ));
    assert!(matches!(
        item_spawned_telemetry_snapshot(&rf.world.vm),
        Err(VmError::Registration { .. })
    ));
}

// ---------------------------------------------------------------------------------------------------------------
// 2. Map-route `adopt`: residency preflight, playthrough preservation, Reference refusal
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn adopt_refuses_unresident_objects_write_free_and_preserves_existing_playthroughs() {
    // Reference strictly refuses adopt.
    let mut rf = bridge_fixture("adopt-ref", ParityMode::Reference);
    let _ = setup_map_world(&mut rf);
    match MissionScript::adopt(&mut rf.world, &rf.mission).unwrap_err() {
        BehaviorError::Vm(VmError::NotYet(n)) => assert_eq!(n.missing, Missing::NotPorted),
        other => panic!("expected NotPorted, got {other:?}"),
    }

    // Slotless Resource stand-in in GRI.MissionTracker refuses write-free before any write.
    let mut f = bridge_fixture("adopt-unres", ParityMode::Off);
    let objs = setup_map_world(&mut f);
    let tr_cls = f.world.vm.find_class("WillowGame.MissionTracker").unwrap();
    let unres_tracker = f
        .world
        .vm
        .space
        .alloc_stand_in(tr_cls, "UnresTracker", Origin::Resource { package: 0, index: 1 })
        .unwrap();
    put(&mut f.world.vm, objs.gri, "MissionTracker", Value::Object(Some(unres_tracker)));
    let mark = WriteMark::now(&f.world.vm);
    match MissionScript::adopt(&mut f.world, &f.mission).unwrap_err() {
        BehaviorError::Vm(VmError::NotYet(n)) => {
            assert_eq!(n.missing, Missing::NotRead);
            assert!(n.what.contains("GRI.MissionTracker"), "{}", n.what);
            assert!(!ow_core::notyet::is_partial_writes(&n.what));
        }
        other => panic!("expected NotRead, got {other:?}"),
    }
    assert!(mark.still(&f.world.vm), "no writes before residency failure");

    // Pre-existing non-empty MissionPlaythroughs on adopted controller is preserved intact.
    let mut f2 = bridge_fixture("adopt-keep", ParityMode::Off);
    let objs2 = setup_map_world(&mut f2);
    let rec0 = make_struct(
        &f2.world.vm,
        "WillowGame.MissionPlaythroughData",
        vec![("MissionList", Value::array(Vec::new()))],
    );
    let rec1 = rec0.clone();
    put(&mut f2.world.vm, objs2.controller, "MissionPlaythroughs", Value::array(vec![rec0, rec1]));
    let script = MissionScript::adopt(&mut f2.world, &f2.mission).unwrap();
    let pts = get(&f2.world.vm, objs2.controller, "MissionPlaythroughs");
    assert_eq!(pts.elements().map(<[Value]>::len), Some(2), "existing playthrough records preserved");
    assert!(
        f2.world.vm.log.iter().any(|l| l.contains("already carries 2 MissionPlaythroughs")),
        "expected preservation harness log note: {:?}",
        f2.world.vm.log
    );
    assert_eq!(script.player_controller(), objs2.controller);
    for path in GLOBALS_NATIVES {
        let fid = f2.world.vm.find_function(path).unwrap();
        assert!(f2.world.vm.is_bound_unaudited(fid), "{path} bound on map route");
    }
}

// ---------------------------------------------------------------------------------------------------------------
// 3. Adopted-world `RefreshBalanceDataFromMissionCompletion` reads live globals definition
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn adopted_world_refresh_balance_reads_live_globals_definition_without_caching() {
    let mut f = bridge_fixture("adopt-bal", ParityMode::Off);
    let objs = setup_map_world(&mut f);
    let _script = MissionScript::adopt(&mut f.world, &f.mission).unwrap();
    let mission_obj = f.mission.definition();
    let refresh_fn = f
        .world
        .vm
        .find_function("WillowGame.WillowPlayerController.RefreshBalanceDataFromMissionCompletion")
        .unwrap();

    // Unset TheGlobalsDefinition -> GLOBALS_UNSET.
    match f
        .world
        .vm
        .call(refresh_fn, Some(objs.controller), vec![Value::Object(Some(mission_obj))])
        .unwrap_err()
    {
        VmError::NotYet(n) => {
            assert_eq!(n.missing, Missing::NotRead);
            assert_eq!(n.what, GLOBALS_UNSET);
        }
        other => panic!("expected GLOBALS_UNSET, got {other:?}"),
    }

    // Unloaded TheGlobalsDefinition -> GLOBALS_UNLOADED with zero loads.
    let lazy_path = ObjectPath::parse("WillowGame.LazyHolder").unwrap();
    let holder = f.world.vm.defs.find(&mut f.world.vm.space, &lazy_path).unwrap().unwrap();
    let Value::Object(Some(lazy_bal)) = get(&f.world.vm, holder, "Ref") else {
        panic!("expected lazy balance handle");
    };
    put(&mut f.world.vm, objs.globals, "TheGlobalsDefinition", Value::Object(Some(lazy_bal)));
    let loads = f.world.vm.defs.load_transitions();
    match f
        .world
        .vm
        .call(refresh_fn, Some(objs.controller), vec![Value::Object(Some(mission_obj))])
        .unwrap_err()
    {
        VmError::NotYet(n) => {
            assert_eq!(n.missing, Missing::NotRead);
            assert_eq!(n.what, GLOBALS_UNLOADED);
        }
        other => panic!("expected GLOBALS_UNLOADED, got {other:?}"),
    }
    assert_eq!(f.world.vm.defs.load_transitions(), loads, "zero loads on unloaded globals def");

    // Resident TheGlobalsDefinition with a matching override -> true and removes RegionGameStages record.
    let region = new_obj(&mut f.world.vm, "WillowGame.RegionDefinition");
    let balance = new_obj(&mut f.world.vm, "WillowGame.GameBalanceDefinition");
    let adj = make_struct(
        &f.world.vm,
        "WillowGame.MissionStateBalanceAdjustment",
        vec![("Mission", Value::Object(Some(mission_obj)))],
    );
    let rrec = make_struct(
        &f.world.vm,
        "WillowGame.RegionBalanceDataRec",
        vec![("Region", Value::Object(Some(region))), ("MissionOverrides", Value::array(vec![adj]))],
    );
    put(&mut f.world.vm, balance, "BalanceByRegion", Value::array(vec![rrec]));
    let pt = make_struct(
        &f.world.vm,
        "WillowGame.PlayThroughData",
        vec![
            ("PlayThroughNumber", Value::Int(0)),
            ("BalanceDefinitions", Value::array(vec![Value::Object(Some(balance))])),
        ],
    );
    let gdef = new_obj(&mut f.world.vm, "WillowGame.GlobalsDefinition");
    put(&mut f.world.vm, gdef, "RegionBalanceData", Value::array(vec![pt]));
    put(&mut f.world.vm, objs.globals, "TheGlobalsDefinition", Value::Object(Some(gdef)));
    let stage = make_struct(
        &f.world.vm,
        "WillowGame.RegionGameStageData",
        vec![
            ("RegionDef", Value::Object(Some(region))),
            ("GameStage", Value::Int(5)),
            ("PlaythroughIdx", Value::Int(0)),
        ],
    );
    put(&mut f.world.vm, objs.controller, "RegionGameStages", Value::array(vec![stage]));

    let ret = f
        .world
        .vm
        .call(refresh_fn, Some(objs.controller), vec![Value::Object(Some(mission_obj))])
        .unwrap()
        .ret;
    assert_eq!(ret, Value::Bool(true));
    assert_eq!(
        get(&f.world.vm, objs.controller, "RegionGameStages")
            .elements()
            .map(<[Value]>::len),
        Some(0)
    );

    // Clearing TheGlobalsDefinition takes effect immediately (no stale cache).
    put(&mut f.world.vm, objs.globals, "TheGlobalsDefinition", Value::Object(None));
    match f
        .world
        .vm
        .call(refresh_fn, Some(objs.controller), vec![Value::Object(Some(mission_obj))])
        .unwrap_err()
    {
        VmError::NotYet(n) => assert_eq!(n.what, GLOBALS_UNSET),
        other => panic!("expected GLOBALS_UNSET after clearing, got {other:?}"),
    }
}

// ---------------------------------------------------------------------------------------------------------------
// 4. `player_archetype`: empty, whitespace, decode-skipped, and valid loaded guards
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn player_archetype_empty_whitespace_skipped_and_valid_guards_in_off() {
    for (export_name, expect_skipped) in [
        ("CharClass_EmptyPath", false),
        ("CharClass_WhitespacePath", false),
        ("CharClass_SkippedPath", true),
    ] {
        let mut f = bridge_fixture("arch-guard", ParityMode::Off);
        let script = MissionScript::new(&mut f.world, &f.mission).unwrap();
        let ctrl = script.player_controller();
        let cls_obj = f
            .world
            .vm
            .defs
            .find(&mut f.world.vm.space, &ObjectPath::parse(&format!("WillowGame.{export_name}")).unwrap())
            .unwrap()
            .unwrap();
        put(&mut f.world.vm, ctrl, "PlayerClass", Value::Object(Some(cls_obj)));
        let loads = f.world.vm.defs.load_transitions();
        let objs = f.world.vm.space.heap.len();
        match script.player_pawn(&mut f.world.vm).unwrap_err() {
            BehaviorError::Vm(VmError::NotYet(n)) => {
                assert_eq!(n.missing, Missing::NotRead);
                if expect_skipped {
                    assert!(n.what.contains("skipped during decode"), "{export_name}: {}", n.what);
                } else {
                    assert_eq!(n.what, ARCHETYPE_NOT_LOADED, "{export_name}");
                }
            }
            other => panic!("{export_name}: expected NotRead, got {other:?}"),
        }
        assert_eq!(f.world.vm.defs.load_transitions(), loads, "{export_name}: zero loads");
        assert_eq!(f.world.vm.space.heap.len(), objs, "{export_name}: zero spawns");
    }

    // Valid loaded archetype spawns the pawn cleanly.
    let mut f = bridge_fixture("arch-ok", ParityMode::Off);
    let script = MissionScript::new(&mut f.world, &f.mission).unwrap();
    let ctrl = script.player_controller();
    let cls_obj = f
        .world
        .vm
        .defs
        .find(&mut f.world.vm.space, &ObjectPath::parse("WillowGame.CharClass_Valid").unwrap())
        .unwrap()
        .unwrap();
    let arch = f
        .world
        .vm
        .defs
        .find(&mut f.world.vm.space, &ObjectPath::parse("WillowGame.Pawn_Valid").unwrap())
        .unwrap()
        .unwrap();
    put(&mut f.world.vm, ctrl, "PlayerClass", Value::Object(Some(cls_obj)));
    let pawn = script.player_pawn(&mut f.world.vm).unwrap();
    assert_ne!(pawn, arch);
    assert_eq!(get(&f.world.vm, pawn, "ToyTag"), Value::Int(42));
    assert_eq!(get(&f.world.vm, pawn, "Controller"), Value::Object(Some(ctrl)));
}

// ---------------------------------------------------------------------------------------------------------------
// 5. `balance_refresh`: Reference refusal, strict `plan` vs bounded `plan_bounded_off`, preload dedup
// ---------------------------------------------------------------------------------------------------------------

struct BalEnv {
    vm: Vm,
    dir: PathBuf,
    controller: ClassId,
    mission: ClassId,
    globals: ClassId,
    balance: ClassId,
    region: ClassId,
    stage: StructId,
    playthrough: StructId,
    by_region: StructId,
    adjustment: StructId,
}

impl Drop for BalEnv {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn decl(vm: &mut Vm, name: &str, kind: PropKind) -> PropertyDecl {
    PropertyDecl::new(vm.space.names.intern(name), kind)
}

fn bal_env(mode: ParityMode) -> BalEnv {
    let dir = temp_dir("bal-env");
    let mut t = ScriptToy::with_imports(&[
        "Class",
        "ScriptStruct",
        "IntProperty",
        "ObjectProperty",
        "ArrayProperty",
        "StructProperty",
        "StrProperty",
    ]);
    let object = t.class("Object", 0);
    let rbd = t.class("GameBalanceDefinition", object);
    let int_elem = t.prop("Int", 0, "IntElem", 0, 0);
    t.prop("Array", rbd, "BalanceByRegion", 0, int_elem);
    let mut bad_pl = ints(&[0]);
    bad_pl.extend_from_slice(&t.p.str_tag("BalanceByRegion", "bad-type"));
    bad_pl.extend_from_slice(&t.none);
    t.p.add_export(rbd, "Balance_SkippedDecode", bad_pl);
    let mut lazy_pl = ints(&[0]);
    lazy_pl.extend_from_slice(&t.none);
    let lazy_exp = t.p.add_export(rbd, "Balance_LazyExp", lazy_pl);
    let mholder = t.class("LazyHolder", object);
    t.prop("Object", mholder, "Ref", 0, rbd);
    let mut holder_pl = ints(&[0]);
    holder_pl.extend_from_slice(&t.p.object_tag("Ref", lazy_exp));
    holder_pl.extend_from_slice(&t.none);
    t.p.add_export(mholder, "Holder", holder_pl);
    let bytes = t.build();

    let defs = DefStore::from_synthetic(&dir, &[("WillowGame.upk", &bytes)], IdentityPolicy::FirstInScanOrder, mode).unwrap();
    let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), mode);
    let obj_cls = vm.find_class("WillowGame.Object").unwrap();
    let o = PropKind::Object { class: obj_cls };
    let stage_props = vec![
        decl(&mut vm, "RegionDef", o.clone()),
        decl(&mut vm, "GameStage", PropKind::Int),
        decl(&mut vm, "PlaythroughIdx", PropKind::Int),
    ];
    let stage = vm
        .space
        .classes
        .define_struct("WillowGame.PlayerSaveGame.RegionGameStageData", None, stage_props)
        .unwrap();
    let ctrl_props = vec![decl(&mut vm, "RegionGameStages", PropKind::Array(Box::new(PropKind::Struct(stage))))];
    let controller = vm.space.classes.define(CONTROLLER_CLASS, Some(obj_cls), ctrl_props).unwrap();
    let pt_props = vec![
        decl(&mut vm, "PlayThroughNumber", PropKind::Int),
        decl(&mut vm, "BalanceDefinitions", PropKind::Array(Box::new(o.clone()))),
    ];
    let playthrough = vm
        .space
        .classes
        .define_struct("WillowGame.GlobalsDefinition.PlayThroughData", None, pt_props)
        .unwrap();
    let gd_props = vec![decl(&mut vm, "RegionBalanceData", PropKind::Array(Box::new(PropKind::Struct(playthrough))))];
    let globals = vm
        .space
        .classes
        .define("WillowGame.GlobalsDefinition", Some(obj_cls), gd_props)
        .unwrap();
    let m_props = vec![decl(&mut vm, "DlcExpansion", o.clone())];
    let mission = vm.space.classes.define(MISSION_CLASS, Some(obj_cls), m_props).unwrap();
    let region = vm.space.classes.define("WillowGame.RegionDefinition", Some(obj_cls), Vec::new()).unwrap();
    let adj_props = vec![decl(&mut vm, "Mission", o.clone())];
    let adjustment = vm
        .space
        .classes
        .define_struct("WillowGame.GameBalanceDefinition.MissionStateBalanceAdjustment", None, adj_props)
        .unwrap();
    let br_props = vec![
        decl(&mut vm, "Region", o),
        decl(&mut vm, "MissionOverrides", PropKind::Array(Box::new(PropKind::Struct(adjustment)))),
    ];
    let by_region = vm
        .space
        .classes
        .define_struct("WillowGame.GameBalanceDefinition.RegionBalanceData", None, br_props)
        .unwrap();
    let balance = vm.find_class("WillowGame.GameBalanceDefinition").unwrap();
    BalEnv { vm, dir, controller, mission, globals, balance, region, stage, playthrough, by_region, adjustment }
}

fn make_b(e: &mut BalEnv, class: ClassId, name: &str) -> ObjRef {
    e.vm.space.alloc(class, name, None, Origin::Runtime).unwrap()
}

fn struct_b(e: &BalEnv, s: StructId, fields: Vec<(&str, Value)>) -> Value {
    let mut v = e.vm.space.classes.struct_defaults(s).unwrap();
    for (n, x) in fields {
        let id = e.vm.space.names.find(n).unwrap();
        let (i, _) = e.vm.space.classes.struct_layout(s).unwrap().field(id).unwrap();
        v.struct_mut().unwrap().fields[i as usize] = x;
    }
    v
}

#[test]
fn balance_refresh_reference_refusal_strict_vs_bounded_off() {
    // 1. Strict Reference refusal on both `plan` and `plan_bounded_off`.
    {
        let mut r = bal_env(ParityMode::Reference);
        let (pc_cls, m_cls, g_cls) = (r.controller, r.mission, r.globals);
        let pc = make_b(&mut r, pc_cls, "PC");
        let m = make_b(&mut r, m_cls, "M");
        let g = make_b(&mut r, g_cls, "G");
        let before = r.vm.space.heap.committed_writes();
        assert!(matches!(
            balance_refresh::plan(&r.vm, pc, &Value::Object(Some(m)), Some(g), 0),
            Err(VmError::NotYet(ref n)) if n.missing == Missing::NotPorted
        ));
        assert!(matches!(
            balance_refresh::plan_bounded_off(&r.vm, pc, &Value::Object(Some(m)), Some(g), 0),
            Err(VmError::NotYet(ref n)) if n.missing == Missing::NotPorted
        ));
        assert_eq!(r.vm.space.heap.committed_writes(), before);
    }

    // 2. Off: mixed unloaded + slotless export + decode-skipped + resident matching balance.
    let mut e = bal_env(ParityMode::Off);
    let (pc_cls, m_cls, reg_cls, g_cls, bal_cls) = (e.controller, e.mission, e.region, e.globals, e.balance);
    let pc = make_b(&mut e, pc_cls, "PC");
    let m = make_b(&mut e, m_cls, "M_Target");
    let region = make_b(&mut e, reg_cls, "Zone");
    let g = make_b(&mut e, g_cls, "Globals");
    let holder = e
        .vm
        .defs
        .find(&mut e.vm.space, &ObjectPath::parse("WillowGame.Holder").unwrap())
        .unwrap()
        .unwrap();
    let Value::Object(Some(lazy_bal)) = get(&e.vm, holder, "Ref") else { panic!("no Ref") };
    let skipped_bal = e
        .vm
        .defs
        .find(&mut e.vm.space, &ObjectPath::parse("WillowGame.Balance_SkippedDecode").unwrap())
        .unwrap()
        .unwrap();
    let slotless_res = e
        .vm
        .space
        .alloc_stand_in(e.balance, "SlotlessRes", Origin::Resource { package: 0, index: 99 })
        .unwrap();
    let good_bal = make_b(&mut e, bal_cls, "Balance_Good");
    let ov = struct_b(&e, e.adjustment, vec![("Mission", Value::Object(Some(m)))]);
    let rr = struct_b(&e, e.by_region, vec![("Region", Value::Object(Some(region))), ("MissionOverrides", Value::array(vec![ov]))]);
    {
        let cls = e.vm.space.heap.get(good_bal).unwrap().class;
        let p = e.vm.space.prop(cls, "BalanceByRegion").unwrap();
        *e.vm.space.slot_mut(good_bal, PropAddr::scalar(p)).unwrap() = Value::array(vec![rr]);
    }
    let st = struct_b(
        &e,
        e.stage,
        vec![
            ("RegionDef", Value::Object(Some(region))),
            ("GameStage", Value::Int(12)),
            ("PlaythroughIdx", Value::Int(0)),
        ],
    );
    put(&mut e.vm, pc, "RegionGameStages", Value::array(vec![st]));

    // Empty resets short-circuits before reading malformed RegionGameStages.
    let empty_pt = struct_b(&e, e.playthrough, vec![("PlayThroughNumber", Value::Int(0)), ("BalanceDefinitions", Value::array(vec![]))]);
    put(&mut e.vm, g, "RegionBalanceData", Value::array(vec![empty_pt]));
    let bad_st = struct_b(&e, e.adjustment, vec![("Mission", Value::Object(None))]);
    let pc_bad = make_b(&mut e, pc_cls, "PC_BadStage");
    {
        let cls = e.vm.space.heap.get(pc_bad).unwrap().class;
        let p = e.vm.space.prop(cls, "RegionGameStages").unwrap();
        *e.vm.space.slot_mut(pc_bad, PropAddr::scalar(p)).unwrap() = Value::array(vec![bad_st]);
    }
    assert_eq!(
        balance_refresh::plan(&e.vm, pc_bad, &Value::Object(Some(m)), Some(g), 0).unwrap(),
        Outcome { matched: false, stages: None }
    );

    // Strict `plan` still refuses unloaded, slotless export, and decode-skipped balances.
    let pt_unloaded = struct_b(&e, e.playthrough, vec![("PlayThroughNumber", Value::Int(0)), ("BalanceDefinitions", Value::array(vec![Value::Object(Some(lazy_bal))]))]);
    put(&mut e.vm, g, "RegionBalanceData", Value::array(vec![pt_unloaded]));
    match balance_refresh::plan(&e.vm, pc, &Value::Object(Some(m)), Some(g), 0).unwrap_err() {
        VmError::NotYet(n) => {
            assert!(matches!(&n.missing, Missing::LayerAbsent(l) if *l == BALANCE_LAYER));
            assert_eq!(n.what, unloaded_balance("WillowGame.Balance_LazyExp"));
        }
        other => panic!("expected LayerAbsent, got {other:?}"),
    }

    let pt_slotless = struct_b(&e, e.playthrough, vec![("PlayThroughNumber", Value::Int(0)), ("BalanceDefinitions", Value::array(vec![Value::Object(Some(slotless_res))]))]);
    put(&mut e.vm, g, "RegionBalanceData", Value::array(vec![pt_slotless]));
    assert!(matches!(
        balance_refresh::plan(&e.vm, pc, &Value::Object(Some(m)), Some(g), 0),
        Err(VmError::NotYet(ref n)) if matches!(n.missing, Missing::LayerAbsent(_))
    ));

    let pt_skipped = struct_b(&e, e.playthrough, vec![("PlayThroughNumber", Value::Int(0)), ("BalanceDefinitions", Value::array(vec![Value::Object(Some(skipped_bal))]))]);
    put(&mut e.vm, g, "RegionBalanceData", Value::array(vec![pt_skipped]));
    assert!(matches!(
        balance_refresh::plan(&e.vm, pc, &Value::Object(Some(m)), Some(g), 0),
        Err(VmError::NotYet(ref n)) if n.missing == Missing::NotRead
    ));

    // Bounded Off skips unloaded, slotless export, and decode-skipped balances while applying good_bal.
    let pt_mixed = struct_b(
        &e,
        e.playthrough,
        vec![
            ("PlayThroughNumber", Value::Int(0)),
            (
                "BalanceDefinitions",
                Value::array(vec![
                    Value::Object(Some(lazy_bal)),
                    Value::Object(Some(slotless_res)),
                    Value::Object(Some(skipped_bal)),
                    Value::Object(Some(good_bal)),
                ]),
            ),
        ],
    );
    put(&mut e.vm, g, "RegionBalanceData", Value::array(vec![pt_mixed]));
    let bounded = balance_refresh::plan_bounded_off(&e.vm, pc, &Value::Object(Some(m)), Some(g), 0).unwrap();
    assert!(bounded.outcome.matched);
    assert_eq!(bounded.outcome.stages.unwrap().elements().map(<[Value]>::len), Some(0));
    assert_eq!(bounded.unloaded_balances.len(), 2);
    assert_eq!(bounded.skipped_balances.len(), 1);
    assert!(!bounded.issues_truncated);

    // Bounded issue list truncation past MAX_BOUNDED_ISSUES.
    let many: Vec<Value> = (0..(MAX_BOUNDED_ISSUES + 5)).map(|_| Value::Object(Some(lazy_bal))).collect();
    let pt_many = struct_b(&e, e.playthrough, vec![("PlayThroughNumber", Value::Int(0)), ("BalanceDefinitions", Value::array(many))]);
    put(&mut e.vm, g, "RegionBalanceData", Value::array(vec![pt_many]));
    let bounded_cap = balance_refresh::plan_bounded_off(&e.vm, pc, &Value::Object(Some(m)), Some(g), 0).unwrap();
    assert_eq!(bounded_cap.unloaded_balances.len(), MAX_BOUNDED_ISSUES);
    assert!(bounded_cap.issues_truncated);
    assert!(!bounded_cap.outcome.matched);

    // Strict preflight errors still fire in `plan_bounded_off`.
    match balance_refresh::plan_bounded_off(&e.vm, pc, &Value::Object(Some(m)), Some(g), -1).unwrap_err() {
        VmError::Script { message, .. } => assert!(message.contains(NEGATIVE), "{message}"),
        other => panic!("expected Script negative index error, got {other:?}"),
    }
    let pt_none = struct_b(&e, e.playthrough, vec![("PlayThroughNumber", Value::Int(0)), ("BalanceDefinitions", Value::array(vec![Value::Object(None)]))]);
    put(&mut e.vm, g, "RegionBalanceData", Value::array(vec![pt_none]));
    assert!(matches!(
        balance_refresh::plan_bounded_off(&e.vm, pc, &Value::Object(Some(m)), Some(g), 0),
        Err(VmError::Script { .. })
    ));
}

#[test]
fn preload_balance_definitions_deduplicates_in_off_and_skips_reference() {
    let mut f = bridge_fixture("preload-dedup", ParityMode::Off);
    let objs = setup_map_world(&mut f);
    let script = MissionScript::adopt(&mut f.world, &f.mission).unwrap();

    let bal_a = new_obj(&mut f.world.vm, "WillowGame.GameBalanceDefinition");
    let bal_b = new_obj(&mut f.world.vm, "WillowGame.GameBalanceDefinition");
    let gdef = new_obj(&mut f.world.vm, "WillowGame.GlobalsDefinition");
    let pt0 = make_struct(
        &f.world.vm,
        "WillowGame.PlayThroughData",
        vec![
            ("PlayThroughNumber", Value::Int(0)),
            ("BalanceDefinitions", Value::array(vec![Value::Object(Some(bal_a)), Value::Object(Some(bal_a))])),
        ],
    );
    let pt1 = make_struct(
        &f.world.vm,
        "WillowGame.PlayThroughData",
        vec![
            ("PlayThroughNumber", Value::Int(1)),
            ("BalanceDefinitions", Value::array(vec![Value::Object(Some(bal_a)), Value::Object(Some(bal_b))])),
        ],
    );
    put(&mut f.world.vm, gdef, "RegionBalanceData", Value::array(vec![pt0, pt1]));
    put(&mut f.world.vm, objs.globals, "TheGlobalsDefinition", Value::Object(Some(gdef)));

    let preloaded = script.preload_balance_definitions(&mut f.world.vm).unwrap();
    assert_eq!(preloaded.len(), 2, "duplicate balance handles must be deduplicated: {preloaded:?}");

    // Reference mode returns empty without loading anything.
    let mut rf = bridge_fixture("preload-ref", ParityMode::Reference);
    let rscript = MissionScript::new(&mut rf.world, &rf.mission).unwrap();
    let loads = rf.world.vm.defs.load_transitions();
    assert!(rscript.preload_balance_definitions(&mut rf.world.vm).unwrap().is_empty());
    assert_eq!(rf.world.vm.defs.load_transitions(), loads);
}
