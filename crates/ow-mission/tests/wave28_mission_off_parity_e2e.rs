//! Wave 28 synthetic unit & E2E tests for `ow-mission` opt-in `ParityMode::Off` fallbacks and zero-panic hardening:
//! - Verifies every Wave 28 opt-in fallback service and snapshot getter is strictly refused in `ParityMode::Reference`
//!   with `VmError::Registration`, and duplicate enablement in `ParityMode::Off` is refused cleanly.
//! - Verifies default (non-opted-in) `ParityMode::Off` paths remain strictly `NotYet::not_ported` / `LayerAbsent`.
//! - Verifies opted-in `ParityMode::Off` executes the First-Hour mission fallback surface cleanly:
//!   kill credit (`DefendMissions` & non-Actor `DamageCauser`), interactive usability (unresident/undefined),
//!   dialog group event (`TriggerGroupEvent`), `build_mission_list` (idempotent rebuild & tie-break),
//!   conservative `side_missions::walk_bounded_off`, and bounded `balance_refresh`.
//! - Verifies zero-panic / NaN / Inf / negative delta guards in `DialogSystem::tick` & `advance_to`, plus bounded
//!   telemetry ring capping across sinks.
//!
//! All fixtures use invented synthetic values (AGENTS.md rule 9).
//! AI-assisted (Antigravity / swarm worker w28-ow-mission).

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};

use ow_attr::AttributeSystem;
use ow_behavior::provider::BehaviorError;
use ow_core::{ObjectPath, PackageName, ParityMode};
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_mission::balance_refresh;
use ow_mission::bridge::{
    MAX_BRIDGE_OFF_FALLBACK_EVENTS, MissionScript, behavior_fallback_telemetry_snapshot,
    enable_behavior_fallback_off, enable_bounded_balance_refresh_off, enable_mission_list_fallback_off,
    enable_optional_rewards_fallback_off, mission_list_fallback_telemetry_snapshot,
    optional_rewards_telemetry_snapshot,
};
use ow_mission::dialog::{
    DialogSystem, dialog_ancestor_match_snapshot, enable_dialog_ancestor_match_off, register_trigger_group_event,
};
use ow_mission::interactive::{
    self, enable_interactive_fallback_off, interactive_fallback_snapshot,
};
use ow_mission::mission_list::{self, BuildOutcome};
use ow_mission::side_missions::{self, Step};
use ow_mission::slice::{dummy_damage_fallback_snapshot, enable_dummy_damage_fallback_off};
use ow_mission::tracker::kill_credit::{
    self, KillEvent, MAX_KILL_CREDIT_FALLBACK_EVENTS, damage_causer_type, enable_kill_credit_fallback_off,
    kill_credit_fallback_snapshot,
};
use ow_mission::tracker::{self, MissionSystem, Status, enable_unknown_objective_set_fallback_off};
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{ObjRef, PropAddr};
use ow_object::value::Value;
use ow_package::testkit::reflect::{toy_array_of, toy_struct};
use ow_package::testkit::script::{Asm, FunctionSpec, Param, ScriptToy};
use ow_package::testkit::{Export, PackageBuilder};
use ow_vm::api::{NativePack, Vm};
use ow_vm::error::VmError;

static NEXT: AtomicU32 = AtomicU32::new(0);

const KINDS: [&str; 9] = ["Byte", "Object", "Bool", "Float", "Array", "Struct", "Name", "Int", "Str"];
const NATIVE: u32 = 0x400 | 0x20000;
const STATIC: u32 = 0x2000;
const SCRIPT: u32 = 0x1 | 0x2 | 0x20000;
const ROLES: [&str; 4] = ["ROLE_None", "ROLE_SimulatedProxy", "ROLE_AutonomousProxy", "ROLE_Authority"];

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "ow-mission-w28-{tag}-{}-{}",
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
    t.prop("Byte", wi, "NetMode", 0, 0);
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

    let ctx = toy_struct(&mut t, 0, "BehaviorContextInfo", None);
    t.prop("Byte", ctx, "BehaviorContext", 0, 0);
    t.prop("Name", ctx, "InstancedDataContextName", 0, 0);
    t.prop("Object", ctx, "ContextObject", 0, object);

    let bb = t.class("BehaviorBase", object);
    native(&mut t, bb, "RunBehaviors", &[], None, NATIVE);
    native(
        &mut t,
        bb,
        "GetBehaviorContext",
        &[
            param("Struct", "Info", ctx),
            param("Object", "SelfObj", object),
            param("Object", "InstObj", object),
            param("Object", "OtherObj", object),
        ],
        Some(("Object", object)),
        NATIVE,
    );

    let tag = t.class("GearboxDialogEventTag", object);
    t.prop("Object", tag, "ParentTag", 0, tag);
    t.prop("Bool", tag, "bSoundEffect", 0, 0);

    let event_s = toy_struct(&mut t, 0, "DialogEvent", None);
    t.prop("Object", event_s, "Tag", 0, tag);
    t.prop("Bool", event_s, "bEnabled", 0, 0);

    let group = t.class("GearboxDialogGroup", object);
    t.prop("Object", group, "SharedDialogEvent", 0, tag);
    toy_array_of(&mut t, group, "DialogEvents", "Struct", event_s);

    let dm = t.class("GearboxDialogManager", object);
    native(
        &mut t,
        dm,
        "TriggerGroupEvent",
        &[
            param("Object", "Group", group),
            param("Object", "Tag", tag),
            param("Object", "Instigator", object),
            param("Object", "Other", object),
            param("Object", "ObjParam", object),
            param("Object", "Reuse", object),
        ],
        Some(("Object", object)),
        NATIVE,
    );
    t.build()
}

fn willow_pkg() -> Vec<u8> {
    let mut t = ScriptToy::new(&KINDS);
    let core = t.p.add_import("Core", "Package", 0, "Core");
    let object = t.p.add_import("Core", "Class", core, "Object");
    let eng = t.p.add_import("Core", "Package", 0, "Engine");
    let eng_gri = t.p.add_import("Engine", "Class", eng, "GameReplicationInfo");
    let eng_pri = t.p.add_import("Engine", "Class", eng, "PlayerReplicationInfo");
    let eng_pc = t.p.add_import("Engine", "Class", eng, "PlayerController");
    let eng_pawn = t.p.add_import("Engine", "Class", eng, "Pawn");
    let eng_actor = t.p.add_import("Engine", "Class", eng, "Actor");
    let gbx = t.p.add_import("Core", "Package", 0, "GearboxFramework");
    let gbx_gg = t.p.add_import("GearboxFramework", "Class", gbx, "GearboxGlobals");
    let gbx_dm = t.p.add_import("GearboxFramework", "Class", gbx, "GearboxDialogManager");

    let region = t.class("RegionDefinition", object);
    let dlc_exp = t.class("DownloadableExpansionDefinition", object);
    let mission_def = t.class("MissionDefinition", object);
    t.prop("Object", mission_def, "DlcExpansion", 0, dlc_exp);
    t.prop("Object", mission_def, "MarketingUnlock", 0, object);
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

    let init_s = toy_struct(&mut t, 0, "AttributeInitializationData", None);
    t.prop("Float", init_s, "BaseValueConstant", 0, 0);
    t.prop("Float", init_s, "BaseValueScaleConstant", 0, 0);
    let reward_s = toy_struct(&mut t, 0, "MissionRewardData", None);
    t.prop("Byte", reward_s, "CurrencyRewardType", 0, 0);
    t.prop("Struct", reward_s, "CreditRewardMultiplier", 0, init_s);
    t.prop("Struct", reward_s, "OtherCurrencyReward", 0, init_s);
    t.prop("Struct", reward_s, "ExperienceRewardPercentage", 0, init_s);
    t.prop("Struct", mission_def, "Reward", 0, reward_s);
    t.prop("Struct", mission_def, "AlternativeReward", 0, reward_s);

    native(&mut t, mission_def, "GetExperienceReward", &[param("Object", "PC", object), param("Bool", "bAlt", 0)], Some(("Int", 0)), NATIVE);
    native(&mut t, mission_def, "GetGameStage", &[], Some(("Int", 0)), NATIVE);
    native(&mut t, mission_def, "GetCurrencyRewardType", &[param("Bool", "bAlt", 0)], Some(("Byte", 0)), NATIVE);
    native(&mut t, mission_def, "GetCurrencyReward", &[param("Object", "PC", object), param("Bool", "bAlt", 0)], Some(("Int", 0)), NATIVE);
    native(&mut t, mission_def, "ShouldGrantAlternateReward", &[param("Array", "P", 0)], Some(("Bool", 0)), NATIVE);
    native(&mut t, mission_def, "GetItemRewardsForPlayer", &[param("Object", "PC", object), param("Struct", "R", 0)], None, NATIVE);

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
    toy_array_of(&mut t, globals_def, "RegionBalanceData", "Struct", pt_data);
    toy_array_of(&mut t, dlc_exp, "RegionBalanceData", "Struct", pt_data);
    let globals = t.class("WillowGlobals", gbx_gg);
    t.prop("Object", globals, "TheGlobalsDefinition", 0, globals_def);
    native(&mut t, globals, "GetWillowGlobals", &[], Some(("Object", globals)), NATIVE | STATIC);
    native(&mut t, globals, "GetGlobalsDefinition", &[], Some(("Object", globals_def)), NATIVE | STATIC);

    let im = t.class("IMission", object);
    enum_export(&mut t, im, "EMissionStatus", &["MS_NotStarted", "MS_Active", "MS_RequiredObjectivesComplete", "MS_ReadyToTurnIn", "MS_Complete", "MS_Failed"]);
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
    toy_array_of(&mut t, tracker, "DefendMissions", "Object", object);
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
    t.prop("Object", wpawn, "MissionObjectiveToUpdateOnDeath", 0, object);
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
    native(&mut t, wpc, "RefreshBalanceDataFromMissionCompletion", &[param("Object", "M", mission_def)], Some(("Bool", 0)), NATIVE);
    native(&mut t, wpc, "CanAffordToUseUsableObject", &[param("Object", "O", object), param("Byte", "T", 0)], Some(("Bool", 0)), NATIVE);
    native(&mut t, wpc, "PayForUsedObject", &[param("Object", "O", object), param("Byte", "T", 0)], None, NATIVE);
    native(&mut t, wpc, "GetNumGoldenKeysAvailable", &[], Some(("Int", 0)), NATIVE);
    empty_script(&mut t, wpc, "ClientValidateMissionData", &[]);
    empty_script(&mut t, wpc, "UpdateMissionStatus", &[param("Object", "M", mission_def), param("Byte", "S", 0)]);
    empty_script(&mut t, wpc, "UpdateMissionObjective", &[param("Object", "O", object), param("Int", "B", 0)]);
    empty_script(&mut t, wpc, "AcceptMission", &[param("Object", "M", mission_def), param("Object", "D", object)]);
    empty_script(&mut t, wpc, "ServerCompleteMission", &[param("Object", "M", mission_def), param("Object", "D", object)]);
    empty_script(&mut t, wpc, "IsMissionMoviePlaying", &[]);
    empty_script(&mut t, wpc, "ExpLevelUp", &[param("Bool", "bCheated", 0)]);

    let wio = t.class("WillowInteractiveObject", eng_actor);
    native(&mut t, wio, "IsComponentUsable", &[param("Object", "C", object), param("Byte", "T", 0)], Some(("Bool", 0)), NATIVE);

    t.class("WillowDialogManager", gbx_dm);
    t.build()
}

fn mission_pkg(def_name: &str) -> Vec<u8> {
    let mut p = PackageBuilder::new_empty();
    let willow = p.add_import("Core", "Package", 0, "WillowGame");
    let m_cls = p.add_import("WillowGame", "Class", willow, "MissionDefinition");
    let mut payload = vec![0u8; 4];
    payload.extend(p.fname("None", 0));
    p.add_export(m_cls, def_name, payload);
    p.build()
}

fn open_vm(tag: &str, mode: ParityMode) -> (PathBuf, Vm) {
    let dir = temp_dir(tag);
    let c = core_pkg();
    let e = engine_pkg();
    let g = gbx_pkg();
    let w = willow_pkg();
    let m = mission_pkg("M_FirstHour");
    let refs: [(&str, &[u8]); 5] = [
        ("Core.upk", &c),
        ("Engine.upk", &e),
        ("GearboxFramework.upk", &g),
        ("WillowGame.upk", &w),
        ("ToyMissionPkg.upk", &m),
    ];
    let defs = DefStore::from_synthetic(&dir, &refs, IdentityPolicy::FirstInScanOrder, mode).expect("defs");
    let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), mode);
    vm.defs
        .find(&mut vm.space, &ObjectPath::parse("ToyMissionPkg.M_FirstHour").expect("path"))
        .expect("find")
        .expect("obj");
    (dir, vm)
}

fn new_obj(vm: &mut Vm, path: &str) -> ObjRef {
    let cls = vm.find_class(path).expect("class");
    vm.space.alloc(cls, "Obj", None, Origin::Runtime).expect("alloc")
}

fn make_kill_event(killed_pawn: ObjRef, damage_causer: Option<ObjRef>) -> KillEvent {
    KillEvent {
        killed_pawn,
        instigated_by: None,
        damage_type_class: Value::None,
        damage_type_def: None,
        damage_causer,
        killed_by_critical: false,
        hit_info: None,
    }
}

#[test]
fn reference_mode_refuses_all_wave28_opt_in_services_and_snapshots() {
    let (dir, mut vm) = open_vm("ref-refuse", ParityMode::Reference);
    let check_reg = |r: Result<(), VmError>, label: &str| {
        assert!(matches!(r, Err(VmError::Registration { .. })), "{label} must refuse Reference");
    };
    check_reg(enable_optional_rewards_fallback_off(&mut vm), "optional_rewards");
    check_reg(enable_behavior_fallback_off(&mut vm), "behavior_fallback");
    check_reg(enable_mission_list_fallback_off(&mut vm), "mission_list_fallback");
    check_reg(enable_dialog_ancestor_match_off(&mut vm), "dialog_ancestor");
    check_reg(enable_unknown_objective_set_fallback_off(&mut vm), "unknown_obj_set");
    check_reg(enable_kill_credit_fallback_off(&mut vm), "kill_credit");
    check_reg(enable_interactive_fallback_off(&mut vm), "interactive");
    check_reg(enable_dummy_damage_fallback_off(&mut vm), "dummy_damage");

    assert!(matches!(optional_rewards_telemetry_snapshot(&vm), Err(VmError::Registration { .. })));
    assert!(matches!(behavior_fallback_telemetry_snapshot(&vm), Err(VmError::Registration { .. })));
    assert!(matches!(mission_list_fallback_telemetry_snapshot(&vm), Err(VmError::Registration { .. })));
    assert!(matches!(dialog_ancestor_match_snapshot(&vm), Err(VmError::Registration { .. })));
    assert!(matches!(kill_credit_fallback_snapshot(&vm), Err(VmError::Registration { .. })));
    assert!(matches!(interactive_fallback_snapshot(&vm), Err(VmError::Registration { .. })));
    assert!(matches!(dummy_damage_fallback_snapshot(&vm), Err(VmError::Registration { .. })));

    let tracker = new_obj(&mut vm, "WillowGame.MissionTracker");
    let mut ran = false;
    assert!(matches!(mission_list::build_bounded_off(&mut vm, tracker, &mut ran), Err(VmError::Registration { .. })));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn off_mode_duplicate_enable_refused_and_default_stays_strict() {
    let (dir, mut vm) = open_vm("off-dup", ParityMode::Off);
    enable_optional_rewards_fallback_off(&mut vm).expect("enable 1");
    assert!(matches!(enable_optional_rewards_fallback_off(&mut vm), Err(VmError::Registration { .. })));
    enable_behavior_fallback_off(&mut vm).expect("enable 1");
    assert!(matches!(enable_behavior_fallback_off(&mut vm), Err(VmError::Registration { .. })));
    enable_mission_list_fallback_off(&mut vm).expect("enable 1");
    assert!(matches!(enable_mission_list_fallback_off(&mut vm), Err(VmError::Registration { .. })));
    enable_dialog_ancestor_match_off(&mut vm).expect("enable 1");
    assert!(matches!(enable_dialog_ancestor_match_off(&mut vm), Err(VmError::Registration { .. })));
    enable_unknown_objective_set_fallback_off(&mut vm).expect("enable 1");
    assert!(matches!(enable_unknown_objective_set_fallback_off(&mut vm), Err(VmError::Registration { .. })));
    enable_kill_credit_fallback_off(&mut vm).expect("enable 1");
    assert!(matches!(enable_kill_credit_fallback_off(&mut vm), Err(VmError::Registration { .. })));
    enable_interactive_fallback_off(&mut vm).expect("enable 1");
    assert!(matches!(enable_interactive_fallback_off(&mut vm), Err(VmError::Registration { .. })));
    enable_dummy_damage_fallback_off(&mut vm).expect("enable 1");
    assert!(matches!(enable_dummy_damage_fallback_off(&mut vm), Err(VmError::Registration { .. })));

    // Strict Off (without kill_credit fallback enabled) still refuses non-Actor DamageCauser and DefendMissions.
    let (dir2, mut strict_vm) = open_vm("off-strict", ParityMode::Off);
    let non_actor = new_obj(&mut strict_vm, "Core.Object");
    assert!(matches!(
        kill_credit::classify_damage_causer(&strict_vm, &Value::None, Some(non_actor)),
        Err(VmError::NotYet(_))
    ));
    let tracker_obj = new_obj(&mut strict_vm, "WillowGame.MissionTracker");
    let pawn_obj = new_obj(&mut strict_vm, "WillowGame.WillowPlayerPawn");
    let def_p = strict_vm.space.prop(strict_vm.space.heap.get(tracker_obj).expect("t").class, "DefendMissions").expect("p");
    strict_vm
        .space
        .write(tracker_obj, PropAddr::scalar(def_p), Value::array(vec![Value::Object(Some(non_actor))]))
        .expect("write");
    let mission = MissionSystem::new(&mut strict_vm, &PackageName::parse("ToyMissionPkg").expect("pkg"), "M_FirstHour").expect("mission");
    let ev = make_kill_event(pawn_obj, None);
    assert!(matches!(
        mission.notify_pawn_died(&mut strict_vm, tracker_obj, &ev),
        Err(BehaviorError::Vm(VmError::NotYet(_)))
    ));

    // Strict Off interactive IsComponentUsable refuses unresident object (slotless instance of a class with slots).
    interactive::Pack.register(&mut strict_vm).expect("pack");
    let unres_obj = new_obj(&mut strict_vm, "WillowGame.WillowInteractiveObject");
    if let Ok(entry) = strict_vm.space.heap.get_mut(unres_obj) {
        entry.slots.clear();
    }
    let fn_id = strict_vm.find_function("WillowGame.WillowInteractiveObject.IsComponentUsable").expect("fn");
    assert!(matches!(
        strict_vm.call(fn_id, Some(unres_obj), vec![Value::Object(None), Value::Byte(0)]),
        Err(VmError::NotYet(_))
    ));

    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&dir2);
}

#[test]
fn off_mode_kill_credit_interactive_dialog_list_and_telemetry_caps() {
    let (dir, mut vm) = open_vm("off-e2e", ParityMode::Off);
    enable_kill_credit_fallback_off(&mut vm).expect("kc");
    enable_interactive_fallback_off(&mut vm).expect("interactive");
    enable_dialog_ancestor_match_off(&mut vm).expect("dialog");
    enable_optional_rewards_fallback_off(&mut vm).expect("rewards");
    enable_behavior_fallback_off(&mut vm).expect("behavior");
    enable_mission_list_fallback_off(&mut vm).expect("list");
    enable_bounded_balance_refresh_off(&mut vm).expect("balance");
    interactive::Pack.register(&mut vm).expect("interactive pack");
    register_trigger_group_event(&mut vm).expect("dialog native");

    // 1. Kill credit: non-Actor DamageCauser classifies as UNKNOWN cleanly, and DefendMissions skipped.
    let non_actor = new_obj(&mut vm, "Core.Object");
    for _ in 0..(MAX_KILL_CREDIT_FALLBACK_EVENTS + 5) {
        let ty = kill_credit::classify_damage_causer(&vm, &Value::None, Some(non_actor)).expect("fallback ok");
        assert_eq!(ty, damage_causer_type::UNKNOWN);
    }
    let kc_snap = kill_credit_fallback_snapshot(&vm).expect("snap").expect("some");
    assert_eq!(kc_snap.total_events, (MAX_KILL_CREDIT_FALLBACK_EVENTS + 5) as u64);
    assert_eq!(kc_snap.dropped_oldest, 5);
    assert_eq!(kc_snap.recent_reasons.len(), MAX_KILL_CREDIT_FALLBACK_EVENTS);

    let tracker_obj = new_obj(&mut vm, "WillowGame.MissionTracker");
    let pawn_obj = new_obj(&mut vm, "WillowGame.WillowPlayerPawn");
    let def_p = vm.space.prop(vm.space.heap.get(tracker_obj).expect("t").class, "DefendMissions").expect("p");
    vm.space
        .write(tracker_obj, PropAddr::scalar(def_p), Value::array(vec![Value::Object(Some(non_actor))]))
        .expect("write");
    let mission = MissionSystem::new(&mut vm, &PackageName::parse("ToyMissionPkg").expect("pkg"), "M_FirstHour").expect("mission");
    assert_eq!(mission.status(), Status::NotStarted);
    let ev = make_kill_event(pawn_obj, None);
    let hits = mission.notify_pawn_died(&mut vm, tracker_obj, &ev).expect("defends skipped");
    assert_eq!(hits, 0);

    // 2. Interactive: unresident IsComponentUsable returns false cleanly under opt-in fallback.
    let unres_obj = new_obj(&mut vm, "WillowGame.WillowInteractiveObject");
    if let Ok(entry) = vm.space.heap.get_mut(unres_obj) {
        entry.slots.clear();
    }
    let usable_fn = vm.find_function("WillowGame.WillowInteractiveObject.IsComponentUsable").expect("fn");
    let usable = vm.call(usable_fn, Some(unres_obj), vec![Value::Object(None), Value::Byte(0)]).expect("ok");
    assert_eq!(usable.ret, Value::Bool(false));
    let int_snap = interactive_fallback_snapshot(&vm).expect("snap").expect("some");
    assert_eq!(int_snap.total_events, 1);

    // 3. Dialog: TriggerGroupEvent matching an enabled event returns None cleanly with telemetry.
    let dm = new_obj(&mut vm, "WillowGame.WillowDialogManager");
    let group = new_obj(&mut vm, "GearboxFramework.GearboxDialogGroup");
    let tag = new_obj(&mut vm, "GearboxFramework.GearboxDialogEventTag");
    let g_cls = vm.space.heap.get(group).expect("g").class;
    let ev_prop = vm.space.prop(g_cls, "DialogEvents").expect("DialogEvents");
    let ev_sid = vm.space.classes.struct_by_path("GearboxFramework.DialogEvent").expect("DialogEvent");
    let tag_nid = vm.space.names.intern("Tag");
    let en_nid = vm.space.names.intern("bEnabled");
    let layout = vm.space.classes.struct_layout(ev_sid).expect("ev layout");
    let tag_idx = layout.field(tag_nid).expect("Tag field").0 as usize;
    let en_idx = layout.field(en_nid).expect("bEnabled field").0 as usize;
    let mut ev_val = vm.space.classes.struct_defaults(ev_sid).expect("defaults");
    if let Some(s) = ev_val.struct_mut() {
        s.fields[tag_idx] = Value::Object(Some(tag));
        s.fields[en_idx] = Value::Bool(true);
    }
    vm.space.write(group, PropAddr::scalar(ev_prop), Value::array(vec![ev_val])).expect("write events");
    let trig_fn = vm
        .find_function("GearboxFramework.GearboxDialogManager.TriggerGroupEvent")
        .expect("trig");
    let trig_out = vm
        .call(
            trig_fn,
            Some(dm),
            vec![
                Value::Object(Some(group)),
                Value::Object(Some(tag)),
                Value::None,
                Value::None,
                Value::None,
                Value::None,
            ],
        )
        .expect("dialog fallback ok");
    assert_eq!(trig_out.ret, Value::Object(None));
    let dlg_snap = dialog_ancestor_match_snapshot(&vm).expect("snap").expect("some");
    assert_eq!(dlg_snap.total_events, 1);

    // 4. Mission list: build_bounded_off is idempotent on second call.
    let mut ran = false;
    let first = mission_list::build_bounded_off(&mut vm, tracker_obj, &mut ran).expect("build 1");
    assert_eq!(first, BuildOutcome::Built);
    let second = mission_list::build_bounded_off(&mut vm, tracker_obj, &mut ran).expect("build 2");
    assert_eq!(second, BuildOutcome::SkippedAlreadyBuilt);

    // 5. Side missions: walk_bounded_off returns conservative false on missing mission record.
    let pc = new_obj(&mut vm, "WillowGame.WillowPlayerController");
    let mpd_sid = vm.space.classes.struct_by_path("WillowGame.MissionPlaythroughData").expect("mpd");
    let mpd = vm.space.classes.struct_defaults(mpd_sid).expect("mpd def");
    let mp_prop = vm.space.prop(vm.space.heap.get(pc).expect("pc").class, "MissionPlaythroughs").expect("mp");
    vm.space.write(pc, PropAddr::scalar(mp_prop), Value::array(vec![mpd])).expect("write mp");
    let mdef = vm.defs.find(&mut vm.space, &ObjectPath::parse("ToyMissionPkg.M_FirstHour").expect("path")).expect("find").expect("obj");
    let step = side_missions::prepare(&vm, &Value::Object(Some(pc)), &Value::None, |_| Ok(0)).expect("prep");
    let Step::Walk(walk) = step else { panic!("expected Walk") };
    let sm_out = side_missions::walk_bounded_off(&vm, &walk, &[Value::Object(Some(mdef))]).expect("walk");
    assert!(!sm_out.all_complete);

    // 6. Balance refresh bounded Off handles unset globals cleanly.
    let outcome = balance_refresh::plan_bounded_off(&vm, pc, &Value::Object(Some(mdef)), None, 0).expect("plan");
    assert!(!outcome.outcome.matched);

    // 7. Bridge fallback snapshots initialized cleanly + deterministic harness notices logged.
    assert_eq!(MAX_BRIDGE_OFF_FALLBACK_EVENTS, 64);
    assert!(optional_rewards_telemetry_snapshot(&vm).expect("snap").is_some());
    assert!(behavior_fallback_telemetry_snapshot(&vm).expect("snap").is_some());
    assert!(mission_list_fallback_telemetry_snapshot(&vm).expect("snap").is_some());
    assert!(vm.log.iter().any(|l| l.contains("optional-rewards Off fallback enabled")));
    assert!(vm.log.iter().any(|l| l.contains("behavior Off fallback enabled")));
    assert!(vm.log.iter().any(|l| l.contains("mission-list Off fallback enabled")));
    let _ = std::any::type_name::<MissionScript>();
    let _ = std::any::type_name::<tracker::UnknownObjectiveSetFallbackOff>();

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn dialog_tick_and_advance_to_ignore_nan_inf_and_negative_deltas() {
    let mut dlg = DialogSystem::new(None);
    dlg.tick(f64::NAN);
    dlg.tick(f64::INFINITY);
    dlg.tick(f64::NEG_INFINITY);
    dlg.tick(-5.0);
    dlg.advance_to(f64::NAN);
    dlg.advance_to(f64::INFINITY);
    dlg.advance_to(-1.0);
    dlg.tick(0.25);
    assert_eq!(dlg.pool_len(), 0);
}
