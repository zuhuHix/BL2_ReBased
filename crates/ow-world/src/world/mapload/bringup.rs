//! Owner: lanes MAP-LOAD-NATIVES, MAP-LOAD-C, and IMPL-MAPLOAD-GAPS. Bringing a loaded map up for play
//! (`NATIVE_MAP_LOAD.md` sections 2 to 4; `NATIVE_MAPLOAD_GAPS.md` section 3), coded from the published notes alone
//! (clean room, `docs/LANE_BRIEF.md`). AI-assisted (Antigravity). Every rule here is **UNVERIFIED** in the running game.
//!
//! [`bring_up_for_play`] runs `UWorld::BeginPlay`, `ULevel::InitializeActorsForPlay`, and `ULevel::RouteActorInitialization`
//! (`NATIVE_MAPLOAD_GAPS.md` §3.1–§3.5):
//!
//! 1. **Inputs & pre-checks:** reads `WorldInfo.Game` (allowing `None` inside `bring_up_for_play` to match native
//!    `UWorld::BeginPlay`, which skips `InitGame` when `WorldInfo.Game == None`), validates `WorldInfo` fields
//!    (`bBegunPlay`, `bStartup`, `NetMode`, and time fields when `reset_time` is set), and reads the engine PhysX level
//!    (`Engine.PhysXLevel`, defaulting to [`HARNESS_PHYSX_LEVEL`] = `0` when no engine object is installed).
//! 2. **Time reset:** when `options.reset_time` is set (`UEngine::LoadMap` passes `reset_time = true` and
//!    `RouteMode::EveryActor`), resets `TimeSeconds`, `RealTimeSeconds`, and `AudioTimeSeconds` to `0.0`.
//! 3. **Once:** nothing more when `WorldInfo.bBegunPlay` is already set.
//! 4. **Initialisation pass (`ULevel::InitializeActorsForPlay`, §3.2):**
//!    - Skip guard: when `RouteMode::SkipStatic`, skips every actor with `bStatic == true`.
//!    - Network client pass (`NetMode == NM_Client` and `!bScriptInitialized`): destroys actors with
//!      `!bStatic && !bNoDelete`; otherwise when `!bExchangedRoles`, swaps `Role` and `RemoteRole` and sets
//!      `bExchangedRoles = true`.
//!    - PhysX level filter: keeps an actor iff `bLoadIfPhysXLevel{0,1,2}` matches `Engine.PhysXLevel`. If clear:
//!      non-static actors are destroyed (`actors::destroy`); static actors are hidden (`bHidden = true`) and have
//!      `CollisionType = COLLIDE_NO_COLLISION` (`1`).
//!    - Core actor init (when `!bDeleteMe`): sets `LastRenderTime = f32::MIN` and clears `Touching`.
//! 5. Sets `bBegunPlay = true`, `bStartup = true`, and `Actors::begin_play()`.
//! 6. **`InitGame(Options, Error)`** on `WorldInfo.Game` when present and `!bScriptInitialized`.
//! 7. **Routing (`ULevel::RouteActorInitialization`, §3.3):** two passes over the actor list snapshot. When
//!    `RouteMode::SkipStatic`, skips every `bStatic` actor in both passes (even if `bRouteBeginPlayEvenIfStatic` is
//!    set, and without marking `bScriptInitialized = true`).
//! 8. Clears `bStartup = false`, on the error path too.
//!
//! Remaining unmodeled engine subsystems (timing helper, world subsystem setup, `DefaultPhysicsVolume` / Kismet
//! `GameSequences`, `ULevel::SortActorList`, component/volume/registration layers, and `ULevel` binary tail nav-list
//! loader) are reported as typed `NotYet { LayerAbsent }` in [`BringUp::pending`] and [`MapBringUp::pending`].

use ow_core::{NotYet, ParityMode};
use ow_object::ids::ObjRef;
use ow_object::layout::PropKind;
use ow_object::value::Value;
use ow_vm::api::Vm;
use ow_vm::error::VmError;

use super::{GAPS_RECORD, RECORD};
use super::game_info::{WriteMark, require_resident};
use crate::actors::{self, NET_MODE_CLIENT, is_destroyed, send_event};
use crate::world::World;
use crate::world::online::EngineObject;
use crate::world::physx_level::HARNESS_PHYSX_LEVEL;

/// `Engine.Actor.ECollisionType.COLLIDE_NoCollision` (`1`, verified in `Engine.upk`).
pub const COLLIDE_NO_COLLISION: u8 = 1;

/// What the begin-play routing would reach over the world's actor list (NATIVE_MAP_LOAD.md, section 2.1). Null list
/// entries are never placed, so none is counted.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct BeginPlayReach {
    /// Actors in the world's list, the `WorldInfo` included.
    pub actors: usize,
    /// Already `bScriptInitialized`: the routing gives them nothing.
    pub script_initialized: usize,
    /// Not script-initialised and routing (not static, or static with `bRouteBeginPlayEvenIfStatic`).
    pub routes: usize,
    /// Not script-initialised, static and not routing: they only get `bScriptInitialized`.
    pub static_unrouted: usize,
    /// The persistent `WorldInfo`'s `bBegunPlay`, `None` when its class declares no such field.
    pub world_info_begun_play: Option<bool>,
}

/// Whether `o` routes (module documentation, step 7).
fn routes(vm: &Vm, o: ObjRef) -> Result<bool, VmError> {
    let space = &vm.space;
    Ok(!actors::flag(space, o, "bStatic")? || actors::flag(space, o, "bRouteBeginPlayEvenIfStatic")?)
}

/// The routing's reach over `world`'s actor list (module documentation).
pub fn begin_play_reach(world: &World) -> Result<BeginPlayReach, VmError> {
    let list = actor_list(world)?;
    let vm = &world.vm;
    let mut reach = BeginPlayReach { actors: list.len(), ..BeginPlayReach::default() };
    for &o in &list {
        require_resident(vm, o, "begin_play_reach (Actor)")?;
        if actors::flag(&vm.space, o, "bScriptInitialized")? {
            reach.script_initialized += 1;
        } else if routes(vm, o)? {
            reach.routes += 1;
        } else {
            reach.static_unrouted += 1;
        }
    }
    if let Some(info) = world_info_of(world)? {
        require_resident(vm, info, "begin_play_reach (WorldInfo)")?;
        let class = vm.space.heap.get(info)?.class;
        if vm.space.prop(class, "bBegunPlay").is_some() {
            reach.world_info_begun_play = Some(actors::flag(&vm.space, info, "bBegunPlay")?);
        }
    }
    Ok(reach)
}

fn actor_list(world: &World) -> Result<Vec<ObjRef>, VmError> {
    Ok(world.actors().try_borrow().map_err(|_| VmError::ServiceBorrowed("Actors"))?.list().to_vec())
}

fn world_info_of(world: &World) -> Result<Option<ObjRef>, VmError> {
    Ok(world.actors().try_borrow().map_err(|_| VmError::ServiceBorrowed("Actors"))?.world_info())
}

/// Reads `WorldInfo.Game` (`Ok(Some(game))` or `Ok(None)` when unset, matching native `UWorld::BeginPlay`;
/// `NATIVE_MAPLOAD_GAPS.md` section 1.1). No `WorldInfo` placed is `NotYet { LayerAbsent }` naming the map load.
pub fn game_info(world: &World) -> Result<Option<ObjRef>, VmError> {
    let Some(info) = world_info_of(world)? else {
        return Err(NotYet::layer_absent(
            "the game info of a world without its WorldInfo",
            "the map load (mapload::load_map)",
            RECORD,
        )
        .into());
    };
    require_resident(&world.vm, info, "WorldInfo.Game")?;
    match actors::field(&world.vm.space, info, "Game")? {
        Value::Object(game) => Ok(game),
        other => Err(VmError::Script {
            function: "Game".into(),
            message: format!("WorldInfo.Game holds {}, expected an object ({RECORD}, section 3)", other.kind_name()),
        }),
    }
}

/// The routing's `bSkipStatic` argument (`NATIVE_MAPLOAD_GAPS.md` section 3.1).
/// `UEngine::LoadMap` calls `UWorld::BeginPlay(URL, bResetTime = true)` which passes [`RouteMode::EveryActor`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RouteMode {
    /// `bSkipStatic = false`: every actor goes through init and routing (`UEngine::LoadMap`'s argument). UNVERIFIED.
    EveryActor,
    /// `bSkipStatic = true`: static actors are skipped in both init and routing, and nav-list join is skipped. UNVERIFIED.
    SkipStatic,
}

/// What the caller passes to [`bring_up_for_play`].
/// `UEngine::LoadMap` passes `reset_time: true, mode: RouteMode::EveryActor` (`NATIVE_MAPLOAD_GAPS.md` §3.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BringUpOptions {
    pub reset_time: bool,
    pub mode: RouteMode,
}

/// What the routing did.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Routed {
    /// The game info's `InitGame` was raised (and returned).
    pub init_game: bool,
    /// Actors whose init-pass resets ran.
    pub init_pass: usize,
    /// Events raised (the actor's class or state defines them).
    pub pre_begin_play: usize,
    pub post_begin_play: usize,
    pub set_initial_state: usize,
    /// Static actors that did not route: `bScriptInitialized` set.
    pub marked_static: usize,
    /// Already script-initialised: nothing.
    pub skipped_initialized: usize,
    /// Destroyed by an event before their later steps.
    pub destroyed: usize,
}

/// One failed step of the bring-up (module documentation, "Failures are counted").
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct Failure {
    /// `init_pass`, `InitGame`, `PreBeginPlay`, `PostBeginPlay`, `SetInitialState` or `base search`.
    pub step: &'static str,
    pub actor: ObjRef,
    pub class: String,
    pub text: String,
    pub not_yet: bool,
}

/// What [`bring_up_for_play`] did.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct BringUp {
    /// `WorldInfo.Game` at bring-up (`None` when unset, e.g. on a network client).
    pub game: Option<ObjRef>,
    /// The reach before the bring-up.
    pub reach: BeginPlayReach,
    pub routed: Routed,
    pub failures: Vec<Failure>,
    /// Unmodeled engine-subsystem steps not run (each `LayerAbsent`, `NATIVE_MAPLOAD_GAPS.md` section 3.4).
    pub pending: Vec<NotYet>,
}

impl BringUp {
    /// Every settled step ran without a failure (the unmodeled subsystem layers in `pending` still did not run).
    pub fn complete(&self) -> bool {
        self.failures.is_empty()
    }
}

fn class_of(vm: &Vm, o: ObjRef) -> String {
    ow_attr::eval::class_path(&vm.space, o)
}

fn failure(vm: &Vm, step: &'static str, actor: ObjRef, e: &VmError) -> Failure {
    Failure {
        step,
        actor,
        class: class_of(vm, actor),
        text: e.to_string(),
        not_yet: matches!(e, VmError::NotYet(_)),
    }
}

/// Remaining unmodeled engine subsystems in `UWorld::BeginPlay` / `ULevel::RouteActorInitialization`
/// (`NATIVE_MAPLOAD_GAPS.md` section 3.4; closed items removed, subsystems reclassified to `LayerAbsent`).
fn pending() -> Vec<NotYet> {
    [
        ("the time reset's engine timing helper struct (UWorld::BeginPlay step 1)", "engine timing helper"),
        (
            "the bring-up's internal UWorld.URL copy and world subsystem setup (UWorld::BeginPlay steps 2-3)",
            "world subsystem setup",
        ),
        (
            "WorldInfo.GetDefaultPhysicsVolume() and PersistentLevel.GameSequences[0].BeginPlay() \
             (UWorld::BeginPlay step 4)",
            "physics volume / Kismet sequence",
        ),
        ("ULevel::SortActorList() and TickableActors cache rebuild (UWorld::BeginPlay step 5)", "level actor-list sort / tick cache"),
        (
            "routing engine calls without script events: SetVolumes, UActorComponent::BeginPlay, rigid-body \
             TickGroup hook, Pawn/SkeletalMeshActor registration (ULevel::RouteActorInitialization)",
            "collision/component/registration subsystems",
        ),
    ]
    .into_iter()
    .map(|(what, layer)| NotYet::layer_absent(what, layer, GAPS_RECORD))
    .collect()
}

/// Reads `Engine.PhysXLevel` from the world's [`EngineObject`] when installed, defaulting to [`HARNESS_PHYSX_LEVEL`] (`0`).
fn world_physx_level(vm: &Vm) -> Result<i32, VmError> {
    let Some(svc) = vm.service::<EngineObject>() else {
        return Ok(HARNESS_PHYSX_LEVEL);
    };
    let engine = svc.try_borrow().map_err(|_| VmError::ServiceBorrowed("EngineObject"))?.0;
    require_resident(vm, engine, "bring_up_for_play (EngineObject)")?;
    let class = vm.space.heap.get(engine)?.class;
    let Some(prop) = vm.space.prop(class, "PhysXLevel") else {
        return Ok(HARNESS_PHYSX_LEVEL);
    };
    match vm.space.classes.decl(prop).map(|d| (&d.kind, d.array_dim)) {
        Some((PropKind::Int, 1)) => {}
        Some((other, _)) => {
            return Err(VmError::Script {
                function: "bring_up_for_play".into(),
                message: format!("Engine.PhysXLevel is declared as {}, expected scalar int", other.kind_name()),
            });
        }
        None => {
            return Err(VmError::Script {
                function: "bring_up_for_play".into(),
                message: "Engine.PhysXLevel has no declaration".into(),
            });
        }
    }
    match vm.space.read(engine, prop.into())? {
        Value::Int(level) => Ok(*level),
        other => Err(VmError::Script {
            function: "bring_up_for_play".into(),
            message: format!("Engine.PhysXLevel holds {}, expected int", other.kind_name()),
        }),
    }
}

enum InitOutcome {
    Initialized,
    Skipped,
    Destroyed,
}

/// `ULevel::InitializeActorsForPlay` for one actor (`NATIVE_MAPLOAD_GAPS.md` section 3.2, UNVERIFIED in game).
fn init_actor(
    vm: &mut Vm,
    o: ObjRef,
    client: bool,
    physx_level: i32,
    skip_static: bool,
) -> Result<InitOutcome, VmError> {
    // 0. Skip actors already marked `bDeleteMe` or `RF_PendingKill` (`o.destroyed`), e.g. destroyed earlier in the
    //    pass by another actor's `Destroyed` event (`NATIVE_MAPLOAD_GAPS.md` section 3.2).
    if is_destroyed(&vm.space, o)? {
        return Ok(InitOutcome::Skipped);
    }
    let is_static = actors::flag(&vm.space, o, "bStatic")?;
    // 1. Skip guard.
    if skip_static && is_static {
        return Ok(InitOutcome::Skipped);
    }

    // 2. Network client pass (`NM_Client` and `!bScriptInitialized`).
    if client && !actors::flag(&vm.space, o, "bScriptInitialized")? {
        let no_delete = actors::flag(&vm.space, o, "bNoDelete")?;
        if !is_static && !no_delete {
            if actors::destroy(vm, o)? {
                return Ok(InitOutcome::Destroyed);
            }
        } else if !actors::flag(&vm.space, o, "bExchangedRoles")? {
            let role = actors::byte(&vm.space, o, "Role")?;
            let remote = actors::byte(&vm.space, o, "RemoteRole")?;
            actors::set_field(&mut vm.space, o, "Role", Value::Byte(remote))?;
            actors::set_field(&mut vm.space, o, "RemoteRole", Value::Byte(role))?;
            actors::set_field(&mut vm.space, o, "bExchangedRoles", Value::Bool(true))?;
        }
    }

    // 3. PhysX level filter (`Engine.PhysXLevel` against `bLoadIfPhysXLevel{0,1,2}`).
    let passes_physx = match physx_level {
        0 => actors::flag(&vm.space, o, "bLoadIfPhysXLevel0")?,
        1 => actors::flag(&vm.space, o, "bLoadIfPhysXLevel1")?,
        2 => actors::flag(&vm.space, o, "bLoadIfPhysXLevel2")?,
        _ => false,
    };
    if !passes_physx {
        if !is_static {
            if actors::destroy(vm, o)? {
                return Ok(InitOutcome::Destroyed);
            }
        } else {
            actors::flag(&vm.space, o, "bHidden")?;
            actors::byte(&vm.space, o, "CollisionType")?;
            actors::set_field(&mut vm.space, o, "bHidden", Value::Bool(true))?;
            actors::set_field(&mut vm.space, o, "CollisionType", Value::Byte(COLLIDE_NO_COLLISION))?;
        }
    }

    // 4. Core actor initialization (`!bDeleteMe && !RF_PendingKill`).
    if is_destroyed(&vm.space, o)? {
        return Ok(InitOutcome::Skipped);
    }
    actors::float(&vm.space, o, "LastRenderTime")?;
    actors::prop_of(&vm.space, o, "Touching")?;
    actors::set_field(&mut vm.space, o, "LastRenderTime", Value::Float(f32::MIN))?;
    actors::set_field(&mut vm.space, o, "Touching", Value::array(Vec::new()))?;
    Ok(InitOutcome::Initialized)
}

fn base_search() -> VmError {
    NotYet::layer_absent(
        "the base search after SetInitialState at begin play",
        "collision (the world's collision hash is not modelled)",
        RECORD,
    )
    .into()
}

struct BringUpPreflight {
    reach: BeginPlayReach,
    game: Option<ObjRef>,
    info: ObjRef,
    begun: bool,
    client: bool,
    physx_level: i32,
}

fn preflight_bring_up(world: &World, options: BringUpOptions) -> Result<BringUpPreflight, VmError> {
    let reach = begin_play_reach(world)?;
    let game = game_info(world)?;
    if let Some(g) = game {
        require_resident(&world.vm, g, "bring_up_for_play (GameInfo)")?;
    }
    let info = world_info_of(world)?.ok_or_else(|| VmError::Script {
        function: "bring_up_for_play".into(),
        message: "no WorldInfo".into(),
    })?;
    // Every WorldInfo field the bring-up reads or writes is checked before anything changes (review r1 of #409).
    let space = &world.vm.space;
    let begun = actors::flag(space, info, "bBegunPlay")?;
    actors::flag(space, info, "bStartup")?;
    let client = actors::byte(space, info, "NetMode")? == NET_MODE_CLIENT;
    if options.reset_time {
        for name in TIME_FIELDS {
            actors::float(space, info, name)?;
        }
    }
    let physx_level = world_physx_level(&world.vm)?;
    Ok(BringUpPreflight { reach, game, info, begun, client, physx_level })
}

/// Brings `world`'s loaded map up for play (`NATIVE_MAPLOAD_GAPS.md` section 3, UNVERIFIED in game).
pub fn bring_up_for_play(world: &mut World, options: BringUpOptions) -> Result<BringUp, VmError> {
    let BringUpPreflight { reach, game, info, begun, client, physx_level } = preflight_bring_up(world, options)?;
    let skip_static = options.mode == RouteMode::SkipStatic;
    let mut out = BringUp { game, reach, routed: Routed::default(), failures: Vec::new(), pending: pending() };
    let mark = WriteMark::now(&world.vm);
    let vm = &mut world.vm;
    if options.reset_time {
        for name in TIME_FIELDS {
            actors::set_field(&mut vm.space, info, name, Value::Float(0.0)).map_err(|e| mark.mark_all(vm, e))?;
        }
    }
    if begun {
        return Ok(out);
    }
    let list = {
        let a = world.actors();
        let a = a.try_borrow().map_err(|_| mark.mark_all(&world.vm, VmError::ServiceBorrowed("Actors")))?;
        a.list().to_vec()
    };
    let vm = &mut world.vm;
    // `stopped` holds actors removed or failed during init_pass or PreBeginPlay so later routing passes skip them.
    let mut stopped: Vec<ObjRef> = Vec::new();
    for &o in &list {
        match init_actor(vm, o, client, physx_level, skip_static) {
            Ok(InitOutcome::Initialized) => out.routed.init_pass += 1,
            Ok(InitOutcome::Skipped) => {}
            Ok(InitOutcome::Destroyed) => stopped.push(o),
            Err(e) => {
                out.failures.push(failure(vm, "init_pass", o, &mark.mark_all(vm, e)));
                stopped.push(o);
            }
        }
    }
    actors::set_field(&mut vm.space, info, "bBegunPlay", Value::Bool(true)).map_err(|e| mark.mark_all(vm, e))?;
    actors::set_field(&mut vm.space, info, "bStartup", Value::Bool(true)).map_err(|e| mark.mark_all(vm, e))?;
    world
        .actors()
        .try_borrow_mut()
        .map_err(|_| mark.mark_all(&world.vm, VmError::ServiceBorrowed("Actors")))?
        .begin_play();
    let vm = &mut world.vm;
    let routed = route(vm, &mark, game, &list, skip_static, &mut stopped, &mut out);
    // bStartup is cleared on the error path too: it is set only while begin play is routed.
    actors::set_field(&mut vm.space, info, "bStartup", Value::Bool(false)).map_err(|e| mark.mark_all(vm, e))?;
    routed.map_err(|e| mark.mark_all(vm, e))?;
    Ok(out)
}

/// What [`bring_up_map_for_play`] did.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct MapBringUp {
    /// The game info routine's result (`game: None` on `NM_Client`).
    pub game_info: super::game_info::GameInfoSpawned,
    pub bring_up: BringUp,
    /// Unmodeled map-route loader boundaries (`LayerAbsent`, `NATIVE_MAPLOAD_GAPS.md` section 3.5).
    pub pending: Vec<NotYet>,
}

/// The map route's remaining loader boundary (`NATIVE_MAPLOAD_GAPS.md` section 3.5: runtime `AddLevelNavList` is read;
/// decoding the `ULevel::Serialize` binary tail for `NavListStart..PylonListEnd` is a loader follow-up).
pub fn map_route_pending() -> Vec<NotYet> {
    vec![NotYet::layer_absent(
        "WorldInfo.NavigationPointList prepend from ULevel::Serialize NavListStart..PylonListEnd \
         (NATIVE_MAPLOAD_GAPS.md section 3.5)",
        "ULevel binary tail / nav-list loader",
        GAPS_RECORD,
    )]
}

/// The map route: `SetGameInfo`, then `BeginPlay` (`NATIVE_MAPLOAD_GAPS.md` sections 1 and 3).
pub fn bring_up_map_for_play(
    world: &mut World,
    input: &super::game_info::GameInfoInput<'_>,
    options: BringUpOptions,
) -> Result<MapBringUp, VmError> {
    if world.vm.parity != ParityMode::Off {
        return Err(NotYet::not_ported(
            "the map load's game info routine under ParityMode::Reference (the C++ has no map load)",
            RECORD,
        )
        .into());
    }
    // Write-free bring-up preflight before `spawn_game_info` can mutate the world (`NATIVE_MAPLOAD_GAPS.md` §4).
    preflight_bring_up(world, options)?;
    let mark = WriteMark::now(&world.vm);
    let game_info = super::game_info::spawn_game_info(world, input)?;
    let bring_up = bring_up_for_play(world, options).map_err(|e| mark.mark_all(&world.vm, e))?;
    // NATIVE_MAPLOAD_GAPS.md section 3.1: RouteMode::SkipStatic skips AddLevelNavList.
    let pending = if options.mode == RouteMode::SkipStatic { Vec::new() } else { map_route_pending() };
    Ok(MapBringUp { game_info, bring_up, pending })
}

/// The world info's three time fields (step 2).
const TIME_FIELDS: [&str; 3] = ["TimeSeconds", "RealTimeSeconds", "AudioTimeSeconds"];

/// `InitGame` and the two routing passes (`NATIVE_MAPLOAD_GAPS.md` section 3.3).
fn route(
    vm: &mut Vm,
    mark: &WriteMark,
    game: Option<ObjRef>,
    list: &[ObjRef],
    skip_static: bool,
    stopped: &mut Vec<ObjRef>,
    out: &mut BringUp,
) -> Result<(), VmError> {
    if let Some(game) = game
        && !actors::flag(&vm.space, game, "bScriptInitialized")?
    {
        match send_event(vm, game, "InitGame", vec![Value::Str("".into())]) {
            Ok(raised) => out.routed.init_game = raised,
            Err(e) => out.failures.push(failure(vm, "InitGame", game, &mark.mark_all(vm, e))),
        }
    }
    // Pass 1.
    for &o in list {
        if skip_static && actors::flag(&vm.space, o, "bStatic")? {
            continue;
        }
        if actors::flag(&vm.space, o, "bScriptInitialized")? {
            out.routed.skipped_initialized += 1;
            continue;
        }
        if !routes(vm, o)? || stopped.contains(&o) || is_destroyed(&vm.space, o)? {
            continue;
        }
        match send_event(vm, o, "PreBeginPlay", Vec::new()) {
            Ok(raised) => out.routed.pre_begin_play += usize::from(raised),
            Err(e) => {
                out.failures.push(failure(vm, "PreBeginPlay", o, &mark.mark_all(vm, e)));
                stopped.push(o);
            }
        }
    }
    // Pass 2.
    for &o in list {
        if skip_static && actors::flag(&vm.space, o, "bStatic")? {
            continue;
        }
        if stopped.contains(&o) {
            continue;
        }
        if is_destroyed(&vm.space, o)? {
            out.routed.destroyed += 1;
            continue;
        }
        if actors::flag(&vm.space, o, "bScriptInitialized")? {
            continue;
        }
        if !routes(vm, o)? {
            actors::set_field(&mut vm.space, o, "bScriptInitialized", Value::Bool(true))?;
            out.routed.marked_static += 1;
            continue;
        }
        match send_event(vm, o, "PostBeginPlay", Vec::new()) {
            Ok(raised) => out.routed.post_begin_play += usize::from(raised),
            Err(e) => {
                out.failures.push(failure(vm, "PostBeginPlay", o, &mark.mark_all(vm, e)));
                continue;
            }
        }
        if is_destroyed(&vm.space, o)? {
            out.routed.destroyed += 1;
            continue;
        }
        if !actors::flag(&vm.space, o, "bDeleteMe")? {
            match send_event(vm, o, "SetInitialState", Vec::new()) {
                Ok(raised) => out.routed.set_initial_state += usize::from(raised),
                Err(e) => {
                    out.failures.push(failure(vm, "SetInitialState", o, &mark.mark_all(vm, e)));
                    continue;
                }
            }
        }
        if !is_destroyed(&vm.space, o)? && actors::needs_base_search(&vm.space, o)? {
            out.failures.push(failure(vm, "base search", o, &mark.mark_all(vm, base_search())));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
