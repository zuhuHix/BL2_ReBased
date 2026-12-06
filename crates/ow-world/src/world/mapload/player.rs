//! Owner: lane IMPL-MAPLOAD-PLAYER (updated by lane IMPL-MAPLOAD-GAPS). The local player and its play actor on the
//! map route (`NATIVE_MAP_LOAD.md` sections 4 and 6; `NATIVE_MAPLOAD_GAPS.md` section 2), in `ParityMode::Off`, coded
//! from the published notes alone (clean room, `docs/LANE_BRIEF.md`). AI-assisted (Antigravity). Every rule here is
//! **UNVERIFIED** in the running game.
//!
//! **The routine** (`NATIVE_MAPLOAD_GAPS.md` §2.1–§2.3):
//! - **Parity guard:** `ParityMode::Reference` returns `NotYet { NotPorted }` unchanged.
//! - **No guard against an existing `LocalPlayer.Actor`:** both server and client branches unconditionally overwrite
//!   `LocalPlayer.Actor` (with the new controller on success, or `None` on server `Login` failure).
//! - **Server / standalone branch (`NetMode != NM_Client`):**
//!   1. Requires `WorldInfo.Game` (else `NotYet { LayerAbsent }`) and `player` in `GamePlayers` (else data error).
//!   2. Offline `GetUniqueNetId` returns `NetIdAnswer::Empty` (exact UnrealScript answer when `OnlineSubsystem` is
//!      absent); [`NetIdAnswer::Unknown`] refuses write-free with `NotYet { LayerAbsent("online subsystem") }`.
//!   3. Unconditionally passes `RemoteRole = ROLE_SimulatedProxy` (`1`) to the world play-actor spawn step.
//!   4. Calls `GameInfo.Login(Portal, Options, UniqueId, out ErrorMessage)`. When `Login` returns `None` (whether
//!      `ErrorMessage` is empty or non-empty), sets `LocalPlayer.Actor = None` and returns
//!      [`PlayActorOutcome::LoginFailed`] without running `PostLogin` or adding a local player.
//!   5. On a returned controller: sets `NetPlayerIndex`, `Player`, `Role = ROLE_Authority`,
//!      `RemoteRole = ROLE_SimulatedProxy`, invokes `GameInfo.PostLogin(controller)`, sets `LocalPlayer.Actor`, and
//!      registers the controller in `Actors::add_local_player`.
//! - **Network client branch (`NetMode == NM_Client`):**
//!   1. Does not require `WorldInfo.Game` and does not call `Login` or `PostLogin`.
//!   2. Reads `GameEngine.PendingLevelPlayerControllerClassName` when an [`EngineObject`] is registered, falling back
//!      to `Engine.PlayerController` if absent, empty, or unloadable.
//!   3. Spawns the controller at zero origin/rotation, sets `NetPlayerIndex` from `GamePlayers` position (or `255` if
//!      absent), sets `controller.Player = player`, overwrites `LocalPlayer.Actor = controller`, clears
//!      `LocalPlayer.bSentSplitJoin = false` (when declared), and registers `Actors::add_local_player`.

use ow_core::{NotYet, ParityMode};
use ow_object::ids::ObjRef;
use ow_object::layout::PropKind;
use ow_object::value::Value;
use ow_vm::api::Vm;
use ow_vm::error::VmError;

use super::{GAPS_RECORD, RECORD};
use super::bringup::game_info;
use super::game_info::{WriteMark, require_not_skipped, require_resident, strip_class_syntax};
use crate::actors::{
    self, NET_MODE_CLIENT, ROLE_AUTHORITY, ROLE_SIMULATED_PROXY, SpawnRequest, call_with_zeros, send_event,
};
use crate::world::World;
use crate::world::online::EngineObject;

/// What `GetUniqueNetId` answers for the local player (`NATIVE_MAPLOAD_GAPS.md` section 2.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NetIdAnswer {
    /// The empty id (the parameter's zero value): exact UnrealScript behavior when `OnlineSubsystem` is absent.
    Empty,
    /// An active online subsystem is modeled: refuses with `LayerAbsent("online subsystem")`.
    Unknown,
}

/// What the caller states for the routine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlayActorInput<'a> {
    /// The URL's text (the map URL as a string): `map?option?option#portal`.
    pub url: &'a str,
    /// The engine's local-player list (`GamePlayers`), in order.
    pub game_players: &'a [ObjRef],
    pub net_id: NetIdAnswer,
    /// Ignored by the native local-player spawn routine, which unconditionally passes [`ROLE_SIMULATED_PROXY`] (`1`)
    /// (`NATIVE_MAPLOAD_GAPS.md` section 2.1). Kept on the struct for caller compatibility.
    pub remote_role: Option<u8>,
}

/// The play actor [`spawn_play_actor`] made.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlayActor {
    pub controller: ObjRef,
    /// The local player's index in `GamePlayers` (or `255` on a client when not in `GamePlayers`).
    pub index: u8,
}

/// What [`spawn_play_actor`] answered.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlayActorOutcome {
    /// A controller was spawned and attached to the local player.
    Spawned(PlayActor),
    /// `Login` gave `None` (with `error` empty or non-empty); `LocalPlayer.Actor` was set to `None`.
    LoginFailed { error: String },
}

/// A local player of `class` (a `LocalPlayer` class path) from its class defaults, as `CreatePlayer` makes it before
/// any map: a harness input (module documentation).
pub fn make_local_player(world: &mut World, class: &str) -> Result<ObjRef, VmError> {
    let c = world.vm.find_class(class)?;
    ow_vm::interp::instantiate_from_defaults(&mut world.vm, c)
}

/// The URL text's options joined with `?` before each, and its portal.
pub fn url_options(url: &str) -> (String, String) {
    let (rest, portal) = url.split_once('#').unwrap_or((url, ""));
    let mut parts = rest.split('?');
    parts.next();
    let options: String = parts.filter(|o| !o.is_empty()).map(|o| format!("?{o}")).collect();
    (options, portal.to_string())
}

enum Plan {
    Server {
        game: ObjRef,
        index: u8,
        remote_role: u8,
        options: String,
        portal: String,
    },
    Client {
        info: ObjRef,
        index: u8,
        pending_pc: Option<String>,
    },
}

fn data_error(message: String) -> VmError {
    VmError::Script { function: "the local-player spawn".into(), message: format!("{message} ({RECORD}, section 4)") }
}

/// Write-free preflight (`NATIVE_MAPLOAD_GAPS.md` section 2.1–2.2).
fn preflight(world: &World, player: ObjRef, input: &PlayActorInput<'_>) -> Result<Plan, VmError> {
    if world.vm.parity != ParityMode::Off {
        return Err(NotYet::not_ported(
            "the map load's local-player spawn under ParityMode::Reference (the C++ has no map load)",
            RECORD,
        )
        .into());
    }
    let info = world.actors().try_borrow().map_err(|_| VmError::ServiceBorrowed("Actors"))?.world_info();
    let info = info.ok_or_else(|| {
        NotYet::layer_absent(
            "the local-player spawn on a world without its WorldInfo",
            "the map load (mapload::load_map)",
            RECORD,
        )
    })?;
    require_resident(&world.vm, info, "local-player play-actor spawn (WorldInfo)")?;
    require_resident(&world.vm, player, "local-player play-actor spawn (LocalPlayer)")?;
    require_not_skipped(&world.vm, player, "Actor", "local-player play-actor spawn (LocalPlayer)")?;
    let space = &world.vm.space;
    // Validate `LocalPlayer.Actor` is readable before any mutation.
    actors::object(space, player, "Actor")?;
    require_not_skipped(&world.vm, info, "NetMode", "local-player play-actor spawn (WorldInfo)")?;
    let net_mode = actors::byte(space, info, "NetMode")?;
    if net_mode == NET_MODE_CLIENT {
        let player_class = space.heap.get(player)?.class;
        if space.prop(player_class, "bSentSplitJoin").is_some() {
            require_not_skipped(&world.vm, player, "bSentSplitJoin", "local-player play-actor spawn (LocalPlayer)")?;
            actors::flag(space, player, "bSentSplitJoin")?;
        }
        let index = match input.game_players.iter().position(|&p| p == player) {
            Some(pos) => u8::try_from(pos).map_err(|_| data_error(format!("a player index of {pos}")))?,
            None => u8::MAX,
        };
        let pending_pc = pending_client_pc_class_name(&world.vm)?;
        return Ok(Plan::Client { info, index, pending_pc });
    }
    let Some(game) = game_info(world)? else {
        return Err(NotYet::layer_absent(
            "the local-player spawn needs WorldInfo.Game",
            "the game info routine (game_info::spawn_game_info)",
            GAPS_RECORD,
        )
        .into());
    };
    require_resident(&world.vm, game, "local-player play-actor spawn (GameInfo)")?;
    if input.net_id == NetIdAnswer::Unknown {
        return Err(NotYet::layer_absent(
            "LocalPlayer.GetUniqueNetId: active online subsystem player interface",
            "online subsystem",
            GAPS_RECORD,
        )
        .into());
    }
    let index = input
        .game_players
        .iter()
        .position(|&p| p == player)
        .ok_or_else(|| data_error("the local player is not in GamePlayers".into()))?;
    let index = u8::try_from(index).map_err(|_| data_error(format!("a player index of {index}")))?;
    let (options, portal) = url_options(input.url);
    Ok(Plan::Server {
        game,
        index,
        remote_role: ROLE_SIMULATED_PROXY,
        options,
        portal,
    })
}

/// The local-player spawn (`NATIVE_MAPLOAD_GAPS.md` section 2, UNVERIFIED in game).
pub fn spawn_play_actor(
    world: &mut World,
    player: ObjRef,
    input: &PlayActorInput<'_>,
) -> Result<PlayActorOutcome, VmError> {
    let plan = preflight(world, player, input)?;
    let mark = WriteMark::now(&world.vm);
    match plan {
        Plan::Server { game, index, remote_role, options, portal } => {
            run_server(world, player, game, index, remote_role, &options, &portal)
        }
        Plan::Client { info, index, pending_pc } => run_client(world, player, info, index, pending_pc),
    }
    .map_err(|e| mark.mark_all(&world.vm, e))
}

fn run_server(
    world: &mut World,
    player: ObjRef,
    game: ObjRef,
    index: u8,
    remote_role: u8,
    options: &str,
    portal: &str,
) -> Result<PlayActorOutcome, VmError> {
    let vm = &mut world.vm;
    // The lookup can load the function (a write), so it runs after the counters' mark.
    let (class, state) = {
        let g = vm.space.heap.get(game)?;
        (g.class, g.state)
    };
    let login = match vm.find_loaded_method(class, "Login", state) {
        Some(found) => found,
        None => vm.find_method(class, "Login", state)?,
    }
    .ok_or_else(|| {
        data_error(format!("{} defines no Login", ow_attr::eval::class_path(&vm.space, game)))
    })?;
    let args = vec![Value::Str(portal.into()), Value::Str(options.into())];
    let result = call_with_zeros(vm, login, Some(game), args)?;
    let error = match result.outs.get(3) {
        Some(Value::Str(s)) => s.to_string(),
        other => return Err(data_error(format!("Login's ErrorMessage is {other:?}, expected a string"))),
    };
    let controller = match result.ret {
        Value::Object(Some(c)) => c,
        Value::Object(None) => {
            // NATIVE_MAPLOAD_GAPS.md section 2.3: both empty and non-empty ErrorMessage set LocalPlayer.Actor = None
            // and return LoginFailed cleanly.
            actors::set_field(&mut vm.space, player, "Actor", Value::Object(None))?;
            return Ok(PlayActorOutcome::LoginFailed { error });
        }
        other => return Err(data_error(format!("Login returned {}, expected an object", other.kind_name()))),
    };
    // The controller's residency and four fields read before the first write to it.
    require_resident(vm, controller, "world play-actor spawn (PlayerController)")?;
    for name in ["NetPlayerIndex", "Role", "RemoteRole"] {
        require_not_skipped(vm, controller, name, "world play-actor spawn (PlayerController)")?;
        actors::byte(&vm.space, controller, name)?;
    }
    require_not_skipped(vm, controller, "Player", "world play-actor spawn (PlayerController)")?;
    actors::object(&vm.space, controller, "Player")?;
    actors::set_field(&mut vm.space, controller, "NetPlayerIndex", Value::Byte(index))?;
    actors::set_field(&mut vm.space, controller, "Player", Value::Object(Some(player)))?;
    actors::set_field(&mut vm.space, controller, "Role", Value::Byte(ROLE_AUTHORITY))?;
    actors::set_field(&mut vm.space, controller, "RemoteRole", Value::Byte(remote_role))?;
    send_event(vm, game, "PostLogin", vec![Value::Object(Some(controller))])?;
    actors::set_field(&mut vm.space, player, "Actor", Value::Object(Some(controller)))?;
    world.actors().try_borrow_mut().map_err(|_| VmError::ServiceBorrowed("Actors"))?.add_local_player(controller)?;
    Ok(PlayActorOutcome::Spawned(PlayActor { controller, index }))
}

/// Reads `GameEngine.PendingLevelPlayerControllerClassName` if an [`EngineObject`] is registered and declares it.
fn pending_client_pc_class_name(vm: &Vm) -> Result<Option<String>, VmError> {
    let Some(svc) = vm.service::<EngineObject>() else {
        return Ok(None);
    };
    let engine = svc.try_borrow().map_err(|_| VmError::ServiceBorrowed("EngineObject"))?.0;
    require_resident(vm, engine, "world play-actor spawn (EngineObject)")?;
    let class = vm.space.heap.get(engine)?.class;
    let Some(prop) = vm.space.prop(class, "PendingLevelPlayerControllerClassName") else {
        return Ok(None);
    };
    require_not_skipped(
        vm,
        engine,
        "PendingLevelPlayerControllerClassName",
        "world play-actor spawn (EngineObject)",
    )?;
    if !matches!(vm.space.classes.decl(prop).map(|d| (&d.kind, d.array_dim)), Some((PropKind::Str, 1))) {
        return Err(data_error(
            "GameEngine.PendingLevelPlayerControllerClassName is not declared as a scalar string".into(),
        ));
    }
    match vm.space.read(engine, prop.into())? {
        Value::Str(s) if !s.trim().is_empty() => Ok(Some(s.trim().to_string())),
        Value::Str(_) => Ok(None),
        other => Err(data_error(format!(
            "GameEngine.PendingLevelPlayerControllerClassName holds {}, expected a string",
            other.kind_name()
        ))),
    }
}

/// Zero-valued struct for `prop_name` on `actor` (if declared as a struct), used to spawn at zero origin/rotation.
fn zero_struct_field(vm: &Vm, actor: ObjRef, prop_name: &str) -> Result<Option<Value>, VmError> {
    let class = vm.space.heap.get(actor)?.class;
    let Some(prop) = vm.space.prop(class, prop_name) else {
        return Ok(None);
    };
    let Some((PropKind::Struct(ty), 1)) = vm.space.classes.decl(prop).map(|d| (&d.kind, d.array_dim)) else {
        return Err(data_error(format!(
            "{prop_name} is not declared as a scalar struct property"
        )));
    };
    vm.space
        .classes
        .struct_defaults(*ty)
        .map(Some)
        .map_err(|e| data_error(format!("{prop_name} struct layout error: {e}")))
}

/// Network client branch (`NM_Client`, `NATIVE_MAPLOAD_GAPS.md` section 2.1, UNVERIFIED in game).
fn run_client(
    world: &mut World,
    player: ObjRef,
    info: ObjRef,
    index: u8,
    pending_pc: Option<String>,
) -> Result<PlayActorOutcome, VmError> {
    let vm = &mut world.vm;
    let base_pc = vm.find_class("Engine.PlayerController")?;
    let pc_class = match pending_pc {
        Some(raw) => {
            let name = strip_class_syntax(&raw);
            let loaded = if name.is_empty() {
                None
            } else if let Some(c) = vm.space.classes.by_path(name)
                && vm.space.classes.get_layout(c).is_some_and(|l| l.is_defined())
            {
                Some(c)
            } else if name.contains('.') {
                match vm.find_class_if_present(name) {
                    Ok(c) => c.filter(|&id| vm.space.classes.get_layout(id).is_some_and(|l| l.is_defined())),
                    Err(VmError::Def(ow_defs::store::DefError::Store(
                        ow_package::store::StoreError::PackageNotFound(_),
                    ))) => None,
                    Err(e) => return Err(e),
                }
            } else {
                None
            };
            match loaded {
                Some(c) if vm.space.classes.is_child_of(c, base_pc) => c,
                _ => base_pc,
            }
        }
        None => base_pc,
    };
    let req = SpawnRequest {
        location: zero_struct_field(vm, info, "Location")?,
        rotation: zero_struct_field(vm, info, "Rotation")?,
        ..SpawnRequest::new(Some(pc_class))
    };
    let Some(controller) = actors::spawn(vm, info, &req)? else {
        actors::set_field(&mut vm.space, player, "Actor", Value::Object(None))?;
        return Ok(PlayActorOutcome::LoginFailed { error: String::new() });
    };
    require_resident(vm, controller, "world play-actor spawn (PlayerController)")?;
    require_not_skipped(vm, controller, "NetPlayerIndex", "world play-actor spawn (PlayerController)")?;
    require_not_skipped(vm, controller, "Player", "world play-actor spawn (PlayerController)")?;
    actors::byte(&vm.space, controller, "NetPlayerIndex")?;
    actors::object(&vm.space, controller, "Player")?;
    actors::set_field(&mut vm.space, controller, "NetPlayerIndex", Value::Byte(index))?;
    actors::set_field(&mut vm.space, controller, "Player", Value::Object(Some(player)))?;
    actors::set_field(&mut vm.space, player, "Actor", Value::Object(Some(controller)))?;
    let player_class = vm.space.heap.get(player)?.class;
    if vm.space.prop(player_class, "bSentSplitJoin").is_some() {
        actors::set_field(&mut vm.space, player, "bSentSplitJoin", Value::Bool(false))?;
    }
    world.actors().try_borrow_mut().map_err(|_| VmError::ServiceBorrowed("Actors"))?.add_local_player(controller)?;
    Ok(PlayActorOutcome::Spawned(PlayActor { controller, index }))
}

#[cfg(test)]
mod tests;
