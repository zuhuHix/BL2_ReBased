//! Owner: lane W6-COMBAT. Death on the VM (plan step S-c): the world a kill needs, what a pawn's death needs, and the
//! natives the installed death chain reaches. Port of `src/combat_death.cpp`. AI-assisted (Claude Code).
//!
//! Records: COMBAT_DEATH.md and NATIVE_COMBAT_GROUNDWORK.md section 4.2. Every rule is **UNVERIFIED** in the running
//! game unless a line says otherwise.
//!
//! **What is not here.** The loot natives the C++ death half binds (`DropLootOnDeath` and the pool natives,
//! `src/combat_loot.cpp`) are lane W6-LOOT's (`crate::loot`). Two natives the C++ binds here are the lower packs'
//! (`hit::LEFT_TO_LOWER_PACKS`): `ResourcePool.GetCurrentValue` (W5-POOLS, the same reading) and `Actor.Destroy`
//! (W5-WORLD: the world's destroy rule, which removes the actor where the C++ only sets `bDeleteMe` and logs
//! `Destroy <name>`).

use std::cell::RefCell;
use std::rc::Rc;

use ow_behavior::kernel::natives;
use ow_core::{NotYet, ParityMode};
use ow_object::ids::ObjRef;
use ow_object::value::Value;
use ow_vm::api::{NativeCall, NativeFn, Vm};
use ow_vm::error::VmError;
use ow_vm::interp::instantiate_from_defaults;

use crate::hit::access::{
    class_name, error, field, get, integer, loaded, name_of, object, object_of, required, set,
    set_field, set_required, truth,
};
use crate::hit::{
    arg_object, arg_text, bind_fn, call_method, copy_of, is_player_controller, not_implemented,
    note, this, with_state,
};

/// The records of death.
pub const RECORD: &str = "COMBAT_DEATH.md; NATIVE_COMBAT_GROUNDWORK.md section 4.2";

/// This crate's name as the owner of the consumer handles it gives out (`ow_behavior::kernel::natives`).
pub const CONSUMER_OWNER: &str = "ow-combat";

/// Which provider family a [`BehaviorEvent`] targets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BehaviorTarget {
    /// Death definition's provider (plus class provider when `broadcast` is true).
    #[default]
    Death,
    /// AI definition's own provider (`AIDefinition` / `WillowAIDefinition`), never colliding with a pawn's cached
    /// death provider.
    AiDefinition,
}

/// A behavior event the death chain raises on a pawn's providers (`BodyClassDeathDefinition.OnKilledBy`,
/// `OnPlayDeathPizazz`, `OnDeathNonGib`, `OnDeathGib`, a custom event a script behavior broadcasts, or an AI
/// definition event such as `AIDefinition.OnKilledPawn` / `WillowAIDefinition.OnRevivedPlayerMaster`). The owner of
/// the providers raises it ([`crate::hit::CombatState::on_behavior_event`]).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BehaviorEvent {
    pub pawn: ObjRef,
    pub definition: Option<ObjRef>,
    pub killer: Option<ObjRef>,
    pub name: String,
    /// `BehaviorKernel.BroadcastBehaviorEventFromScript`: every provider of the consumer, not the death definition's.
    pub broadcast: bool,
    /// Which provider family the event targets (`Death` vs `AiDefinition`).
    pub target: BehaviorTarget,
    /// Optional typed payload (`OnKilledPawn`: `[PayloadElement::object(killed)]`); `None` for payload-less events.
    pub payload: Option<Vec<ow_behavior::kernel::PayloadElement>>,
}

/// The death definition events the natives raise.
pub const DEATH_EVENTS: [&str; 4] = [
    "OnKilledBy",
    "OnPlayDeathPizazz",
    "OnDeathNonGib",
    "OnDeathGib",
];

/// Death bookkeeping with nothing to keep in the VM (no status effects, no sounds, no ragdoll, no allegiance
/// hierarchy): bound no-ops, as the C++ binds them.
pub const PRESENTATION_NO_OPS: [&str; 8] = [
    "WillowGame.WillowPawn.StopSounds",
    "WillowGame.WillowAIPawn.DropCombatPerch",
    "WillowGame.WillowAIPawn.SetVehicleRBActorEnabled",
    "Engine.Pawn.PlayDyingSound",
    "Engine.PrimitiveComponent.SetRBChannel",
    "Engine.PrimitiveComponent.SetRBCollidesWithChannel",
    "GearboxFramework.SpecialMoveComponent.StopAny",
    "WillowGame.WillowPawn.PlayPainSound",
];

/// Binds [`PRESENTATION_NO_OPS`] (keep-existing), less the ones Off gives their own rule.
pub(crate) fn bind_presentation_no_ops(vm: &mut Vm) -> Result<(), VmError> {
    for path in PRESENTATION_NO_OPS {
        // In Off, DropCombatPerch has its own rule (crate::hit::pools, NATIVE_DROP_COMBAT_PERCH.md; lane
        // IMPL-DROPCOMBATPERCH), which `Died` and `Staggered.BeginState` reach; Reference keeps this no-op.
        if path == crate::hit::pools::DROP_COMBAT_PERCH && vm.parity == ow_core::ParityMode::Off {
            continue;
        }
        // In Off, SetRBChannel has its own rule (ow-world collision_setters, NATIVE_LINK1_TAIL_SETTERS.md 2.D; lane
        // IMPL-LINK1-TAIL-SETTERS); Reference keeps this no-op.
        if path == SET_RB_CHANNEL_PATH && vm.parity == ow_core::ParityMode::Off {
            continue;
        }
        // In Off, StopSounds has its own rule (crate::bleed_natives, NATIVE_RECENT_DAMAGE_AND_LINK14_BLEED.md §5.6;
        // lane IMPL-LINK14-BLEED-NATIVES); Reference keeps this no-op.
        if path == crate::bleed_natives::STOP_SOUNDS && vm.parity == ow_core::ParityMode::Off {
            continue;
        }
        // In Off, SetVehicleRBActorEnabled has its own rule (crate::l3_l5_tail, NATIVE_L3_L5_TAIL.md §4.5; lane
        // IMPL-L3-L5-TAIL-AND-UNINIT-SKILL-TREE); Reference keeps this no-op.
        if path == crate::l3_l5_tail::SET_VEHICLE_RB_ACTOR_ENABLED && vm.parity == ow_core::ParityMode::Off {
            continue;
        }
        // In Off, SetRBCollidesWithChannel has its own rule (crate::l14_respawn_tail,
        // NATIVE_L14_BLEED_OUT_RESPAWN.md §3.3; lane IMPL-L14-BLEED-OUT-RESPAWN); Reference keeps this no-op.
        if path == crate::l14_respawn_tail::SET_RB_COLLIDES_WITH_CHANNEL && vm.parity == ow_core::ParityMode::Off {
            continue;
        }
        bind_fn(vm, path, |_| Ok(Value::None))?;
    }
    Ok(())
}

/// `SetRBChannel`'s path in [`PRESENTATION_NO_OPS`]: Off binds ow-world's rule instead (lane IMPL-LINK1-TAIL-SETTERS).
pub const SET_RB_CHANNEL_PATH: &str = "Engine.PrimitiveComponent.SetRBChannel";

/// The same, with an event naming what had nothing to update.
pub const LOGGED_NO_OPS: [&str; 3] = [
    "Engine.PawnAllegiance.RemoveParent",
    "Engine.PawnAllegiance.RemoveChildren",
    "WillowGame.StatusEffectsComponent.OwnerDied",
];

/// The world a kill needs (C++ `enableDeaths`). The installed `Pawn.Died` begins with a test of `WorldInfo.Game` and
/// returns without one, and the kill credit is the game's script (`WillowGameInfo.Killed`), so the world gets a
/// `WillowGameInfo`; `WillowPawn.HandleHealthDepleted` reaches the mission tracker through `WorldInfo.GRI`, so a
/// world that has none gets a `WillowGameReplicationInfo` with a `MissionTracker`. Both are plain instances of the
/// installed classes at their defaults. A package set without these classes has no deaths to run (nothing is
/// enabled, as the C++ returns). A pawn adopted from now on is prepared for death ([`prepare_for_death`]).
///
/// **The replication info is a harness stand-in** (review r1 of #393; the same kind of label as decision 2026-11-16-49's
/// game info). The running game spawns its own; this one is a class-default `WillowGameReplicationInfo`. Since
/// decision 2026-11-19-06 the world's `GameReplicationInfo` query answers it (`ow_world::query`), in both parity modes,
/// so Off's playthrough native reads its default `CurrentPlaythrough` 0: **the run is assumed to be Normal mode**
/// (playthrough count 1). UNVERIFIED as the game's state for any run.
pub fn enable_deaths(vm: &mut Vm) -> Result<(), VmError> {
    let (deaths, world, authority) = with_state(vm, |s| (s.deaths, s.world, s.authority))?;
    if deaths {
        return Ok(());
    }
    let Some(world) = world else {
        return Err(crate::hit::access::error(
            "combat death: the run has no world",
        ));
    };
    if object(vm, world, "Game")?.is_none() {
        let Ok(class) = vm.find_class("WillowGame.WillowGameInfo") else {
            return Ok(());
        };
        let game = instantiate_from_defaults(vm, class)?;
        set_required(vm, game, "Role", Value::Byte(authority), "combat death")?;
        set_required(
            vm,
            game,
            "WorldInfo",
            Value::Object(Some(world)),
            "combat death",
        )?;
        set_required(vm, world, "Game", Value::Object(Some(game)), "combat death")?;
    }
    if object(vm, world, "GRI")?.is_none() {
        let (Ok(tracker_class), Ok(info_class)) = (
            vm.find_class("WillowGame.MissionTracker"),
            vm.find_class("WillowGame.WillowGameReplicationInfo"),
        ) else {
            return Ok(());
        };
        let tracker = instantiate_from_defaults(vm, tracker_class)?;
        let info = instantiate_from_defaults(vm, info_class)?;
        set_required(
            vm,
            info,
            "MissionTracker",
            Value::Object(Some(tracker)),
            "combat death",
        )?;
        set_required(vm, world, "GRI", Value::Object(Some(info)), "combat death")?;
    }
    with_state(vm, |s| s.deaths = true)
}

/// Preloads `pawn.BodyClass`, its `AnimationParentBody` ancestor chain (in `ParityMode::Off`, logging any unloaded
/// ancestor), and `BodyClass.DeathDef` without mutating `pawn`. Called ahead of adoption writes in Off so a failed
/// body/ancestor preload never leaves a partially adopted pawn with `MyWillowMind` set.
pub(crate) fn preload_body_for_death(vm: &mut Vm, pawn: ObjRef) -> Result<Option<(ObjRef, Option<ObjRef>)>, VmError> {
    let Some(body) = object(vm, pawn, "BodyClass")? else {
        return Ok(None);
    };
    let body = loaded(vm, body)?;
    if vm.parity == ow_core::ParityMode::Off {
        let mut seen = std::collections::BTreeSet::new();
        seen.insert(body);
        let mut cur = body;
        while seen.len() <= 64
            && let Some(parent) = object(vm, cur, "AnimationParentBody")?
        {
            if !seen.insert(parent) {
                break;
            }
            let was_unloaded = vm.defs.is_unloaded(&vm.space, parent);
            let parent = loaded(vm, parent)?;
            if was_unloaded {
                let label = vm
                    .defs
                    .handle_path(parent)
                    .unwrap_or_else(|| name_of(vm, parent));
                vm.log.push(format!(
                    "harness input: set-up preload: AnimationParentBody {label} (UNVERIFIED: streamed with the character)"
                ));
            }
            cur = parent;
        }
    }
    let death_def = if let Some(definition) = object(vm, body, "DeathDef")? {
        Some(loaded(vm, definition)?)
    } else {
        None
    };
    Ok(Some((body, death_def)))
}

/// What the stock spawn gives a pawn that its death needs (C++ `prepareForDeath`; the rest of that path is not run):
/// an inventory manager of its `InventoryManagerClass` (`WillowPawn.Died` drops loot only for a pawn that has one;
/// the inventory stays empty), its own copies of its `StatusEffectComp` and `SMComponent` (the archetype holds them
/// as references to its subobjects), the death definition of its body class (`MyDeathDef`, which the stock spawn sets
/// from `ApplyBodyClassStartingValues`), a consumer handle (from 100 up), and walking physics for a pawn whose
/// `Physics` is `PHYS_None` (a pawn placed on the ground; the stock landing sets it, UNVERIFIED stand-in, the
/// bullymong's class provider tests it).
pub fn prepare_for_death(vm: &mut Vm, pawn: ObjRef) -> Result<(), VmError> {
    let unit = "combat death";
    let authority = with_state(vm, |s| s.authority)?;
    let world = with_state(vm, |s| s.world)?;
    if let Some(manager) = get(vm, pawn, "InvManager")?
        && object_of(&manager).is_none()
        && let Some(Value::Class(Some(class))) = get(vm, pawn, "InventoryManagerClass")?
    {
        let made = instantiate_from_defaults(vm, class)?;
        set_required(vm, made, "Role", Value::Byte(authority), unit)?;
        set_required(vm, made, "WorldInfo", Value::Object(world), unit)?;
        set(vm, pawn, "InvManager", Value::Object(Some(made)))?;
    }
    for name in ["StatusEffectComp", "SMComponent"] {
        if let Some(component) = object(vm, pawn, name)?
            && matches!(
                vm.space.heap.get(component)?.origin,
                ow_object::heap::Origin::Export { .. }
            )
        {
            let own = copy_of(vm, component)?;
            set(vm, pawn, name, Value::Object(Some(own)))?;
        }
    }
    if let Some((_, Some(definition))) = preload_body_for_death(vm, pawn)? {
        set_required(
            vm,
            pawn,
            "MyDeathDef",
            Value::Object(Some(definition)),
            unit,
        )?;
    }
    if let Some(mut handle) = get(vm, pawn, "ConsumerHandle")?
        && field(vm, &handle, "PID").is_some_and(|pid| integer(&pid) == -1)
    {
        // The handle is claimed in the kernel's consumer table, so the kernel natives route it here.
        let from = with_state(vm, |s| s.next_consumer)?;
        let pid = natives::allocate(vm, CONSUMER_OWNER, from)?;
        with_state(vm, |s| {
            s.consumers.insert(pid, pawn);
            s.next_consumer = pid.saturating_add(1);
        })?;
        set_field(vm, &mut handle, "PID", Value::Int(pid));
        set(vm, pawn, "ConsumerHandle", handle)?;
    }
    if let Ok(physics) = ow_behavior::provider::enum_names(vm, "Engine", "Actor.EPhysics")
        && let Some(walking) = physics.iter().position(|n| n == "PHYS_Walking")
        && let Some(current) = get(vm, pawn, "Physics")?
        && integer(&current) == 0
        && let Ok(walking) = u8::try_from(walking)
    {
        set(vm, pawn, "Physics", Value::Byte(walking))?;
    }
    Ok(())
}

/// The pawn a consumer handle struct names (its `PID`), if any.
fn consumer_of(vm: &Vm, handle: &Value) -> Result<Option<ObjRef>, VmError> {
    let Some(pid) = field(vm, handle, "PID") else {
        return Ok(None);
    };
    // A PID is an int; the low 32 bits as the C++ map key.
    let pid = crate::hit::access::low_i32(integer(&pid));
    with_state(vm, |s| s.consumers.get(&pid).copied())
}

/// Hands `event` to the owner's raise, if one is set and the event has a pawn.
fn raise(vm: &mut Vm, event: BehaviorEvent) -> Result<(), VmError> {
    let hook = with_state(vm, |s| s.on_behavior_event.clone())?;
    match hook {
        Some(hook) => hook(vm, &event),
        None => Ok(()),
    }
}

thread_local! {
    static ACTIVE_EVALUATORS: std::cell::RefCell<Vec<ObjRef>> = const { std::cell::RefCell::new(Vec::new()) };
}

const MAX_EXPRESSION_EVAL_DEPTH: usize = 64;

/// RAII cycle and depth guard for all-native expression evaluation (`ExpressionTree.Evaluate` and
/// `CompoundExpressionEvaluator.Evaluate`): prevents infinite recursion / stack overflow if `Expression1` mutates
/// `Expression2` (or `RootChild`) to point back to an active enclosing evaluator.
struct ActiveEvalGuard {
    target: ObjRef,
}

impl ActiveEvalGuard {
    fn enter(target: ObjRef, what: &str) -> Result<Self, VmError> {
        ACTIVE_EVALUATORS.with(|stack| {
            let mut stack = stack.borrow_mut();
            if stack.contains(&target) {
                return Err(crate::hit::access::error(format!(
                    "{what}: expression cycle detected (evaluator re-entered while active)"
                )));
            }
            if stack.len() >= MAX_EXPRESSION_EVAL_DEPTH {
                return Err(crate::hit::access::error(format!(
                    "{what}: expression nesting exceeded {MAX_EXPRESSION_EVAL_DEPTH}"
                )));
            }
            stack.push(target);
            Ok(Self { target })
        })
    }
}

impl Drop for ActiveEvalGuard {
    fn drop(&mut self) {
        ACTIVE_EVALUATORS.with(|stack| {
            let mut stack = stack.borrow_mut();
            if let Some(pos) = stack.iter().rposition(|&o| o == self.target) {
                stack.remove(pos);
            }
        });
    }
}

/// An expression object's `Evaluate(context)` (false for a class without it). When `GetParticleEffect`'s
/// `RequireResidentEvaluators` guard is active, enforces residency and loaded `Evaluate` class code without loading
/// (so a compound's first child mutating `Expression2` to a cold evaluator cannot trigger a lazy load).
fn evaluate_child(vm: &mut Vm, child: ObjRef, context: Value) -> Result<bool, VmError> {
    if ow_inventory::equip::particle_effect::RequireResidentEvaluators::is_active(vm) {
        if vm.defs.is_failed(&vm.space, child) {
            return Err(crate::hit::access::error("an entry's evaluator failed to load"));
        }
        if vm.defs.is_unloaded(&vm.space, child) {
            return Err(ow_core::NotYet::layer_absent(
                ow_inventory::equip::particle_effect::EVALUATOR_NOT_LOADED,
                ow_inventory::equip::particle_effect::DEFS_LAYER,
                ow_inventory::equip::particle_effect::RECORD,
            )
            .into());
        }
        let (class, state) = {
            let o = vm.space.heap.get(child)?;
            (o.class, o.state)
        };
        let Some(found) = vm.find_loaded_method(class, "Evaluate", state) else {
            return Err(ow_core::NotYet::layer_absent(
                ow_inventory::equip::particle_effect::EVALUATOR_CODE_NOT_LOADED,
                ow_inventory::equip::particle_effect::DEFS_LAYER,
                ow_inventory::equip::particle_effect::RECORD,
            )
            .into());
        };
        let Some(f) = found else {
            return Ok(false);
        };
        let r = vm.call(f, Some(child), vec![context])?.ret;
        return Ok(truth(vm, &r));
    }
    let child = loaded(vm, child)?;
    Ok(call_method(vm, child, "Evaluate", vec![context])?.is_some_and(|v| truth(vm, &v)))
}

/// Shared native path for `WillowGame.MissionTracker.NotifyPawnDied`.
pub const NOTIFY_PAWN_DIED_PATH: &str = "WillowGame.MissionTracker.NotifyPawnDied";

#[derive(Default)]
struct NotifyPawnDiedRoute {
    owned: bool,
    mission_handler: Option<NativeFn>,
}

fn ensure_notify_pawn_died_route(vm: &mut Vm) -> Result<Rc<RefCell<NotifyPawnDiedRoute>>, VmError> {
    if let Some(svc) = vm.service::<NotifyPawnDiedRoute>() {
        return Ok(svc);
    }
    vm.add_service(NotifyPawnDiedRoute::default())
}

fn combat_notify_pawn_died_placeholder(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let me = this(c, "NotifyPawnDied")?;
    let dead = arg_object(c, 0)?;
    let mut stat = String::new();
    if let Some(dead) = dead {
        if object(c.vm, dead, "MissionObjectiveToUpdateOnDeath")?.is_some() {
            not_implemented(
                c.vm,
                "MissionTracker.NotifyPawnDied: the pawn's MissionObjectiveToUpdateOnDeath",
                RECORD,
            )?;
        }
        if let Some(controller) = object(c.vm, dead, "Controller")?
            && let Some(class) = object(c.vm, controller, "CharacterClass")?
        {
            let class = loaded(c.vm, class)?;
            if let Some(Value::Name(n)) = get(c.vm, class, "KilledStatID")? {
                stat = c.vm.space.names.text(n).into_owned();
            }
        }
    }
    if !crate::hit::access::array(c.vm, me, "DefendMissions")?.is_empty() {
        not_implemented(
            c.vm,
            "MissionTracker.NotifyPawnDied: defend entries",
            RECORD,
        )?;
    }
    note(
        c.vm,
        format!(
            "NotifyPawnDied killed_stat={stat} (no objective is registered with the VM tracker for it)"
        ),
    )?;
    Ok(Value::None)
}

fn notify_pawn_died_dispatch(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let mission_handler = match c.vm.service::<NotifyPawnDiedRoute>() {
        Some(svc) => svc
            .try_borrow()
            .map_err(|_| VmError::ServiceBorrowed("NotifyPawnDiedRoute"))?
            .mission_handler
            .clone(),
        None => None,
    };
    if c.vm.parity == ParityMode::Off
        && let Some(handler) = mission_handler
    {
        return handler(c);
    }
    combat_notify_pawn_died_placeholder(c)
}

/// Registers `ow-mission`'s `WillowGame.MissionTracker.NotifyPawnDied` handler through this module's single shared
/// binding owner (`ParityMode::Off` only; `Reference` binds nothing). Composes cleanly with `ow-combat`'s
/// `death::register` in either registration order with zero shadows, skips only confirmed absence, and refuses a
/// duplicate mission handler strictly with `VmError::Registration`.
pub fn route_notify_pawn_died(vm: &mut Vm, mission_handler: NativeFn) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Ok(());
    }
    let Some(id) = vm.find_function_if_any(NOTIFY_PAWN_DIED_PATH)? else {
        return Ok(());
    };
    if !vm.function(id).is_some_and(|d| d.is_native()) {
        return Ok(());
    }
    let svc = ensure_notify_pawn_died_route(vm)?;
    let owned = {
        let g = svc
            .try_borrow()
            .map_err(|_| VmError::ServiceBorrowed("NotifyPawnDiedRoute"))?;
        if g.mission_handler.is_some() {
            return Err(VmError::Registration {
                key: NOTIFY_PAWN_DIED_PATH.to_string(),
                reason: "duplicate mission NotifyPawnDied handler registration",
            });
        }
        g.owned
    };
    if !owned {
        vm.register_native_for(id, Rc::new(notify_pawn_died_dispatch))?;
    }
    let mut g = svc
        .try_borrow_mut()
        .map_err(|_| VmError::ServiceBorrowed("NotifyPawnDiedRoute"))?;
    g.owned = true;
    g.mission_handler = Some(mission_handler);
    Ok(())
}

pub(crate) fn register(vm: &mut Vm) -> Result<(), VmError> {
    // Pawn.IsHumanControlled: the pawn's controller is a player controller.
    bind_fn(vm, "Engine.Pawn.IsHumanControlled", |c| {
        let me = this(c, "IsHumanControlled")?;
        let controller = object(c.vm, me, "Controller")?;
        Ok(Value::Bool(is_player_controller(c.vm, controller)?))
    })?;

    // MissionTracker.NotifyPawnDied(KilledPawn, InstigatedBy, DamageTypeClass, DamageTypeDefinition, DamageCauser,
    // bKilledByCritical, HitInfo) (NATIVE_COMBAT_GROUNDWORK.md section 4.2, UNVERIFIED): owned once through
    // `NotifyPawnDiedRoute` so `ow-mission`'s Off kill-credit handler and `ow-combat`'s standalone/Reference
    // placeholder compose in either pack order with zero shadows.
    let route = ensure_notify_pawn_died_route(vm)?;
    let already_owned = route
        .try_borrow()
        .map_err(|_| VmError::ServiceBorrowed("NotifyPawnDiedRoute"))?
        .owned;
    if !already_owned {
        bind_fn(vm, NOTIFY_PAWN_DIED_PATH, notify_pawn_died_dispatch)?;
        route
            .try_borrow_mut()
            .map_err(|_| VmError::ServiceBorrowed("NotifyPawnDiedRoute"))?
            .owned = true;
    }

    // The death definition's behavior events (WillowPawn.Died: OnKilledBy; PlayDying: OnPlayDeathPizazz,
    // OnDeathNonGib / OnDeathGib): the native raises the event on the definition's provider for the consumer the
    // handle names. The raise belongs to the owner of the providers.
    for name in DEATH_EVENTS {
        bind_fn(
            vm,
            &format!("WillowGame.BodyClassDeathDefinition.{name}"),
            move |c| {
                let me = this(c, name)?;
                let pawn = consumer_of(c.vm, c.arg(0)?)?;
                let killer = if c.arg_count() > 1 {
                    arg_object(c, 1)?
                } else {
                    None
                };
                let shown = match pawn {
                    Some(p) => name_of(c.vm, p),
                    None => "?".to_string(),
                };
                note(c.vm, format!("{name} pawn={shown}"))?;
                if let Some(pawn) = pawn {
                    raise(
                        c.vm,
                        BehaviorEvent {
                            pawn,
                            definition: Some(me),
                            killer,
                            name: name.to_string(),
                            broadcast: false,
                            target: BehaviorTarget::Death,
                            payload: None,
                        },
                    )?;
                }
                Ok(Value::None)
            },
        )?;
    }
    // BehaviorKernel.ActivateBehaviorOutputLink, IBehaviorConsumer.GetBehaviorConsumerHandle and the routed kernel
    // natives are the behavior kernel pack's (ow_behavior::kernel::natives). It runs the bodies below for the handles
    // this crate gave out, and in Reference also for a handle nobody owns, as the C++ combat pack binds them.
    // IBehaviorConsumer.GetBehaviorConsumerHandle on the pawn: its ConsumerHandle (Off reads it in the kernel pack).
    let handle: NativeFn = Rc::new(|c: &mut NativeCall<'_>| {
        let me = this(c, "GetBehaviorConsumerHandle")?;
        required(c.vm, me, "ConsumerHandle", "combat death")
    });
    natives::route(vm, CONSUMER_OWNER, natives::CONSUMER_HANDLE, handle.clone())?;
    natives::fallback(vm, CONSUMER_OWNER, natives::CONSUMER_HANDLE, handle)?;
    // BehaviorKernel.BroadcastBehaviorEventFromScript(ConsumerHandle, EventName, ...): a script behavior raises a
    // named event on every provider the consumer has registered. The note is written for every PID, as in the C++.
    let broadcast: NativeFn = Rc::new(|c: &mut NativeCall<'_>| {
        let event = arg_text(c, 1)?;
        let pawn = consumer_of(c.vm, c.arg(0)?)?;
        note(c.vm, format!("BroadcastBehaviorEventFromScript {event}"))?;
        if let Some(pawn) = pawn {
            raise(
                c.vm,
                BehaviorEvent {
                    pawn,
                    definition: None,
                    killer: None,
                    name: event,
                    broadcast: true,
                    target: BehaviorTarget::Death,
                    payload: None,
                },
            )?;
        }
        Ok(Value::None)
    });
    natives::route(vm, CONSUMER_OWNER, natives::BROADCAST_FROM_SCRIPT, broadcast.clone())?;
    natives::fallback(vm, CONSUMER_OWNER, natives::BROADCAST_FROM_SCRIPT, broadcast)?;

    // Expression evaluators (Behavior_Conditional's conditions; the natives' bodies are unread, so these three are the
    // data's plain reading, UNVERIFIED): a tree evaluates its root; a compound combines its two expressions by its
    // operator enum (AND / OR by name); a physics-state expression compares the context pawn's Physics with the
    // expression's state, inverted when bIsInState is false.
    bind_fn(vm, "Engine.ExpressionTree.Evaluate", |c| {
        let me = this(c, "ExpressionTree.Evaluate")?;
        let _guard = ActiveEvalGuard::enter(me, "ExpressionTree.Evaluate")?;
        let context = c.arg(0)?.clone();
        if ow_inventory::equip::particle_effect::RequireResidentEvaluators::is_active(c.vm) {
            ow_world::world::component_setters::check_not_skipped(
                c.vm,
                me,
                "RootChild",
                ow_inventory::equip::particle_effect::GET_PARTICLE_EFFECT,
                ow_inventory::equip::particle_effect::RECORD,
            )?;
        }
        Ok(Value::Bool(match object(c.vm, me, "RootChild")? {
            Some(root) => evaluate_child(c.vm, root, context)?,
            None => true,
        }))
    })?;
    bind_fn(
        vm,
        COMPOUND_EVALUATE_PATH,
        |c| {
            if c.vm.parity == ParityMode::Off {
                return compound_evaluate_off(c);
            }
            let me = this(c, "CompoundExpressionEvaluator.Evaluate")?;
            let _guard = ActiveEvalGuard::enter(me, "CompoundExpressionEvaluator.Evaluate")?;
            let context = c.arg(0)?.clone();
            let operators = ow_behavior::provider::enum_names(
                c.vm,
                "GearboxFramework",
                "CompoundExpressionEvaluator.ECExpressionOperatorType",
            )
            .map_err(|e| crate::hit::access::error(e.to_string()))?;
            let which = integer(&required(c.vm, me, "Operator", "combat death")?);
            let name = usize::try_from(which)
                .ok()
                .and_then(|i| operators.get(i))
                .map(|n| n.to_ascii_lowercase())
                .unwrap_or_default();
            let side = |vm: &mut Vm, property: &str| -> Result<bool, VmError> {
                if ow_inventory::equip::particle_effect::RequireResidentEvaluators::is_active(vm) {
                    ow_world::world::component_setters::check_not_skipped(
                        vm,
                        me,
                        property,
                        ow_inventory::equip::particle_effect::GET_PARTICLE_EFFECT,
                        ow_inventory::equip::particle_effect::RECORD,
                    )?;
                }
                match object(vm, me, property)? {
                    Some(child) => evaluate_child(vm, child, context.clone()),
                    None => Ok(false),
                }
            };
            let first = side(c.vm, "Expression1")?;
            let second = side(c.vm, "Expression2")?;
            if name.ends_with("_and") {
                return Ok(Value::Bool(first && second));
            }
            if name.ends_with("_or") {
                return Ok(Value::Bool(first || second));
            }
            not_implemented(
                c.vm,
                &format!("CompoundExpressionEvaluator.Evaluate: operator {name}"),
                RECORD,
            )?;
            Ok(Value::Bool(false))
        },
    )?;
    bind_fn(
        vm,
        "GearboxFramework.PhysicsStateExpressionEvaluator.Evaluate",
        |c| {
            let me = this(c, "PhysicsStateExpressionEvaluator.Evaluate")?;
            let Some(context) = arg_object(c, 0)? else {
                return Ok(Value::Bool(false));
            };
            let physics = get(c.vm, context, "Physics")?;
            let state = integer(&required(c.vm, me, "PhysicsState", "combat death")?);
            let in_state = physics.is_some_and(|p| integer(&p) == state);
            let wanted = required(c.vm, me, "bIsInState", "combat death")?;
            Ok(Value::Bool(in_state == truth(c.vm, &wanted)))
        },
    )?;

    bind_presentation_no_ops(vm)?;
    for path in LOGGED_NO_OPS {
        bind_fn(vm, path, move |c| {
            note(c.vm, format!("{path} (nothing to update in the VM)"))?;
            Ok(Value::None)
        })?;
    }
    // Pawn.InitRagdoll: the host builds the ragdoll; the death clip is the host's, so it is taken as having worked
    // (the C++ reading: a presentation answer, not a game rule).
    bind_fn(vm, "Engine.Pawn.InitRagdoll", init_ragdoll)?;
    // The spawned-inventory levels are plain fields of the pawn (NATIVE_LOOT.md).
    bind_fn(vm, "WillowGame.WillowAIPawn.GetAwesomeLevel", |c| {
        let me = this(c, "GetAwesomeLevel")?;
        // An int field: the low 32 bits, as the C++ makeInt.
        Ok(Value::Int(
            get(c.vm, me, "AwesomeLevel")?.map_or(0, |v| crate::hit::access::low_i32(integer(&v))),
        ))
    })?;
    // Off binds all six `Get/SetGameStageForSpawnedInventory` keys in `crate::loot_gamestage` (zero shadow); Reference
    // keeps its existing `WillowAIPawn` binding unchanged.
    if vm.parity != ow_core::ParityMode::Off {
        bind_fn(
            vm,
            "WillowGame.WillowAIPawn.GetGameStageForSpawnedInventory",
            |c| {
                let me = this(c, "GetGameStageForSpawnedInventory")?;
                Ok(Value::Int(
                    get(c.vm, me, "GameStageForSpawnedInventory")?
                        .map_or(0, |v| crate::hit::access::low_i32(integer(&v))),
                ))
            },
        )?;
    }
    // WillowPawn/WillowAIPawn.GetItemTossVelocity and WillowAIPawn.GetClosestTossTarget in Off (toss module documentation).
    toss::register(vm)
}

pub mod toss;

/// Canonical script function path for `CompoundExpressionEvaluator.Evaluate`.
pub const COMPOUND_EVALUATE_PATH: &str = "GearboxFramework.CompoundExpressionEvaluator.Evaluate";
const RECORD_COMPOUND_OFF: &str = "docs/verification/NATIVE_SKILL_EFFECTS_AND_CONSTRAINTS.md";

fn compound_resident(vm: &Vm, o: ObjRef, what: &str) -> Result<(), VmError> {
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
            .unwrap_or_else(|| class_name(vm, o).to_string());
        return Err(NotYet::not_read(
            format!("{what}: {name} is an unloaded handle (a load is a write)"),
            RECORD_COMPOUND_OFF,
        )
        .into());
    }
    Ok(())
}

fn compound_scalar_decl<'a>(
    vm: &'a Vm,
    o: ObjRef,
    name: &str,
    what: &str,
) -> Result<(ow_object::ids::PropId, &'a ow_object::layout::PropertyDecl), VmError> {
    let class = vm.space.heap.get(o)?.class;
    let p = vm
        .space
        .prop(class, name)
        .ok_or_else(|| error(format!("{what}: {} declares no {name}", class_name(vm, o))))?;
    let d = vm
        .space
        .classes
        .decl(p)
        .ok_or_else(|| error(format!("{what}: {name} has no declaration")))?;
    if d.array_dim != 1 {
        return Err(error(format!(
            "{what}: {name} must be scalar (array_dim == 1), found {}",
            d.array_dim
        )));
    }
    if vm.defs.is_skipped_or_inherited(&vm.space, o, p) {
        return Err(NotYet::not_read(
            format!("{what}: {}.{name} was skipped during decode", class_name(vm, o)),
            RECORD_COMPOUND_OFF,
        )
        .into());
    }
    Ok((p, d))
}

fn compound_scalar_obj(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<Option<ObjRef>, VmError> {
    let (p, d) = compound_scalar_decl(vm, o, name, what)?;
    if !matches!(
        d.kind,
        ow_object::layout::PropKind::Object { .. } | ow_object::layout::PropKind::Interface { .. }
    ) {
        return Err(error(format!("{what}: {name} is not declared as an object")));
    }
    match vm.space.read(o, ow_object::ids::PropAddr::scalar(p))? {
        Value::Object(r) | Value::Interface(r) => Ok(*r),
        other => Err(error(format!("{what}: {name} holds {}, not an object", other.kind_name()))),
    }
}

/// Loads an unloaded definition handle while preserving typed `DefError::NotYet` -> `VmError::NotYet`.
fn load_typed_off(vm: &mut Vm, o: ObjRef) -> Result<(), VmError> {
    if vm.defs.is_unloaded(&vm.space, o) {
        let r = vm.defs.ensure_loaded(&mut vm.space, o);
        vm.log.extend(vm.defs.take_log());
        r?;
    }
    Ok(())
}

/// Canonical `ParityMode::Off` rule for `CompoundExpressionEvaluator.Evaluate(Object Context)`
/// (`NATIVE_SKILL_EFFECTS_AND_CONSTRAINTS.md` §3.1; UNVERIFIED):
/// `Or` (`0` or `*_or` enum) / `And` (`1` or `*_and` enum); `None` child evaluates as `true`;
/// short-circuits `And` on false `Expression1` and `Or` on true `Expression1` without evaluating `Expression2`.
/// Shared between `ow-combat::death` and `ow-skills::action_skill::effects_lifecycle`.
pub fn evaluate_compound_expression_off(
    vm: &mut Vm,
    evaluator: ObjRef,
    context: Option<ObjRef>,
) -> Result<bool, VmError> {
    let before = (
        vm.space.heap.committed_writes(),
        vm.rng.draws(),
        vm.defs.load_transitions(),
        vm.class_code_loads(),
        vm.global_slots.get(0).to_bits(),
        vm.global_slots.get(1).to_bits(),
    );
    evaluate_compound_expression_off_inner(vm, evaluator, context).map_err(|err| {
        let after = (
            vm.space.heap.committed_writes(),
            vm.rng.draws(),
            vm.defs.load_transitions(),
            vm.class_code_loads(),
            vm.global_slots.get(0).to_bits(),
            vm.global_slots.get(1).to_bits(),
        );
        match err {
            VmError::NotYet(n) if after != before => VmError::NotYet(n.after_partial_writes()),
            other => other,
        }
    })
}

fn evaluate_compound_expression_off_inner(
    vm: &mut Vm,
    evaluator: ObjRef,
    context: Option<ObjRef>,
) -> Result<bool, VmError> {
    const WHAT: &str = COMPOUND_EVALUATE_PATH;
    let _guard = ActiveEvalGuard::enter(evaluator, WHAT)?;
    let require_resident =
        ow_inventory::equip::particle_effect::RequireResidentEvaluators::is_active(vm);
    if !require_resident {
        load_typed_off(vm, evaluator)?;
    }
    compound_resident(vm, evaluator, WHAT)?;
    let expr1 = compound_scalar_obj(vm, evaluator, "Expression1", WHAT)?;
    let (op_p, op_d) = compound_scalar_decl(vm, evaluator, "Operator", WHAT)?;
    let op_kind = op_d.kind.clone();
    if !matches!(
        op_kind,
        ow_object::layout::PropKind::Byte { .. } | ow_object::layout::PropKind::ByteAttribute { .. }
    ) {
        return Err(error(format!("{WHAT}: Operator is not declared as a byte")));
    }
    let op_byte = match vm.space.read(evaluator, ow_object::ids::PropAddr::scalar(op_p))? {
        Value::Byte(b) => *b,
        other => return Err(error(format!("{WHAT}: Operator holds {}, not a byte", other.kind_name()))),
    };
    let is_and = match op_kind {
        ow_object::layout::PropKind::Byte { enum_: Some(e) }
        | ow_object::layout::PropKind::ByteAttribute { enum_: Some(e) } => {
            let name = vm
                .space
                .classes
                .enum_layout(e)
                .and_then(|l| l.values().get(usize::from(op_byte)))
                .map(|n| vm.space.names.text(*n).to_ascii_lowercase())
                .unwrap_or_default();
            if name.ends_with("_or") {
                false
            } else if name.ends_with("_and") {
                true
            } else {
                return Err(NotYet::not_ported(
                    format!("CompoundExpressionEvaluator.Evaluate: operator {name}"),
                    RECORD_COMPOUND_OFF,
                )
                .into());
            }
        }
        _ => match op_byte {
            0 => false,
            1 => true,
            _ => {
                return Err(error(format!(
                    "{WHAT}: Operator byte {op_byte} outside CompoundExpressionEvaluator operator (0 = Or, 1 = And)"
                )));
            }
        },
    };
    let eval_side = |vm: &mut Vm, child: Option<ObjRef>| -> Result<bool, VmError> {
        let Some(c_obj) = child else {
            return Ok(true);
        };
        if ow_inventory::equip::particle_effect::RequireResidentEvaluators::is_active(vm) {
            return evaluate_child(vm, c_obj, Value::Object(context));
        }
        load_typed_off(vm, c_obj)?;
        compound_resident(vm, c_obj, WHAT)?;
        let (c_class, c_state) = {
            let entry = vm.space.heap.get(c_obj)?;
            (entry.class, entry.state)
        };
        let Some(f) = vm.find_method(c_class, "Evaluate", c_state)? else {
            return Err(NotYet::not_read(
                format!("{WHAT}: {} declares no Evaluate", class_name(vm, c_obj)),
                RECORD_COMPOUND_OFF,
            )
            .into());
        };
        match vm.call(f, Some(c_obj), vec![Value::Object(context)])?.ret {
            Value::Bool(b) => Ok(b),
            other => Err(error(format!("{WHAT}: Evaluate returned {}, not a bool", other.kind_name()))),
        }
    };
    let first = eval_side(vm, expr1)?;
    if is_and && !first {
        return Ok(false);
    }
    if !is_and && first {
        return Ok(true);
    }
    let expr2 = compound_scalar_obj(vm, evaluator, "Expression2", WHAT)?;
    let second = eval_side(vm, expr2)?;
    Ok(if is_and { first && second } else { first || second })
}

/// Native callback wrapper for [`evaluate_compound_expression_off`], shared by `ow-combat` and `ow-skills`.
pub fn compound_evaluate_off(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let me = this(c, COMPOUND_EVALUATE_PATH)?;
    let ctx = if c.arg_count() > 0 && c.has(0) {
        match c.arg(0)? {
            Value::None => None,
            Value::Object(r) | Value::Interface(r) => *r,
            other => {
                return Err(error(format!(
                    "{COMPOUND_EVALUATE_PATH}: argument 0 holds {}, not an object",
                    other.kind_name()
                )));
            }
        }
    } else {
        None
    };
    Ok(Value::Bool(evaluate_compound_expression_off(c.vm, me, ctx)?))
}

#[cfg(test)]
mod tests;

/// `Pawn.InitRagdoll`'s presentation answer (COMBAT_DEATH.md: the host builds the ragdoll, so the call is taken as
/// having worked; a stand-in, not a reading). `crate::go_down` gives the `WillowPlayerPawn` key the same answer in Off.
pub(crate) fn init_ragdoll(_: &mut ow_vm::api::NativeCall<'_>) -> Result<Value, VmError> {
    Ok(Value::Bool(true))
}
