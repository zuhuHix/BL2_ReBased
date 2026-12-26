//! Owner: lane IMPL-LOGIN-STATUS (decision 2026-11-19-95; updated by lane
//! IMPL-WORLD-PAWN-MESHES-ONLINE-MISSION-NUMBERS-GAPS, decision 2026-12-05-100). The natives on the login status path.
//! AI-assisted (Claude Code / Antigravity).
//!
//! Coded from `docs/verification/NATIVE_LOGIN_STATUS.md` and
//! `docs/verification/NATIVE_WORLD_PAWN_MESHES_ONLINE_MISSION_NUMBERS_GAPS.md` §3 alone. No native code or analysis
//! output was opened. **Every rule is UNVERIFIED in the running game.** Off only: under `ParityMode::Reference` the
//! C++ binds neither, so the VM's stub policy answers (R3).
//!
//! **The note's section 7 is the contract.** Everything else on the path is installed script, which the VM runs as it
//! is:
//! - `UIInteraction.GetLoginStatus` is script (section 2), so there is nothing to bind for it;
//! - `WillowPlayerReplicationInfo.IsInvalidName` reaches it only for a local owner (`IsLocalPlayerController`, already
//!   bound in Off, decision 2026-11-19-15). That gate is the script's own, and nothing here bypasses it.
//!
//! **`GameEngine.GetOnlineSubsystem()`** (section 3, gaps §3.3), with four answers that exclude each other:
//! - **no engine object** (the world has registered no [`EngineObject`], the case of every headless world today): the
//!   note's named `NotYet { LayerAbsent }` naming the engine object and its online subsystem, never None (open
//!   question 1);
//! - **an engine object that is not a `GameEngine`** (nor below it): None, the native's own answer;
//! - **a `GameEngine` whose `OnlineSubsystem` slot is empty:** None, the field as stored (a world that makes a
//!   `GameEngine` and leaves the slot empty has chosen this);
//! - **a `GameEngine` with a subsystem in the slot:** that object when the world's set-up record ([`OnlineSetUp`])
//!   says its interfaces were initialised; otherwise `NotYet { NotPorted }` for Steamworks SDK player-interface
//!   initialisation (`OnlineSubsystemSteamworks.Init`). Any non-Steamworks `PlayerInterface` is `NotYet { NotPorted }`
//!   (`OnlineSubsystemSteamworks` is the sole concrete `OnlineSubsystem` in PC Borderlands 2).
//!
//! A `GameEngine` that declares no scalar object `OnlineSubsystem`, or a slot that holds another kind, is a data error.
//! It reads and writes nothing.
//!
//! **`OnlineSubsystemSteamworks.GetLoginStatus(LocalUserNum)`** (section 4, gaps §3.3). The rule is `LoggedInStatus`
//! when the number equals `LoggedInPlayerNum`, and 0 otherwise. The stored fields are used only for a subsystem whose
//! login state the world's set-up has filled ([`OnlineSetUp`]); any other Steamworks subsystem is `NotYet { NotPorted }`
//! naming Steamworks SDK login-state initialisation. It writes nothing.
//!
//! **The natives after the login status:** `WillowPlayerInput.SetupInputDevices` is a named `NotYet { NotPorted }`
//! (input-device binding table layer, [`UNPORTED`]). `UpdateInputContext`, `UpdateURL` and `SaveConfig` follow
//! `NATIVE_LOGIN_URL_CONFIG_INPUT.md` (`super::after_login`, lane IMPL-LINK1-AFTER-LOGIN). `SetName` and
//! `ServerChangeName` dispatch `GameInfo.ChangeName` through the VM as installed script (0 overrides exist across all
//! nine cooked script packages); with an empty name they return with no effects.
//!
//! **Writes and the preflight.** Neither login-status native writes. `SetupInputDevices` preflights
//! `InputContextSelector` (`check_write_in`) and `UpdateInputContext` (`check_call`) before clearing the selector.

use std::rc::Rc;

use ow_core::NotYet;
use ow_object::ids::{ObjRef, PropAddr, PropId};
use ow_object::layout::PropKind;
use ow_object::value::Value;
use ow_vm::api::{NativeCall, Vm};
use ow_vm::error::VmError;

/// The record these rules come from.
pub const RECORD: &str = "docs/verification/NATIVE_LOGIN_STATUS.md";
/// The gaps note closing all `NotRead` stops in this module.
pub const RECORD_GAPS: &str = "docs/verification/NATIVE_WORLD_PAWN_MESHES_ONLINE_MISSION_NUMBERS_GAPS.md";

/// `GameEngine.GetOnlineSubsystem`.
pub const GET_ONLINE_SUBSYSTEM: &str = "Engine.GameEngine.GetOnlineSubsystem";
/// `OnlineSubsystemSteamworks.GetLoginStatus`.
pub const STEAMWORKS_LOGIN_STATUS: &str = "OnlineSubsystemSteamworks.OnlineSubsystemSteamworks.GetLoginStatus";

/// The layer `GetOnlineSubsystem`'s `NotYet` names.
pub const ONLINE_LAYER: &str = "the engine object and its online subsystem (the port's world has none)";

/// The native key of `GameEngine.GetOnlineSubsystem()`.
pub const GET_ONLINE_SUBSYSTEM_KEY: &str = "GameEngine.GetOnlineSubsystem()";
/// The native key of `OnlineSubsystemSteamworks.GetLoginStatus(byte)`.
pub const STEAMWORKS_LOGIN_STATUS_KEY: &str = "OnlineSubsystemSteamworks.GetLoginStatus(byte)";

/// Binds the two natives by native key (Off only; the caller checks the mode). By key, not by function lookup, so the
/// binding holds whether or not the package that declares the function is loaded yet.
pub(crate) fn register(vm: &mut Vm) -> Result<(), VmError> {
    register_core(vm)?;
    super::after_login::register(vm)
}

/// Everything [`register`] binds but `super::after_login`'s three natives (a test binds its own stand-in for one).
pub(crate) fn register_core(vm: &mut Vm) -> Result<(), VmError> {
    vm.register_native(GET_ONLINE_SUBSYSTEM_KEY, Rc::new(get_online_subsystem))?;
    vm.register_native(STEAMWORKS_LOGIN_STATUS_KEY, Rc::new(steamworks_login_status))?;
    for &(key, what) in UNPORTED {
        vm.register_native(key, Rc::new(move |_: &mut NativeCall<'_>| Err(unported(what))))?;
    }
    override_if_script(vm, SETUP_INPUT_DEVICES, Rc::new(setup_input_devices))?;
    override_if_script(vm, SERVER_CHANGE_NAME, Rc::new(server_change_name))
}

/// The controller's script `SetupInputDevices` (section 6.3), the boundary that owns the clear.
pub const SETUP_INPUT_DEVICES: &str = "WillowGame.WillowPlayerController.SetupInputDevices";
/// The controller's script `ServerChangeName` (section 6.2), the boundary of the game info's `ChangeName` dispatch.
pub const SERVER_CHANGE_NAME: &str = "Engine.PlayerController.ServerChangeName";
/// The base `GameInfo.ChangeName` (script; 0 overrides exist across all nine cooked packages).
pub const BASE_CHANGE_NAME: &str = "Engine.GameInfo.ChangeName";

fn require_resident(vm: &Vm, o: ObjRef, what: &str) -> Result<(), VmError> {
    let x = vm.space.heap.get(o)?;
    let undefined = vm.space.classes.get_layout(x.class).is_none_or(|l| !l.is_defined());
    let short = vm.space.classes.get_layout(x.class).is_some_and(|l| x.slots.len() < l.slot_count() as usize);
    if undefined || short || vm.defs.is_unloaded(&vm.space, o) || vm.defs.is_failed(&vm.space, o) {
        return Err(NotYet::not_ported(
            format!("{what}: {} is not resident (a load is a write)", super::pawn_meshes::handle_path(vm, o)),
            RECORD_GAPS,
        )
        .into());
    }
    Ok(())
}

fn require_not_skipped(vm: &Vm, o: ObjRef, p: PropId, name: &str, what: &str) -> Result<(), VmError> {
    if vm.defs.is_skipped_or_inherited(&vm.space, o, p) {
        return Err(NotYet::not_read(
            format!("{what}: {}.{name} was skipped on decode (tainted default)", super::pawn_meshes::handle_path(vm, o)),
            RECORD_GAPS,
        )
        .into());
    }
    Ok(())
}

fn scalar_prop(vm: &Vm, o: ObjRef, name: &str, missing_msg: &str) -> Result<(PropId, PropKind), VmError> {
    let class = vm.space.heap.get(o)?.class;
    let prop = vm.space.prop(class, name).ok_or_else(|| bad(missing_msg))?;
    let decl = vm.space.classes.decl(prop).ok_or_else(|| bad(&format!("{name} has no declaration")))?;
    if decl.array_dim != 1 {
        return Err(bad(&format!("{name} has array_dim {}, expected 1", decl.array_dim)));
    }
    Ok((prop, decl.kind.clone()))
}

/// Overrides the script function at `path` in Off when the package set declares it as script; otherwise nothing.
fn override_if_script(vm: &mut Vm, path: &str, f: ow_vm::api::NativeFn) -> Result<(), VmError> {
    // A package set that does not declare the function skips it: the package is not indexed at all, or it has no such
    // export (`Ok(None)`). Any other lookup or load error propagates (review r2 of #479, item 1).
    let package = path.split_once('.').map_or(path, |(p, _)| p);
    let found = match vm.find_function_if_any(path) {
        Ok(found) => found,
        // The only refusal taken as absence: the package set has no package of that name at all.
        Err(_) if vm.defs.packages().paths_named(package).is_empty() => None,
        Err(e) => return Err(e),
    };
    if let Some(id) = found
        && vm.function(id).is_some_and(|d| !d.is_native())
    {
        vm.override_script(path, f)?;
    }
    Ok(())
}

/// The scalar object/interface property `name` of `o`; None when `o`'s class declares no such property or it holds None.
fn object_prop(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<Option<ObjRef>, VmError> {
    let class = vm.space.heap.get(o)?.class;
    let Some(prop) = vm.space.prop(class, name) else {
        return Ok(None);
    };
    let decl = vm.space.classes.decl(prop).ok_or_else(|| bad(&format!("{name} has no declaration")))?;
    if decl.array_dim != 1 || !matches!(decl.kind, PropKind::Object { .. } | PropKind::Interface { .. }) {
        return Err(bad(&format!("{name} is not declared as a scalar object")));
    }
    require_not_skipped(vm, o, prop, name, what)?;
    match vm.space.read(o, PropAddr::scalar(prop))? {
        Value::Object(v) | Value::Interface(v) => Ok(*v),
        Value::None => Ok(None),
        other => Err(bad(&format!("{name} holds a {}, not an object", other.kind_name()))),
    }
}

/// `WillowPlayerController.SetupInputDevices` in Off, the note's section 6.3 in order (review r1 of #479, item 1):
/// 1. with a `WillowPlayerInput` in `PlayerInput`, its native `SetupInputDevices`. Nothing was written yet by this
///    function, so its refusal passes unchanged unless a cold class-code load occurred;
/// 2. the clear of `InputContextSelector`, in either case;
/// 3. `UpdateInputContext`, in either case. Its refusal comes after the clear, so it is terminal here: "stopped after
///    partial writes: ", its kind and record kept, the clear left in place.
fn setup_input_devices(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let this = c.this.ok_or_else(|| bad("SetupInputDevices without a controller"))?;
    require_resident(c.vm, this, SETUP_INPUT_DEVICES)?;
    let (class, state) = {
        let o = c.vm.space.heap.get(this)?;
        (o.class, o.state)
    };
    let (prop, prop_kind) = scalar_prop(c.vm, this, "InputContextSelector", "no InputContextSelector")?;
    if !matches!(prop_kind, PropKind::Object { .. }) {
        return Err(bad("InputContextSelector is not declared as an object"));
    }
    c.vm.space
        .heap
        .check_write_in(&c.vm.space.classes, this, PropAddr::scalar(prop), &[], &Value::Object(None))?;
    // Preflight `UpdateInputContext` load-free when already loaded, so refusals on `InputContextSelector` or
    // `PlayerInput` never trigger a cold class-code load of `UpdateInputContext`.
    let loaded_update = match c.vm.find_loaded_method(class, "UpdateInputContext", state) {
        Some(Some(f)) => {
            c.vm.check_call(f, vec![])?;
            Some(f)
        }
        Some(None) => return Err(bad("no UpdateInputContext to call")),
        None => None,
    };
    let before = crate::pools::Counters::read(c.vm);
    if let Some(input) = object_prop(c.vm, this, "PlayerInput", SETUP_INPUT_DEVICES)? {
        let (input_class, input_state) = {
            let obj = c.vm.space.heap.get(input)?;
            (obj.class, obj.state)
        };
        if descends_from(c.vm, input_class, "WillowGame.WillowPlayerInput")? {
            require_resident(c.vm, input, SETUP_INPUT_DEVICES)?;
            let f_in = match c.vm.find_loaded_method(input_class, "SetupInputDevices", input_state) {
                Some(Some(f)) if c.vm.is_bound_unaudited(f) => f,
                Some(Some(f)) => f,
                Some(None) => return Err(bad("no SetupInputDevices to call")),
                None => c
                    .vm
                    .find_method(input_class, "SetupInputDevices", input_state)
                    .map_err(|e| crate::pools::after_counted_writes(c.vm, before, e))?
                    .ok_or_else(|| bad("no SetupInputDevices to call"))?,
            };
            c.vm.call(f_in, Some(input), vec![])
                .map_err(|e| crate::pools::after_counted_writes(c.vm, before, e))?;
        }
    }
    let update = match loaded_update {
        Some(f) => f,
        None => {
            let f = c
                .vm
                .find_method(class, "UpdateInputContext", state)
                .map_err(|e| crate::pools::after_counted_writes(c.vm, before, e))?
                .ok_or_else(|| bad("no UpdateInputContext to call"))?;
            c.vm.check_call(f, vec![])
                .map_err(|e| crate::pools::after_counted_writes(c.vm, before, e))?;
            f
        }
    };
    c.vm.space
        .write(this, PropAddr::scalar(prop), Value::Object(None))
        .map_err(|e| crate::pools::after_counted_writes(c.vm, before, e.into()))?;
    c.vm.call(update, Some(this), vec![])
        .map_err(|e| crate::pools::after_counted_writes(c.vm, before, e))?;
    Ok(Value::None)
}

/// `PlayerController.ServerChangeName(S)` in Off (section 6.2, gaps §3.1): an empty name returns with no effects; with
/// no `WorldInfo` or no game info, the call is skipped (the accessed-None answer). Otherwise resolves `ChangeName` on
/// `WorldInfo.Game` and dispatches it through the VM as installed script with `(Self, S, true)` (zero overrides of
/// `Engine.GameInfo.ChangeName` exist across all nine cooked script packages).
fn server_change_name(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let this = c.this.ok_or_else(|| bad("ServerChangeName without a controller"))?;
    require_resident(c.vm, this, SERVER_CHANGE_NAME)?;
    let name = match c.arg(0)? {
        Value::Str(s) => s.clone(),
        other => return Err(bad(&format!("ServerChangeName: S holds a {}, not a string", other.kind_name()))),
    };
    if name.is_empty() {
        return Ok(Value::None);
    }
    let Some(world) = object_prop(c.vm, this, "WorldInfo", SERVER_CHANGE_NAME)? else {
        return Ok(Value::None);
    };
    require_resident(c.vm, world, SERVER_CHANGE_NAME)?;
    let Some(game) = object_prop(c.vm, world, "Game", SERVER_CHANGE_NAME)? else {
        return Ok(Value::None);
    };
    require_resident(c.vm, game, SERVER_CHANGE_NAME)?;
    let (class, state) = {
        let g = c.vm.space.heap.get(game)?;
        (g.class, g.state)
    };
    let args = vec![Value::Object(Some(this)), Value::Str(name), Value::Bool(true)];
    let before = crate::pools::Counters::read(c.vm);
    let resolved = match c.vm.find_loaded_method(class, "ChangeName", state) {
        Some(found) => found,
        None => c
            .vm
            .find_method(class, "ChangeName", state)
            .map_err(|e| crate::pools::after_counted_writes(c.vm, before, e))?,
    };
    match resolved {
        Some(f) => {
            c.vm.check_call(f, args.clone())
                .map_err(|e| crate::pools::after_counted_writes(c.vm, before, e))?;
            c.vm.call(f, Some(game), args)
                .map_err(|e| crate::pools::after_counted_writes(c.vm, before, e))?;
            Ok(Value::None)
        }
        None => {
            let path = c.vm.space.classes.get_layout(class).map(|l| l.path().as_str().to_string()).unwrap_or_default();
            Err(bad(&format!("PlayerController.ServerChangeName: {path} declares no ChangeName")))
        }
    }
}

/// The native after the login status whose native input-binding table rebuild is not ported (section 7, gaps §3.2):
/// `WillowPlayerInput.SetupInputDevices`, bound in Off as a named `NotYet { NotPorted }`. The script calls it only
/// with a `WillowPlayerInput`, so its refusal comes **before** the script's clear of `InputContextSelector`.
/// `UpdateInputContext`, `UpdateURL` and `SaveConfig` follow `NATIVE_LOGIN_URL_CONFIG_INPUT.md` in `super::after_login`.
pub const UNPORTED: &[(&str, &str)] = &[
    (
        "WillowPlayerInput.SetupInputDevices()",
        "WillowPlayerInput.SetupInputDevices: the player input's native device binding tables (not ported)",
    ),
];

fn unported(what: &'static str) -> VmError {
    NotYet::not_ported(what, RECORD).into()
}

/// The engine object, when a world has one (a VM service). The slice worlds register it in Off (`combat::world`, the
/// offline engine of #501: a `GameEngine` with an empty `OnlineSubsystem` slot); a world without it answers
/// `GetOnlineSubsystem` with the no-engine `NotYet` (module documentation).
#[derive(Debug, Clone, Copy)]
pub struct EngineObject(pub ObjRef);

/// Registers the slice worlds' engine object (decision 2026-11-19-112, the hub's ruling of 2026-11-19, reversible): a
/// `GameEngine` made from its class defaults, with its `OnlineSubsystem` slot written empty.
///
/// **Port Off answer: the port has no online subsystem; UNVERIFIED against a logged-in game.** It is a fact of the
/// port, not an invented game value, and it matches a real game state (playing offline). No Steamworks object is made
/// and no login status is set, so `GetOnlineSubsystem` answers None by the note's empty-slot rule, and
/// `UIInteraction.GetLoginStatus` answers 0 by its script.
///
/// Off only: in Reference it refuses, so a Reference world is never given one. A world that has an engine object
/// already is refused too. Loading `Engine.GameEngine` here is world set-up, before any flow runs. A package set
/// that holds no `Engine.GameEngine` (a synthetic world) registers nothing and answers `Ok(None)`: its
/// `GetOnlineSubsystem` keeps the no-engine `NotYet { LayerAbsent }`.
pub fn register_offline_engine(vm: &mut Vm) -> Result<Option<ObjRef>, VmError> {
    let refused = |reason: &'static str| VmError::Registration {
        key: "EngineObject".to_string(),
        reason,
    };
    if vm.parity == ow_core::ParityMode::Reference {
        return Err(refused("the offline engine object is an Off answer; Reference keeps no engine object"));
    }
    if vm.service::<EngineObject>().is_some() {
        return Err(refused("the world has an engine object already"));
    }
    let Some(class) = vm.find_class_if_present(GAME_ENGINE)? else {
        return Ok(None);
    };
    // The declaration is checked before the object is made, so a refusal leaves nothing on the heap (review r1 of #501).
    let prop = vm.space.prop(class, "OnlineSubsystem").ok_or_else(|| bad("GameEngine declares no OnlineSubsystem"))?;
    let decl = vm.space.classes.decl(prop).ok_or_else(|| bad("OnlineSubsystem has no declaration"))?;
    if decl.array_dim != 1 || !matches!(decl.kind, PropKind::Object { .. }) {
        return Err(bad("GameEngine.OnlineSubsystem is not declared as a scalar object"));
    }
    let engine = ow_vm::interp::instantiate_from_defaults(vm, class)?;
    vm.space.write(engine, PropAddr::scalar(prop), Value::Object(None))?;
    vm.add_service(EngineObject(engine))?;
    Ok(Some(engine))
}

/// The world's set-up record of its online subsystems (a VM service). No world registers it yet.
/// - `interfaces`: the subsystems whose interfaces (`PlayerInterface` among them) a set-up step initialised. Only for
///   those is an empty `PlayerInterface` a modelled "empty", which the script answers with status 0.
/// - `login_state`: the Steamworks subsystems whose login state (`LoggedInStatus`, `LoggedInPlayerNum`) it filled.
#[derive(Debug, Clone, Default)]
pub struct OnlineSetUp {
    pub interfaces: Vec<ObjRef>,
    pub login_state: Vec<ObjRef>,
}

/// Whether `vm`'s set-up record lists `o` in the list `pick` chooses.
fn set_up(vm: &Vm, o: ObjRef, pick: fn(&OnlineSetUp) -> &Vec<ObjRef>) -> Result<bool, VmError> {
    match vm.service::<OnlineSetUp>() {
        Some(s) => {
            let record = s.try_borrow().map_err(|_| VmError::ServiceBorrowed("OnlineSetUp"))?;
            Ok(pick(&record).contains(&o))
        }
        None => Ok(false),
    }
}

/// The class `GetOnlineSubsystem` requires of the engine object.
pub const GAME_ENGINE: &str = "Engine.GameEngine";

/// What `GameEngine.GetOnlineSubsystem()` answers on `vm`, read only (module documentation): the subsystem; None for an
/// engine object that is not a `GameEngine` or for an empty slot; the named `NotYet { LayerAbsent }` with no engine.
pub fn subsystem(vm: &mut Vm) -> Result<Option<ObjRef>, VmError> {
    let Some(engine) = vm.service::<EngineObject>() else {
        return Err(NotYet::layer_absent(
            "GameEngine.GetOnlineSubsystem: the world has no engine object (section 7; never None, open question 1)",
            ONLINE_LAYER,
            RECORD,
        )
        .into());
    };
    let engine = engine.try_borrow().map_err(|_| VmError::ServiceBorrowed("EngineObject"))?.0;
    let class = vm.space.heap.get(engine)?.class;
    // The engine object's own class chain, read from the layout table: no class is looked up or loaded to answer
    // None (review r1 of #479, item 2).
    if !descends_from(vm, class, GAME_ENGINE)? {
        return Ok(None);
    }
    require_resident(vm, engine, GET_ONLINE_SUBSYSTEM)?;
    let (prop, prop_kind) = scalar_prop(vm, engine, "OnlineSubsystem", "GameEngine declares no OnlineSubsystem")?;
    if !matches!(prop_kind, PropKind::Object { .. }) {
        return Err(bad("GameEngine.OnlineSubsystem is not declared as a scalar object"));
    }
    require_not_skipped(vm, engine, prop, "OnlineSubsystem", GET_ONLINE_SUBSYSTEM)?;
    let sub = match vm.space.read(engine, PropAddr::scalar(prop))? {
        Value::Object(slot) => *slot,
        other => return Err(bad(&format!("GameEngine.OnlineSubsystem holds a {}, not an object", other.kind_name()))),
    };
    let Some(s) = sub else {
        return Ok(None);
    };
    require_resident(vm, s, GET_ONLINE_SUBSYSTEM)?;
    if !set_up(vm, s, |r| &r.interfaces)? {
        return Err(unported(
            "GameEngine.GetOnlineSubsystem: the online subsystem's player interface initialisation \
             (OnlineSubsystemSteamworks.Init, not ported); an empty PlayerInterface is not taken as status 0",
        ));
    }
    // OnlineSubsystemSteamworks is the sole concrete OnlineSubsystem in PC Borderlands 2 (gaps §3.3); any other
    // PlayerInterface class is an unsupported/synthetic subsystem (`NotPorted`).
    let (p_pi, pi_kind) = scalar_prop(vm, s, "PlayerInterface", "the subsystem declares no PlayerInterface")?;
    if !matches!(pi_kind, PropKind::Object { .. } | PropKind::Interface { .. }) {
        return Err(bad("OnlineSubsystem.PlayerInterface is not declared as a scalar object or interface"));
    }
    require_not_skipped(vm, s, p_pi, "PlayerInterface", GET_ONLINE_SUBSYSTEM)?;
    let receiver = match vm.space.read(s, PropAddr::scalar(p_pi))? {
        Value::Object(o) | Value::Interface(o) => *o,
        other => return Err(bad(&format!("OnlineSubsystem.PlayerInterface holds a {}", other.kind_name()))),
    };
    if let Some(r) = receiver {
        let class = vm.space.heap.get(r)?.class;
        if !descends_from(vm, class, STEAMWORKS)? {
            let name = vm.space.classes.get_layout(class).map(|l| l.path().as_str().to_string()).unwrap_or_default();
            return Err(NotYet::not_ported(
                format!(
                    "GameEngine.GetOnlineSubsystem: unsupported non-Steamworks PlayerInterface class {name} \
                     (OnlineSubsystemSteamworks is the sole concrete OnlineSubsystem)"
                ),
                RECORD,
            )
            .into());
        }
        require_resident(vm, r, GET_ONLINE_SUBSYSTEM)?;
    }
    Ok(Some(s))
}

/// The Steamworks subsystem class, the sole concrete `OnlineSubsystem` in PC Borderlands 2.
pub const STEAMWORKS: &str = "OnlineSubsystemSteamworks.OnlineSubsystemSteamworks";

/// Whether `class`, or a class above it, has the path `path`, walking the chain already in the layout table. No class
/// is looked up or loaded. A class id the table did not make is a data error.
fn descends_from(vm: &Vm, class: ow_object::ids::ClassId, path: &str) -> Result<bool, VmError> {
    let target = ow_core::ObjectPath::parse(path).map_err(|_| bad(&format!("{path} is not an object path")))?;
    let max_steps = vm.space.classes.len();
    let mut cursor = Some(class);
    for _ in 0..max_steps {
        let Some(c) = cursor else { break };
        let layout = vm.space.classes.get_layout(c).ok_or_else(|| bad("a class id the layout table did not make"))?;
        if *layout.path() == target {
            return Ok(true);
        }
        cursor = layout.super_class();
    }
    Ok(false)
}

fn bad(reason: &str) -> VmError {
    ow_attr::api::AttrError::BadData { reason: reason.to_string().into() }.into()
}

/// `GameEngine.GetOnlineSubsystem()` (module documentation).
fn get_online_subsystem(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    Ok(Value::Object(subsystem(c.vm)?))
}

/// `OnlineSubsystemSteamworks.GetLoginStatus(LocalUserNum)` (module documentation).
fn steamworks_login_status(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let this = c.this.ok_or_else(|| bad("GetLoginStatus without a subsystem"))?;
    require_resident(c.vm, this, STEAMWORKS_LOGIN_STATUS)?;
    if !set_up(c.vm, this, |r| &r.login_state)? {
        return Err(NotYet::not_ported(
            "OnlineSubsystemSteamworks.GetLoginStatus: the subsystem's login state (LoggedInStatus, \
             LoggedInPlayerNum from OnlineSubsystemSteamworks.Init, not ported)",
            RECORD,
        )
        .into());
    }
    let number = match c.arg(0)? {
        Value::Byte(b) => i32::from(*b),
        other => return Err(bad(&format!("GetLoginStatus: LocalUserNum holds a {}, not a byte", other.kind_name()))),
    };
    let (p_player, player_kind) = scalar_prop(c.vm, this, "LoggedInPlayerNum", "the subsystem declares no LoggedInPlayerNum")?;
    if !matches!(player_kind, PropKind::Int) {
        return Err(bad("LoggedInPlayerNum is not declared as a scalar int"));
    }
    require_not_skipped(c.vm, this, p_player, "LoggedInPlayerNum", STEAMWORKS_LOGIN_STATUS)?;
    let player = match c.vm.space.read(this, PropAddr::scalar(p_player))? {
        Value::Int(i) => *i,
        other => return Err(bad(&format!("LoggedInPlayerNum holds a {}, not an int", other.kind_name()))),
    };
    if number != player {
        return Ok(Value::Byte(0));
    }
    let (p_status, status_kind) = scalar_prop(c.vm, this, "LoggedInStatus", "the subsystem declares no LoggedInStatus")?;
    if !matches!(status_kind, PropKind::Byte { .. }) {
        return Err(bad("LoggedInStatus is not declared as a scalar byte"));
    }
    require_not_skipped(c.vm, this, p_status, "LoggedInStatus", STEAMWORKS_LOGIN_STATUS)?;
    match c.vm.space.read(this, PropAddr::scalar(p_status))? {
        Value::Byte(b) => Ok(Value::Byte(*b)),
        other => Err(bad(&format!("LoggedInStatus holds a {}, not a byte", other.kind_name()))),
    }
}

#[cfg(test)]
#[path = "online_tests.rs"]
mod tests;
