//! Wave 22 #4 synthetic unit & E2E tests for `ow-mission` (`bridge.rs` and `balance_refresh.rs`):
//! - Preserves every strict `ParityMode::Reference` refusal unchanged.
//! - Verifies `balance_refresh::plan_bounded_off` skips unresident handles (`mission`, `globals definition`,
//!   `DlcExpansion`, `BalanceDefinitions` entries) and decode-skipped properties (`DlcExpansion`, `RegionBalanceData`,
//!   `BalanceByRegion`, `RegionGameStages`) with bounded issue tracking & deterministic fallback telemetry while
//!   preserving strict preflight errors.
//! - Verifies opt-in `BoundedBalanceRefreshOff` through `MissionScript::n_refresh_balance` and
//!   `preload_balance_definitions`, including ring & log capping.
//! - Verifies bounded `MissionTracker.RegisterMissionObserver` deduplication & cap and `BridgeTelemetrySnapshot`.
//! - Verifies seamless Chapter 1–4 (`Glacial_P -> SouthernShelf_P -> Ice_P -> Sanctuary_P`) `MissionScript::adopt`
//!   handoffs in `ParityMode::Off` with preserved `MissionPlaythroughs` and bounded telemetry.
//!
//! All fixtures use invented synthetic values (AGENTS.md rule 9).
//! AI-assisted (Antigravity / remote zuhuPC worker).

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};

use ow_attr::AttributeSystem;
use ow_behavior::provider::BehaviorError;
use ow_core::{Missing, ObjectPath, PackageName, ParityMode};
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_mission::balance_refresh::{
    self, CONTROLLER_CLASS, FALLBACK_TELEMETRY_PREFIX, MAX_BOUNDED_ISSUES, MISSION_CLASS, NEGATIVE, Outcome,
};
use ow_mission::bridge::{
    BOUNDED_BALANCE_REFRESH_CAP_LINE, BOUNDED_BALANCE_REFRESH_INPUT, MAX_BALANCE_REFRESH_TELEMETRY_EVENTS,
    MAX_BALANCE_REFRESH_TELEMETRY_LOG_LINES, MAX_ITEM_SPAWNED_TELEMETRY_EVENTS, MAX_MISSION_OBSERVERS,
    MISSION_OBSERVERS_CAP_LINE, MISSION_REWARD_TELEMETRY_SOURCE, MissionScript, balance_refresh_telemetry_snapshot,
    enable_bounded_balance_refresh_off, enable_item_spawned_telemetry_no_op, item_spawned_telemetry_snapshot,
    record_item_spawned_telemetry, world,
};
use ow_mission::tracker::MissionSystem;
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{ObjRef, PropAddr};
use ow_object::value::Value;
use ow_package::testkit::reflect::{toy_array_of, toy_struct};
use ow_package::testkit::script::{Asm, FunctionSpec, Param, ScriptToy};
use ow_package::testkit::{Export, PackageBuilder, ints};
use ow_vm::api::Vm;
use ow_vm::error::VmError;
use ow_world::world::World;

static NEXT: AtomicU32 = AtomicU32::new(0);

const KINDS: [&str; 9] = ["Byte", "Object", "Bool", "Float", "Array", "Struct", "Name", "Int", "Str"];
const NATIVE: u32 = 0x400 | 0x20000;
const STATIC: u32 = 0x2000;
const SCRIPT: u32 = 0x1 | 0x2 | 0x20000;
const ROLES: [&str; 4] = ["ROLE_None", "ROLE_SimulatedProxy", "ROLE_AutonomousProxy", "ROLE_Authority"];

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "ow-mission-w22-{tag}-{}-{}",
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
    t.prop("Int", actor, "Physics", 0, 0);
    t.prop("Bool", actor, "bHidden", 0, 0);
    t.prop("Bool", actor, "bCollideActors", 0, 0);
    t.prop("Bool", actor, "bBlockActors", 0, 0);
    t.prop("Bool", actor, "bProjTarget", 0, 0);
    t.prop("Bool", actor, "bDeleteMe", 0, 0);
    t.prop("Float", actor, "DrawScale", 0, 0);
    toy_array_of(&mut t, actor, "Touching", "Object", actor);
    native(&mut t, actor, "IsPlayerOwned", &[], Some(("Bool", 0)), NATIVE);
    enum_export(&mut t, actor, "ENetRole", &ROLES);

    let pawn = t.class("Pawn", actor);
    t.prop("Object", pawn, "Controller", 0, object);
    let info = t.class("Info", actor);
    let gri = t.class("GameReplicationInfo", info);
    toy_array_of(&mut t, gri, "PRIArray", "Object", object);
    let wi = t.class("WorldInfo", info);
    t.prop("Object", wi, "GRI", 0, gri);
    t.prop("Object", wi, "ControllerList", 0, object);
    native(&mut t, wi, "IsMenuLevel", &[], Some(("Bool", 0)), NATIVE);
    let pri = t.class("PlayerReplicationInfo", info);
    t.prop("Object", pri, "Owner", 0, object);
    let controller = t.class("Controller", actor);
    t.prop("Object", controller, "PlayerReplicationInfo", 0, pri);
    t.prop("Object", controller, "Pawn", 0, pawn);
    t.prop("Object", controller, "NextController", 0, controller);
    let pc = t.class("PlayerController", controller);
    native(&mut t, pc, "IsPrimaryPlayer", &[], Some(("Bool", 0)), NATIVE);

    let geg = t.class("GearboxEngineGlobals", object);
    native(&mut t, geg, "GetGearboxEngineGlobals", &[], Some(("Object", geg)), NATIVE | STATIC);
    t.build()
}

fn gbx_pkg() -> Vec<u8> {
    let mut t = ScriptToy::new(&KINDS);
    let object = object_import(&mut t.p);
    let gg = t.class("GearboxGlobals", object);
    native(&mut t, gg, "GetGearboxGlobals", &[], Some(("Object", gg)), NATIVE | STATIC);
    native(&mut t, gg, "GetBehaviorKernel", &[], Some(("Object", object)), NATIVE);
    let bb = t.class("BehaviorBase", object);
    native(&mut t, bb, "RunBehaviors", &[], None, NATIVE);
    t.build()
}

fn willow_pkg() -> Vec<u8> {
    let mut t = ScriptToy::new(&KINDS);
    let core = t.p.add_import("Core", "Package", 0, "Core");
    let object = t.p.add_import("Core", "Class", core, "Object");
    let eng = t.p.add_import("Core", "Package", 0, "Engine");
    let eng_wi = t.p.add_import("Engine", "Class", eng, "WorldInfo");
    let eng_gri = t.p.add_import("Engine", "Class", eng, "GameReplicationInfo");
    let eng_pri = t.p.add_import("Engine", "Class", eng, "PlayerReplicationInfo");
    let eng_pc = t.p.add_import("Engine", "Class", eng, "PlayerController");
    let eng_pawn = t.p.add_import("Engine", "Class", eng, "Pawn");
    let gbx = t.p.add_import("Core", "Package", 0, "GearboxFramework");
    let gbx_gg = t.p.add_import("GearboxFramework", "Class", gbx, "GearboxGlobals");

    let region = t.class("RegionDefinition", object);
    let mission_def = t.class("MissionDefinition", object);
    let dlc_exp = t.class("DownloadableExpansionDefinition", object);
    t.prop("Object", mission_def, "DlcExpansion", 0, dlc_exp);
    t.prop("Str", mission_def, "MissionName", 0, 0);
    t.prop("Bool", mission_def, "bRepeatable", 0, 0);
    t.prop("Bool", mission_def, "bPlotCritical", 0, 0);
    t.prop("Bool", mission_def, "bGameStageLocked", 0, 0);
    t.prop("Int", mission_def, "GameStage", 0, 0);
    t.prop("Int", mission_def, "MissionNumber", 0, 0);
    toy_array_of(&mut t, mission_def, "Dependencies", "Object", mission_def);
    t.prop("Object", mission_def, "NextMissionInChain", 0, mission_def);
    let osd_cls = t.class("MissionObjectiveSetDefinition", object);
    toy_array_of(&mut t, mission_def, "ObjectiveSetDefs", "Object", osd_cls);
    native(&mut t, mission_def, "GetExperienceReward", &[param("Object", "PC", object), param("Bool", "bAlt", 0)], Some(("Int", 0)), NATIVE);
    native(&mut t, mission_def, "GetGameStage", &[], Some(("Int", 0)), NATIVE);
    native(&mut t, mission_def, "GetCurrencyRewardType", &[param("Bool", "bAlt", 0)], Some(("Byte", 0)), NATIVE);
    native(&mut t, mission_def, "GetCurrencyReward", &[param("Object", "PC", object), param("Bool", "bAlt", 0)], Some(("Int", 0)), NATIVE);
    native(&mut t, mission_def, "ShouldGrantAlternateReward", &[param("Array", "P", 0)], Some(("Bool", 0)), NATIVE);
    native(&mut t, mission_def, "GetItemRewardsForPlayer", &[param("Object", "PC", object), param("Struct", "R", 0)], None, NATIVE);
    native(&mut t, mission_def, "GetObjectiveCount", &[], Some(("Int", 0)), NATIVE);
    native(&mut t, mission_def, "IsMissionObjectiveComplete", &[param("Object", "O", object), param("Array", "P", 0)], Some(("Bool", 0)), NATIVE);
    native(&mut t, mission_def, "IsObjectiveSetActive", &[param("Object", "S", object), param("Array", "P", 0)], Some(("Bool", 0)), NATIVE);

    let adj = toy_struct(&mut t, 0, "MissionStateBalanceAdjustment", None);
    t.prop("Object", adj, "Mission", 0, mission_def);
    let reg_bal = toy_struct(&mut t, 0, "RegionBalanceData", None);
    t.prop("Object", reg_bal, "Region", 0, region);
    toy_array_of(&mut t, reg_bal, "MissionOverrides", "Struct", adj);
    let bal_def = t.class("GameBalanceDefinition", object);
    toy_array_of(&mut t, bal_def, "BalanceByRegion", "Struct", reg_bal);

    let pt_data = toy_struct(&mut t, 0, "PlayThroughData", None);
    t.prop("Int", pt_data, "PlayThroughNumber", 0, 0);
    toy_array_of(&mut t, pt_data, "BalanceDefinitions", "Object", bal_def);

    let globals_def = t.class("GlobalsDefinition", object);
    t.prop("Float", globals_def, "PlayerInteractionDistance", 0, 0);
    toy_array_of(&mut t, globals_def, "RegionBalanceData", "Struct", pt_data);
    toy_array_of(&mut t, dlc_exp, "RegionBalanceData", "Struct", pt_data);

    let globals = t.class("WillowGlobals", gbx_gg);
    t.prop("Object", globals, "TheGlobalsDefinition", 0, globals_def);
    native(&mut t, globals, "GetWillowGlobals", &[], Some(("Object", globals)), NATIVE | STATIC);
    native(&mut t, globals, "GetGlobalsDefinition", &[], Some(("Object", globals_def)), NATIVE | STATIC);

    let im = t.class("IMission", object);
    let mspd = toy_struct(&mut t, im, "MissionStatusPlayerData", None);
    t.prop("Object", mspd, "MissionDef", 0, mission_def);
    t.prop("Byte", mspd, "Status", 0, 0);
    t.prop("Int", mspd, "GameStage", 0, 0);
    t.prop("Bool", mspd, "bHasBeenViewedInLog", 0, 0);
    toy_array_of(&mut t, mspd, "ObjectivesProgress", "Int", 0);

    let mpd = toy_struct(&mut t, 0, "MissionPlaythroughData", None);
    toy_array_of(&mut t, mpd, "MissionList", "Struct", mspd);
    t.prop("Int", mpd, "PlayThroughNumber", 0, 0);

    let rgs = toy_struct(&mut t, 0, "RegionGameStageData", None);
    t.prop("Object", rgs, "RegionDef", 0, region);
    t.prop("Int", rgs, "GameStage", 0, 0);
    t.prop("Int", rgs, "PlaythroughIdx", 0, 0);

    let tracker = t.class("MissionTracker", object);
    t.prop("Byte", tracker, "Role", 0, 0);
    t.prop("Bool", tracker, "bDataValidated", 0, 0);
    toy_array_of(&mut t, tracker, "MissionList", "Struct", mspd);
    native(&mut t, tracker, "ActivateMission", &[param("Object", "M", mission_def)], None, NATIVE);
    native(&mut t, tracker, "CompleteMission", &[param("Object", "M", mission_def)], None, NATIVE);
    native(&mut t, tracker, "PlayTurnIn", &[param("Object", "M", mission_def)], None, NATIVE);
    native(&mut t, tracker, "GetMissionStatus", &[param("Object", "M", mission_def)], Some(("Byte", 0)), NATIVE);
    native(&mut t, tracker, "CanStartMission", &[param("Object", "M", mission_def)], Some(("Bool", 0)), NATIVE);
    native(&mut t, tracker, "CanEndMission", &[param("Object", "M", mission_def)], Some(("Bool", 0)), NATIVE);
    native(&mut t, tracker, "GetCompletedBranch", &[param("Object", "M", mission_def)], Some(("Int", 0)), NATIVE);
    native(&mut t, tracker, "IsDataValid", &[], Some(("Bool", 0)), NATIVE);
    native(&mut t, tracker, "ValidateData", &[], None, NATIVE);
    native(&mut t, tracker, "IsMissionObjectiveActive", &[param("Object", "O", object)], Some(("Bool", 0)), NATIVE);
    native(&mut t, tracker, "IsMissionObjectiveComplete", &[param("Object", "O", object)], Some(("Bool", 0)), NATIVE);
    native(&mut t, tracker, "IsObjectiveSetActive", &[param("Object", "S", object)], Some(("Bool", 0)), NATIVE);
    native(&mut t, tracker, "GetObjectiveData", &[param("Object", "M", mission_def)], Some(("Bool", 0)), NATIVE);
    native(&mut t, tracker, "UpdateObjective", &[param("Object", "O", object), param("Int", "V", 0)], None, NATIVE);
    native(&mut t, tracker, "RegisterMissionObserver", &[param("Object", "O", object), param("Object", "M", mission_def)], None, NATIVE);
    native(&mut t, tracker, "GetObjectivesProgress", &[param("Object", "M", mission_def)], Some(("Bool", 0)), NATIVE);
    native(&mut t, tracker, "GetActivePrimaryObjectiveSet", &[param("Object", "M", mission_def)], Some(("Object", object)), NATIVE);
    native(&mut t, tracker, "GetAllMissions", &[], None, NATIVE);
    native(&mut t, tracker, "AllExpansionSideMissionsComplete", &[param("Object", "C", object), param("Object", "E", object)], Some(("Bool", 0)), NATIVE);

    let wgri = t.class("WillowGameReplicationInfo", eng_gri);
    t.prop("Object", wgri, "MissionTracker", 0, tracker);
    let wpri = t.class("WillowPlayerReplicationInfo", eng_pri);
    t.prop("Int", wpri, "ExpLevel", 0, 0);
    t.prop("Int", wpri, "ExpPointsNextLevelAt", 0, 0);
    t.prop("Int", wpri, "GeneralSkillPoints", 0, 0);
    let wpawn = t.class("WillowPlayerPawn", eng_pawn);
    t.prop("Int", wpawn, "GameStage", 0, 0);
    let pclass = t.class("PlayerClassDefinition", object);
    let wpc = t.class("WillowPlayerController", eng_pc);
    toy_array_of(&mut t, wpc, "MissionPlaythroughs", "Struct", mpd);
    toy_array_of(&mut t, wpc, "RegionGameStages", "Struct", rgs);
    t.prop("Object", wpc, "PlayerClass", 0, pclass);
    t.prop("Int", wpc, "CurrentPlaythrough", 0, 0);
    native(&mut t, wpc, "NativeGetMissionIndex", &[param("Object", "M", mission_def)], Some(("Int", 0)), NATIVE);
    native(&mut t, wpc, "GetCurrentPlaythrough", &[], Some(("Int", 0)), NATIVE);
    native(&mut t, wpc, "UpdateLcdMissionStatus", &[], None, NATIVE);
    native(&mut t, wpc, "GetHUDMovie", &[], Some(("Object", object)), NATIVE);
    native(&mut t, wpc, "PlayUIAkEvent", &[param("Object", "E", object)], None, NATIVE);
    native(&mut t, wpc, "GetMissionTracker", &[], Some(("Object", tracker)), NATIVE);
    native(&mut t, wpc, "GetExpPoints", &[], Some(("Int", 0)), NATIVE);
    native(&mut t, wpc, "GetMaxExpLevel", &[], Some(("Int", 0)), NATIVE);
    native(&mut t, wpc, "GetExpPointsRequiredForLevel", &[param("Int", "L", 0)], Some(("Int", 0)), NATIVE);
    native(&mut t, wpc, "ExpEarn", &[param("Int", "A", 0), param("Byte", "S", 0), param("Byte", "T", 0)], None, NATIVE);
    native(&mut t, wpc, "ApplyExpPointsToExpLevel", &[param("Bool", "C", 0)], None, NATIVE);
    native(&mut t, wpc, "GetPlayerInteractionDistance", &[], Some(("Float", 0)), NATIVE);
    native(&mut t, wpc, "RefreshBalanceDataFromMissionCompletion", &[param("Object", "M", mission_def)], Some(("Bool", 0)), NATIVE);
    t.function(wpc, "ClientValidateMissionData", &[], None, &[], &FunctionSpec::new(SCRIPT, "ClientValidateMissionData"), |_| {
        let mut a = Asm::new();
        a.stmt().return_nothing();
        a.end();
        Some(a)
    });
    empty_script(&mut t, wpc, "UpdateMissionStatus", &[param("Object", "M", mission_def), param("Byte", "S", 0)]);
    empty_script(&mut t, wpc, "UpdateMissionObjective", &[param("Object", "O", object), param("Int", "B", 0)]);
    empty_script(&mut t, wpc, "AcceptMission", &[param("Object", "M", mission_def), param("Object", "D", object)]);
    empty_script(&mut t, wpc, "ServerCompleteMission", &[param("Object", "M", mission_def), param("Object", "D", object)]);
    empty_script(&mut t, wpc, "IsMissionMoviePlaying", &[]);
    empty_script(&mut t, wpc, "ExpLevelUp", &[param("Bool", "bCheated", 0)]);

    let observer = t.class("ToyObserver", object);
    empty_script(&mut t, observer, "MissionReactionLevelLoad", &[param("Object", "T", tracker), param("Object", "M", mission_def)]);

    let lev = t.class("WillowLeviathanService", object);
    native(
        &mut t,
        lev,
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

    // Exports used for lazy/unloaded and decode-skipped tests.
    let mut empty = ints(&[0]);
    empty.extend_from_slice(&t.none);
    let lazy_exp = t.p.add_export(bal_def, "Balance_LazyExp", empty.clone());
    let mut h_pl = ints(&[0]);
    h_pl.extend_from_slice(&t.p.object_tag("Ref", lazy_exp));
    h_pl.extend_from_slice(&t.none);
    let holder_cls = t.class("ToyHolder", object);
    t.prop("Object", holder_cls, "Ref", 0, object);
    t.p.add_export(holder_cls, "Holder", h_pl);

    let mut bad_bal = ints(&[0]);
    bad_bal.extend_from_slice(&t.p.str_tag("BalanceByRegion", "bad-decode-type"));
    bad_bal.extend_from_slice(&t.none);
    t.p.add_export(bal_def, "Balance_SkippedDecode", bad_bal);

    let mut bad_gd = ints(&[0]);
    bad_gd.extend_from_slice(&t.p.str_tag("RegionBalanceData", "bad-decode-type"));
    bad_gd.extend_from_slice(&t.none);
    t.p.add_export(globals_def, "Globals_SkippedRBD", bad_gd);

    let mut bad_m = ints(&[0]);
    bad_m.extend_from_slice(&t.p.str_tag("DlcExpansion", "bad-decode-type"));
    bad_m.extend_from_slice(&t.none);
    t.p.add_export(mission_def, "Mission_SkippedDlc", bad_m);

    let mut bad_pc = ints(&[0]);
    bad_pc.extend_from_slice(&t.p.str_tag("RegionGameStages", "bad-decode-type"));
    bad_pc.extend_from_slice(&t.none);
    t.p.add_export(wpc, "PC_SkippedStages", bad_pc);

    let mut m_pl = ints(&[0]);
    m_pl.extend_from_slice(&t.p.str_tag("MissionName", "ToyChapterMission"));
    m_pl.extend_from_slice(&t.none);
    t.p.add_export(mission_def, "M_Chapter", m_pl);

    let mut gd_pl = ints(&[0]);
    gd_pl.extend_from_slice(&t.p.tag("PlayerInteractionDistance", "FloatProperty", &420.0f32.to_le_bytes()));
    gd_pl.extend_from_slice(&t.none);
    t.p.add_export(globals_def, "GD_Globals", gd_pl);

    let _ = (eng_wi,);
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
    let core = core_pkg();
    let eng = engine_pkg();
    let gbx = gbx_pkg();
    let willow = willow_pkg();
    let files = [
        ("Core.upk", core.as_slice()),
        ("Engine.upk", eng.as_slice()),
        ("GearboxFramework.upk", gbx.as_slice()),
        ("WillowGame.upk", willow.as_slice()),
    ];
    let defs = DefStore::from_synthetic(&dir, &files, IdentityPolicy::FirstInScanOrder, mode).unwrap();
    let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), mode);
    let m_def = vm
        .defs
        .find(&mut vm.space, &ObjectPath::parse("WillowGame.M_Chapter").unwrap())
        .unwrap()
        .unwrap();
    let mut w = world(vm).unwrap();
    ow_vm::natives_core::register(&mut w.vm).unwrap();
    let pkg = PackageName::parse("WillowGame").unwrap();
    let mission = MissionSystem::new(&mut w.vm, &pkg, "M_Chapter").unwrap();
    let _ = m_def;
    BridgeFixture { world: w, mission, dir }
}

fn new_obj(vm: &mut Vm, class_path: &str) -> ObjRef {
    let cls = vm.find_class(class_path).unwrap();
    vm.space.alloc(cls, "Obj", None, Origin::Runtime).unwrap()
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
    let sid = vm.space.classes.struct_by_path(path).unwrap();
    let mut v = vm.space.classes.struct_defaults(sid).unwrap();
    for (n, x) in fields {
        let id = vm.space.names.find(n).unwrap();
        let (i, _) = vm.space.classes.struct_layout(sid).unwrap().field(id).unwrap();
        v.struct_mut().unwrap().fields[i as usize] = x;
    }
    v
}

struct MapObjs {
    controller: ObjRef,
    globals: ObjRef,
    tracker: ObjRef,
}

fn setup_map_world(f: &mut BridgeFixture, existing_playthroughs: usize) -> MapObjs {
    let wi = new_obj(&mut f.world.vm, "Engine.WorldInfo");
    let gri = new_obj(&mut f.world.vm, "WillowGame.WillowGameReplicationInfo");
    let tracker = new_obj(&mut f.world.vm, "WillowGame.MissionTracker");
    let controller = new_obj(&mut f.world.vm, "WillowGame.WillowPlayerController");
    let pri = new_obj(&mut f.world.vm, "WillowGame.WillowPlayerReplicationInfo");
    let globals = new_obj(&mut f.world.vm, "WillowGame.WillowGlobals");
    put(&mut f.world.vm, gri, "MissionTracker", Value::Object(Some(tracker)));
    put(&mut f.world.vm, wi, "GRI", Value::Object(Some(gri)));
    put(&mut f.world.vm, controller, "PlayerReplicationInfo", Value::Object(Some(pri)));
    put(&mut f.world.vm, controller, "WorldInfo", Value::Object(Some(wi)));
    if existing_playthroughs > 0 {
        let records: Vec<Value> = (0..existing_playthroughs)
            .map(|i| {
                make_struct(
                    &f.world.vm,
                    "WillowGame.MissionPlaythroughData",
                    vec![("PlayThroughNumber", Value::Int(i as i32)), ("MissionList", Value::array(Vec::new()))],
                )
            })
            .collect();
        put(&mut f.world.vm, controller, "MissionPlaythroughs", Value::array(records));
    }
    f.world.actors().borrow_mut().place_world_info(wi).unwrap();
    f.world.actors().borrow_mut().add_local_player(controller).unwrap();
    f.world.query().borrow_mut().set_globals(globals);
    ow_inventory::globals::register(&mut f.world.vm).unwrap();
    ow_behavior::kernel::natives::register_kernel_getter(&mut f.world.vm).unwrap();
    MapObjs { controller, globals, tracker }
}

// ---------------------------------------------------------------------------------------------------------------
// 1. Strict ParityMode::Reference refusals remain 100% intact
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn reference_mode_keeps_all_strict_refusals() {
    let mut rf = bridge_fixture("ref-strict", ParityMode::Reference);
    let _objs = setup_map_world(&mut rf, 0);

    // Adopt is strictly refused in Reference.
    match MissionScript::adopt(&mut rf.world, &rf.mission).unwrap_err() {
        BehaviorError::Vm(VmError::NotYet(n)) => assert_eq!(n.missing, Missing::NotPorted),
        other => panic!("expected NotPorted on Reference adopt, got {other:?}"),
    }

    // Opt-in Off telemetry & bounded balance refresh APIs strictly refuse Reference.
    assert!(matches!(
        enable_bounded_balance_refresh_off(&mut rf.world.vm),
        Err(VmError::Registration { .. })
    ));
    assert!(matches!(
        balance_refresh_telemetry_snapshot(&rf.world.vm),
        Err(VmError::Registration { .. })
    ));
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

    // Fresh Reference bridge keeps telemetry unbounded (`bounded == false`) and preload inert.
    let mut rf2 = bridge_fixture("ref-bridge", ParityMode::Reference);
    let script = MissionScript::new(&mut rf2.world, &rf2.mission).unwrap();
    assert!(!script.telemetry_snapshot().bounded);
    let loads = rf2.world.vm.defs.load_transitions();
    assert!(script.preload_balance_definitions(&mut rf2.world.vm).unwrap().is_empty());
    assert_eq!(rf2.world.vm.defs.load_transitions(), loads);

    // balance_refresh::plan & plan_bounded_off both strictly refuse Reference with zero writes.
    let pc = script.player_controller();
    let m = rf2.mission.definition();
    let g = new_obj(&mut rf2.world.vm, "WillowGame.GlobalsDefinition");
    let before = rf2.world.vm.space.heap.committed_writes();
    assert!(matches!(
        balance_refresh::plan(&rf2.world.vm, pc, &Value::Object(Some(m)), Some(g), 0),
        Err(VmError::NotYet(ref n)) if n.missing == Missing::NotPorted
    ));
    assert!(matches!(
        balance_refresh::plan_bounded_off(&rf2.world.vm, pc, &Value::Object(Some(m)), Some(g), 0),
        Err(VmError::NotYet(ref n)) if n.missing == Missing::NotPorted
    ));
    assert_eq!(rf2.world.vm.space.heap.committed_writes(), before);
}

// ---------------------------------------------------------------------------------------------------------------
// 2. balance_refresh::plan_bounded_off handles unresident & decode-skipped objects cleanly
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn balance_refresh_bounded_off_skips_unresident_and_decode_skipped_owners() {
    let mut f = bridge_fixture("bal-owners", ParityMode::Off);
    let vm = &mut f.world.vm;
    let pc = new_obj(vm, CONTROLLER_CLASS);
    let m = new_obj(vm, MISSION_CLASS);
    let g = new_obj(vm, "WillowGame.GlobalsDefinition");
    let reg = new_obj(vm, "WillowGame.RegionDefinition");
    let dlc = new_obj(vm, "WillowGame.DownloadableExpansionDefinition");
    let bal_ok = new_obj(vm, "WillowGame.GameBalanceDefinition");

    let holder = vm.defs.find(&mut vm.space, &ObjectPath::parse("WillowGame.Holder").unwrap()).unwrap().unwrap();
    let Value::Object(Some(lazy)) = get(vm, holder, "Ref") else { panic!("missing Ref") };
    let skipped_bal = vm
        .defs
        .find(&mut vm.space, &ObjectPath::parse("WillowGame.Balance_SkippedDecode").unwrap())
        .unwrap()
        .unwrap();
    let skipped_gd = vm
        .defs
        .find(&mut vm.space, &ObjectPath::parse("WillowGame.Globals_SkippedRBD").unwrap())
        .unwrap()
        .unwrap();
    let skipped_m = vm
        .defs
        .find(&mut vm.space, &ObjectPath::parse("WillowGame.Mission_SkippedDlc").unwrap())
        .unwrap()
        .unwrap();
    let skipped_pc = vm
        .defs
        .find(&mut vm.space, &ObjectPath::parse("WillowGame.PC_SkippedStages").unwrap())
        .unwrap()
        .unwrap();

    // Unresident mission handle: strict plan refuses LayerAbsent, bounded_off skips cleanly with summary_line.
    let mission_cls = vm.find_class(MISSION_CLASS).unwrap();
    let lazy_mission = vm.space.alloc_stand_in(
        mission_cls,
        "LazyMission",
        Origin::Resource { package: 0, index: 77 },
    ).unwrap();
    assert!(matches!(
        balance_refresh::plan(vm, pc, &Value::Object(Some(lazy_mission)), Some(g), 0),
        Err(VmError::NotYet(ref n)) if matches!(n.missing, Missing::LayerAbsent(_))
    ));
    let out_m = balance_refresh::plan_bounded_off(vm, pc, &Value::Object(Some(lazy_mission)), Some(g), 0).unwrap();
    assert_eq!(out_m.outcome, Outcome { matched: false, stages: None });
    assert_eq!(out_m.unloaded_balances.len(), 1);
    assert!(out_m.summary_line("M_Lazy").unwrap().starts_with(FALLBACK_TELEMETRY_PREFIX));

    // Unresident globals definition: strict plan refuses LayerAbsent, bounded_off skips cleanly.
    assert!(matches!(
        balance_refresh::plan(vm, pc, &Value::Object(Some(m)), Some(lazy), 0),
        Err(VmError::NotYet(ref n)) if matches!(n.missing, Missing::LayerAbsent(_))
    ));
    let out_g = balance_refresh::plan_bounded_off(vm, pc, &Value::Object(Some(m)), Some(lazy), 0).unwrap();
    assert_eq!(out_g.outcome, Outcome { matched: false, stages: None });
    assert_eq!(out_g.unloaded_balances.len(), 1);

    // Unresident DlcExpansion: strict plan refuses LayerAbsent, bounded_off skips cleanly.
    let dlc_cls = vm.find_class("WillowGame.DownloadableExpansionDefinition").unwrap();
    let lazy_dlc = vm.space.alloc_stand_in(
        dlc_cls,
        "LazyDlc",
        Origin::Resource { package: 0, index: 88 },
    ).unwrap();
    put(vm, m, "DlcExpansion", Value::Object(Some(lazy_dlc)));
    assert!(matches!(
        balance_refresh::plan(vm, pc, &Value::Object(Some(m)), Some(g), 0),
        Err(VmError::NotYet(ref n)) if matches!(n.missing, Missing::LayerAbsent(_))
    ));
    let out_d = balance_refresh::plan_bounded_off(vm, pc, &Value::Object(Some(m)), Some(g), 0).unwrap();
    assert_eq!(out_d.outcome, Outcome { matched: false, stages: None });
    assert_eq!(out_d.unloaded_balances.len(), 1);
    put(vm, m, "DlcExpansion", Value::Object(None));
    let _ = dlc;

    // Decode-skipped DlcExpansion on mission: strict refuses NotRead, bounded_off skips cleanly.
    assert!(matches!(
        balance_refresh::plan(vm, pc, &Value::Object(Some(skipped_m)), Some(g), 0),
        Err(VmError::NotYet(ref n)) if n.missing == Missing::NotRead
    ));
    let out_sm = balance_refresh::plan_bounded_off(vm, pc, &Value::Object(Some(skipped_m)), Some(g), 0).unwrap();
    assert_eq!(out_sm.outcome, Outcome { matched: false, stages: None });
    assert_eq!(out_sm.skipped_balances, vec!["WillowGame.Mission_SkippedDlc.DlcExpansion"]);

    // Decode-skipped RegionBalanceData on globals: strict refuses NotRead, bounded_off skips cleanly.
    assert!(matches!(
        balance_refresh::plan(vm, pc, &Value::Object(Some(m)), Some(skipped_gd), 0),
        Err(VmError::NotYet(ref n)) if n.missing == Missing::NotRead
    ));
    let out_sg = balance_refresh::plan_bounded_off(vm, pc, &Value::Object(Some(m)), Some(skipped_gd), 0).unwrap();
    assert_eq!(out_sg.outcome, Outcome { matched: false, stages: None });
    assert_eq!(out_sg.skipped_balances, vec!["WillowGame.Globals_SkippedRBD.RegionBalanceData"]);

    // Decode-skipped RegionGameStages on controller after matching override: strict refuses NotRead, bounded_off returns matched=true, stages=None.
    let ov = make_struct(vm, "WillowGame.MissionStateBalanceAdjustment", vec![("Mission", Value::Object(Some(m)))]);
    let rb = make_struct(vm, "WillowGame.RegionBalanceData", vec![("Region", Value::Object(Some(reg))), ("MissionOverrides", Value::array(vec![ov]))]);
    put(vm, bal_ok, "BalanceByRegion", Value::array(vec![rb]));
    let pt_ok_only = make_struct(
        vm,
        "WillowGame.PlayThroughData",
        vec![("PlayThroughNumber", Value::Int(0)), ("BalanceDefinitions", Value::array(vec![Value::Object(Some(bal_ok))]))],
    );
    put(vm, g, "RegionBalanceData", Value::array(vec![pt_ok_only]));
    assert!(matches!(
        balance_refresh::plan(vm, skipped_pc, &Value::Object(Some(m)), Some(g), 0),
        Err(VmError::NotYet(ref n)) if n.missing == Missing::NotRead
    ));
    let pt = make_struct(
        vm,
        "WillowGame.PlayThroughData",
        vec![
            ("PlayThroughNumber", Value::Int(0)),
            ("BalanceDefinitions", Value::array(vec![Value::Object(Some(lazy)), Value::Object(Some(skipped_bal)), Value::Object(Some(bal_ok))])),
        ],
    );
    put(vm, g, "RegionBalanceData", Value::array(vec![pt]));
    assert!(matches!(
        balance_refresh::plan(vm, skipped_pc, &Value::Object(Some(m)), Some(g), 0),
        Err(VmError::NotYet(ref n)) if matches!(n.missing, Missing::LayerAbsent(_))
    ));
    let out_sp = balance_refresh::plan_bounded_off(vm, skipped_pc, &Value::Object(Some(m)), Some(g), 0).unwrap();
    assert_eq!(out_sp.outcome, Outcome { matched: true, stages: None });
    assert_eq!(out_sp.unloaded_balances.len(), 1);
    assert_eq!(out_sp.skipped_balances.len(), 2);
    assert!(out_sp.has_issues());

    // Strict preflight errors still hold in plan_bounded_off.
    match balance_refresh::plan_bounded_off(vm, pc, &Value::Object(Some(m)), Some(g), -1).unwrap_err() {
        VmError::Script { message, .. } => assert!(message.contains(NEGATIVE), "{message}"),
        other => panic!("expected negative index Script error, got {other:?}"),
    }
    let many: Vec<Value> = (0..(MAX_BOUNDED_ISSUES + 9)).map(|_| Value::Object(Some(lazy))).collect();
    let pt_many = make_struct(vm, "WillowGame.PlayThroughData", vec![("PlayThroughNumber", Value::Int(0)), ("BalanceDefinitions", Value::array(many))]);
    put(vm, g, "RegionBalanceData", Value::array(vec![pt_many]));
    let cap_out = balance_refresh::plan_bounded_off(vm, pc, &Value::Object(Some(m)), Some(g), 0).unwrap();
    assert_eq!(cap_out.unloaded_balances.len(), MAX_BOUNDED_ISSUES);
    assert!(cap_out.issues_truncated);
}

// ---------------------------------------------------------------------------------------------------------------
// 3. Opt-in BoundedBalanceRefreshOff ring/log cap & Chapter 1-4 MissionScript::adopt handoff E2E
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn bounded_balance_refresh_opt_in_and_log_cap_in_off() {
    let mut f = bridge_fixture("br-cap", ParityMode::Off);
    let objs = setup_map_world(&mut f, 0);
    let _script = MissionScript::adopt(&mut f.world, &f.mission).unwrap();
    let refresh_fn = f
        .world
        .vm
        .find_function("WillowGame.WillowPlayerController.RefreshBalanceDataFromMissionCompletion")
        .unwrap();
    let m_def = f.mission.definition();

    // Disabled by default: adopted world with unset TheGlobalsDefinition refuses strictly.
    assert_eq!(balance_refresh_telemetry_snapshot(&f.world.vm).unwrap(), None);
    assert!(matches!(
        f.world.vm.call(refresh_fn, Some(objs.controller), vec![Value::Object(Some(m_def))]),
        Err(VmError::NotYet(ref n)) if n.missing == Missing::NotRead
    ));

    // Enable once, check input line, refuse duplicate.
    enable_bounded_balance_refresh_off(&mut f.world.vm).unwrap();
    assert_eq!(f.world.vm.log.last().map(String::as_str), Some(BOUNDED_BALANCE_REFRESH_INPUT));
    assert!(matches!(
        enable_bounded_balance_refresh_off(&mut f.world.vm),
        Err(VmError::Registration { .. })
    ));

    // Flood fallback calls past MAX_BALANCE_REFRESH_TELEMETRY_LOG_LINES to verify strict ring & log caps.
    let log_start = f.world.vm.log.len();
    let total = MAX_BALANCE_REFRESH_TELEMETRY_LOG_LINES + 10;
    for _ in 0..total {
        let res = f
            .world
            .vm
            .call(refresh_fn, Some(objs.controller), vec![Value::Object(Some(m_def))])
            .unwrap();
        assert_eq!(res.ret, Value::Bool(false));
    }

    let snap = balance_refresh_telemetry_snapshot(&f.world.vm).unwrap().unwrap();
    assert_eq!(snap.total_calls, total as u64);
    assert_eq!(snap.total_fallbacks, total as u64);
    assert_eq!(snap.unloaded_skipped, total as u64);
    assert_eq!(snap.decode_skipped, 0);
    assert_eq!(snap.recent_issues.len(), MAX_BALANCE_REFRESH_TELEMETRY_EVENTS);
    assert_eq!(snap.dropped_oldest, (total - MAX_BALANCE_REFRESH_TELEMETRY_EVENTS) as u64);
    assert!(snap.log_capped);

    let new_lines = &f.world.vm.log[log_start..];
    assert_eq!(new_lines.len(), MAX_BALANCE_REFRESH_TELEMETRY_LOG_LINES + 1);
    assert_eq!(
        new_lines.iter().filter(|l| l.as_str() == BOUNDED_BALANCE_REFRESH_CAP_LINE).count(),
        1
    );

    // Preload also skips unset TheGlobalsDefinition cleanly when opted in.
    assert!(_script.preload_balance_definitions(&mut f.world.vm).unwrap().is_empty());
}

#[test]
fn chapters_1_to_4_adopt_handoffs_and_bounded_telemetry_in_off() {
    let chapters: [(&str, usize, &str); 4] = [
        ("Glacial_P", 0, "unset_globals"),
        ("SouthernShelf_P", 1, "unloaded_and_skipped"),
        ("Ice_P", 2, "skipped_and_match"),
        ("Sanctuary_P", 3, "resident_match"),
    ];

    for (idx, (map_name, incoming_pts, scenario)) in chapters.iter().enumerate() {
        let mut f = bridge_fixture(&format!("ch-{idx}-{map_name}"), ParityMode::Off);
        let objs = setup_map_world(&mut f, *incoming_pts);
        enable_item_spawned_telemetry_no_op(&mut f.world.vm).unwrap();
        enable_bounded_balance_refresh_off(&mut f.world.vm).unwrap();

        let script = MissionScript::adopt(&mut f.world, &f.mission).unwrap();
        assert!(script.telemetry_snapshot().bounded);
        let pt_count = get(&f.world.vm, objs.controller, "MissionPlaythroughs")
            .elements()
            .map_or(0, <[Value]>::len);
        let expected_playthroughs = (*incoming_pts).max(1);
        assert_eq!(pt_count, expected_playthroughs, "{map_name}: playthrough count preserved/initialized");

        let refresh_fn = f
            .world
            .vm
            .find_function("WillowGame.WillowPlayerController.RefreshBalanceDataFromMissionCompletion")
            .unwrap();
        let m_def = f.mission.definition();
        let reg = new_obj(&mut f.world.vm, "WillowGame.RegionDefinition");
        let st = make_struct(
            &f.world.vm,
            "WillowGame.RegionGameStageData",
            vec![("RegionDef", Value::Object(Some(reg))), ("GameStage", Value::Int((idx + 2) as i32)), ("PlaythroughIdx", Value::Int(0))],
        );
        put(&mut f.world.vm, objs.controller, "RegionGameStages", Value::array(vec![st]));

        match *scenario {
            "unset_globals" => {
                let r = f.world.vm.call(refresh_fn, Some(objs.controller), vec![Value::Object(Some(m_def))]).unwrap();
                assert_eq!(r.ret, Value::Bool(false));
                let bs = balance_refresh_telemetry_snapshot(&f.world.vm).unwrap().unwrap();
                assert_eq!(bs.total_fallbacks, 1);
            }
            "unloaded_and_skipped" | "skipped_and_match" => {
                let holder = f.world.vm.defs.find(&mut f.world.vm.space, &ObjectPath::parse("WillowGame.Holder").unwrap()).unwrap().unwrap();
                let Value::Object(Some(lazy)) = get(&f.world.vm, holder, "Ref") else { panic!("missing Ref") };
                let skipped = f.world.vm.defs.find(&mut f.world.vm.space, &ObjectPath::parse("WillowGame.Balance_SkippedDecode").unwrap()).unwrap().unwrap();
                let good = new_obj(&mut f.world.vm, "WillowGame.GameBalanceDefinition");
                let gdef = new_obj(&mut f.world.vm, "WillowGame.GlobalsDefinition");
                let ov = make_struct(&f.world.vm, "WillowGame.MissionStateBalanceAdjustment", vec![("Mission", Value::Object(Some(m_def)))]);
                let rb = make_struct(&f.world.vm, "WillowGame.RegionBalanceData", vec![("Region", Value::Object(Some(reg))), ("MissionOverrides", Value::array(vec![ov]))]);
                put(&mut f.world.vm, good, "BalanceByRegion", Value::array(vec![rb]));
                let pt = make_struct(
                    &f.world.vm,
                    "WillowGame.PlayThroughData",
                    vec![
                        ("PlayThroughNumber", Value::Int(0)),
                        ("BalanceDefinitions", Value::array(vec![Value::Object(Some(lazy)), Value::Object(Some(skipped)), Value::Object(Some(good))])),
                    ],
                );
                put(&mut f.world.vm, gdef, "RegionBalanceData", Value::array(vec![pt]));
                put(&mut f.world.vm, objs.globals, "TheGlobalsDefinition", Value::Object(Some(gdef)));

                let r = f.world.vm.call(refresh_fn, Some(objs.controller), vec![Value::Object(Some(m_def))]).unwrap();
                assert_eq!(r.ret, Value::Bool(true), "{map_name} must apply resident override despite lazy/skipped entries");
                assert_eq!(get(&f.world.vm, objs.controller, "RegionGameStages").elements().map(<[Value]>::len), Some(0));
                let bs = balance_refresh_telemetry_snapshot(&f.world.vm).unwrap().unwrap();
                assert_eq!(bs.unloaded_skipped, 1);
                assert_eq!(bs.decode_skipped, 1);
            }
            "resident_match" => {
                let good = new_obj(&mut f.world.vm, "WillowGame.GameBalanceDefinition");
                let gdef = new_obj(&mut f.world.vm, "WillowGame.GlobalsDefinition");
                let ov = make_struct(&f.world.vm, "WillowGame.MissionStateBalanceAdjustment", vec![("Mission", Value::Object(Some(m_def)))]);
                let rb = make_struct(&f.world.vm, "WillowGame.RegionBalanceData", vec![("Region", Value::Object(Some(reg))), ("MissionOverrides", Value::array(vec![ov]))]);
                put(&mut f.world.vm, good, "BalanceByRegion", Value::array(vec![rb]));
                let pt = make_struct(
                    &f.world.vm,
                    "WillowGame.PlayThroughData",
                    vec![("PlayThroughNumber", Value::Int(0)), ("BalanceDefinitions", Value::array(vec![Value::Object(Some(good))]))],
                );
                put(&mut f.world.vm, gdef, "RegionBalanceData", Value::array(vec![pt]));
                put(&mut f.world.vm, objs.globals, "TheGlobalsDefinition", Value::Object(Some(gdef)));

                let preloaded = script.preload_balance_definitions(&mut f.world.vm).unwrap();
                assert_eq!(preloaded.len(), 1);
                let r = f.world.vm.call(refresh_fn, Some(objs.controller), vec![Value::Object(Some(m_def))]).unwrap();
                assert_eq!(r.ret, Value::Bool(true));
                let bs = balance_refresh_telemetry_snapshot(&f.world.vm).unwrap().unwrap();
                assert_eq!(bs.total_fallbacks, 0);
            }
            _ => unreachable!(),
        }

        // Mission reward telemetry stays strictly bounded across every chapter.
        for _ in 0..(MAX_ITEM_SPAWNED_TELEMETRY_EVENTS + 5) {
            record_item_spawned_telemetry(&mut f.world.vm, MISSION_REWARD_TELEMETRY_SOURCE).unwrap();
        }
        let ts = item_spawned_telemetry_snapshot(&f.world.vm).unwrap().unwrap();
        assert_eq!(ts.recent_sources.len(), MAX_ITEM_SPAWNED_TELEMETRY_EVENTS);
        assert_eq!(ts.dropped_oldest, 5);
        assert_eq!(ts.total_recorded, (MAX_ITEM_SPAWNED_TELEMETRY_EVENTS + 5) as u64);

        // RegisterMissionObserver deduplicates and stays bounded.
        let reg_fn = f.world.vm.find_function("WillowGame.MissionTracker.RegisterMissionObserver").unwrap();
        let obs = new_obj(&mut f.world.vm, "WillowGame.ToyObserver");
        f.world.vm.call(reg_fn, Some(objs.tracker), vec![Value::Object(Some(obs)), Value::Object(Some(m_def))]).unwrap();
        f.world.vm.call(reg_fn, Some(objs.tracker), vec![Value::Object(Some(obs)), Value::Object(Some(m_def))]).unwrap();
        assert_eq!(script.telemetry_snapshot().observers_count, 1);
    }
}

// ---------------------------------------------------------------------------------------------------------------
// 4. Bounded MissionTracker observer cap in ParityMode::Off
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn register_mission_observer_deduplicates_and_caps_in_off() {
    let mut f = bridge_fixture("obs-cap", ParityMode::Off);
    let objs = setup_map_world(&mut f, 0);
    let script = MissionScript::adopt(&mut f.world, &f.mission).unwrap();
    let reg_fn = f.world.vm.find_function("WillowGame.MissionTracker.RegisterMissionObserver").unwrap();
    let m_def = f.mission.definition();

    let first = new_obj(&mut f.world.vm, "WillowGame.ToyObserver");
    // Duplicate registrations do not grow observers vector.
    for _ in 0..4 {
        f.world
            .vm
            .call(reg_fn, Some(objs.tracker), vec![Value::Object(Some(first)), Value::Object(Some(m_def))])
            .unwrap();
    }
    assert_eq!(script.telemetry_snapshot().observers_count, 1);
    assert_eq!(script.telemetry_snapshot().observers_dropped, 0);

    // Fill past MAX_MISSION_OBSERVERS and verify single cap notice & drop counter.
    let overflow = 8usize;
    for _ in 1..(MAX_MISSION_OBSERVERS + overflow) {
        let obs = new_obj(&mut f.world.vm, "WillowGame.ToyObserver");
        f.world
            .vm
            .call(reg_fn, Some(objs.tracker), vec![Value::Object(Some(obs)), Value::Object(Some(m_def))])
            .unwrap();
    }
    let snap = script.telemetry_snapshot();
    assert!(snap.bounded);
    assert_eq!(snap.observers_count, MAX_MISSION_OBSERVERS);
    assert_eq!(snap.observers_dropped, overflow as u64);
    assert_eq!(
        f.world.vm.log.iter().filter(|l| l.as_str() == MISSION_OBSERVERS_CAP_LINE).count(),
        1
    );
}
