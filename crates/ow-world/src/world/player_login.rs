//! Owner: lane U3-SANCTUARY-VM-BRINGUP. Stock UE3 / Gearbox standalone map login & player-spawn natives in
//! `ParityMode::Off`. AI-assisted (Antigravity / Gemini 4 Neon). **Every rule here is UNVERIFIED in the running game.**
//!
//! `ParityMode::Reference` leaves every key here unbound and refuses write-free.
//!
//! Bound keys (`ParityMode::Off` only, keep-existing per package-qualified key):
//! - `Engine.GameInfo.GetNextPlayerID()` — increments `self.CurrentID` and returns the previous value (`CurrentID++`,
//!   stock UE3 `AGameInfo::GetNextPlayerID`, UNVERIFIED).
//! - `Engine.WorldInfo.IsInSeamlessTravel()` — returns `false` on standalone map load (UNVERIFIED).
//! - `Engine.WorldInfo.GetGameSequence()` — returns `None` while the Kismet `GameSequences` layer is absent
//!   (`bringup::pending()`, UNVERIFIED).
//! - `Engine.PlayerController.HasClientLoadedCurrentWorld()` — returns `true` for standalone/local players
//!   (non-`NetConnection`), else `NotYet::layer_absent("networking / NetConnection")` (UNVERIFIED).
//! - `Engine.PlayerController.GetPlayerNetworkAddress()` — returns `""` for standalone/local players
//!   (non-`NetConnection`, stock UE3), else `NotYet::layer_absent("networking / NetConnection")` (UNVERIFIED).
//! - `Engine.PlayerController.ResetTimeMargin()` — sets `self.TimeMargin = 0.0` (stock UE3, UNVERIFIED).
//! - `Engine.Pawn.SetAnchor(object)` — updates `self.Anchor` (and `NewAnchor.AnchoredPawn = self`,
//!   `LastAnchoredPawnTime = WorldInfo.TimeSeconds` when `NewAnchor` is non-None, stock UE3, UNVERIFIED).
//! - `Engine.Actor.SetTickIsDisabled(bool)` — sets `self.bTickIsDisabled = bInDisabled` (stock UE3, UNVERIFIED).
//! - `GearboxFramework.GearboxPlayerController.TryAndSpawnLeviathanChannel(object)` — no-op when `Connection` is
//!   `None` (standalone `LocalPlayer`), else `NotYet::layer_absent("networking / Leviathan channel")` (UNVERIFIED).

use std::rc::Rc;

use ow_core::{NotYet, ParityMode};
use ow_object::ids::{ObjRef, PropAddr, PropId};
use ow_object::layout::PropKind;
use ow_object::value::Value;
use ow_vm::api::{IteratorResult, NativeCall, Vm};
use ow_vm::error::VmError;

use crate::actors::Actors;

/// Decision record for the Sanctuary VM bring-up native pack.
pub const RECORD: &str = "docs/decisions/2026-12/2026-12-08-04-sanctuary-vm-bringup.md";

pub const ENGINE_PACKAGE: &str = "Engine";
pub const GAME_FRAMEWORK_PACKAGE: &str = "GameFramework";
pub const GEARBOX_PACKAGE: &str = "GearboxFramework";
pub const WILLOW_PACKAGE: &str = "WillowGame";

pub const GET_NEXT_PLAYER_ID_KEY: &str = "GameInfo.GetNextPlayerID()";
pub const IS_IN_SEAMLESS_TRAVEL_KEY: &str = "WorldInfo.IsInSeamlessTravel()";
pub const IS_CONSOLE_BUILD_KEY: &str = "WorldInfo.IsConsoleBuild(byte)";
pub const IS_MENU_LEVEL_KEY: &str = "WorldInfo.IsMenuLevel(string)";
pub const NOTIFY_MATCH_STARTED_KEY: &str = "WorldInfo.NotifyMatchStarted(bool,bool,bool)";
pub const GET_GAME_SEQUENCE_KEY: &str = "WorldInfo.GetGameSequence()";
pub const FIND_SEQ_OBJECTS_BY_CLASS_KEY: &str = "Sequence.FindSeqObjectsByClass(class,bool,array)";
pub const ADD_PLAYER_TO_DIRECTOR_TRACKS_KEY: &str = "SeqAct_Interp.AddPlayerToDirectorTracks(object)";
pub const SEQUENCE_EVENT_CHECK_ACTIVATE_KEY: &str = "SequenceEvent.CheckActivate(object,object,bool,array,bool)";
pub const HAS_CLIENT_LOADED_KEY: &str = "PlayerController.HasClientLoadedCurrentWorld()";
pub const GET_PLAYER_NET_ADDR_KEY: &str = "PlayerController.GetPlayerNetworkAddress()";
pub const IS_PRIMARY_PLAYER_KEY: &str = "PlayerController.IsPrimaryPlayer()";
pub const IS_SPLITSCREEN_PLAYER_KEY: &str = "PlayerController.IsSplitscreenPlayer(int)";
pub const SET_NET_SPEED_KEY: &str = "PlayerController.SetNetSpeed(int)";
pub const RESET_TIME_MARGIN_KEY: &str = "PlayerController.ResetTimeMargin()";
pub const CLIENT_UPDATE_STREAMING_KEY: &str = "PlayerController.ClientUpdateLevelStreamingStatus(name,bool,bool,bool)";
pub const CLIENT_FLUSH_STREAMING_KEY: &str = "PlayerController.ClientFlushLevelStreaming()";
pub const SET_ANCHOR_KEY: &str = "Pawn.SetAnchor(object)";
pub const CLEAR_PATH_STEP_KEY: &str = "Pawn.ClearPathStep()";
pub const SET_DESIRED_ROTATION_KEY: &str = "Pawn.SetDesiredRotation(rotator,bool,bool,float,bool)";
pub const SET_TICK_IS_DISABLED_KEY: &str = "Actor.SetTickIsDisabled(bool)";
pub const IS_USING_VEHICLE_EX_KEY: &str = "Controller.IsUsingVehicleEx(bool,object)";
pub const UNIQUE_NET_ID_TO_STRING_KEY: &str = "OnlineSubsystem.UniqueNetIdToString(uniquenetid)";
pub const ACTOR_SET_CAN_TARGET_CHEAT_KEY: &str = "Actor.SetCanTargetCheat(bool)";
pub const VEHICLE_SET_CAN_TARGET_CHEAT_KEY: &str = "Vehicle.SetCanTargetCheat(bool)";
pub const GET_TARGETABLE_LIST_KEY: &str = "GearboxEngineGlobals.GetTargetableList()";
pub const TOUCHING_ACTORS_KEY: &str = "Actor.TouchingActors(class,object)";
pub const TRY_SPAWN_LEVIATHAN_KEY: &str = "GearboxPlayerController.TryAndSpawnLeviathanChannel(object)";
pub const GET_NO_TARGET_PLAYERS_KEY: &str = "GearboxPlayerController.GetNoTargetPlayers()";
pub const GET_GFX_MANAGER_KEY: &str = "GearboxGlobals.GetGFxManager()";
pub const GET_RENDER_TEXTURE_MANAGER_KEY: &str = "GearboxGlobals.GetRenderTextureManager()";
pub const GET_PLATFORM_KEY: &str = "GearboxGlobals.GetPlatform()";
pub const GET_MY_CONTROLLER_ID_KEY: &str = "GearboxPlayerController.GetMyControllerId()";
pub const GFX_SUBSCRIBE_KEY: &str = "GFxMovieManager.Subscribe(object)";
pub const KEEP_PLAYING_LOADING_MOVIE_KEY: &str = "GamePlayerController.KeepPlayingLoadingMovie()";
pub const IS_BINK_MOVIE_PLAYING_KEY: &str = "WillowPlayerController.IsBinkMoviePlaying(string)";
pub const USE_SCALEFORM_LOADING_MOVIE_KEY: &str = "WillowPlayerController.UseScaleformLoadingMovie()";
pub const WILLOW_SHOW_LOADING_MOVIE_KEY: &str =
    "WillowPlayerController.WillowShowLoadingMovie(string,bool,bool,float,float,bool)";
pub const GET_THE_LCD_HELPER_KEY: &str = "WillowGlobals.GetTheLCDHelper()";
pub const WILLOW_HUD_LOAD_BUILD_INFO_KEY: &str = "WillowHUD.LoadBuildInfo()";
pub const GET_DEFAULT_DEFAULT_FOV_KEY: &str = "WillowPlayerController.GetDefaultDefaultFOV()";
pub const TO_VFOV_KEY: &str = "WillowPlayerController.ToVFOV(float)";
pub const DIRTY_VIEW_POINT_KEY: &str = "WillowPlayerController.DirtyViewPoint()";
pub const GET_WILLOW_SAVE_GAME_MANAGER_KEY: &str = "WillowGlobals.GetWillowSaveGameManager()";
pub const COMPUTE_PACKED_SYSTEM_TIME_KEY: &str = "LockoutDefinition.ComputePackedSystemTime()";
pub const COMPUTE_LOCKOUT_TIME_ADJUST_KEY: &str = "WillowPlayerController.ComputeLockoutTimeAdjust(int)";
pub const WILLOW_CLIENT_UPDATE_STREAMING_KEY: &str =
    "WillowPlayerController.ClientUpdateLevelStreamingStatus(name,bool,bool,bool)";
pub const SET_RESTART_AFTER_LOGIN_KEY: &str = "WillowGameInfo.SetRestartPlayerAfterLogin(int,bool)";
pub const SHOULD_RESTART_AFTER_LOGIN_KEY: &str = "WillowGameInfo.ShouldRestartPlayerAfterLogin(int)";
pub const TRY_SPAWN_STATS_REPL_KEY: &str = "WillowBaseStats.TryAndSpawnReplicationChannel(object)";
pub const CREATE_SAVE_REPL_KEY: &str = "WillowPlayerController.CreateSaveGameReplicationChannel()";
pub const PAUSE_TICKER_SET_TIMER_KEY: &str = "WillowPauseTicker.SetTimer(float,bool,name,object)";
pub const PAUSE_TICKER_IS_TIMER_ACTIVE_KEY: &str = "WillowPauseTicker.IsTimerActive(name,object)";
pub const PAUSE_TICKER_CLEAR_TIMER_KEY: &str = "WillowPauseTicker.ClearTimer(name,object)";
pub const LEVIATHAN_PARTNER_JOINED_KEY: &str =
    "WillowLeviathanService.RecordPartnerJoinedGameEventForAllPlayers(string,int,byte)";
pub const WORLD_SOUND_STATIC_SET_STATE_KEY: &str = "WorldSoundManager.StaticSetState(object)";
pub const PAWN_DATA_REF_APPLIED_KEY: &str = "WillowPlayerPawnDataManager.ReferenceHasBeenApplied(object)";
pub const WILLOW_VEHICLE_SET_CAN_TARGET_CHEAT_KEY: &str = "WillowVehicle.SetCanTargetCheat(bool)";

/// Script functions with known undecodable opcodes (`docs/verification/SCRIPT_BYTECODE_DISASM.md`) that are
/// purely multiplayer host-migration / online-presence bookkeeping and no-ops in standalone `ParityMode::Off`
/// (UNVERIFIED).
pub const UPDATE_BEST_NEXT_HOSTS_SCRIPT: &str = "Engine.GameInfo.UpdateBestNextHosts";
pub const INNER_SET_ONLINE_STATUS_SCRIPT: &str = "WillowGame.WillowPlayerController.InnerSetOnlineStatus";
/// `Engine.GameInfo.SetGameType` returns `Default.Class`, which reads the unpopulated `Core.Object.Class`
/// slot on a CDO as `None`; overriding it in Off returns the receiver's runtime `ClassId` directly (UNVERIFIED).
pub const GAME_INFO_SET_GAME_TYPE_SCRIPT: &str = "Engine.GameInfo.SetGameType";
/// `WillowGame.WillowGFxUIManager.PlayMovie` fails bytecode decode (`SCRIPT_BYTECODE_DISASM.md`) and only opens
/// Flash UI movies (presentation-side, driven by `ow-ui`); overriding it in Off returns `None` (UNVERIFIED).
pub const GFX_UI_MANAGER_PLAY_MOVIE_SCRIPT: &str = "WillowGame.WillowGFxUIManager.PlayMovie";

/// `GearboxGlobals.EGBXPlatform.GBXPlatform_PC` (`0`, from `GearboxFramework.upk`).
pub const GBX_PLATFORM_PC: u8 = 0;

/// Per-player-index restart-after-login flags stored as an Off-only VM service for
/// `WillowGameInfo.{Set,Should}RestartPlayerAfterLogin` (UNVERIFIED).
#[derive(Debug, Default)]
pub struct RestartAfterLoginFlags {
    flags: ow_core::DetMap<i32, bool>,
}

/// Off-only timer table backing `WillowPauseTicker.{SetTimer,IsTimerActive,ClearTimer}` (UNVERIFIED).
#[derive(Debug, Default)]
pub struct PauseTickerTimers {
    /// Keyed by `(ticker, target, func_name)` -> `(rate, looping)`.
    entries: ow_core::DetMap<(ObjRef, ObjRef, ow_object::ids::NameId), (f32, bool)>,
}

/// Registers standalone login / player-spawn natives in `ParityMode::Off` (keep-existing).
/// No-op in `ParityMode::Reference`.
pub fn register(vm: &mut Vm) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Ok(());
    }
    let engine_bindings: [(&str, ow_vm::api::NativeFn); 27] = [
        (GET_NEXT_PLAYER_ID_KEY, Rc::new(get_next_player_id)),
        (IS_IN_SEAMLESS_TRAVEL_KEY, Rc::new(is_in_seamless_travel)),
        (IS_CONSOLE_BUILD_KEY, Rc::new(is_console_build)),
        (IS_MENU_LEVEL_KEY, Rc::new(is_menu_level)),
        (NOTIFY_MATCH_STARTED_KEY, Rc::new(notify_match_started)),
        (GET_GAME_SEQUENCE_KEY, Rc::new(get_game_sequence)),
        (FIND_SEQ_OBJECTS_BY_CLASS_KEY, Rc::new(find_seq_objects_by_class)),
        (ADD_PLAYER_TO_DIRECTOR_TRACKS_KEY, Rc::new(add_player_to_director_tracks)),
        (SEQUENCE_EVENT_CHECK_ACTIVATE_KEY, Rc::new(sequence_event_check_activate)),
        (HAS_CLIENT_LOADED_KEY, Rc::new(has_client_loaded_current_world)),
        (GET_PLAYER_NET_ADDR_KEY, Rc::new(get_player_network_address)),
        (IS_PRIMARY_PLAYER_KEY, Rc::new(is_primary_player)),
        (IS_SPLITSCREEN_PLAYER_KEY, Rc::new(is_splitscreen_player)),
        (SET_NET_SPEED_KEY, Rc::new(set_net_speed)),
        (RESET_TIME_MARGIN_KEY, Rc::new(reset_time_margin)),
        (CLIENT_UPDATE_STREAMING_KEY, Rc::new(client_update_level_streaming_status)),
        (CLIENT_FLUSH_STREAMING_KEY, Rc::new(client_flush_level_streaming)),
        (SET_ANCHOR_KEY, Rc::new(set_anchor)),
        (CLEAR_PATH_STEP_KEY, Rc::new(clear_path_step)),
        (SET_DESIRED_ROTATION_KEY, Rc::new(set_desired_rotation)),
        (SET_TICK_IS_DISABLED_KEY, Rc::new(set_tick_is_disabled)),
        (IS_USING_VEHICLE_EX_KEY, Rc::new(is_using_vehicle_ex)),
        (UNIQUE_NET_ID_TO_STRING_KEY, Rc::new(unique_net_id_to_string)),
        (ACTOR_SET_CAN_TARGET_CHEAT_KEY, Rc::new(set_can_target_cheat)),
        (VEHICLE_SET_CAN_TARGET_CHEAT_KEY, Rc::new(set_can_target_cheat)),
        (GET_TARGETABLE_LIST_KEY, Rc::new(get_targetable_list)),
        (WORLD_SOUND_STATIC_SET_STATE_KEY, Rc::new(world_sound_static_set_state)),
    ];
    for (key, f) in engine_bindings {
        if !vm.is_bound_in(ENGINE_PACKAGE, key) {
            vm.register_native_in(ENGINE_PACKAGE, key, f)?;
        }
    }
    if let Err(VmError::Registration { .. }) = vm.register_iterator(TOUCHING_ACTORS_KEY, Rc::new(touching_actors)) {
        // Keep-existing if another pack already registered Actor.TouchingActors.
    }
    let gearbox_bindings: [(&str, ow_vm::api::NativeFn); 7] = [
        (TRY_SPAWN_LEVIATHAN_KEY, Rc::new(try_and_spawn_leviathan_channel)),
        (GET_NO_TARGET_PLAYERS_KEY, Rc::new(get_no_target_players)),
        (GET_GFX_MANAGER_KEY, Rc::new(get_gfx_manager)),
        (GET_RENDER_TEXTURE_MANAGER_KEY, Rc::new(get_render_texture_manager)),
        (GET_PLATFORM_KEY, Rc::new(get_platform)),
        (GET_MY_CONTROLLER_ID_KEY, Rc::new(get_my_controller_id)),
        (GFX_SUBSCRIBE_KEY, Rc::new(gfx_subscribe)),
    ];
    for (key, f) in gearbox_bindings {
        if !vm.is_bound_in(GEARBOX_PACKAGE, key) {
            vm.register_native_in(GEARBOX_PACKAGE, key, f)?;
        }
    }
    if !vm.is_bound_in(GAME_FRAMEWORK_PACKAGE, KEEP_PLAYING_LOADING_MOVIE_KEY) {
        vm.register_native_in(
            GAME_FRAMEWORK_PACKAGE,
            KEEP_PLAYING_LOADING_MOVIE_KEY,
            Rc::new(keep_playing_loading_movie),
        )?;
    }
    let willow_bindings: [(&str, ow_vm::api::NativeFn); 22] = [
        (IS_BINK_MOVIE_PLAYING_KEY, Rc::new(is_bink_movie_playing)),
        (USE_SCALEFORM_LOADING_MOVIE_KEY, Rc::new(use_scaleform_loading_movie)),
        (WILLOW_SHOW_LOADING_MOVIE_KEY, Rc::new(willow_show_loading_movie)),
        (GET_THE_LCD_HELPER_KEY, Rc::new(get_the_lcd_helper)),
        (WILLOW_HUD_LOAD_BUILD_INFO_KEY, Rc::new(willow_hud_load_build_info)),
        (GET_DEFAULT_DEFAULT_FOV_KEY, Rc::new(get_default_default_fov)),
        (TO_VFOV_KEY, Rc::new(to_vfov)),
        (DIRTY_VIEW_POINT_KEY, Rc::new(dirty_view_point)),
        (GET_WILLOW_SAVE_GAME_MANAGER_KEY, Rc::new(get_willow_save_game_manager)),
        (COMPUTE_PACKED_SYSTEM_TIME_KEY, Rc::new(compute_packed_system_time)),
        (COMPUTE_LOCKOUT_TIME_ADJUST_KEY, Rc::new(compute_lockout_time_adjust)),
        (WILLOW_CLIENT_UPDATE_STREAMING_KEY, Rc::new(client_update_level_streaming_status)),
        (SET_RESTART_AFTER_LOGIN_KEY, Rc::new(set_restart_player_after_login)),
        (SHOULD_RESTART_AFTER_LOGIN_KEY, Rc::new(should_restart_player_after_login)),
        (TRY_SPAWN_STATS_REPL_KEY, Rc::new(try_and_spawn_stats_replication_channel)),
        (CREATE_SAVE_REPL_KEY, Rc::new(create_save_game_replication_channel)),
        (PAUSE_TICKER_SET_TIMER_KEY, Rc::new(pause_ticker_set_timer)),
        (PAUSE_TICKER_IS_TIMER_ACTIVE_KEY, Rc::new(pause_ticker_is_timer_active)),
        (PAUSE_TICKER_CLEAR_TIMER_KEY, Rc::new(pause_ticker_clear_timer)),
        (LEVIATHAN_PARTNER_JOINED_KEY, Rc::new(leviathan_record_partner_joined)),
        (PAWN_DATA_REF_APPLIED_KEY, Rc::new(pawn_data_reference_applied)),
        (WILLOW_VEHICLE_SET_CAN_TARGET_CHEAT_KEY, Rc::new(set_can_target_cheat)),
    ];
    for (key, f) in willow_bindings {
        if !vm.is_bound_in(WILLOW_PACKAGE, key) {
            vm.register_native_in(WILLOW_PACKAGE, key, f)?;
        }
    }
    override_if_script(vm, UPDATE_BEST_NEXT_HOSTS_SCRIPT, Rc::new(update_best_next_hosts))?;
    override_if_script(vm, INNER_SET_ONLINE_STATUS_SCRIPT, Rc::new(inner_set_online_status))?;
    override_if_script(vm, GAME_INFO_SET_GAME_TYPE_SCRIPT, Rc::new(game_info_set_game_type))?;
    override_if_script(vm, GFX_UI_MANAGER_PLAY_MOVIE_SCRIPT, Rc::new(gfx_ui_manager_play_movie))?;
    Ok(())
}

/// Overrides a script function in Off only when the active package set declares it as non-native script
/// (mirrors `online::override_if_script`). Skips silently if the package or function is absent or already overridden.
fn override_if_script(vm: &mut Vm, path: &str, f: ow_vm::api::NativeFn) -> Result<(), VmError> {
    let package = path.split_once('.').map_or(path, |(p, _)| p);
    let found = match vm.find_function_if_any(path) {
        Ok(found) => found,
        Err(_) if vm.defs.packages().paths_named(package).is_empty() => None,
        Err(e) => return Err(e),
    };
    if let Some(id) = found
        && vm.function(id).is_some_and(|d| !d.is_native())
    {
        match vm.override_script(path, f) {
            Ok(()) => {}
            Err(VmError::Registration { reason, .. }) if reason.contains("already overridden") => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

fn script(what: &str, message: impl Into<String>) -> VmError {
    VmError::Script {
        function: what.to_string(),
        message: format!("{what}: {}", message.into()),
    }
}

fn class_path(vm: &Vm, o: ObjRef) -> String {
    vm.space
        .heap
        .get(o)
        .ok()
        .and_then(|x| vm.space.classes.get_layout(x.class))
        .map_or_else(String::new, |l| l.path().to_string())
}

fn require_resident(vm: &Vm, o: ObjRef, label: &str, what: &str) -> Result<(), VmError> {
    let obj = vm.space.heap.get(o)?;
    let undefined = vm.space.classes.get_layout(obj.class).is_none_or(|l| !l.is_defined());
    let short = vm.space.classes.get_layout(obj.class).is_some_and(|l| obj.slots.len() < l.slot_count() as usize);
    if undefined || vm.defs.is_unloaded(&vm.space, o) || vm.defs.is_failed(&vm.space, o) || short {
        return Err(NotYet::not_ported(format!("{what}: {label} is not resident (a load is a write)"), RECORD).into());
    }
    Ok(())
}

fn is_actor_destroyed(vm: &Vm, o: ObjRef) -> Result<bool, VmError> {
    let obj = vm.space.heap.get(o)?;
    if obj.destroyed {
        return Ok(true);
    }
    if let Some(prop) = vm.space.prop(obj.class, "bDeleteMe")
        && !vm.defs.is_skipped_or_inherited(&vm.space, o, prop)
        && let Some(decl) = vm.space.classes.decl(prop)
        && decl.array_dim == 1
        && matches!(decl.kind, PropKind::Bool)
        && let Ok(Value::Bool(true)) = vm.space.read(o, PropAddr::scalar(prop))
    {
        return Ok(true);
    }
    Ok(false)
}

fn require_live_receiver(vm: &Vm, this: Option<ObjRef>, expected_class: &str, what: &str) -> Result<ObjRef, VmError> {
    if vm.parity != ParityMode::Off {
        return Err(NotYet::not_ported(format!("{what} under ParityMode::Reference"), RECORD).into());
    }
    let me = this.ok_or_else(|| script(what, format!("called without a {expected_class} receiver")))?;
    let obj = vm.space.heap.get(me)?;
    if obj.destroyed {
        return Err(script(what, format!("receiver {expected_class} is destroyed")));
    }
    require_resident(vm, me, "receiver", what)?;
    let class = vm.space.heap.get(me)?.class;
    let is_child = vm
        .space
        .classes
        .by_path(expected_class)
        .is_some_and(|c| vm.space.classes.is_child_of(class, c));
    if !is_child {
        return Err(script(what, format!("receiver {} does not derive from {expected_class}", class_path(vm, me))));
    }
    Ok(me)
}

fn require_scalar_prop(
    vm: &Vm,
    o: ObjRef,
    name: &str,
    check_kind: impl FnOnce(&PropKind) -> bool,
    expected: &str,
    what: &str,
) -> Result<PropId, VmError> {
    let class = vm.space.heap.get(o)?.class;
    let prop = vm
        .space
        .prop(class, name)
        .ok_or_else(|| script(what, format!("{} declares no {name}", class_path(vm, o))))?;
    let decl = vm
        .space
        .classes
        .decl(prop)
        .ok_or_else(|| script(what, format!("{name} has no declaration")))?;
    if decl.array_dim != 1 {
        return Err(script(what, format!("{name} has array_dim {}, expected scalar (1)", decl.array_dim)));
    }
    if !check_kind(&decl.kind) {
        return Err(script(what, format!("{name} is declared as {}, expected {expected}", decl.kind.kind_name())));
    }
    if vm.defs.is_skipped_or_inherited(&vm.space, o, prop) {
        return Err(NotYet::not_read(
            format!("{what}: {}.{name} was skipped on decode (tainted default)", class_path(vm, o)),
            RECORD,
        )
        .into());
    }
    Ok(prop)
}

fn is_net_connection_player(vm: &Vm, pc: ObjRef, what: &str) -> Result<bool, VmError> {
    let player_prop = require_scalar_prop(
        vm,
        pc,
        "Player",
        |k| matches!(k, PropKind::Object { .. }),
        "an object property",
        what,
    )?;
    let Value::Object(Some(player)) = vm.space.read(pc, PropAddr::scalar(player_prop))? else {
        return Ok(false);
    };
    let Some(net_cls) = vm.space.classes.by_path("Engine.NetConnection") else {
        return Ok(false);
    };
    let player_class = vm.space.heap.get(*player)?.class;
    Ok(vm.space.classes.is_child_of(player_class, net_cls))
}

fn get_next_player_id(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "GameInfo.GetNextPlayerID";
    let me = require_live_receiver(c.vm, c.this, "Engine.GameInfo", WHAT)?;
    let prop = require_scalar_prop(c.vm, me, "CurrentID", |k| matches!(k, PropKind::Int), "an int property", WHAT)?;
    let current = match c.vm.space.read(me, PropAddr::scalar(prop))? {
        Value::Int(n) => *n,
        other => return Err(script(WHAT, format!("CurrentID holds {}, expected int", other.kind_name()))),
    };
    c.vm.space.write(me, PropAddr::scalar(prop), Value::Int(current.wrapping_add(1)))?;
    Ok(Value::Int(current))
}

fn is_in_seamless_travel(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WorldInfo.IsInSeamlessTravel";
    let _me = require_live_receiver(c.vm, c.this, "Engine.WorldInfo", WHAT)?;
    Ok(Value::Bool(false))
}

fn is_console_build(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WorldInfo.IsConsoleBuild";
    if c.vm.parity != ParityMode::Off {
        return Err(NotYet::not_ported(format!("{WHAT} under ParityMode::Reference"), RECORD).into());
    }
    // Static native on WorldInfo (PC build is never a console build; UNVERIFIED).
    Ok(Value::Bool(false))
}

fn is_menu_level(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WorldInfo.IsMenuLevel";
    if c.vm.parity != ParityMode::Off {
        return Err(NotYet::not_ported(format!("{WHAT} under ParityMode::Reference"), RECORD).into());
    }
    if let Ok(Value::Str(name)) = c.arg(0)
        && !name.is_empty()
    {
        return Ok(Value::Bool(name.eq_ignore_ascii_case("menumap")));
    }
    if let Some(wi) = c
        .vm
        .service::<Actors>()
        .and_then(|a| a.try_borrow().ok()?.world_info())
        && let Ok(obj) = c.vm.space.heap.get(wi)
        && let Some(prop) = c.vm.space.prop(obj.class, "bIsMenuLevel")
        && let Ok(Value::Bool(flag)) = c.vm.space.read(wi, PropAddr::scalar(prop))
    {
        return Ok(Value::Bool(*flag));
    }
    Ok(Value::Bool(false))
}

fn req_opt_bool(c: &NativeCall<'_>, idx: usize, name: &str, default: bool, what: &str) -> Result<bool, VmError> {
    if !c.has(idx) {
        return Ok(default);
    }
    match c.arg(idx)? {
        Value::Bool(b) => Ok(*b),
        Value::None => Ok(default),
        other => Err(script(what, format!("{name} holds {}, expected bool", other.kind_name()))),
    }
}

fn req_opt_obj(c: &NativeCall<'_>, idx: usize, name: &str, what: &str) -> Result<Option<ObjRef>, VmError> {
    if !c.has(idx) {
        return Ok(None);
    }
    match c.arg(idx)? {
        Value::Object(o) => Ok(*o),
        Value::None => Ok(None),
        other => Err(script(what, format!("{name} holds {}, expected object", other.kind_name()))),
    }
}

fn notify_match_started(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WorldInfo.NotifyMatchStarted";
    let _me = require_live_receiver(c.vm, c.this, "Engine.WorldInfo", WHAT)?;
    let event = crate::world::SequenceBringupEvent::MatchStarted {
        activate_level_startup: req_opt_bool(c, 0, "bShouldActivateLevelStartupEvents", true, WHAT)?,
        activate_level_beginning: req_opt_bool(c, 1, "bShouldActivateLevelBeginningEvents", true, WHAT)?,
        activate_level_loaded: req_opt_bool(c, 2, "bShouldActivateLevelLoadedEvents", true, WHAT)?,
    };
    crate::world::notify_level_sequence_bringup(c.vm, event)?;
    Ok(Value::None)
}

fn get_game_sequence(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WorldInfo.GetGameSequence";
    let _me = require_live_receiver(c.vm, c.this, "Engine.WorldInfo", WHAT)?;
    let primary = match c.vm.service::<crate::world::GameSequences>() {
        Some(svc) => svc
            .try_borrow()
            .map_err(|_| VmError::ServiceBorrowed("GameSequences"))?
            .primary(),
        None => None,
    };
    Ok(Value::Object(primary))
}

fn find_seq_objects_by_class(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "Sequence.FindSeqObjectsByClass";
    if c.vm.parity != ParityMode::Off {
        return Err(NotYet::not_ported(format!("{WHAT} under ParityMode::Reference"), RECORD).into());
    }
    let root = require_live_receiver(c.vm, c.this, "Engine.Sequence", WHAT)?;
    let target_class = match c.arg(0)? {
        Value::Class(cls) => *cls,
        Value::None => None,
        other => return Err(script(WHAT, format!("DesiredClass holds {}, expected class", other.kind_name()))),
    };
    let recursive = req_opt_bool(c, 1, "bRecursive", true, WHAT)?;
    let mut results: Vec<Value> = if !c.has(2) {
        Vec::new()
    } else {
        match c.arg(2)? {
            Value::Array(existing) => existing.as_ref().clone(),
            Value::None => Vec::new(),
            other => {
                return Err(script(
                    WHAT,
                    format!("OutputObjects holds {}, expected array", other.kind_name()),
                ));
            }
        }
    };
    if let Some(target_cls) = target_class {
        let seq_cls = c.vm.space.classes.by_path("Engine.Sequence");
        let mut visited = ow_core::DetSet::new();
        let mut stack = vec![root];
        while let Some(seq) = stack.pop() {
            if !visited.insert(seq) {
                continue;
            }
            if c.vm.defs.ensure_loaded(&mut c.vm.space, seq).is_err() {
                continue;
            }
            let Ok(seq_obj) = c.vm.space.heap.get(seq) else {
                continue;
            };
            if seq_obj.destroyed {
                continue;
            }
            let Some(prop) = c.vm.space.prop(seq_obj.class, "SequenceObjects") else {
                continue;
            };
            let items: Vec<ObjRef> = match c.vm.space.read(seq, PropAddr::scalar(prop)) {
                Ok(Value::Array(arr)) => arr
                    .iter()
                    .filter_map(|v| match v {
                        Value::Object(Some(r)) => Some(*r),
                        _ => None,
                    })
                    .collect(),
                _ => Vec::new(),
            };
            for item in items {
                let Ok(obj) = c.vm.space.heap.get(item) else {
                    continue;
                };
                if obj.destroyed {
                    continue;
                }
                let item_cls = obj.class;
                if c.vm.space.classes.is_child_of(item_cls, target_cls) {
                    if c.vm.defs.ensure_loaded(&mut c.vm.space, item).is_ok() {
                        results.push(Value::Object(Some(item)));
                    }
                }
                if recursive && seq_cls.is_some_and(|sc| c.vm.space.classes.is_child_of(item_cls, sc)) {
                    stack.push(item);
                }
            }
        }
    }
    if c.arg_count() > 2 {
        c.set_out(2, Value::array(results))?;
    }
    Ok(Value::None)
}

fn add_player_to_director_tracks(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "SeqAct_Interp.AddPlayerToDirectorTracks";
    if c.vm.parity != ParityMode::Off {
        return Err(NotYet::not_ported(format!("{WHAT} under ParityMode::Reference"), RECORD).into());
    }
    let _me = require_live_receiver(c.vm, c.this, "Engine.SeqAct_Interp", WHAT)?;
    let _pc = req_opt_obj(c, 0, "PC", WHAT)?;
    // Host MatineeRuntime resolves local players when activating InterpGroupDirector tracks; during PostLogin
    // no director group is active yet (UNVERIFIED).
    Ok(Value::None)
}

fn sequence_event_check_activate(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "SequenceEvent.CheckActivate";
    if c.vm.parity != ParityMode::Off {
        return Err(NotYet::not_ported(format!("{WHAT} under ParityMode::Reference"), RECORD).into());
    }
    let _me = require_live_receiver(c.vm, c.this, "Engine.SequenceEvent", WHAT)?;
    let _orig = req_opt_obj(c, 0, "InOriginator", WHAT)?;
    let _inst = req_opt_obj(c, 1, "InInstigator", WHAT)?;
    let _test = req_opt_bool(c, 2, "bTest", false, WHAT)?;
    if c.has(3) {
        match c.arg(3)? {
            Value::Array(_) | Value::None => {}
            other => {
                return Err(script(
                    WHAT,
                    format!("ActivateIndices holds {}, expected array", other.kind_name()),
                ));
            }
        }
    }
    let _push_top = req_opt_bool(c, 4, "bPushTop", false, WHAT)?;
    // Kismet event impulse dispatch belongs to the Phase 2B Kismet runtime (keep-existing binding so Phase 2B can
    // provide full CheckActivate dispatch without changing ow-world; UNVERIFIED).
    Ok(Value::Bool(false))
}

fn is_primary_player(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "PlayerController.IsPrimaryPlayer";
    let me = require_live_receiver(c.vm, c.this, "Engine.PlayerController", WHAT)?;
    if is_net_connection_player(c.vm, me, WHAT)? {
        return Ok(Value::Bool(false));
    }
    let idx_prop = require_scalar_prop(
        c.vm,
        me,
        "NetPlayerIndex",
        |k| matches!(k, PropKind::Byte { .. }),
        "a byte property",
        WHAT,
    )?;
    let idx = match c.vm.space.read(me, PropAddr::scalar(idx_prop))? {
        Value::Byte(b) => *b,
        other => return Err(script(WHAT, format!("NetPlayerIndex holds {}, expected byte", other.kind_name()))),
    };
    Ok(Value::Bool(idx == 0))
}

fn is_splitscreen_player(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "PlayerController.IsSplitscreenPlayer";
    let _me = require_live_receiver(c.vm, c.this, "Engine.PlayerController", WHAT)?;
    if c.arg_count() > 0 {
        c.set_out(0, Value::Int(0))?;
    }
    // Single-player standalone session has no splitscreen players (UNVERIFIED).
    Ok(Value::Bool(false))
}

fn set_net_speed(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "PlayerController.SetNetSpeed";
    let me = require_live_receiver(c.vm, c.this, "Engine.PlayerController", WHAT)?;
    let speed = match c.arg(0)? {
        Value::Int(n) => *n,
        other => return Err(script(WHAT, format!("NewSpeed holds {}, expected int", other.kind_name()))),
    };
    let player_prop = require_scalar_prop(
        c.vm,
        me,
        "Player",
        |k| matches!(k, PropKind::Object { .. }),
        "an object property",
        WHAT,
    )?;
    if let Value::Object(Some(player)) = c.vm.space.read(me, PropAddr::scalar(player_prop))? {
        let player = *player;
        if c.vm.space.heap.get(player).is_ok_and(|o| !o.destroyed)
            && let Some(speed_prop) = c.vm.space.prop(c.vm.space.heap.get(player)?.class, "CurrentNetSpeed")
            && c.vm
                .space
                .classes
                .decl(speed_prop)
                .is_some_and(|d| d.array_dim == 1 && matches!(d.kind, PropKind::Int))
        {
            c.vm.space.write(player, PropAddr::scalar(speed_prop), Value::Int(speed.max(1800)))?;
        }
    }
    Ok(Value::None)
}

fn has_client_loaded_current_world(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "PlayerController.HasClientLoadedCurrentWorld";
    let me = require_live_receiver(c.vm, c.this, "Engine.PlayerController", WHAT)?;
    if is_net_connection_player(c.vm, me, WHAT)? {
        return Err(NotYet::layer_absent(
            "PlayerController.HasClientLoadedCurrentWorld for remote NetConnection players",
            "networking / NetConnection",
            RECORD,
        )
        .into());
    }
    Ok(Value::Bool(true))
}

fn get_player_network_address(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "PlayerController.GetPlayerNetworkAddress";
    let me = require_live_receiver(c.vm, c.this, "Engine.PlayerController", WHAT)?;
    if is_net_connection_player(c.vm, me, WHAT)? {
        return Err(NotYet::layer_absent(
            "PlayerController.GetPlayerNetworkAddress for remote NetConnection players",
            "networking / NetConnection",
            RECORD,
        )
        .into());
    }
    Ok(Value::Str(String::new().into()))
}

fn reset_time_margin(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "PlayerController.ResetTimeMargin";
    let me = require_live_receiver(c.vm, c.this, "Engine.PlayerController", WHAT)?;
    let prop = require_scalar_prop(c.vm, me, "TimeMargin", |k| matches!(k, PropKind::Float), "a float property", WHAT)?;
    c.vm.space.write(me, PropAddr::scalar(prop), Value::Float(0.0))?;
    Ok(Value::None)
}

fn set_anchor(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "Pawn.SetAnchor";
    let me = require_live_receiver(c.vm, c.this, "Engine.Pawn", WHAT)?;
    let anchor_prop = require_scalar_prop(
        c.vm,
        me,
        "Anchor",
        |k| matches!(k, PropKind::Object { .. }),
        "an object property",
        WHAT,
    )?;
    let new_anchor = match c.arg(0)? {
        Value::Object(opt) => *opt,
        Value::None => None,
        other => return Err(script(WHAT, format!("NewAnchor holds {}, expected an object", other.kind_name()))),
    };
    let nav_update = if let Some(nav) = new_anchor {
        let nav_obj = c.vm.space.heap.get(nav)?;
        if nav_obj.destroyed {
            None
        } else {
            require_resident(c.vm, nav, "NewAnchor", WHAT)?;
            if is_actor_destroyed(c.vm, nav)? {
                None
            } else {
                let nav_class = c.vm.space.heap.get(nav)?.class;
                if let Some(nav_cls) = c.vm.space.classes.by_path("Engine.NavigationPoint")
                    && !c.vm.space.classes.is_child_of(nav_class, nav_cls)
                {
                    return Err(script(
                        WHAT,
                        format!("NewAnchor {} does not derive from Engine.NavigationPoint", class_path(c.vm, nav)),
                    ));
                }
                let anchored_prop = c
                    .vm
                    .space
                    .prop(nav_class, "AnchoredPawn")
                    .filter(|&p| {
                        !c.vm.defs.is_skipped_or_inherited(&c.vm.space, nav, p)
                            && c.vm
                                .space
                                .classes
                                .decl(p)
                                .is_some_and(|d| d.array_dim == 1 && matches!(d.kind, PropKind::Object { .. }))
                    });
                let time_prop = c
                    .vm
                    .space
                    .prop(nav_class, "LastAnchoredPawnTime")
                    .filter(|&p| {
                        !c.vm.defs.is_skipped_or_inherited(&c.vm.space, nav, p)
                            && c.vm
                                .space
                                .classes
                                .decl(p)
                                .is_some_and(|d| d.array_dim == 1 && matches!(d.kind, PropKind::Float))
                    });
                let now = if time_prop.is_some() {
                    c.vm.service::<Actors>()
                        .and_then(|a| a.try_borrow().ok()?.world_info())
                        .and_then(|wi| {
                            let wi_cls = c.vm.space.heap.get(wi).ok()?.class;
                            let ts = c.vm.space.prop(wi_cls, "TimeSeconds")?;
                            match c.vm.space.read(wi, PropAddr::scalar(ts)).ok()? {
                                Value::Float(f) => Some(*f),
                                _ => None,
                            }
                        })
                        .unwrap_or(0.0)
                } else {
                    0.0
                };
                Some((nav, anchored_prop, time_prop, now))
            }
        }
    } else {
        None
    };

    let stored_anchor = nav_update.as_ref().map(|(nav, _, _, _)| *nav);
    c.vm.space.write(me, PropAddr::scalar(anchor_prop), Value::Object(stored_anchor))?;
    if let Some((nav, anchored_prop, time_prop, now)) = nav_update {
        if let Some(ap) = anchored_prop {
            c.vm.space.write(nav, PropAddr::scalar(ap), Value::Object(Some(me)))?;
        }
        if let Some(tp) = time_prop {
            c.vm.space.write(nav, PropAddr::scalar(tp), Value::Float(now))?;
        }
    }
    Ok(Value::None)
}

fn set_tick_is_disabled(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "Actor.SetTickIsDisabled";
    let me = require_live_receiver(c.vm, c.this, "Engine.Actor", WHAT)?;
    let prop = require_scalar_prop(
        c.vm,
        me,
        "bTickIsDisabled",
        |k| matches!(k, PropKind::Bool),
        "a bool property",
        WHAT,
    )?;
    let disabled = match c.arg(0)? {
        Value::Bool(b) => *b,
        other => return Err(script(WHAT, format!("bInDisabled holds {}, expected bool", other.kind_name()))),
    };
    c.vm.space.write(me, PropAddr::scalar(prop), Value::Bool(disabled))?;
    Ok(Value::None)
}

fn unique_net_id_to_string(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "OnlineSubsystem.UniqueNetIdToString";
    if c.vm.parity != ParityMode::Off {
        return Err(NotYet::not_ported(format!("{WHAT} under ParityMode::Reference"), RECORD).into());
    }
    let (mut lo, mut hi): (u32, u32) = (0, 0);
    if let Value::Struct(s) = c.arg(0)? {
        for v in &s.fields {
            if let Value::Struct(q) = v
                && let [Value::Int(a), Value::Int(b), ..] = q.fields.as_slice()
            {
                lo = *a as u32;
                hi = *b as u32;
                break;
            }
        }
    }
    // Stock UE3 `OnlineSubsystem.UniqueNetIdToString` formats the 64-bit QWord as 16 uppercase hex digits (UNVERIFIED).
    Ok(Value::Str(format!("{hi:08X}{lo:08X}").into()))
}

fn try_and_spawn_leviathan_channel(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "GearboxPlayerController.TryAndSpawnLeviathanChannel";
    let _me = require_live_receiver(c.vm, c.this, "GearboxFramework.GearboxPlayerController", WHAT)?;
    match c.arg(0)? {
        Value::Object(None) | Value::None => Ok(Value::None),
        Value::Object(Some(_)) => Err(NotYet::layer_absent(
            "GearboxPlayerController.TryAndSpawnLeviathanChannel for remote NetConnection",
            "networking / Leviathan replication channel",
            RECORD,
        )
        .into()),
        other => Err(script(WHAT, format!("Connection holds {}, expected an object", other.kind_name()))),
    }
}

fn is_bink_movie_playing(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowPlayerController.IsBinkMoviePlaying";
    let _me = require_live_receiver(c.vm, c.this, "WillowGame.WillowPlayerController", WHAT)?;
    // Bink video playback is absent in the port (UNVERIFIED).
    Ok(Value::Bool(false))
}

fn keep_playing_loading_movie(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "GamePlayerController.KeepPlayingLoadingMovie";
    let _me = require_live_receiver(c.vm, c.this, "GameFramework.GamePlayerController", WHAT)?;
    // Loading-movie presentation is absent in the port (UNVERIFIED).
    Ok(Value::None)
}

fn use_scaleform_loading_movie(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowPlayerController.UseScaleformLoadingMovie";
    let _me = require_live_receiver(c.vm, c.this, "WillowGame.WillowPlayerController", WHAT)?;
    // Loading-movie presentation is absent in the port (UNVERIFIED).
    Ok(Value::Bool(false))
}

fn willow_show_loading_movie(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowPlayerController.WillowShowLoadingMovie";
    let _me = require_live_receiver(c.vm, c.this, "WillowGame.WillowPlayerController", WHAT)?;
    // Loading-movie presentation is absent in the port (UNVERIFIED).
    Ok(Value::None)
}

fn get_the_lcd_helper(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowGlobals.GetTheLCDHelper";
    let _me = require_live_receiver(c.vm, c.this, "WillowGame.WillowGlobals", WHAT)?;
    // External keyboard LCD hardware is absent in the port (UNVERIFIED).
    Ok(Value::Object(None))
}

fn willow_hud_load_build_info(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowHUD.LoadBuildInfo";
    let _me = require_live_receiver(c.vm, c.this, "WillowGame.WillowHUD", WHAT)?;
    // Developer build-watermark display is presentation-only (UNVERIFIED).
    Ok(Value::None)
}

fn compute_packed_system_time(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "LockoutDefinition.ComputePackedSystemTime";
    if c.vm.parity != ParityMode::Off {
        return Err(NotYet::not_ported(format!("{WHAT} under ParityMode::Reference"), RECORD).into());
    }
    // Deterministic standalone offline time (0, no wall-clock dependency; UNVERIFIED).
    Ok(Value::Int(0))
}

fn compute_lockout_time_adjust(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowPlayerController.ComputeLockoutTimeAdjust";
    let _me = require_live_receiver(c.vm, c.this, "WillowGame.WillowPlayerController", WHAT)?;
    let _client_time = match c.arg(0)? {
        Value::Int(n) => *n,
        other => return Err(script(WHAT, format!("ClientPackedSystemTime holds {}, expected int", other.kind_name()))),
    };
    // Standalone local player shares the host clock, so adjustment is 0 (UNVERIFIED).
    Ok(Value::Int(0))
}

fn client_update_level_streaming_status(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "PlayerController.ClientUpdateLevelStreamingStatus";
    let _me = require_live_receiver(c.vm, c.this, "Engine.PlayerController", WHAT)?;
    // Standalone map load already loaded the map's levels; network streaming replication is a no-op (UNVERIFIED).
    Ok(Value::None)
}

fn client_flush_level_streaming(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "PlayerController.ClientFlushLevelStreaming";
    let _me = require_live_receiver(c.vm, c.this, "Engine.PlayerController", WHAT)?;
    Ok(Value::None)
}

fn get_gfx_manager(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "GearboxGlobals.GetGFxManager";
    let me = require_live_receiver(c.vm, c.this, "GearboxFramework.GearboxGlobals", WHAT)?;
    let prop = require_scalar_prop(
        c.vm,
        me,
        "TheGFxManager",
        |k| matches!(k, PropKind::Object { .. }),
        "an object property",
        WHAT,
    )?;
    let val = match c.vm.space.read(me, PropAddr::scalar(prop))? {
        Value::Object(opt) => *opt,
        other => return Err(script(WHAT, format!("TheGFxManager holds {}, expected an object", other.kind_name()))),
    };
    Ok(Value::Object(val))
}

fn get_render_texture_manager(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "GearboxGlobals.GetRenderTextureManager";
    let me = require_live_receiver(c.vm, c.this, "GearboxFramework.GearboxGlobals", WHAT)?;
    let class = c.vm.space.heap.get(me)?.class;
    if let Some(prop) = c.vm.space.prop(class, "TheRenderTextureManager")
        && c.vm
            .space
            .classes
            .decl(prop)
            .is_some_and(|d| d.array_dim == 1 && matches!(d.kind, PropKind::Object { .. }))
        && let Value::Object(opt) = c.vm.space.read(me, PropAddr::scalar(prop))?
    {
        return Ok(Value::Object(*opt));
    }
    Ok(Value::Object(None))
}

fn get_default_default_fov(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowPlayerController.GetDefaultDefaultFOV";
    let _me = require_live_receiver(c.vm, c.this, "WillowGame.WillowPlayerController", WHAT)?;
    // PC default horizontal FOV (90.0 deg; UNVERIFIED).
    Ok(Value::Float(90.0))
}

fn to_vfov(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowPlayerController.ToVFOV";
    let _me = require_live_receiver(c.vm, c.this, "WillowGame.WillowPlayerController", WHAT)?;
    let hfov = match c.arg(0)? {
        Value::Float(f) => *f,
        other => return Err(script(WHAT, format!("HFOV holds {}, expected float", other.kind_name()))),
    };
    // 16:9 horizontal-to-vertical FOV conversion: 2 * atan(tan(hfov / 2) * 9 / 16) (UNVERIFIED).
    // Guard non-finite / non-positive / >= 180 deg inputs so tan(pi/2) cannot produce Inf/NaN.
    if !hfov.is_finite() || hfov <= 0.0 {
        return Ok(Value::Float(0.0));
    }
    let half_rad = f64::from(hfov.min(179.0)).to_radians() * 0.5;
    let vfov = (2.0 * ow_core::num::atan_f64(ow_core::num::tan_f64(half_rad) * 0.5625)).to_degrees() as f32;
    Ok(Value::Float(vfov))
}

fn dirty_view_point(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowPlayerController.DirtyViewPoint";
    let me = require_live_receiver(c.vm, c.this, "WillowGame.WillowPlayerController", WHAT)?;
    let prop = require_scalar_prop(
        c.vm,
        me,
        "bViewPointDirty",
        |k| matches!(k, PropKind::Bool),
        "a bool property",
        WHAT,
    )?;
    c.vm.space.write(me, PropAddr::scalar(prop), Value::Bool(true))?;
    Ok(Value::None)
}

fn is_using_vehicle_ex(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "Controller.IsUsingVehicleEx";
    let me = require_live_receiver(c.vm, c.this, "Engine.Controller", WHAT)?;
    let pawn_prop = require_scalar_prop(
        c.vm,
        me,
        "Pawn",
        |k| matches!(k, PropKind::Object { .. }),
        "an object property",
        WHAT,
    )?;
    let vehicle = match c.vm.space.read(me, PropAddr::scalar(pawn_prop))? {
        Value::Object(Some(pawn)) => {
            let pawn = *pawn;
            if let Some(veh_cls) = c.vm.space.classes.by_path("Engine.Vehicle")
                && c.vm
                    .space
                    .heap
                    .get(pawn)
                    .is_ok_and(|o| !o.destroyed && c.vm.space.classes.is_child_of(o.class, veh_cls))
            {
                Some(pawn)
            } else {
                None
            }
        }
        _ => None,
    };
    if c.arg_count() > 1 {
        c.set_out(1, Value::Object(vehicle))?;
    }
    Ok(Value::Bool(vehicle.is_some()))
}

fn get_willow_save_game_manager(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowGlobals.GetWillowSaveGameManager";
    let me = require_live_receiver(c.vm, c.this, "WillowGame.WillowGlobals", WHAT)?;
    let class = c.vm.space.heap.get(me)?.class;
    if let Some(prop) = c.vm.space.prop(class, "TheWillowSaveGameManager")
        && c.vm
            .space
            .classes
            .decl(prop)
            .is_some_and(|d| d.array_dim == 1 && matches!(d.kind, PropKind::Object { .. }))
        && let Value::Object(opt) = c.vm.space.read(me, PropAddr::scalar(prop))?
    {
        return Ok(Value::Object(*opt));
    }
    Ok(Value::Object(None))
}

fn get_platform(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "GearboxGlobals.GetPlatform";
    if c.vm.parity != ParityMode::Off {
        return Err(NotYet::not_ported(format!("{WHAT} under ParityMode::Reference"), RECORD).into());
    }
    Ok(Value::Byte(GBX_PLATFORM_PC))
}

fn get_my_controller_id(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "GearboxPlayerController.GetMyControllerId";
    let me = require_live_receiver(c.vm, c.this, "GearboxFramework.GearboxPlayerController", WHAT)?;
    let idx_prop = require_scalar_prop(
        c.vm,
        me,
        "NetPlayerIndex",
        |k| matches!(k, PropKind::Byte { .. }),
        "a byte property",
        WHAT,
    )?;
    let idx = match c.vm.space.read(me, PropAddr::scalar(idx_prop))? {
        Value::Byte(b) => *b,
        other => return Err(script(WHAT, format!("NetPlayerIndex holds {}, expected byte", other.kind_name()))),
    };
    Ok(Value::Byte(idx))
}

fn gfx_subscribe(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "GFxMovieManager.Subscribe";
    let _me = require_live_receiver(c.vm, c.this, "GearboxFramework.GFxMovieManager", WHAT)?;
    // UI movie manager subscription is presentation-side (UNVERIFIED).
    Ok(Value::None)
}

fn set_restart_player_after_login(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowGameInfo.SetRestartPlayerAfterLogin";
    if c.vm.parity != ParityMode::Off {
        return Err(NotYet::not_ported(format!("{WHAT} under ParityMode::Reference"), RECORD).into());
    }
    let player_index = match c.arg(0)? {
        Value::Int(n) => *n,
        other => return Err(script(WHAT, format!("PlayerIndex holds {}, expected int", other.kind_name()))),
    };
    let enabled = match c.arg(1)? {
        Value::Bool(b) => *b,
        other => return Err(script(WHAT, format!("bEnabled holds {}, expected bool", other.kind_name()))),
    };
    let svc = match c.vm.service::<RestartAfterLoginFlags>() {
        Some(svc) => svc,
        None => c.vm.add_service(RestartAfterLoginFlags::default())?,
    };
    svc.try_borrow_mut()
        .map_err(|_| VmError::ServiceBorrowed("RestartAfterLoginFlags"))?
        .flags
        .insert(player_index, enabled);
    Ok(Value::None)
}

fn should_restart_player_after_login(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowGameInfo.ShouldRestartPlayerAfterLogin";
    if c.vm.parity != ParityMode::Off {
        return Err(NotYet::not_ported(format!("{WHAT} under ParityMode::Reference"), RECORD).into());
    }
    let player_index = match c.arg(0)? {
        Value::Int(n) => *n,
        other => return Err(script(WHAT, format!("PlayerIndex holds {}, expected int", other.kind_name()))),
    };
    let flag = c
        .vm
        .service::<RestartAfterLoginFlags>()
        .and_then(|svc| svc.try_borrow().ok()?.flags.get(&player_index).copied())
        .unwrap_or(false);
    Ok(Value::Bool(flag))
}

fn try_and_spawn_stats_replication_channel(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowBaseStats.TryAndSpawnReplicationChannel";
    let _me = require_live_receiver(c.vm, c.this, "WillowGame.WillowBaseStats", WHAT)?;
    match c.arg(0)? {
        Value::Object(None) | Value::None => Ok(Value::None),
        Value::Object(Some(_)) => Err(NotYet::layer_absent(
            "WillowBaseStats.TryAndSpawnReplicationChannel for remote NetConnection",
            "networking / stats replication channel",
            RECORD,
        )
        .into()),
        other => Err(script(WHAT, format!("Connection holds {}, expected an object", other.kind_name()))),
    }
}

fn create_save_game_replication_channel(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowPlayerController.CreateSaveGameReplicationChannel";
    let me = require_live_receiver(c.vm, c.this, "WillowGame.WillowPlayerController", WHAT)?;
    if is_net_connection_player(c.vm, me, WHAT)? {
        return Err(NotYet::layer_absent(
            "WillowPlayerController.CreateSaveGameReplicationChannel for remote NetConnection",
            "networking / save-game replication channel",
            RECORD,
        )
        .into());
    }
    Ok(Value::None)
}

fn update_best_next_hosts(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "GameInfo.UpdateBestNextHosts";
    let _me = require_live_receiver(c.vm, c.this, "Engine.GameInfo", WHAT)?;
    // Multiplayer host-migration peer ranking (undecodable bytecode in SCRIPT_BYTECODE_DISASM.md):
    // standalone single-player no-op (UNVERIFIED).
    Ok(Value::None)
}

fn inner_set_online_status(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowPlayerController.InnerSetOnlineStatus";
    let _me = require_live_receiver(c.vm, c.this, "WillowGame.WillowPlayerController", WHAT)?;
    // Online presence status update (undecodable bytecode in SCRIPT_BYTECODE_DISASM.md):
    // standalone offline no-op (UNVERIFIED).
    Ok(Value::None)
}

fn game_info_set_game_type(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "GameInfo.SetGameType";
    let me = require_live_receiver(c.vm, c.this, "Engine.GameInfo", WHAT)?;
    let cls = c.vm.space.heap.get(me)?.class;
    Ok(Value::Class(Some(cls)))
}

fn gfx_ui_manager_play_movie(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowGFxUIManager.PlayMovie";
    let _me = require_live_receiver(c.vm, c.this, "WillowGame.WillowGFxUIManager", WHAT)?;
    // UI movie playback is driven by `ow-ui` / `ow-host` presentation layer (UNVERIFIED).
    Ok(Value::Object(None))
}

fn pause_ticker_name(c: &mut NativeCall<'_>, idx: usize, what: &str) -> Result<ow_object::ids::NameId, VmError> {
    if !c.has(idx) {
        return Ok(c.vm.space.names.intern("Timer"));
    }
    match c.arg(idx)? {
        Value::Name(n) => Ok(*n),
        Value::None => Ok(c.vm.space.names.intern("Timer")),
        other => Err(script(what, format!("timer function name holds {}, expected name", other.kind_name()))),
    }
}

fn pause_ticker_target(c: &NativeCall<'_>, idx: usize, fallback: ObjRef, what: &str) -> Result<ObjRef, VmError> {
    if !c.has(idx) {
        return Ok(fallback);
    }
    match c.arg(idx)? {
        Value::Object(Some(o)) => Ok(*o),
        Value::Object(None) | Value::None => Ok(fallback),
        other => Err(script(what, format!("timer target holds {}, expected object", other.kind_name()))),
    }
}

fn pause_ticker_set_timer(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowPauseTicker.SetTimer";
    let me = require_live_receiver(c.vm, c.this, "WillowGame.WillowPauseTicker", WHAT)?;
    let rate = match c.arg(0)? {
        Value::Float(f) => *f,
        other => return Err(script(WHAT, format!("Rate holds {}, expected float", other.kind_name()))),
    };
    let looping = if c.has(1) {
        match c.arg(1)? {
            Value::Bool(b) => *b,
            other => return Err(script(WHAT, format!("bLoop holds {}, expected bool", other.kind_name()))),
        }
    } else {
        false
    };
    let func = pause_ticker_name(c, 2, WHAT)?;
    let target = pause_ticker_target(c, 3, me, WHAT)?;
    let svc = match c.vm.service::<PauseTickerTimers>() {
        Some(svc) => svc,
        None => c.vm.add_service(PauseTickerTimers::default())?,
    };
    let mut table = svc.try_borrow_mut().map_err(|_| VmError::ServiceBorrowed("PauseTickerTimers"))?;
    // UNVERIFIED guard: non-finite (NaN / +/-Inf) or non-positive rates clear the entry instead of storing NaN/Inf.
    if !rate.is_finite() || rate <= 0.0 {
        table.entries.remove(&(me, target, func));
    } else {
        table.entries.insert((me, target, func), (rate, looping));
    }
    Ok(Value::None)
}

fn pause_ticker_is_timer_active(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowPauseTicker.IsTimerActive";
    let me = require_live_receiver(c.vm, c.this, "WillowGame.WillowPauseTicker", WHAT)?;
    let func = pause_ticker_name(c, 0, WHAT)?;
    let target = pause_ticker_target(c, 1, me, WHAT)?;
    let active = c
        .vm
        .service::<PauseTickerTimers>()
        .and_then(|svc| svc.try_borrow().ok()?.entries.get(&(me, target, func)).copied())
        .is_some_and(|(rate, _)| rate > 0.0);
    Ok(Value::Bool(active))
}

fn pause_ticker_clear_timer(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowPauseTicker.ClearTimer";
    let me = require_live_receiver(c.vm, c.this, "WillowGame.WillowPauseTicker", WHAT)?;
    let func = pause_ticker_name(c, 0, WHAT)?;
    let target = pause_ticker_target(c, 1, me, WHAT)?;
    if let Some(svc) = c.vm.service::<PauseTickerTimers>() {
        svc.try_borrow_mut()
            .map_err(|_| VmError::ServiceBorrowed("PauseTickerTimers"))?
            .entries
            .remove(&(me, target, func));
    }
    Ok(Value::None)
}

fn leviathan_record_partner_joined(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowLeviathanService.RecordPartnerJoinedGameEventForAllPlayers";
    if c.vm.parity != ParityMode::Off {
        return Err(NotYet::not_ported(format!("{WHAT} under ParityMode::Reference"), RECORD).into());
    }
    // Online telemetry service is absent in offline standalone runs (UNVERIFIED).
    Ok(Value::None)
}

fn world_sound_static_set_state(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WorldSoundManager.StaticSetState";
    if c.vm.parity != ParityMode::Off {
        return Err(NotYet::not_ported(format!("{WHAT} under ParityMode::Reference"), RECORD).into());
    }
    // Wwise world audio state switch is presentation-only (UNVERIFIED).
    Ok(Value::None)
}

fn pawn_data_reference_applied(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowPlayerPawnDataManager.ReferenceHasBeenApplied";
    let _me = require_live_receiver(c.vm, c.this, "WillowGame.WillowPlayerPawnDataManager", WHAT)?;
    // Streaming GC refcount bookkeeping is a no-op for preloaded archetypes (UNVERIFIED).
    Ok(Value::None)
}

fn get_no_target_players(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "GearboxPlayerController.GetNoTargetPlayers";
    let _me = require_live_receiver(c.vm, c.this, "GearboxFramework.GearboxPlayerController", WHAT)?;
    // Debug cheat flag defaults to off (UNVERIFIED).
    Ok(Value::Bool(false))
}

fn set_can_target_cheat(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "Actor.SetCanTargetCheat";
    let _me = require_live_receiver(c.vm, c.this, "Engine.Actor", WHAT)?;
    let _can_target = match c.arg(0)? {
        Value::Bool(b) => *b,
        other => return Err(script(WHAT, format!("bCanTargetIn holds {}, expected bool", other.kind_name()))),
    };
    // Debug cheat toggle is a no-op in normal play (UNVERIFIED).
    Ok(Value::None)
}

fn clear_path_step(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "Pawn.ClearPathStep";
    let _me = require_live_receiver(c.vm, c.this, "Engine.Pawn", WHAT)?;
    // Navigation path-step state is not active on player spawn/possess (UNVERIFIED).
    Ok(Value::None)
}

fn get_targetable_list(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "GearboxEngineGlobals.GetTargetableList";
    if c.vm.parity != ParityMode::Off {
        return Err(NotYet::not_ported(format!("{WHAT} under ParityMode::Reference"), RECORD).into());
    }
    let globals = match c.this {
        Some(me) => Some(require_live_receiver(c.vm, Some(me), "Engine.GearboxEngineGlobals", WHAT)?),
        None => c.vm.service::<crate::world::WorldQuery>().and_then(|q| q.try_borrow().ok()?.globals()),
    };
    let Some(g) = globals else {
        return Ok(Value::Object(None));
    };
    let class = c.vm.space.heap.get(g)?.class;
    if let Some(p) = c.vm.space.prop(class, "TheTargetableList")
        && let Ok(Value::Object(opt)) = c.vm.space.read(g, PropAddr::scalar(p))
    {
        return Ok(Value::Object(*opt));
    }
    Ok(Value::Object(None))
}

fn touching_actors(c: &mut NativeCall<'_>) -> Result<IteratorResult, VmError> {
    const WHAT: &str = "Actor.TouchingActors";
    let me = require_live_receiver(c.vm, c.this, "Engine.Actor", WHAT)?;
    let base = match c.arg(0)? {
        Value::Class(k) => *k,
        Value::Object(None) | Value::None => None,
        other => return Err(script(WHAT, format!("BaseClass holds {}, expected class", other.kind_name()))),
    };
    let touching_prop = require_scalar_prop(
        c.vm,
        me,
        "Touching",
        |k| matches!(k, PropKind::Array(_)),
        "an array property",
        WHAT,
    )?;
    let entries = match c.vm.space.read(me, PropAddr::scalar(touching_prop))? {
        Value::Array(items) => items.as_slice().to_vec(),
        other => return Err(script(WHAT, format!("Touching holds {}, expected array", other.kind_name()))),
    };
    let mut yielded = Vec::new();
    for entry in entries {
        let Value::Object(Some(other)) = entry else {
            continue;
        };
        let Ok(obj) = c.vm.space.heap.get(other) else {
            continue;
        };
        if obj.destroyed {
            continue;
        }
        if crate::actors::is_destroyed(&c.vm.space, other).unwrap_or(false) {
            continue;
        }
        if base.is_none_or(|b| c.vm.space.classes.is_child_of(obj.class, b)) {
            yielded.push(Value::Object(Some(other)));
        }
    }
    Ok(IteratorResult::new(1, yielded))
}

#[cfg(test)]
#[path = "player_login_tests.rs"]
mod tests;

fn set_desired_rotation(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "Pawn.SetDesiredRotation";
    let me = require_live_receiver(c.vm, c.this, "Engine.Pawn", WHAT)?;
    let target_rot = match c.arg(0)? {
        Value::Struct(sv) => Value::Struct(sv.clone()),
        other => {
            return Err(script(
                WHAT,
                format!("TargetDesiredRotation holds {}, expected rotator struct", other.kind_name()),
            ));
        }
    };
    let in_lock = if c.has(1) {
        match c.arg(1)? {
            Value::Bool(b) => *b,
            other => {
                return Err(script(
                    WHAT,
                    format!("InLockDesiredRotation holds {}, expected bool", other.kind_name()),
                ));
            }
        }
    } else {
        false
    };
    let in_unlock = if c.has(2) {
        match c.arg(2)? {
            Value::Bool(b) => *b,
            other => {
                return Err(script(
                    WHAT,
                    format!("InUnlockWhenReached holds {}, expected bool", other.kind_name()),
                ));
            }
        }
    } else {
        false
    };
    if c.has(3) {
        match c.arg(3)? {
            Value::Float(_) => {}
            other => {
                return Err(script(
                    WHAT,
                    format!("InterpolationTime holds {}, expected float", other.kind_name()),
                ));
            }
        }
    }
    if c.has(4) {
        match c.arg(4)? {
            Value::Bool(_) => {}
            other => {
                return Err(script(
                    WHAT,
                    format!("bResetRotationRate holds {}, expected bool", other.kind_name()),
                ));
            }
        }
    }
    let desired_prop = require_scalar_prop(
        c.vm,
        me,
        "DesiredRotation",
        |k| matches!(k, PropKind::Struct(_)),
        "a rotator struct property",
        WHAT,
    )?;
    if let Some(PropKind::Struct(expected_ty)) = c.vm.space.classes.decl(desired_prop).map(|d| &d.kind)
        && let Value::Struct(s) = &target_rot
        && s.ty != *expected_ty
    {
        return Err(script(WHAT, "TargetDesiredRotation struct type does not match DesiredRotation"));
    }
    let class = c.vm.space.heap.get(me)?.class;
    let lock_prop = c
        .vm
        .space
        .prop(class, "bLockDesiredRotation")
        .filter(|&p| {
            !c.vm.defs.is_skipped_or_inherited(&c.vm.space, me, p)
                && c.vm.space.classes.decl(p).is_some_and(|d| d.array_dim == 1 && matches!(d.kind, PropKind::Bool))
        });
    if let Some(p) = lock_prop
        && matches!(c.vm.space.read(me, PropAddr::scalar(p))?, Value::Bool(true))
    {
        return Ok(Value::None);
    }
    let set_prop = c
        .vm
        .space
        .prop(class, "bDesiredRotationSet")
        .filter(|&p| {
            !c.vm.defs.is_skipped_or_inherited(&c.vm.space, me, p)
                && c.vm.space.classes.decl(p).is_some_and(|d| d.array_dim == 1 && matches!(d.kind, PropKind::Bool))
        });
    let unlock_prop = c
        .vm
        .space
        .prop(class, "bUnlockWhenReached")
        .filter(|&p| {
            !c.vm.defs.is_skipped_or_inherited(&c.vm.space, me, p)
                && c.vm.space.classes.decl(p).is_some_and(|d| d.array_dim == 1 && matches!(d.kind, PropKind::Bool))
        });

    // Stock UE3 `APawn::SetDesiredRotation` updates `DesiredRotation`, `bDesiredRotationSet`,
    // `bLockDesiredRotation`, and `bUnlockWhenReached` (UNVERIFIED).
    c.vm.space.write(me, PropAddr::scalar(desired_prop), target_rot)?;
    if let Some(p) = set_prop {
        c.vm.space.write(me, PropAddr::scalar(p), Value::Bool(true))?;
    }
    if let Some(p) = lock_prop {
        c.vm.space.write(me, PropAddr::scalar(p), Value::Bool(in_lock))?;
    }
    if let Some(p) = unlock_prop {
        c.vm.space.write(me, PropAddr::scalar(p), Value::Bool(in_unlock))?;
    }
    Ok(Value::None)
}
