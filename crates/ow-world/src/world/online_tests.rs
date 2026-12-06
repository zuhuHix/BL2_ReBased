//! Tests of the login status path's natives (decision 2026-11-19-95) on invented packages (AGENTS.md rule 9).
//! AI-assisted (Claude Code).

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};

use ow_attr::AttributeSystem;
use ow_core::{Missing, ParityMode};
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{ObjRef, PropAddr};
use ow_object::value::Value;
use ow_package::testkit::script::{Asm, FunctionIds, FunctionSpec, Param, ScriptToy};
use ow_vm::api::{NativePack, Vm};
use ow_vm::error::VmError;

use super::*;

static NEXT: AtomicU32 = AtomicU32::new(0);
const NATIVE: u32 = 0x400 | 0x20000;
const STATIC: u32 = 0x2000;
const SCRIPT: u32 = 0x1 | 0x2 | 0x20000;

/// `Engine.upk`: `Engine` and `GameEngine` below it (its `OnlineSubsystem` object slot, the static native
/// `GetOnlineSubsystem`, and a script `Probe` that returns that native's answer), and `ToySubsystem`.
fn engine() -> Vec<u8> {
    let mut t = ScriptToy::with_imports(&["Class", "Function", "ObjectProperty", "StrProperty", "BoolProperty"]);
    let object = t.class("Object", 0);
    let save = t.function(object, "SaveConfig", &[], None, &[], &FunctionSpec::new(NATIVE, "SaveConfig"), |_| None).function;
    let pc = t.class("PlayerController", object);
    let params = [Param::new("Str", "NewOption"), Param::new("Str", "NewValue"), Param::new("Bool", "bSaveDefault")];
    t.function(pc, "UpdateURL", &params, None, &[], &FunctionSpec::new(NATIVE, "UpdateURL"), |_| None);
    // The name change (section 6.2): the controller's WorldInfo, the WorldInfo's Game, a script ServerChangeName (its
    // body is replaced in Off), the base GameInfo.ChangeName whose invented body calls SaveConfig (so a test sees it
    // ran), and ToyGameInfo's override, whose body would call SaveConfig too.
    let world = t.class("WorldInfo", object);
    let info = t.class("GameInfo", object);
    t.prop("Object", world, "Game", 0, info);
    t.prop("Object", pc, "WorldInfo", 0, world);
    let spec = FunctionSpec::new(SCRIPT, "ServerChangeName");
    t.function(pc, "ServerChangeName", &[Param::new("Str", "S")], None, &[], &spec, |_| {
        let mut a = Asm::new();
        a.stmt().return_nothing();
        a.end();
        Some(a)
    });
    let other = Param { kind: "Object".into(), name: "Other".into(), flags: 0, type_ref: object };
    let change = [other, Param::new("Str", "S"), Param::new("Bool", "bNameChange")];
    let saves = |_: &FunctionIds| {
        let mut a = Asm::new();
        a.stmt().final_function(save, |_| {});
        a.stmt().return_nothing();
        a.end();
        Some(a)
    };
    t.function(info, "ChangeName", &change, None, &[], &FunctionSpec::new(SCRIPT, "ChangeName"), saves);
    let toy_info = t.class("ToyGameInfo", info);
    t.function(toy_info, "ChangeName", &change, None, &[], &FunctionSpec::new(SCRIPT, "ChangeName"), saves);
    t.class("ToyInterface", object);
    let base = t.class("Engine", object);
    let game = t.class("GameEngine", base);
    t.prop("Object", game, "OnlineSubsystem", 0, object);
    let toy_sub = t.class("ToySubsystem", object);
    t.prop("Object", toy_sub, "PlayerInterface", 0, object);
    let spec = FunctionSpec::new(NATIVE | STATIC, "GetOnlineSubsystem");
    let get = t.function(game, "GetOnlineSubsystem", &[], Some(("Object", object)), &[], &spec, |_| None).function;
    t.function(game, "Probe", &[], Some(("Object", object)), &[], &FunctionSpec::new(SCRIPT, "Probe"), |_| {
        let mut a = Asm::new();
        a.stmt().raw(&[0x04]).final_function(get, |_| {});
        a.end();
        Some(a)
    });
    t.p.build()
}

/// `OnlineSubsystemSteamworks.upk`: the subsystem class, its two login state fields and its native
/// `GetLoginStatus(LocalUserNum)`.
fn steamworks() -> Vec<u8> {
    let mut t = ScriptToy::with_imports(&["Class", "Function", "ByteProperty", "IntProperty", "ObjectProperty"]);
    let engine = t.p.add_import("Core", "Package", 0, "Engine");
    let object = t.p.add_import("Core", "Class", engine, "Object");
    let sub = t.class("OnlineSubsystemSteamworks", object);
    t.prop("Object", sub, "PlayerInterface", 0, object);
    t.prop("Byte", sub, "LoggedInStatus", 0, 0);
    t.prop("Int", sub, "LoggedInPlayerNum", 0, 0);
    let spec = FunctionSpec::new(NATIVE, "GetLoginStatus");
    let params = [Param::new("Byte", "LocalUserNum")];
    t.function(sub, "GetLoginStatus", &params, Some(("Byte", 0)), &[], &spec, |_| None);
    t.p.build()
}

/// `WillowGame.upk`: `WillowPlayerInput` with its native `SetupInputDevices`, and `WillowPlayerController` with its
/// `InputContextSelector`, `PlayerInput`, native `UpdateInputContext` and script `SetupInputDevices`.
fn willow() -> Vec<u8> {
    let mut t = ScriptToy::with_imports(&["Class", "Function", "ObjectProperty", "BoolProperty"]);
    let object = t.class("Object", 0);
    let input = t.class("WillowPlayerInput", object);
    t.prop("Bool", input, "bUpdateInputContext", 0, 0);
    // Invented: a subclass of the player input, and an input class that is not one (lane IMPL-LINK1-AFTER-LOGIN).
    t.class("ToyWillowPlayerInputChild", input);
    let other = t.class("ToyOtherInput", object);
    t.prop("Bool", other, "bUpdateInputContext", 0, 0);
    let spec = FunctionSpec::new(NATIVE, "SetupInputDevices");
    t.function(input, "SetupInputDevices", &[], None, &[], &spec, |_| None);
    let pc = t.class("WillowPlayerController", object);
    t.prop("Object", pc, "InputContextSelector", 0, object);
    t.prop("Object", pc, "PlayerInput", 0, object);
    let spec = FunctionSpec::new(NATIVE, "UpdateInputContext");
    t.function(pc, "UpdateInputContext", &[], None, &[], &spec, |_| None);
    // The script the Off override replaces (its invented body is never run in Off).
    t.function(pc, "SetupInputDevices", &[], None, &[], &FunctionSpec::new(SCRIPT, "SetupInputDevices"), |_| {
        let mut a = Asm::new();
        a.stmt().return_nothing();
        a.end();
        Some(a)
    });
    t.p.build()
}

/// `ToyEngines.upk`: an engine class of its own, not below `Engine.GameEngine`.
fn engines() -> Vec<u8> {
    let mut t = ScriptToy::with_imports(&["Class"]);
    let object = t.class("Object", 0);
    t.class("ToyEngine", object);
    t.p.build()
}

struct Toy {
    vm: Vm,
    dir: PathBuf,
}

impl Drop for Toy {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn toy(mode: ParityMode, bind: bool) -> Toy {
    let dir = std::env::temp_dir().join(format!("ow-world-online-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
    let _ = std::fs::remove_dir_all(&dir);
    let (e, s, w, n) = (engine(), steamworks(), willow(), engines());
    let files: [(&str, &[u8]); 4] =
        [("Engine.upk", &e), ("OnlineSubsystemSteamworks.upk", &s), ("WillowGame.upk", &w), ("ToyEngines.upk", &n)];
    let defs = DefStore::from_synthetic(&dir, &files, IdentityPolicy::FirstInScanOrder, mode).unwrap();
    let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), mode);
    if bind {
        register(&mut vm).unwrap();
    }
    Toy { vm, dir }
}

impl Toy {
    fn make(&mut self, class: &str) -> ObjRef {
        let c = self.vm.find_class(class).unwrap();
        self.vm.space.alloc(c, "Toy", None, Origin::Runtime).unwrap()
    }

    fn call(&mut self, path: &str, this: Option<ObjRef>, args: Vec<Value>) -> Result<Value, VmError> {
        let f = self.vm.find_function(path).unwrap();
        Ok(self.vm.call(f, this, args)?.ret)
    }

    fn set(&mut self, o: ObjRef, name: &str, v: Value) {
        let c = self.vm.space.heap.get(o).unwrap().class;
        let p = self.vm.space.prop(c, name).unwrap();
        self.vm.space.write(o, PropAddr::scalar(p), v).unwrap();
    }

    fn engine(&mut self, class: &str, slot: Option<Value>) -> ObjRef {
        let e = self.make(class);
        if let Some(v) = slot {
            self.set(e, "OnlineSubsystem", v);
        }
        self.vm.add_service(EngineObject(e)).unwrap();
        e
    }
}

fn absent(r: Result<Value, VmError>, why: &str) {
    match r {
        Err(VmError::NotYet(n)) => {
            assert!(matches!(n.missing, Missing::LayerAbsent { .. }), "{n:?}");
            assert_eq!(n.record, RECORD);
            assert!(n.what.contains(why), "{}", n.what);
        }
        other => panic!("expected NotYet(LayerAbsent) naming {why:?}, got {other:?}"),
    }
}

/// The answers of `GetOnlineSubsystem`, which exclude each other (the note's section 7): no engine object is the named
/// `NotYet { LayerAbsent }` (never None); an engine that is not a `GameEngine` is None; an empty slot is None, the field
/// as stored; a subsystem whose interfaces a set-up initialised is that object, and one no set-up recorded is the named
/// `NotYet { NotRead }` for that initialisation (an unset `PlayerInterface` is not taken as status 0). Nothing is made
/// or changed by any of them.
#[test]
fn get_online_subsystem_has_four_exclusive_answers() {
    let mut t = toy(ParityMode::Off, true);
    absent(t.call(GET_ONLINE_SUBSYSTEM, None, vec![]), "the world has no engine object");
    let mut t = toy(ParityMode::Off, true);
    t.engine("Engine.Engine", None);
    assert_eq!(t.call(GET_ONLINE_SUBSYSTEM, None, vec![]).unwrap(), Value::Object(None), "not a GameEngine");
    let mut t = toy(ParityMode::Off, true);
    t.engine("Engine.GameEngine", None);
    assert_eq!(t.call(GET_ONLINE_SUBSYSTEM, None, vec![]).unwrap(), Value::Object(None), "an empty slot, as stored");
    let mut t = toy(ParityMode::Off, true);
    let sub = t.make("Engine.ToySubsystem");
    t.engine("Engine.GameEngine", Some(Value::Object(Some(sub))));
    match t.call(GET_ONLINE_SUBSYSTEM, None, vec![]) {
        Err(VmError::NotYet(n)) => {
            assert_eq!(n.missing, Missing::NotPorted);
            assert!(n.what.contains("player interface initialisation"), "{}", n.what);
        }
        other => panic!("no set-up record: {other:?}"),
    }
    t.vm.add_service(OnlineSetUp { interfaces: vec![sub], login_state: vec![] }).unwrap();
    let heap = t.vm.space.heap.len();
    assert_eq!(t.call(GET_ONLINE_SUBSYSTEM, None, vec![]).unwrap(), Value::Object(Some(sub)));
    assert_eq!(subsystem(&mut t.vm).unwrap(), Some(sub), "the read-only form agrees");
    assert_eq!(t.vm.space.heap.len(), heap, "nothing made");
}

/// Script that calls the native gets the typed `VmError::NotYet` with its kind and record (graded by variant): the
/// runtime check the note rules for, at the call.
#[test]
fn script_reaching_the_native_stops_on_the_typed_not_yet() {
    let mut t = toy(ParityMode::Off, true);
    let e = t.make("Engine.GameEngine");
    absent(t.call("Engine.GameEngine.Probe", Some(e), vec![]), "the world has no engine object");
}

/// `OnlineSubsystemSteamworks.GetLoginStatus` on a subsystem whose login state no set-up filled: `NotYet { NotPorted }`
/// naming that state, whatever the number and whatever the fields hold (class defaults are not the game's state).
#[test]
fn steamworks_login_status_is_not_ported_until_the_set_up_fills_it() {
    let mut t = toy(ParityMode::Off, true);
    let sub = t.make("OnlineSubsystemSteamworks.OnlineSubsystemSteamworks");
    t.set(sub, "LoggedInStatus", Value::Byte(2));
    for n in [0u8, 1, 255] {
        match t.call(STEAMWORKS_LOGIN_STATUS, Some(sub), vec![Value::Byte(n)]) {
            Err(VmError::NotYet(e)) => {
                assert_eq!(e.missing, Missing::NotPorted);
                assert_eq!(e.record, RECORD);
                assert!(e.what.contains("login state"), "{}", e.what);
            }
            other => panic!("{n}: {other:?}"),
        }
    }
    // A record that lists another subsystem does not cover this one.
    let other = t.make("OnlineSubsystemSteamworks.OnlineSubsystemSteamworks");
    t.vm.add_service(OnlineSetUp { interfaces: vec![other, sub], login_state: vec![other] }).unwrap();
    assert!(matches!(
        t.call(STEAMWORKS_LOGIN_STATUS, Some(sub), vec![Value::Byte(0)]),
        Err(VmError::NotYet(ref n)) if n.missing == Missing::NotPorted
    ));
}

/// With the set-up record, the rule of section 4: `LoggedInStatus` as stored for the number equal to
/// `LoggedInPlayerNum`, 0 for any other. It writes nothing.
#[test]
fn steamworks_login_status_follows_the_filled_state() {
    let mut t = toy(ParityMode::Off, true);
    let sub = t.make("OnlineSubsystemSteamworks.OnlineSubsystemSteamworks");
    t.set(sub, "LoggedInStatus", Value::Byte(2));
    t.set(sub, "LoggedInPlayerNum", Value::Int(1));
    t.vm.add_service(OnlineSetUp { interfaces: vec![], login_state: vec![sub] }).unwrap();
    for (n, want) in [(1u8, 2u8), (0, 0), (255, 0)] {
        assert_eq!(t.call(STEAMWORKS_LOGIN_STATUS, Some(sub), vec![Value::Byte(n)]).unwrap(), Value::Byte(want), "{n}");
    }
    t.set(sub, "LoggedInPlayerNum", Value::Int(255));
    assert_eq!(t.call(STEAMWORKS_LOGIN_STATUS, Some(sub), vec![Value::Byte(255)]).unwrap(), Value::Byte(2), "widened");
    t.set(sub, "LoggedInPlayerNum", Value::Int(-1));
    assert_eq!(t.call(STEAMWORKS_LOGIN_STATUS, Some(sub), vec![Value::Byte(255)]).unwrap(), Value::Byte(0), "not -1");
}

/// The world's pack binds both natives in Off and neither in Reference (R3), so Reference keeps the stub policy.
#[test]
fn the_pack_binds_both_in_off_and_neither_in_reference() {
    for (mode, bound) in [(ParityMode::Off, true), (ParityMode::Reference, false)] {
        let mut t = toy(mode, false);
        crate::world::Pack.register(&mut t.vm).unwrap();
        // Bound before either package is loaded: the keys are the ones the loaded declarations carry.
        let unported = UNPORTED.iter().map(|&(k, _)| k);
        for key in [GET_ONLINE_SUBSYSTEM_KEY, STEAMWORKS_LOGIN_STATUS_KEY].into_iter().chain(unported) {
            assert_eq!(t.vm.has_native(key), bound, "{mode:?} {key}");
        }
        use crate::world::after_login::{SAVE_CONFIG_KEY, UPDATE_INPUT_CONTEXT_KEY, UPDATE_URL_KEY};
        for key in [UPDATE_INPUT_CONTEXT_KEY, UPDATE_URL_KEY, SAVE_CONFIG_KEY] {
            assert_eq!(t.vm.has_native(key), bound, "{mode:?} {key}");
        }
        let unported = ["WillowGame.WillowPlayerInput.SetupInputDevices"]
            .into_iter()
            .zip(UNPORTED.iter().map(|&(k, _)| k))
            .chain([
                ("WillowGame.WillowPlayerController.UpdateInputContext", UPDATE_INPUT_CONTEXT_KEY),
                ("Engine.PlayerController.UpdateURL", UPDATE_URL_KEY),
                ("Engine.Object.SaveConfig", SAVE_CONFIG_KEY),
            ]);
        let known = [(GET_ONLINE_SUBSYSTEM, GET_ONLINE_SUBSYSTEM_KEY), (STEAMWORKS_LOGIN_STATUS, STEAMWORKS_LOGIN_STATUS_KEY)];
        for (path, key) in known.into_iter().chain(unported) {
            let class = path.rsplit_once('.').unwrap().0;
            t.vm.find_class(class).unwrap();
            let f = t.vm.find_function(path).unwrap();
            assert_eq!(t.vm.function(f).unwrap().native_key.as_deref(), Some(key), "{path}");
        }
    }
}

fn not_ported(r: Result<Value, VmError>, starts: &str) {
    match r {
        Err(VmError::NotYet(n)) => {
            assert_eq!(n.missing, Missing::NotPorted, "{n:?}");
            assert_eq!(n.record, RECORD);
            assert!(n.what.starts_with(starts), "expected {starts:?}: {}", n.what);
        }
        other => panic!("expected NotYet(NotPorted) starting {starts:?}, got {other:?}"),
    }
}

/// `UpdateURL` and `SaveConfig` answer nothing in Off (NATIVE_LOGIN_URL_CONFIG_INPUT.md sections 1.3 and 2.3, under
/// their read-back checks, which `after_login`'s census test keeps): `None`, and the controller unchanged.
#[test]
fn the_url_and_config_natives_answer_nothing() {
    let mut t = toy(ParityMode::Off, true);
    let pc = t.make("Engine.PlayerController");
    let before = format!("{:?}", t.vm.space.heap);
    let args = vec![Value::Str("Name".into()), Value::Str("Maya".into()), Value::Bool(true)];
    assert_eq!(t.call("Engine.PlayerController.UpdateURL", Some(pc), args).unwrap(), Value::None);
    assert_eq!(t.call("Engine.Object.SaveConfig", Some(pc), vec![]).unwrap(), Value::None);
    assert_eq!(format!("{:?}", t.vm.space.heap), before, "the whole heap unchanged: nothing written");
}

fn flag(t: &Toy, input: ObjRef) -> Value {
    let c = t.vm.space.heap.get(input).unwrap().class;
    let p = t.vm.space.prop(c, "bUpdateInputContext").unwrap();
    t.vm.space.read(input, p.into()).unwrap().clone()
}

/// `UpdateInputContext` (section 3.2): no player input, or one that is not a `WillowPlayerInput`, writes nothing; a
/// `WillowPlayerInput`, or a subclass, gets `bUpdateInputContext` true.
#[test]
fn update_input_context_raises_the_flag_on_a_willow_player_input_only() {
    let mut t = toy(ParityMode::Off, true);
    let pc = t.make("WillowGame.WillowPlayerController");
    let update = "WillowGame.WillowPlayerController.UpdateInputContext";
    assert_eq!(t.call(update, Some(pc), vec![]).unwrap(), Value::None, "no player input");
    let other = t.make("WillowGame.ToyOtherInput");
    t.set(pc, "PlayerInput", Value::Object(Some(other)));
    t.call(update, Some(pc), vec![]).unwrap();
    assert_eq!(flag(&t, other), Value::Bool(false), "not a WillowPlayerInput: no write");
    for class in ["WillowGame.WillowPlayerInput", "WillowGame.ToyWillowPlayerInputChild"] {
        let input = t.make(class);
        t.set(pc, "PlayerInput", Value::Object(Some(input)));
        t.call(update, Some(pc), vec![]).unwrap();
        assert_eq!(flag(&t, input), Value::Bool(true), "{class}");
    }
}

fn selector(t: &mut Toy, pc: ObjRef) -> Value {
    let c = t.vm.space.heap.get(pc).unwrap().class;
    let p = t.vm.space.prop(c, "InputContextSelector").unwrap();
    t.vm.space.read(pc, p.into()).unwrap().clone()
}

/// Review r1 of #479, item 1: `SetupInputDevices` in Off. Without a player input it clears `InputContextSelector`,
/// then `UpdateInputContext` (lane IMPL-LINK1-AFTER-LOGIN) writes nothing: the call completes, the clear in place.
/// With a `WillowPlayerInput`, its native refuses first, before the clear, unmarked.
#[test]
fn setup_input_devices_clears_then_completes() {
    let mut t = toy(ParityMode::Off, true);
    let pc = t.make("WillowGame.WillowPlayerController");
    let marker = t.make("WillowGame.WillowPlayerInput");
    t.set(pc, "InputContextSelector", Value::Object(Some(marker)));
    assert_eq!(t.call(SETUP_INPUT_DEVICES, Some(pc), vec![]).unwrap(), Value::None);
    assert_eq!(selector(&mut t, pc), Value::Object(None), "the clear came first and stays");

    t.set(pc, "InputContextSelector", Value::Object(Some(marker)));
    t.set(pc, "PlayerInput", Value::Object(Some(marker)));
    not_ported(t.call(SETUP_INPUT_DEVICES, Some(pc), vec![]), "WillowPlayerInput.SetupInputDevices");
    assert_eq!(selector(&mut t, pc), Value::Object(Some(marker)), "refused before the clear");
}

/// Review r1 of #479, item 2: an engine object of a class that is not below `GameEngine` answers None while
/// `Engine.GameEngine` is not loaded, and the answer loads nothing.
#[test]
fn a_non_game_engine_answers_none_without_loading_game_engine() {
    let mut t = toy(ParityMode::Off, false);
    let e = t.make("ToyEngines.ToyEngine");
    t.vm.add_service(EngineObject(e)).unwrap();
    assert!(t.vm.space.classes.by_path(GAME_ENGINE).is_none(), "GameEngine is not loaded");
    let classes = t.vm.space.classes.len();
    assert_eq!(subsystem(&mut t.vm).unwrap(), None);
    assert!(t.vm.space.classes.by_path(GAME_ENGINE).is_none(), "still not loaded");
    assert_eq!(t.vm.space.classes.len(), classes, "no class loaded");
}

/// Review r1 of #479, item 3 & gaps §3.3: an initialised subsystem's `PlayerInterface` receiver. Steamworks (sole
/// concrete `OnlineSubsystem` in PC BL2), or an empty interface, gives the subsystem; another class is a named
/// `NotYet { NotPorted }` naming it, before any dispatch.
#[test]
fn a_non_steamworks_player_interface_is_named_not_ported() {
    let mut t = toy(ParityMode::Off, true);
    let sub = t.make("Engine.ToySubsystem");
    t.engine("Engine.GameEngine", Some(Value::Object(Some(sub))));
    t.vm.add_service(OnlineSetUp { interfaces: vec![sub], login_state: vec![] }).unwrap();
    assert_eq!(subsystem(&mut t.vm).unwrap(), Some(sub), "an empty interface, modelled as empty");
    let steam = t.make("OnlineSubsystemSteamworks.OnlineSubsystemSteamworks");
    t.set(sub, "PlayerInterface", Value::Object(Some(steam)));
    assert_eq!(subsystem(&mut t.vm).unwrap(), Some(sub), "the Steamworks receiver");
    let other = t.make("Engine.ToyInterface");
    t.set(sub, "PlayerInterface", Value::Object(Some(other)));
    match subsystem(&mut t.vm) {
        Err(VmError::NotYet(n)) => {
            assert_eq!(n.missing, Missing::NotPorted);
            assert!(n.what.contains("Engine.ToyInterface"), "{}", n.what);
        }
        other => panic!("{other:?}"),
    }
}

/// Review r1 of #479, item 4 & gaps §3.1: `ServerChangeName` in Off. An empty name, no `WorldInfo` and no game info
/// return with no effects; both base `GameInfo.ChangeName` and any subclass `ChangeName` dispatch through the VM as
/// installed script (0 overrides exist across all 9 cooked packages).
#[test]
fn server_change_name_dispatches_resolved_change_name() {
    let mut t = toy(ParityMode::Off, true);
    let pc = t.make("Engine.PlayerController");
    let name = |s: &str| vec![Value::Str(s.into())];
    assert_eq!(t.call(SERVER_CHANGE_NAME, Some(pc), name("")).unwrap(), Value::None, "empty name");
    assert_eq!(t.call(SERVER_CHANGE_NAME, Some(pc), name("Maya")).unwrap(), Value::None, "no WorldInfo");
    let world = t.make("Engine.WorldInfo");
    t.set(pc, "WorldInfo", Value::Object(Some(world)));
    assert_eq!(t.call(SERVER_CHANGE_NAME, Some(pc), name("Maya")).unwrap(), Value::None, "no game info");
    let base = t.make("Engine.GameInfo");
    t.set(world, "Game", Value::Object(Some(base)));
    assert_eq!(t.call(SERVER_CHANGE_NAME, Some(pc), name("Maya")).unwrap(), Value::None, "the base ChangeName ran");
    let over = t.make("Engine.ToyGameInfo");
    t.set(world, "Game", Value::Object(Some(over)));
    assert_eq!(
        t.call(SERVER_CHANGE_NAME, Some(pc), name("Maya")).unwrap(),
        Value::None,
        "subclass ChangeName dispatches as installed script"
    );
}

/// Review r1 of #499, item 2: `SetupInputDevices`' own marking. With `UpdateInputContext` answering a `NotYet` (an
/// invented stand-in, bound in its place), the refusal after the clear is terminal at this boundary: the exact prefix
/// once, its kind and record kept, and the clear kept.
#[test]
fn setup_input_devices_marks_a_refusal_after_its_clear() {
    let mut t = toy(ParityMode::Off, false);
    crate::world::online::register_core(&mut t.vm).unwrap();
    t.vm.register_native(
        crate::world::after_login::UPDATE_INPUT_CONTEXT_KEY,
        Rc::new(|_: &mut ow_vm::api::NativeCall<'_>| -> Result<Value, VmError> {
            Err(ow_core::NotYet::not_ported("an invented UpdateInputContext refusal", "an invented record").into())
        }),
    )
    .unwrap();
    let pc = t.make("WillowGame.WillowPlayerController");
    let marker = t.make("WillowGame.WillowPlayerInput");
    t.set(pc, "InputContextSelector", Value::Object(Some(marker)));
    match t.call(SETUP_INPUT_DEVICES, Some(pc), vec![]) {
        Err(VmError::NotYet(n)) => {
            assert_eq!(n.missing, Missing::NotPorted);
            assert_eq!(n.record, "an invented record");
            assert_eq!(n.what, "stopped after partial writes: an invented UpdateInputContext refusal", "the prefix once");
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(selector(&mut t, pc), Value::Object(None), "the clear came first and stays");
}

/// Hardening: non-resident subsystem refuses with `NotYet { NotPorted }` (write-free), and fixed-array
/// `LoggedInPlayerNum[2]` refuses with a bad-data error (write-free).
#[test]
fn non_resident_subsystem_and_non_scalar_login_field_refuse() {
    use ow_object::layout::PropertyDecl;

    let mut t = toy(ParityMode::Off, true);
    let sub = t.make("OnlineSubsystemSteamworks.OnlineSubsystemSteamworks");
    t.vm.space.heap.get_mut(sub).unwrap().slots.clear();
    let err = t.call(STEAMWORKS_LOGIN_STATUS, Some(sub), vec![Value::Byte(0)]).unwrap_err();
    assert!(
        matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotPorted),
        "short-slot subsystem must be NotPorted, got {err:?}"
    );

    let steam_cls = t.vm.find_class(STEAMWORKS).unwrap();
    let bad_cls = t
        .vm
        .space
        .classes
        .define(
            "Test.BadArrayLoginSub",
            Some(steam_cls),
            vec![PropertyDecl::new(t.vm.space.names.intern("LoggedInPlayerNum"), PropKind::Int).with_array_dim(2)],
        )
        .unwrap();
    let bad_sub = t.vm.space.alloc(bad_cls, "BadSub", None, Origin::Runtime).unwrap();
    t.vm.add_service(OnlineSetUp { interfaces: vec![bad_sub], login_state: vec![bad_sub] }).unwrap();
    let f = t.vm.find_function(STEAMWORKS_LOGIN_STATUS).unwrap();
    let err = t.vm.call(f, Some(bad_sub), vec![Value::Byte(0)]).unwrap_err();
    assert!(matches!(err, VmError::Attr(_)), "fixed-array LoggedInPlayerNum must fail as BadData, got {err:?}");
}

/// The slice worlds' offline engine object (decision 2026-11-19-112; port Off answer: the port has no online
/// subsystem, UNVERIFIED against a logged-in game). In Off it is a `GameEngine` whose `OnlineSubsystem` slot is empty,
/// so `GetOnlineSubsystem` answers None (no subsystem is made). A second registration is refused. In Reference it is
/// refused and no engine object is registered.
#[test]
fn the_offline_engine_object_has_an_empty_online_subsystem_slot() {
    let mut t = toy(ParityMode::Off, true);
    // A non-empty class default, so the test fails if the empty-slot write is dropped (review r1 of #501).
    let defaults = t.vm.defs.class_default(&mut t.vm.space, GAME_ENGINE).unwrap();
    let sub = t.make("OnlineSubsystemSteamworks.OnlineSubsystemSteamworks");
    t.set(defaults, "OnlineSubsystem", Value::Object(Some(sub)));
    let engine = register_offline_engine(&mut t.vm).unwrap().expect("the toy declares Engine.GameEngine");
    let class = t.vm.space.heap.get(engine).unwrap().class;
    let slot = PropAddr::scalar(t.vm.space.prop(class, "OnlineSubsystem").unwrap());
    assert_eq!(t.vm.space.read(engine, slot).unwrap(), &Value::Object(None), "the slot is written empty");
    assert_eq!(t.vm.service::<EngineObject>().unwrap().borrow().0, engine);
    let class = t.vm.space.heap.get(engine).unwrap().class;
    assert_eq!(t.vm.find_class(GAME_ENGINE).unwrap(), class, "a GameEngine");
    assert_eq!(t.call(GET_ONLINE_SUBSYSTEM, None, vec![]).unwrap(), Value::Object(None), "the empty-slot rule");
    assert!(matches!(register_offline_engine(&mut t.vm), Err(VmError::Registration { .. })), "only once");

    let mut t = toy(ParityMode::Reference, false);
    assert!(matches!(register_offline_engine(&mut t.vm), Err(VmError::Registration { .. })));
    assert!(t.vm.service::<EngineObject>().is_none(), "Reference keeps no engine object");
}

/// A package set with no `Engine.GameEngine` registers no engine object, and its `GetOnlineSubsystem` keeps the
/// no-engine `NotYet { LayerAbsent }`.
#[test]
fn a_package_set_without_game_engine_registers_no_engine_object() {
    let dir = std::env::temp_dir().join(format!("ow-world-online-noengine-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let n = engines();
    let files: [(&str, &[u8]); 1] = [("ToyEngines.upk", &n)];
    let defs = DefStore::from_synthetic(&dir, &files, IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
    let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), ParityMode::Off);
    assert_eq!(register_offline_engine(&mut vm).unwrap(), None);
    assert!(vm.service::<EngineObject>().is_none());
    absent(subsystem(&mut vm).map(Value::Object), "the world has no engine object");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Residency checks run AFTER class ancestry checks:
/// - a slotless non-`GameEngine` `EngineObject` returns `Ok(None)` without reading any properties;
/// - a slotless non-`WillowPlayerInput` `PlayerInput` is skipped without refusing `NotPorted`;
/// - a slotless non-Steamworks `PlayerInterface` reports the unsupported-class `NotPorted` message.
#[test]
fn class_ancestry_checks_precede_residency_checks() {
    use ow_object::layout::PropertyDecl;

    // 1. Slotless non-GameEngine object returns Ok(None) (does not read OnlineSubsystem).
    let mut t = toy(ParityMode::Off, true);
    let obj_cls = t.vm.find_class("Engine.Object").unwrap();
    let other_eng_cls = t
        .vm
        .space
        .classes
        .define(
            "Test.NonGameEngine",
            Some(obj_cls),
            vec![PropertyDecl::new(t.vm.space.names.intern("Dummy"), PropKind::Int)],
        )
        .unwrap();
    let other_eng = t.vm.space.alloc(other_eng_cls, "OtherEng", None, Origin::Runtime).unwrap();
    t.vm.space.heap.get_mut(other_eng).unwrap().slots.clear();
    t.vm.add_service(EngineObject(other_eng)).unwrap();
    assert_eq!(subsystem(&mut t.vm).unwrap(), None);

    // 2. Slotless non-WillowPlayerInput in PlayerInput is skipped by SetupInputDevices.
    let mut t = toy(ParityMode::Off, true);
    let pc = t.make("WillowGame.WillowPlayerController");
    let obj_cls = t.vm.find_class("WillowGame.Object").unwrap();
    let plain_input_cls = t
        .vm
        .space
        .classes
        .define(
            "Test.PlainPlayerInput",
            Some(obj_cls),
            vec![PropertyDecl::new(t.vm.space.names.intern("Dummy"), PropKind::Int)],
        )
        .unwrap();
    let plain_input = t.vm.space.alloc(plain_input_cls, "PlainInput", None, Origin::Runtime).unwrap();
    t.vm.space.heap.get_mut(plain_input).unwrap().slots.clear();
    let sel = t.make("WillowGame.WillowPlayerInput");
    t.set(pc, "PlayerInput", Value::Object(Some(plain_input)));
    t.set(pc, "InputContextSelector", Value::Object(Some(sel)));
    t.call(SETUP_INPUT_DEVICES, Some(pc), vec![]).unwrap();
    assert_eq!(selector(&mut t, pc), Value::Object(None));

    // 3. Slotless non-Steamworks PlayerInterface reports unsupported-class NotPorted (not "not resident").
    let mut t = toy(ParityMode::Off, true);
    let eng = t.make(GAME_ENGINE);
    let sub = t.make(STEAMWORKS);
    let obj_cls = t.vm.find_class("Engine.Object").unwrap();
    let other_pi_cls = t
        .vm
        .space
        .classes
        .define(
            "Test.OtherOnlinePI",
            Some(obj_cls),
            vec![PropertyDecl::new(t.vm.space.names.intern("Dummy"), PropKind::Int)],
        )
        .unwrap();
    let other_pi = t.vm.space.alloc(other_pi_cls, "OtherPI", None, Origin::Runtime).unwrap();
    t.vm.space.heap.get_mut(other_pi).unwrap().slots.clear();
    t.set(eng, "OnlineSubsystem", Value::Object(Some(sub)));
    t.set(sub, "PlayerInterface", Value::Object(Some(other_pi)));
    t.vm.add_service(EngineObject(eng)).unwrap();
    t.vm.add_service(OnlineSetUp { interfaces: vec![sub], login_state: vec![sub] }).unwrap();
    let err = subsystem(&mut t.vm).unwrap_err();
    match err {
        VmError::NotYet(n) => {
            assert_eq!(n.missing, Missing::NotPorted);
            assert!(n.what.contains("unsupported non-Steamworks"), "expected unsupported-class error, got {n:?}");
        }
        other => panic!("expected NotPorted unsupported non-Steamworks, got {other:?}"),
    }
}

/// Skipped-on-decode properties (`GameEngine.OnlineSubsystem` direct skip, `LoggedInPlayerNum` inherited archetype
/// skip) refuse write-free with `NotYet { NotRead }`, and `SetupInputDevices` does not cold-load `UpdateInputContext`
/// when `PlayerInput` is skipped or unwritable.
#[test]
fn skipped_properties_refuse_write_free_and_preflight_avoids_cold_code_load() {
    use ow_core::ObjectPath;
    use ow_package::testkit::{Export, ints};

    let mut s = ScriptToy::with_imports(&["Class", "ObjectProperty", "IntProperty", "FloatProperty", "ByteProperty"]);
    let eng_pkg = s.p.add_import("Core", "Package", 0, "Engine");
    let ge_cls = s.p.add_import("Core", "Class", eng_pkg, "GameEngine");
    let sw_pkg = s.p.add_import("Core", "Package", 0, "OnlineSubsystemSteamworks");
    let sw_cls = s.p.add_import("Core", "Class", sw_pkg, "OnlineSubsystemSteamworks");
    let wg_pkg = s.p.add_import("Core", "Package", 0, "WillowGame");
    let wpc_cls = s.p.add_import("Core", "Class", wg_pkg, "WillowPlayerController");

    // 1. Direct skip on GameEngine.OnlineSubsystem (IntProperty for ObjectProperty).
    let mut ge_body = ints(&[0]);
    ge_body.extend(s.p.tag("OnlineSubsystem", "IntProperty", &1i32.to_le_bytes()));
    ge_body.extend_from_slice(&s.none);
    s.p.add_export(ge_cls, "SkippedGameEngine", ge_body);

    // 2. Inherited archetype skip on OnlineSubsystemSteamworks.LoggedInPlayerNum (FloatProperty for IntProperty).
    let mut sw_arch = ints(&[0]);
    sw_arch.extend(s.p.tag("LoggedInPlayerNum", "FloatProperty", &2.0f32.to_le_bytes()));
    sw_arch.extend_from_slice(&s.none);
    let arch = s.p.add_export(sw_cls, "SteamArchSkippedNum", sw_arch);
    let mut sw_child = ints(&[0]);
    sw_child.extend_from_slice(&s.none);
    let mut sw_child_exp = Export::new(sw_cls, "SteamChildInheritNum", sw_child);
    sw_child_exp.archetype = arch;
    s.p.add_export_with(sw_child_exp);

    // 3. Direct skip on WillowPlayerController.PlayerInput (IntProperty for ObjectProperty).
    let mut pc_body = ints(&[0]);
    pc_body.extend(s.p.tag("PlayerInput", "IntProperty", &3i32.to_le_bytes()));
    pc_body.extend_from_slice(&s.none);
    s.p.add_export(wpc_cls, "PcSkippedInput", pc_body);

    let skip_bytes = s.build();
    let dir = std::env::temp_dir().join(format!(
        "ow-world-online-skip-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let (e, sw, wg) = (engine(), steamworks(), willow());
    let defs = DefStore::from_synthetic(
        &dir,
        &[
            ("Engine.upk", e.as_slice()),
            ("OnlineSubsystemSteamworks.upk", sw.as_slice()),
            ("WillowGame.upk", wg.as_slice()),
            ("SkipOnline.upk", skip_bytes.as_slice()),
        ],
        IdentityPolicy::FirstInScanOrder,
        ParityMode::Off,
    )
    .unwrap();
    let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), ParityMode::Off);
    register(&mut vm).unwrap();
    vm.find_class(STEAMWORKS).unwrap();
    let f_login = vm.find_function(STEAMWORKS_LOGIN_STATUS).unwrap();
    let f_setup = vm.find_function(SETUP_INPUT_DEVICES).unwrap();

    // Case 1: skipped GameEngine.OnlineSubsystem -> NotRead.
    let bad_eng = vm.defs.find(&mut vm.space, &ObjectPath::parse("SkipOnline.SkippedGameEngine").unwrap()).unwrap().unwrap();
    vm.add_service(EngineObject(bad_eng)).unwrap();
    let c0 = crate::pools::Counters::read(&vm);
    let err = subsystem(&mut vm).unwrap_err();
    assert!(matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotRead), "OnlineSubsystem skip: {err:?}");
    assert!(!c0.moved(&vm));

    // Case 2: inherited archetype skip on LoggedInPlayerNum -> NotRead.
    let bad_sw = vm.defs.find(&mut vm.space, &ObjectPath::parse("SkipOnline.SteamChildInheritNum").unwrap()).unwrap().unwrap();
    vm.add_service(OnlineSetUp { interfaces: vec![bad_sw], login_state: vec![bad_sw] }).unwrap();
    let c0 = crate::pools::Counters::read(&vm);
    let err = vm.call(f_login, Some(bad_sw), vec![Value::Byte(0)]).unwrap_err();
    assert!(matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotRead), "LoggedInPlayerNum skip: {err:?}");
    assert!(!c0.moved(&vm));

    // Case 3: skipped PlayerInput on SetupInputDevices -> NotRead with zero writes and zero cold code loads.
    let bad_pc = vm.defs.find(&mut vm.space, &ObjectPath::parse("SkipOnline.PcSkippedInput").unwrap()).unwrap().unwrap();
    let c0 = crate::pools::Counters::read(&vm);
    let err = vm.call(f_setup, Some(bad_pc), vec![]).unwrap_err();
    assert!(matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotRead), "PlayerInput skip: {err:?}");
    assert!(!c0.moved(&vm));

    let _ = std::fs::remove_dir_all(&dir);
}
