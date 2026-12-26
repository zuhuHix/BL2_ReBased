//! Owner: lane IMPL-GO-DOWN-NATIVES. The natives slice links 13 (`go_down`) and 14 (`bleed_out_respawn`) reach past
//! link 4, in `ParityMode::Off` only: a rule where NATIVE_GO_DOWN_PATH.md (or the note it points to) gives one, else a
//! named `NotYet`. AI-assisted (Claude Code). Every rule is **UNVERIFIED** in the running game.
//!
//! **Why Off only.** Reference keeps its stub policy (a zero for an unbound native), so Reference is unchanged.
//!
//! **The first binding wins.** Binding is
//! first-wins ([`bind_fn`] skips a key already bound), and this module registers last in `ow_combat::hit::Pack`. So a
//! real binding of one of these keys from a pack registered after the combat pack (the skill manager, pawn data or
//! skill tree packs `cmd/combat.rs` adds) would silently lose to the placeholder here. A lane that gives one of them a
//! real answer must replace its entry here, or register its pack before the combat pack.
//!
//! **No prefix here.** Each `NotYet` below is answered at the native's entry, before any write of its own, as a plain
//! `NotYet`. The layer that wrote before (the combat run, the slice gate, the attribute evaluator) marks an escaping
//! `NotYet` "stopped after partial writes" (NATIVE_GO_DOWN_PATH.md section 1). Grade by the kind, never by text.
//!
//! **What is answered** (NATIVE_GO_DOWN_PATH.md sections 3 and 4):
//! - rules: `Pawn.IsLocallyControlled` (3.1), `WillowPlayerController.GetSkillManager` (3.5),
//!   `WillowPawn.GetTechDeathIndexForDamageType` (NATIVE_STAGE15_ARM_AND_TECH_DEATH.md §3),
//!   `Engine.GetCurrentWorldInfo`, `Engine.IsSplitScreen`, `InteractionProxy.IsInteractionDebugEnabled`, the three
//!   `WillowGlobals` getters (4.2 and NATIVE_RESPAWN_STATIONS.md 3.2), `WillowPlayerPawn.SetShadowCasting` (empty
//!   no-op; non-empty writes fitted `CastShadow`/`bCastDynamicShadow` and logs `BeginDeferredReattach` under
//!   `HeadlessPresentation`, settled Option A in decision `2026-12-04-19` extending `2026-12-04-05`),
//!   `WillowPlayerPawn.InitRagdoll` (death.rs's presentation answer, 3.2), `Controller.IsUsingVehicleEx` with no pawn
//!   (NATIVE_RESPAWN_STATIONS.md 3.1), the revived and killed events' telemetry ([`TELEMETRY`], hub ruling R3 of
//!   #504, NATIVE_MISSION_TEXT_LIST.md section 6: nothing, a port answer), `GearboxDialogComponent.StopTalking` with no live line and no flag (NATIVE_DIALOG.md);
//! - `NotRead`: the overridable implementations of 3.2, `ClearAllStatusEffects` (3.3), `SetCollision` and
//!   `SetCollisionSize` (4.1), `SetLocation`, `SetRotation` (`IsUsingVehicle` moved to `ow_world::world::actor_take`,
//!   lane IMPL-UPDATEAMMOCOUNTS),
//!   `ResetAI`'s entries and `StaticTriggerTemplateEvent`'s contents;
//! - `NotPorted`: `Pawn.SetAnchor` (read as bookkeeping in NATIVE_DOWN_TIMERS.md, not ported here) and the parts of
//!   `StopTalking` this lane does not port;
//! - `Actor.Trace`: the shared Off implementation, `ow_world::world::actor_trace` (lane IMPL-ACTOR-TRACE,
//!   NATIVE_ACTOR_TRACE.md), whose refusal with no collision world is still `LayerAbsent`, "Actor.Trace: the world's
//!   collision" (4.5).
//!
//! **The native iterators** of 4.5 cannot be bound by name: the VM's own refusal for an unbound iterator names its
//! key in Off, and a lane that binds one answers `NotYet { NotRead }`, "the engine iterator <key>".

use ow_core::{NotYet, ParityMode};
use ow_object::ids::{ObjRef, PropAddr, PropId, StructId};
use ow_object::layout::{PropKind, PropertyDecl};
use ow_object::value::Value;
use ow_vm::api::{NativeCall, Vm};
use ow_vm::error::VmError;

use crate::hit::access::{error, get, is_a, required};
use crate::hit::{arg_truth, bind_fn, call_method, this, with_state};

/// Where these rules are written down.
pub const RECORD: &str = "NATIVE_GO_DOWN_PATH.md";
/// The record for `SetShadowCasting` Option A (decision `2026-12-04-19`).
pub const RECORD_STAGE15: &str = "docs/verification/NATIVE_STAGE15_ARM_AND_TECH_DEATH.md";
/// The record of the respawn natives this module answers from.
pub const RECORD_RESPAWN: &str = "NATIVE_RESPAWN_STATIONS.md";
/// The record of the dialog natives.
pub const RECORD_DIALOG: &str = "NATIVE_DIALOG.md";
/// The record of the down-timer natives.
pub const RECORD_DOWN: &str = "NATIVE_DOWN_TIMERS.md";

/// Refusal text when `WillowPlayerPawn.SetShadowCasting` has matching `PrimitiveComponent` entries but
/// `HeadlessPresentation` is not enabled (decision `2026-12-04-19` Option A extending `2026-12-04-05`).
pub const SET_SHADOW_CASTING_REATTACH: &str =
    "WillowPlayerPawn.SetShadowCasting: PrimitiveComponent::BeginDeferredReattach";
/// Per-call harness-input log line when `WillowPlayerPawn.SetShadowCasting` writes fitted `CastShadow` and
/// `bCastDynamicShadow` (`UNVERIFIED`) and skips `BeginDeferredReattach` under `HeadlessPresentation`.
pub const SET_SHADOW_CASTING_HEADLESS_LINE: &str =
    "harness input: WillowPlayerPawn.SetShadowCasting wrote CastShadow/bCastDynamicShadow and skipped \
     BeginDeferredReattach (headless presentation stand-in, hub ruling 2026-12-04-19 extending 2026-12-04-05; UNVERIFIED)";
/// Per-call harness-input log line when `GearboxDialogComponent.StopTalking` clears live line state without Wwise
/// stop or interface/manager notifications under `HeadlessPresentation` (`ParityMode::Off` only; UNVERIFIED in game).
pub const STOP_TALKING_HEADLESS_LINE: &str =
    "harness input: GearboxDialogComponent.StopTalking cleared live line state without Wwise audio stop or \
     notifications (headless presentation stand-in; UNVERIFIED)";

/// The layer `Actor.Trace` needs.
pub const COLLISION_LAYER: &str = "the world's collision";

/// The natives of section 3.2 whose class implementation is not resolved: `NotRead` at entry.
/// `WillowPlayerController.UpdateInputContext` left the list (lane PLACEHOLDER-SHADOWS): `ow_world::world::after_login`
/// binds the native's own rule (its section 3.2), and in every world this entry was the binding given up.
/// `IsLocalController`, `SetHidden`, `TermRagdoll`, `PlayCameraAnim`, `StopCameraAnim`, `MarkDLEsForUpdate`, and
/// `RefreshPawnGearLikenessComponents` left the list (lane IMPL-LINK14-BLEED-NATIVES): `crate::bleed_natives` binds
/// their rules first.
/// `WillowPawn`, `WillowPlayerPawn`, and `WillowAIPawn` `SetDefaultStance` all left the list (`crate::stance` binds
/// their rules first, lane IMPL-MAYA9-NATIVES and lane IMPL-AI-DEFAULT-STANCE-AND-SHADOW-CASTING).
pub const UNRESOLVED: [&str; 0] = [];

/// The natives answered `NotRead` with a fixed text, and that text's record.
/// `StaticTriggerTemplateEvent` left the list (lane IMPL-STAGE15-AND-DIALOG-TEMPLATES): `crate::dialog_templates`
/// binds its rule first. `ClearAllStatusEffects`, `SetCollision`, `SetLocation`, `SetRotation`, and `ResetAI` left
/// the list (lane IMPL-LINK14-BLEED-NATIVES): `crate::bleed_natives` binds their rules first.
pub const NOT_READ: [(&str, &str, &str); 0] = [];

/// The events that end in the shared statistics submit routine (NATIVE_MISSION_TEXT_LIST.md section 5): answered
/// nothing in Off under hub ruling R3. `RecordMissionStatusChangedEventForPlayer` shares it too and is bound by the lane
/// that implements that note.
pub const TELEMETRY: [&str; 2] = [
    "WillowGame.WillowLeviathanService.RecordCharacterRevivedEventForPlayer",
    "WillowGame.WillowLeviathanService.RecordCharacterKilledEventForPlayer",
];

/// The status-effect damage type bytes 3.4's unread test runs for.
pub const TECH_DEATH_KINDS: [i64; 4] = [1, 2, 4, 7];

/// Binds this module's natives, in `ParityMode::Off` only (module documentation). A key already bound keeps its
/// binding ([`bind_fn`]).
pub(crate) fn register(vm: &mut Vm) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Ok(());
    }
    // The stance rules first, so either pack order binds the same functions (lane IMPL-MAYA9-NATIVES).
    crate::stance::register(vm)?;
    crate::maya9::register(vm)?;
    crate::default_physics::register(vm)?;
    crate::link34::register(vm)?;
    crate::links34_tail::register(vm)?;
    // Lane IMPL-LINKS-5-13-14-TAIL: GetBalancedActorTypeIdentifier, the down telemetry call and
    // NotifySkillEvent (NATIVE_LINKS_5_13_14_TAIL.md sections 7 and 8; ClearDenStats moved to `crate::reset_ai`).
    crate::links5_13_14::register(vm)?;
    // Lane IMPL-COMBAT-ADD-MODIFIER-AND-PROT-TIMER: the four protection-timer natives (NATIVE_DOWN_TIMERS.md).
    crate::protection_timer::register(vm)?;
    // Lane IMPL-STAGE15-AND-DIALOG-TEMPLATES: dialog template events & pawn loot game stage (#833).
    crate::dialog_templates::register(vm)?;
    crate::loot_gamestage::register(vm)?;
    crate::links1314::register(vm)?;
    // The lazy creation of `GetCombatMusicManager` before `bcyl_tail`'s read (lane IMPL-COMBAT-MUSIC-AND-AFTER).
    crate::combat_music::register(vm)?;
    crate::bcyl_tail::register(vm)?;
    // Lane IMPL-L3-DEATH-TAIL: IsCharmed, IsChampion, PlayTechDeath, ActivateEventRule, CheckInjured,
    // AIComponent.SetTarget, WillowAIComponent.ClearState, and GetTechDeathIndexForDamageType (#843, #841 §3).
    crate::l3_death_tail::register(vm)?;
    // Per-entry ResetAI and ClearDenStats (lane IMPL-RESET-AI-AND-CLEAR-DEN-STATS, NATIVE_RESET_AI_AND_SHIELD_DEPLETED.md §2, §4).
    crate::reset_ai::register(vm)?;
    // Link 13-14 bleed-out natives (lane IMPL-LINK14-BLEED-NATIVES, NATIVE_RECENT_DAMAGE_AND_LINK14_BLEED.md §5).
    crate::bleed_natives::register(vm)?;
    crate::phaselock_target::register(vm)?;
    // Link 5 loot-drop and pickup-spawn natives (lane IMPL-L5-LOOT-TOSS-AND-PICKUP-NATIVES, decision 2026-12-04-36).
    crate::l5_pickup_spawn::register(vm)?;
    crate::shield_depleted::register(vm)?;
    // Link 13 injured-state tail natives (lane IMPL-L13-INJURED-TAIL-NATIVES, NATIVE_L13_INJURED_TAIL.md, #881).
    crate::l13_injured_tail::register(vm)?;
    // Link 3/5 tail natives (lane IMPL-L3-L5-TAIL-AND-UNINIT-SKILL-TREE, NATIVE_L3_L5_TAIL.md §§2, 4).
    crate::l3_l5_tail::register(vm)?;
    // Second Wind exit, kill-skill activation, and headless stand-ins (lane IMPL-SECOND-WIND-EXIT-AND-KILL-SKILLS,
    // decision 2026-12-04-33; unified with l13_injured_tail with zero overlapping native keys).
    crate::second_wind::register(vm)?;
    // Link 14 bleed-out and respawn tail natives (lane IMPL-L14-BLEED-OUT-RESPAWN, decision 2026-12-05-11).
    crate::l14_respawn_tail::register(vm)?;
    // StatusEffectsComponent lifecycle & Hub Ruling 1 presentation stand-ins (lane IMPL-STATUS-EFFECTS-LIFECYCLE).
    crate::status_effects::register(vm)?;
    for path in UNRESOLVED {
        let (class, function) = class_and_function(path);
        let what = format!("{class}.{function}: the class's own implementation is not resolved");
        bind_fn(vm, path, move |_| Err(NotYet::not_read(what.clone(), RECORD).into()))?;
    }
    for (path, what, record) in NOT_READ {
        bind_fn(vm, path, move |_| Err(NotYet::not_read(what, record).into()))?;
    }
    // The shared Off implementation (lane IMPL-ACTOR-TRACE, NATIVE_ACTOR_TRACE.md), replacing the bare layer-absent
    // refusal at its source so either pack order binds the same function.
    bind_fn(vm, ow_world::world::actor_trace::PATH, ow_world::world::actor_trace::trace)?;
    // `Engine.Pawn.SetAnchor` moved to `crate::l14_respawn_tail` (lane IMPL-L14-BLEED-OUT-RESPAWN).
    bind_fn(vm, "WillowGame.WillowPlayerPawn.InitRagdoll", crate::death::init_ragdoll)?;
    bind_fn(vm, "Engine.Pawn.IsLocallyControlled", is_locally_controlled)?;
    bind_fn(vm, "WillowGame.WillowPlayerController.GetSkillManager", get_skill_manager)?;
    bind_fn(vm, "WillowGame.WillowPawn.GetTechDeathIndexForDamageType", crate::l3_death_tail::tech_death_index)?;
    bind_fn(vm, "Engine.Engine.GetCurrentWorldInfo", |c| Ok(Value::Object(Some(world(c.vm)?))))?;
    bind_fn(vm, "Engine.Engine.IsSplitScreen", |c| Ok(Value::Bool(local_player_count(c.vm)? > 1)))?;
    bind_fn(vm, "WillowGame.InteractionProxy.IsInteractionDebugEnabled", |_| Ok(Value::Bool(false)))?;
    bind_fn(vm, "WillowGame.WillowGlobals.GetCustomizationManager", |c| {
        globals_field(c, "GetCustomizationManager", "TheCustomizationManager")
    })?;
    bind_fn(vm, "WillowGame.WillowGlobals.GetEffectCoordinator", |c| {
        globals_field(c, "GetEffectCoordinator", "TheEffectsCoordinator")
    })?;
    // `WillowGame.WillowGlobals.GetVehicleLifetimeManager` moved to `crate::l14_respawn_tail` (lane IMPL-L14-BLEED-OUT-RESPAWN).
    bind_fn(vm, "WillowGame.WillowPlayerPawn.SetShadowCasting", set_shadow_casting)?;
    // `Controller.IsUsingVehicleEx` moved to `crate::bleed_natives` (lane IMPL-LINK14-BLEED-NATIVES).
    // The events that end in the statistics submit routine (hub ruling R3, review of #504; NATIVE_MISSION_TEXT_LIST.md
    // section 6, step 4): the port has no telemetry service, so in Off each answers nothing, with no write and no
    // `NotYet`, for every player. A port answer, UNVERIFIED.
    for path in TELEMETRY {
        bind_fn(vm, path, |_| Ok(Value::None))?;
    }
    bind_fn(vm, "GearboxFramework.GearboxDialogComponent.StopTalking", stop_talking)
}

/// `Package.Class.Function` -> (`Class`, `Function`).
fn class_and_function(path: &str) -> (&str, &str) {
    let mut parts = path.rsplitn(3, '.');
    let function = parts.next().unwrap_or(path);
    let class = parts.next().unwrap_or(path);
    (class, function)
}

/// The world's `WorldInfo` (the combat state's), or `NotYet { LayerAbsent }`, "the world's WorldInfo".
fn world(vm: &Vm) -> Result<ObjRef, VmError> {
    with_state(vm, |s| s.world)?
        .ok_or_else(|| NotYet::layer_absent("the world's WorldInfo", "ow-world (World::new)", RECORD).into())
}

/// The actor's world (notes 3.1 and 3.5): the receiver's own `WorldInfo` field when its class declares it and it is
/// set, as the behavior kernel's `CanPlayBehaviorData` reads it; else the world's (the combat state's); with neither,
/// `NotYet { LayerAbsent }`, "the world's WorldInfo".
fn actor_world(vm: &mut Vm, me: ObjRef) -> Result<ObjRef, VmError> {
    if let Some(v) = get(vm, me, "WorldInfo")? {
        if let Some(w) = crate::hit::access::object_of(&v) {
            return Ok(w);
        }
    }
    world(vm)
}

/// The local players: the level's list when the VM has a world's actor service, else the controllers the combat
/// run made.
pub(crate) fn local_player_count(vm: &Vm) -> Result<usize, VmError> {
    if vm.service::<ow_world::actors::Actors>().is_some() {
        let actors = ow_world::actors::actors_of(vm)?;
        let n = actors.try_borrow().map_err(|_| VmError::ServiceBorrowed("Actors"))?.local_players().len();
        return Ok(n);
    }
    with_state(vm, |s| s.players.len())
}

/// Whether `world` is not standalone, by `NM_Standalone`'s position in the enum `NetMode` is declared with, never a
/// constant (as the behavior kernel reads `NM_Client`).
fn networked(vm: &mut Vm, world: ObjRef, what: &str) -> Result<bool, VmError> {
    let class = vm.space.heap.get(world)?.class;
    let p = vm
        .space
        .prop(class, "NetMode")
        .ok_or_else(|| error(format!("{what}: {} declares no NetMode", crate::hit::access::class_name(vm, world))))?;
    let Some(PropKind::Byte { enum_: Some(e) }) = vm.space.classes.decl(p).map(|d| d.kind.clone()) else {
        return Err(error(format!("{what}: NetMode is not declared with its enum")));
    };
    let standalone = vm
        .space
        .classes
        .enum_layout(e)
        .and_then(|l| l.values().iter().position(|v| vm.space.names.text(*v).eq_ignore_ascii_case("NM_Standalone")))
        .and_then(|i| u8::try_from(i).ok())
        .ok_or_else(|| error(format!("{what}: the NetMode enum has no NM_Standalone")))?;
    match vm.space.read(world, PropAddr::scalar(p))? {
        Value::Byte(m) => Ok(*m != standalone),
        other => Err(error(format!("{what}: NetMode holds {}", other.kind_name()))),
    }
}

/// `Pawn.IsLocallyControlled` (3.1): the pawn's `Controller`, else its `DrivenVehicle`'s; none is false; a standalone
/// world ([`actor_world`]) is true (an Off assumption); a networked one is `NotRead`.
fn is_locally_controlled(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "Pawn.IsLocallyControlled";
    let me = this(c, WHAT)?;
    let mut controller = object_required(c.vm, me, "Controller", WHAT)?;
    if controller.is_none() {
        if let Some(vehicle) = object_required(c.vm, me, "DrivenVehicle", WHAT)? {
            controller = object_required(c.vm, vehicle, "Controller", WHAT)?;
        }
    }
    if controller.is_none() {
        return Ok(Value::Bool(false));
    }
    let world = actor_world(c.vm, me)?;
    if networked(c.vm, world, WHAT)? {
        return Err(NotYet::not_read("Pawn.IsLocallyControlled on a networked world", RECORD).into());
    }
    Ok(Value::Bool(true))
}

/// The object field `name` of `o`, which its class must declare (`VmError::Script` naming it otherwise).
fn object_required(vm: &mut Vm, o: ObjRef, name: &str, what: &str) -> Result<Option<ObjRef>, VmError> {
    Ok(crate::hit::access::object_of(&required(vm, o, name, what)?))
}

/// `WillowPlayerController.GetSkillManager` (3.5): the controller's world's game info (`WorldInfo.Game`, an Off
/// assumption) when it is a `WillowGameInfo`, through its own `GetSkillManager`; else None. No world is not a None
/// answer but a missing layer ([`actor_world`]: `NotYet { LayerAbsent }`). It writes nothing.
fn get_skill_manager(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowPlayerController.GetSkillManager";
    let me = this(c, WHAT)?;
    let world = actor_world(c.vm, me)?;
    let Some(game) = object_required(c.vm, world, "Game", WHAT)? else {
        return Ok(Value::Object(None));
    };
    if !is_a(c.vm, game, "WillowGame.WillowGameInfo")? {
        return Ok(Value::Object(None));
    }
    match call_method(c.vm, game, "GetSkillManager", Vec::new())? {
        Some(v) => Ok(v),
        None => Err(error(format!("{WHAT}: the game info has no GetSkillManager"))),
    }
}

/// A `WillowGlobals` getter that answers its field as stored (4.2, NATIVE_RESPAWN_STATIONS.md 3.2).
fn globals_field(c: &mut NativeCall<'_>, function: &str, field: &str) -> Result<Value, VmError> {
    let what = format!("WillowGlobals.{function}");
    let me = this(c, &what)?;
    required(c.vm, me, field, &what)
}

/// Read-only superclass check on reflected class layouts (never loads class code or definitions).
fn is_a_readonly(vm: &Vm, o: ObjRef, path: &str) -> Result<bool, VmError> {
    let mut cursor = Some(vm.space.heap.get(o)?.class);
    let mut steps = 0;
    while let Some(c) = cursor.filter(|_| steps < 256) {
        steps += 1;
        let Some(l) = vm.space.classes.get_layout(c) else {
            return Ok(false);
        };
        if l.path().as_str().eq_ignore_ascii_case(path) {
            return Ok(true);
        }
        cursor = l.super_class();
    }
    Ok(false)
}

fn resident_stage15(vm: &Vm, o: ObjRef) -> Result<(), VmError> {
    let x = vm.space.heap.get(o)?;
    let short = vm
        .space
        .classes
        .get_layout(x.class)
        .is_some_and(|l| x.slots.len() < l.slot_count() as usize);
    if vm.defs.is_unloaded(&vm.space, o) || vm.defs.is_failed(&vm.space, o) || short {
        let name = vm
            .defs
            .handle_path(o)
            .unwrap_or_else(|| crate::hit::access::class_name(vm, o).to_string());
        return Err(NotYet::not_read(
            format!("{name}: an object the store has not loaded (a load is a write)"),
            RECORD_STAGE15,
        )
        .into());
    }
    Ok(())
}

fn scalar_decl(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<(PropId, PropertyDecl), VmError> {
    let class = vm.space.heap.get(o)?.class;
    let p = vm
        .space
        .prop(class, name)
        .ok_or_else(|| error(format!("{what}: {} declares no {name}", crate::hit::access::class_name(vm, o))))?;
    let decl = vm
        .space
        .classes
        .decl(p)
        .cloned()
        .ok_or_else(|| error(format!("{what}: {name} has no declaration")))?;
    if decl.array_dim != 1 {
        return Err(error(format!("{what}: {name} is not declared as a scalar (array_dim={})", decl.array_dim)));
    }
    Ok((p, decl))
}

fn struct_scalar_field<'a>(
    vm: &'a Vm,
    sid: StructId,
    name: &str,
    what: &str,
) -> Result<(usize, &'a PropertyDecl), VmError> {
    let id = vm
        .space
        .names
        .find(name)
        .ok_or_else(|| error(format!("{what}: struct declares no {name}")))?;
    let layout = vm
        .space
        .classes
        .struct_layout(sid)
        .ok_or_else(|| error(format!("{what}: struct {sid:?} has no layout")))?;
    let (idx, decl) = layout
        .field(id)
        .ok_or_else(|| error(format!("{what}: struct {} declares no {name}", layout.path())))?;
    if decl.array_dim != 1 {
        return Err(error(format!("{what}: {name} is not declared as a scalar (array_dim={})", decl.array_dim)));
    }
    Ok((idx as usize, decl))
}

/// How `InstanceDataUnion.ComponentData` holds its component reference:
/// - `Nested`: cooked `Engine.upk` `IInstanceData.ComponentData` struct with scalar `Component: ComponentProperty`;
/// - `Direct`: flat synthetic `ComponentData: ObjectProperty`.
enum ComponentDataShape {
    Nested { comp_sid: StructId, idx_comp: usize },
    Direct,
}

/// `WillowPlayerPawn.SetShadowCasting(bool Value)` (`NATIVE_STAGE15_ARM_AND_TECH_DEATH.md` §4, settled Option A in
/// decision `2026-12-04-19` extending `2026-12-04-05`; `ParityMode::Off` only, `UNVERIFIED` in game):
///
/// - Empty `InstanceDataState.Data` (headless pawn) or no matching `PrimitiveComponent` entry with
///   `BodyCompositionIndex != 0`: exact no-op with zero writes and zero log lines.
/// - Matching `PrimitiveComponent` entries: writes fitted `CastShadow` and `bCastDynamicShadow` (`UNVERIFIED`, fitted
///   by declaration order from bits 20 and 22) to `Value` and logs `BeginDeferredReattach` when
///   `crate::bleed_natives::HeadlessPresentation` is enabled; refuses with typed `NotPorted`
///   ([`SET_SHADOW_CASTING_REATTACH`]) before any write when `HeadlessPresentation` is off.
fn set_shadow_casting(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowPlayerPawn.SetShadowCasting";
    let me = this(c, WHAT)?;
    resident_stage15(c.vm, me)?;

    if c.arg_count() < 1 || !c.has(0) {
        return Err(error(format!("{WHAT}: missing bool argument 0 (Value)")));
    }
    let cast_shadows = match c.arg(0)? {
        Value::Bool(b) => *b,
        other => {
            return Err(error(format!("{WHAT}: argument 0 (Value) holds {}, not a bool", other.kind_name())));
        }
    };

    // Preflight `InstanceDataState` scalar struct and `Data` dynamic array of structs.
    let (p_state, d_state) = scalar_decl(c.vm, me, "InstanceDataState", WHAT)?;
    let PropKind::Struct(set_sid) = d_state.kind else {
        return Err(error(format!("{WHAT}: InstanceDataState is not declared as a struct")));
    };
    let state_val = c.vm.space.read(me, PropAddr::scalar(p_state))?.clone();
    let Value::Struct(ref state_s) = state_val else {
        return Err(error(format!("{WHAT}: InstanceDataState holds {}, not a struct", state_val.kind_name())));
    };
    if state_s.ty != set_sid {
        return Err(error(format!("{WHAT}: InstanceDataState holds a struct of the wrong type")));
    }

    let (idx_data, d_data) = struct_scalar_field(c.vm, set_sid, "Data", WHAT)?;
    let PropKind::Array(ref inner) = d_data.kind else {
        return Err(error(format!("{WHAT}: InstanceDataState.Data is not declared as an array")));
    };
    let PropKind::Struct(union_sid) = **inner else {
        return Err(error(format!("{WHAT}: InstanceDataState.Data is not declared as an array of structs")));
    };
    let Some(Value::Array(items)) = state_s.fields.get(idx_data) else {
        return Err(error(format!("{WHAT}: InstanceDataState.Data does not hold an array")));
    };

    // Validate element struct schema even when empty.
    let (idx_body, d_body) = struct_scalar_field(c.vm, union_sid, "BodyCompositionIndex", WHAT)?;
    if !matches!(d_body.kind, PropKind::Int) {
        return Err(error(format!("{WHAT}: BodyCompositionIndex is not declared as an int")));
    }
    let (idx_cd, d_cd) = struct_scalar_field(c.vm, union_sid, "ComponentData", WHAT)?;
    let cd_shape = match &d_cd.kind {
        PropKind::Struct(comp_sid) => {
            let comp_sid = *comp_sid;
            let (idx_comp, d_comp) = struct_scalar_field(c.vm, comp_sid, "Component", WHAT)?;
            if !matches!(d_comp.kind, PropKind::Object { .. }) {
                return Err(error(format!("{WHAT}: ComponentData.Component is not declared as an object")));
            }
            ComponentDataShape::Nested { comp_sid, idx_comp }
        }
        PropKind::Object { .. } => ComponentDataShape::Direct,
        _ => {
            return Err(error(format!(
                "{WHAT}: ComponentData is not declared as a struct or object"
            )));
        }
    };

    if items.is_empty() {
        return Ok(Value::None);
    }

    // Walk every entry in preflight: check types, residency, PrimitiveComponent cast, flag declarations, and write dry-run.
    let mut targets: Vec<(ObjRef, PropId, PropId)> = Vec::new();
    for (i, item) in items.iter().enumerate() {
        let Value::Struct(u) = item else {
            return Err(error(format!(
                "{WHAT}: InstanceDataState.Data[{i}] holds {}, not a struct",
                item.kind_name()
            )));
        };
        if u.ty != union_sid {
            return Err(error(format!(
                "{WHAT}: InstanceDataState.Data[{i}] holds a struct of the wrong type"
            )));
        }
        let body_idx = match u.fields.get(idx_body) {
            Some(Value::Int(n)) => *n,
            other => {
                return Err(error(format!(
                    "{WHAT}: InstanceDataState.Data[{i}].BodyCompositionIndex holds {other:?}, not an int"
                )));
            }
        };
        let comp_opt = match (&cd_shape, u.fields.get(idx_cd)) {
            (ComponentDataShape::Nested { comp_sid, idx_comp }, Some(Value::Struct(cs))) => {
                if cs.ty != *comp_sid {
                    return Err(error(format!(
                        "{WHAT}: InstanceDataState.Data[{i}].ComponentData holds a struct of the wrong type"
                    )));
                }
                match cs.fields.get(*idx_comp) {
                    Some(Value::Object(r)) => *r,
                    other => {
                        return Err(error(format!(
                            "{WHAT}: InstanceDataState.Data[{i}].ComponentData.Component holds {other:?}, not an object"
                        )));
                    }
                }
            }
            (ComponentDataShape::Direct, Some(Value::Object(r))) => *r,
            (_, other) => {
                return Err(error(format!(
                    "{WHAT}: InstanceDataState.Data[{i}].ComponentData holds unexpected value {other:?}"
                )));
            }
        };

        if body_idx == 0 {
            continue;
        }
        let Some(comp) = comp_opt else {
            continue;
        };
        if !is_a_readonly(c.vm, comp, "Engine.PrimitiveComponent")? {
            continue;
        }
        resident_stage15(c.vm, comp)?;

        // Fitted shadow flags (UNVERIFIED, fitted by declaration order from bits 20 and 22, #841 §4).
        let (p_cast, d_cast) = scalar_decl(c.vm, comp, "CastShadow", WHAT)?;
        if !matches!(d_cast.kind, PropKind::Bool) {
            return Err(error(format!("{WHAT}: CastShadow is not declared as a bool")));
        }
        if !matches!(c.vm.space.read(comp, PropAddr::scalar(p_cast))?, Value::Bool(_)) {
            return Err(error(format!("{WHAT}: CastShadow does not hold a bool")));
        }
        let (p_dyn, d_dyn) = scalar_decl(c.vm, comp, "bCastDynamicShadow", WHAT)?;
        if !matches!(d_dyn.kind, PropKind::Bool) {
            return Err(error(format!("{WHAT}: bCastDynamicShadow is not declared as a bool")));
        }
        if !matches!(c.vm.space.read(comp, PropAddr::scalar(p_dyn))?, Value::Bool(_)) {
            return Err(error(format!("{WHAT}: bCastDynamicShadow does not hold a bool")));
        }

        c.vm.space
            .heap
            .check_write_in(&c.vm.space.classes, comp, PropAddr::scalar(p_cast), &[], &Value::Bool(cast_shadows))
            .map_err(|e| error(format!("{WHAT}: CastShadow write preflight failed: {e}")))?;
        c.vm.space
            .heap
            .check_write_in(&c.vm.space.classes, comp, PropAddr::scalar(p_dyn), &[], &Value::Bool(cast_shadows))
            .map_err(|e| error(format!("{WHAT}: bCastDynamicShadow write preflight failed: {e}")))?;

        targets.push((comp, p_cast, p_dyn));
    }

    if targets.is_empty() {
        return Ok(Value::None);
    }

    // Option A (decision 2026-12-04-19 extending 2026-12-04-05): require explicit HeadlessPresentation opt-in before
    // mutating CastShadow/bCastDynamicShadow and logging the skipped BeginDeferredReattach.
    if c.vm.service::<crate::bleed_natives::HeadlessPresentation>().is_none() {
        return Err(NotYet::not_ported(SET_SHADOW_CASTING_REATTACH, RECORD_STAGE15).into());
    }

    let component_count = targets.len();
    for (comp, p_cast, p_dyn) in targets {
        c.vm.space.write(comp, PropAddr::scalar(p_cast), Value::Bool(cast_shadows))?;
        c.vm.space.write(comp, PropAddr::scalar(p_dyn), Value::Bool(cast_shadows))?;
    }
    c.vm.log.push(SET_SHADOW_CASTING_HEADLESS_LINE.to_string());
    crate::bleed_natives::record_presentation_event(
        c.vm,
        crate::bleed_natives::OffPresentationEvent::SetShadowCasting {
            pawn: me,
            cast_shadows,
            component_count,
        },
    );
    Ok(Value::None)
}

/// Optional scalar field write helper for `StopTalking` live-line cleanup (preflighted before any write).
fn optional_scalar_write(
    vm: &Vm,
    obj: ObjRef,
    name: &str,
    expected_kind: fn(&PropKind) -> bool,
    value: Value,
    what: &str,
) -> Result<Option<(ObjRef, PropId, Value)>, VmError> {
    let class = vm.space.heap.get(obj)?.class;
    let Some(prop) = vm.space.prop(class, name) else {
        return Ok(None);
    };
    let Some(decl) = vm.space.classes.decl(prop) else {
        return Err(error(format!("{what}: {name} has no declaration")));
    };
    if decl.array_dim != 1 || !expected_kind(&decl.kind) {
        return Ok(None);
    }
    vm.space
        .heap
        .check_write_in(&vm.space.classes, obj, PropAddr::scalar(prop), &[], &value)
        .map_err(|e| error(format!("{what}: {name} write preflight failed: {e}")))?;
    Ok(Some((obj, prop, value)))
}

/// `GearboxDialogComponent.StopTalking(optional Tag, optional bool)` (NATIVE_DIALOG.md): with no live line (the
/// component's `EventData` None, or its `LiveTalkAction` None) and the flag clear, it does nothing. When a live line
/// or the force flag is set:
/// - with `HeadlessPresentation` off: returns `NotPorted` write-free (preserving existing contracts);
/// - with `HeadlessPresentation` on in `ParityMode::Off` (UNVERIFIED in game): preflights and clears the live line
///   fields (`LiveTalkAction`, optional `LiveTalkActionDataID`/`LastTalker`, and the component's `EventData` when
///   stopping a live line), logs [`STOP_TALKING_HEADLESS_LINE`], and records bounded presentation telemetry.
fn stop_talking(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "GearboxDialogComponent.StopTalking";
    let me = this(c, WHAT)?;
    let event_data = object_required(c.vm, me, "EventData", WHAT)?;
    let live = match event_data {
        None => false,
        Some(data) => object_required(c.vm, data, "LiveTalkAction", WHAT)?.is_some(),
    };
    let forced = arg_truth(c, 1)?;
    if !live && !forced {
        return Ok(Value::None);
    }
    if c.vm.service::<crate::bleed_natives::HeadlessPresentation>().is_none() {
        return Err(
            NotYet::not_ported("GearboxDialogComponent.StopTalking: the stop of a live line and its notifications", RECORD_DIALOG)
                .into(),
        );
    }

    // Write-free preflight before committing any cleared dialog state.
    let mut writes: Vec<(ObjRef, PropId, Value)> = Vec::new();
    if live {
        if let Some(data) = event_data {
            let (p_act, d_act) = scalar_decl(c.vm, data, "LiveTalkAction", WHAT)?;
            if !matches!(d_act.kind, PropKind::Object { .. }) {
                return Err(error(format!("{WHAT}: LiveTalkAction is not declared as an object")));
            }
            c.vm.space
                .heap
                .check_write_in(&c.vm.space.classes, data, PropAddr::scalar(p_act), &[], &Value::Object(None))
                .map_err(|e| error(format!("{WHAT}: LiveTalkAction write preflight failed: {e}")))?;
            writes.push((data, p_act, Value::Object(None)));

            if let Some(w) = optional_scalar_write(
                c.vm,
                data,
                "LiveTalkActionDataID",
                |k| matches!(k, PropKind::Int),
                Value::Int(0),
                WHAT,
            )? {
                writes.push(w);
            }
            if let Some(w) = optional_scalar_write(
                c.vm,
                data,
                "LastTalker",
                |k| matches!(k, PropKind::Object { .. }),
                Value::Object(None),
                WHAT,
            )? {
                writes.push(w);
            }

            let (p_ev, d_ev) = scalar_decl(c.vm, me, "EventData", WHAT)?;
            if !matches!(d_ev.kind, PropKind::Object { .. }) {
                return Err(error(format!("{WHAT}: EventData is not declared as an object")));
            }
            c.vm.space
                .heap
                .check_write_in(&c.vm.space.classes, me, PropAddr::scalar(p_ev), &[], &Value::Object(None))
                .map_err(|e| error(format!("{WHAT}: EventData write preflight failed: {e}")))?;
            writes.push((me, p_ev, Value::Object(None)));
        }
    }

    for (obj, prop, val) in writes {
        c.vm.space.write(obj, PropAddr::scalar(prop), val)?;
    }
    c.vm.log.push(STOP_TALKING_HEADLESS_LINE.to_string());
    crate::bleed_natives::record_presentation_event(
        c.vm,
        crate::bleed_natives::OffPresentationEvent::StopTalking {
            component: me,
            forced,
            had_live_line: live,
        },
    );
    Ok(Value::None)
}

#[cfg(test)]
mod tests;
