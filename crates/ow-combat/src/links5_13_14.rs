//! Owner: lane IMPL-LINKS-5-13-14-TAIL (decision 2026-12-04-02). The natives and set-up steps links 3, 5 and 13 meet
//! past link 4's swing, in `ParityMode::Off`. AI-assisted (Antigravity / Claude Opus 5.5).
//!
//! **Clean room.** Implemented from docs/verification/NATIVE_LINKS_5_13_14_TAIL.md (#821 as landed) sections 3, 4, 6, 7
//! and 8 alone; this lane did not read the executable. Section 5 (the `MountDeathNotify` order tripwire) is lane D's.
//! **Every rule is UNVERIFIED in the running game.** Reference binds nothing and installs nothing. Each field is read
//! with its declared kind, else `VmError::Script`; each object read must be resident, else `NotRead`.
//!
//! - **The death roll's engine queries** (section 3, `AmmoDropWeightAttributeValueResolver`), answered in the combat
//!   world ([`install_queries`]), load-free and write-free:
//!   - `WorldController { index }`: the world info's `ControllerList`, then each controller's `NextController`; the
//!     controller at `index`, `Ok(None)` past the end; an unloaded link [`LINK_COLD`] (`NotRead`), a loop
//!     `VmError::Script`;
//!   - `ControllerPool { resource }` of one controller: `Ok(None)` unless it is a `PlayerController` (or below, by the
//!     class table only); then the read-only `pools::existing_pool` path on its `ResourcePoolManager` (never
//!     `pools::controller_pool`, which writes the field). No manager: `Ok(None)`. A manager with no valid pool: the
//!     further provider (by fit, a driven vehicle's) is `pools::VEHICLE_POOL_LOOKUP` (`NotRead`) when the pawn is a
//!     `Vehicle`, else `Ok(None)`. A found pool's `Definition` and that definition's `Resource` must be declared
//!     objects (checked, not compared: the identity is the map's). An unloaded manager, slot pool or definition:
//!     `NotRead`.
//! - **`StatusEffectsComponent.ClearDenStats()`** (section 4): `ActiveStatusEffects` declared an array; empty does
//!   nothing; not empty [`DEN_CLEAR`] (`NotRead`).
//! - **`AdjustDamage`'s instigator factors** (section 6, stage 3 of `crate::damage`): read only from the pipeline's
//!   `DamageInstigatorWPC`, the instigator when its resident class is `WillowGame.WillowPlayerController` or below
//!   (by the class table's lookup, never a load); else 1, reading nothing ([`damage_instigator_wpc`],
//!   [`melee_factor`], [`gun_factor`]).
//! - **`PlayInjured`'s telemetry call** (section 7): the AI mind class chain's interface tables resolved at set-up
//!   ([`resolve_mind_tables`], a logged load); `GetBalancedActorTypeIdentifier()` ([`balanced_actor_type_identifier`]);
//!   `WillowLeviathanService.RecordCharacterDownEventForPlayer` under the Off-only [`DownTelemetryNoOp`] setting (the
//!   hub's ruling of 2026-12-04) a logged no-op writing nothing, else [`DOWN_TELEMETRY`] (`NotRead`).
//! - **The `injured` state's set-up** (section 8): `SkillEffectManager.NotifySkillEvent` checks `ActiveSkills`'
//!   declaration, then answers [`SKILL_EVENT`] (`NotRead`) before the dirty-bit write, since the trailing bookkeeping
//!   is not read ([`notify_skill_event`]); `AttributeDefinitionBase.ResolveContext` bound in the combat world
//!   ([`bind_resolve_context`]) with the partial-writes prefix only when one of #518's counters moved.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::rc::Rc;

use ow_attr::api::{AttrError, EngineQuery, WorldParts};
use ow_core::notyet::PARTIAL_WRITES_PREFIX;
use ow_core::{NotYet, ParityMode};
use ow_defs::DefStore;
use ow_object::heap::ObjectSpace;
use ow_object::ids::{ClassId, ObjRef, PropAddr};
use ow_object::layout::PropKind;
use ow_object::value::Value;
use ow_vm::api::{NativeCall, Vm};
use ow_vm::error::VmError;
use ow_world::actors::Actors;
use ow_world::pools::{Counters, PoolMaps};
use ow_world::query::{QueryFn, QueryKind, WorldQuery};

use crate::combat_music::{bad, member, object, read, resident, this};
use crate::hit::bind_fn;

/// The record of the rules.
pub const RECORD: &str = "docs/verification/NATIVE_LINKS_5_13_14_TAIL.md";

pub const LINK_COLD: &str = "the controller list: a controller the store has not loaded (a load is a write)";
pub const DEN_CLEAR: &str = "ClearDenStats: the per-type clear";
pub const DOWN_TELEMETRY: &str = "WillowLeviathanService.RecordCharacterDownEventForPlayer: the telemetry record";
pub const SKILL_EVENT: &str = "NotifySkillEvent: the skill handlers and the trailing bookkeeping";

pub const CLEAR_DEN_STATS: &str = "WillowGame.StatusEffectsComponent.ClearDenStats";
pub const IDENTIFIER_KEYS: [&str; 4] = [
    "Engine.IBalancedActor.GetBalancedActorTypeIdentifier",
    "WillowGame.WillowPawn.GetBalancedActorTypeIdentifier",
    "WillowGame.WillowAIPawn.GetBalancedActorTypeIdentifier",
    "WillowGame.WillowPlayerPawn.GetBalancedActorTypeIdentifier",
];
pub const IDENTIFIER_OTHER: &str = "GetBalancedActorTypeIdentifier: the IBalancedActor slot of a class outside WillowPawn";
pub const RECORD_DOWN: &str = "WillowGame.WillowLeviathanService.RecordCharacterDownEventForPlayer";
pub const NOTIFY_SKILL_EVENT: &str = "WillowGame.SkillEffectManager.NotifySkillEvent";
/// The AI mind class whose chain [`resolve_mind_tables`] resolves.
pub const MIND_CLASS: &str = "WillowGame.WillowMind";
const PLAYER_CONTROLLER: &str = "Engine.PlayerController";
const WILLOW_PLAYER_CONTROLLER: &str = "WillowGame.WillowPlayerController";
const WILLOW_PAWN: &str = "WillowGame.WillowPawn";
const WILLOW_PLAYER_PAWN: &str = "WillowGame.WillowPlayerPawn";
const VEHICLE: &str = "Engine.Vehicle";
/// The longest controller chain walked (a Rust-only bound matching `AmmoDropWeightAttributeValueResolver`).
const MAX_CONTROLLERS: usize = 4_096;

/// The harness line of [`DownTelemetryNoOp`]'s call, once per call.
pub const DOWN_LINE: &str = "harness input: WillowLeviathanService.RecordCharacterDownEventForPlayer: no telemetry \
     service in the port (no-op; the hub's ruling of 2026-12-04; UNVERIFIED)";
/// The set-up line of [`enable_down_telemetry_no_op`].
pub const DOWN_INPUT: &str = "harness input: the world turns on the character-down telemetry call's no-op stand-in \
     (the hub's ruling of 2026-12-04; UNVERIFIED)";
/// The text that starts [`resolve_mind_tables`]'s line.
pub const MIND_TABLES_INPUT: &str = "harness input: set-up interface tables of the AI mind class chain";

// --- Shared reads ---------------------------------------------------------------------------------------------------

/// `o` resident in a world given as parts (an engine-query handler): an unloaded or failed handle, or an object short
/// of its slots, is `NotRead` naming `what`.
fn resident_in(space: &ObjectSpace, defs: Option<&DefStore>, o: ObjRef, what: &'static str) -> Result<(), VmError> {
    let x = space.heap.get(o)?;
    let short = space.classes.get_layout(x.class).is_some_and(|l| x.slots.len() < l.slot_count() as usize);
    let cold = defs.is_some_and(|d| d.is_unloaded(space, o) || d.is_failed(space, o));
    if cold || short {
        return Err(NotYet::not_read(what, RECORD).into());
    }
    Ok(())
}

/// The object field `name` of `o`, declared as an object, else `VmError::Script`.
fn link(space: &ObjectSpace, o: ObjRef, name: &str, what: &str) -> Result<Option<ObjRef>, VmError> {
    let class = space.heap.get(o)?.class;
    let p = space.prop(class, name).ok_or_else(|| bad(what, format!("declares no {name}")))?;
    match (space.classes.decl(p).map(|d| &d.kind), space.read(o, PropAddr::scalar(p))?) {
        (Some(PropKind::Object { .. }), Value::Object(x)) => Ok(*x),
        _ => Err(bad(what, format!("{name} is not declared as an object"))),
    }
}

/// Whether `class` is the class at `path` or below it, by the class table's lookup only (no load).
fn class_is(space: &ObjectSpace, class: ClassId, path: &str) -> bool {
    space.classes.by_path(path).is_some_and(|b| space.classes.is_child_of(class, b))
}

/// That the class of `o` declares `name` with a kind `fits` accepts, else `VmError::Script`.
fn declared(vm: &Vm, o: ObjRef, name: &str, want: &str, fits: fn(&PropKind) -> bool, what: &str) -> Result<(), VmError> {
    let class = vm.space.heap.get(o)?.class;
    let kind = vm.space.prop(class, name).and_then(|p| vm.space.classes.decl(p)).map(|d| d.kind.clone());
    match kind {
        Some(k) if fits(&k) => Ok(()),
        other => Err(bad(what, format!("{name} is declared as {other:?}, not {want}"))),
    }
}

/// That the class of `o` declares `name` with a scalar (`array_dim == 1`) kind `fits` accepts, else `VmError::Script`.
fn scalar_declared(vm: &Vm, o: ObjRef, name: &str, want: &str, fits: fn(&PropKind) -> bool, what: &str) -> Result<(), VmError> {
    let class = vm.space.heap.get(o)?.class;
    let decl = vm.space.prop(class, name).and_then(|p| vm.space.classes.decl(p));
    match decl {
        Some(d) if d.array_dim == 1 && fits(&d.kind) => Ok(()),
        other => Err(bad(what, format!("{name} is declared as {other:?}, not scalar {want}"))),
    }
}

/// Scalar object field `name` of `o` (`array_dim == 1`, `PropKind::Object`), else `VmError::Script`.
fn scalar_object(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<Option<ObjRef>, VmError> {
    scalar_declared(vm, o, name, "an object", |k| matches!(k, PropKind::Object { .. }), what)?;
    object(vm, o, name, what)
}
/// Checks that `o` is resident (no load), for callers in sibling combat modules (`damage.rs`).
pub(crate) fn check_resident(vm: &Vm, o: ObjRef) -> Result<(), VmError> {
    resident(vm, o)
}

/// Validates that `o` declares `name` as a scalar plain byte (`PropKind::Byte`, `array_dim == 1`), else
/// `VmError::Script` (rejects `ByteAttribute` and static byte arrays).
fn scalar_byte(space: &ObjectSpace, o: ObjRef, name: &str, what: &str) -> Result<(), VmError> {
    let class = space.heap.get(o)?.class;
    let p = space.prop(class, name).ok_or_else(|| bad(what, format!("declares no {name}")))?;
    let d = space.classes.decl(p).ok_or_else(|| bad(what, format!("{name} undeclared")))?;
    if d.array_dim != 1 || !matches!(d.kind, PropKind::Byte { .. }) {
        return Err(bad(what, format!("{name} is declared as {:?}[{}], not a scalar byte", d.kind, d.array_dim)));
    }
    Ok(())
}

/// Validates that `manager` declares `ResourcePools` as a 16-element static array of object references.
fn check_resource_pools_decl(space: &ObjectSpace, manager: ObjRef, what: &str) -> Result<(), VmError> {
    let class = space.heap.get(manager)?.class;
    let p = space.prop(class, "ResourcePools").ok_or_else(|| bad(what, "declares no ResourcePools"))?;
    let d = space.classes.decl(p).ok_or_else(|| bad(what, "ResourcePools undeclared"))?;
    if d.array_dim != i32::from(ow_world::pools::POOL_SLOTS) || !matches!(d.kind, PropKind::Object { .. }) {
        return Err(bad(
            what,
            format!("ResourcePools is declared as {:?}[{}], not Object[{}]", d.kind, d.array_dim, ow_world::pools::POOL_SLOTS),
        ));
    }
    let _ = ow_world::pools::slot(space, manager, 0)?;
    Ok(())
}

// --- Section 3: the death roll's engine queries ---------------------------------------------------------------------

/// The controller at `index` of the world info's controller chain (module documentation). Reads only.
pub fn world_controller(space: &ObjectSpace, defs: Option<&DefStore>, info: ObjRef, index: u32) -> Result<Option<ObjRef>, VmError> {
    const WHAT: &str = "the world-controller query";
    resident_in(space, defs, info, "the controller list: the world info is not loaded (a load is a write)")?;
    let mut seen: BTreeSet<ObjRef> = BTreeSet::new();
    let mut cursor = link(space, info, "ControllerList", WHAT)?;
    while let Some(c) = cursor {
        if !seen.insert(c) {
            return Err(bad(WHAT, "the controller list loops"));
        }
        if seen.len() > MAX_CONTROLLERS {
            return Err(bad(WHAT, format!("the controller list exceeds the traversal limit ({MAX_CONTROLLERS})")));
        }
        resident_in(space, defs, c, LINK_COLD)?;
        if seen.len() - 1 == index as usize {
            return Ok(Some(c));
        }
        cursor = link(space, c, "NextController", WHAT)?;
    }
    Ok(None)
}

/// The pool `controller` provides for `resource` (module documentation). `slot_of` is the resource map's lookup
/// (`PoolMaps::slot`). Reads only: the controller's `ResourcePoolManager` is never written.
pub fn controller_pool(
    space: &ObjectSpace,
    defs: Option<&DefStore>,
    slot_of: impl Fn(ObjRef) -> Option<u8>,
    controller: ObjRef,
) -> Result<Option<ObjRef>, VmError> {
    const WHAT: &str = "the controller-pool query";
    resident_in(space, defs, controller, "the controller-pool query: a controller the store has not loaded (a load is a write)")?;
    let class = space.heap.get(controller)?.class;
    if !class_is(space, class, PLAYER_CONTROLLER) {
        return Ok(None);
    }
    let Some(manager) = link(space, controller, "ResourcePoolManager", WHAT)? else {
        return Ok(None);
    };
    resident_in(space, defs, manager, "the controller-pool query: a pool manager the store has not loaded (a load is a write)")?;
    // Check `ResourcePools`' declaration (16 object slots) even when the map has no entry for this manager.
    check_resource_pools_decl(space, manager, WHAT)?;
    let map_slot = slot_of(manager);
    if let Some(i) = map_slot.filter(|i| *i < ow_world::pools::POOL_SLOTS)
        && let Some(pool) = ow_world::pools::slot(space, manager, i)?
    {
        resident_in(space, defs, pool, "the controller-pool query: a pool the store has not loaded (a load is a write)")?;
        scalar_byte(space, pool, "PoolGUID", WHAT)?;
    }
    let reference = ow_world::pools::existing_pool_in(space, map_slot, manager)?;
    match reference.data {
        Some(pool) => {
            if let Some(definition) = link(space, pool, "Definition", WHAT)? {
                resident_in(space, defs, definition, "the controller-pool query: a pool definition the store has not loaded (a load is a write)")?;
                link(space, definition, "Resource", WHAT)?;
            }
            Ok(Some(pool))
        }
        None => {
            // The further provider (by fit, a driven vehicle's) is not read.
            if let Some(pawn) = link(space, controller, "Pawn", WHAT)?
                && class_is(space, space.heap.get(pawn)?.class, VEHICLE)
            {
                return Err(NotYet::not_read(ow_world::pools::VEHICLE_POOL_LOOKUP, RECORD).into());
            }
            Ok(None)
        }
    }
}

/// Registers the two engine-query handlers of section 3 in the combat world (Off only; a kind already handled keeps
/// its handler, first-wins). Needs the world's query, actor and pool-map services; a missing one registers nothing.
/// The number registered.
pub fn install_queries(vm: &mut Vm) -> Result<usize, VmError> {
    if vm.parity != ParityMode::Off {
        return Ok(0);
    }
    let (Some(query), Some(actors), Some(maps)) = (vm.service::<WorldQuery>(), vm.service::<Actors>(), vm.service::<PoolMaps>()) else {
        return Ok(0);
    };
    let mut q = query.try_borrow_mut().map_err(|_| VmError::ServiceBorrowed("WorldQuery"))?;
    let mut n = 0;
    if !q.has_handler(QueryKind::WorldController) {
        q.register(QueryKind::WorldController, world_controller_handler(actors))?;
        n += 1;
    }
    if !q.has_handler(QueryKind::ControllerPool) {
        q.register(QueryKind::ControllerPool, controller_pool_handler(maps))?;
        n += 1;
    }
    Ok(n)
}

fn world_controller_handler(actors: Rc<RefCell<Actors>>) -> QueryFn {
    Rc::new(move |q, _source, w: WorldParts<'_>| -> Result<Option<ObjRef>, AttrError> {
        let EngineQuery::WorldController { index } = q else {
            return Err(NotYet::not_ported(format!("engine query {q:?} sent to the world-controller handler"), RECORD).into());
        };
        let info = actors.try_borrow().map_err(|_| AttrError::World("the world-controller query: the actor list is borrowed".into()))?.world_info();
        let Some(info) = info else {
            return Err(NotYet::layer_absent("the world's WorldInfo (the controller list's owner)", "ow-world (World::new)", RECORD).into());
        };
        world_controller(w.space, w.defs.as_deref(), info, index).map_err(VmError::into_attr_typed)
    })
}

fn controller_pool_handler(maps: Rc<RefCell<PoolMaps>>) -> QueryFn {
    Rc::new(move |q, source, w: WorldParts<'_>| -> Result<Option<ObjRef>, AttrError> {
        let EngineQuery::ControllerPool { resource } = q else {
            return Err(NotYet::not_ported(format!("engine query {q:?} sent to the controller-pool handler"), RECORD).into());
        };
        let maps = maps.try_borrow().map_err(|_| AttrError::World("the controller-pool query: the pool map is borrowed".into()))?;
        controller_pool(w.space, w.defs.as_deref(), |m| maps.slot(m, resource), source).map_err(VmError::into_attr_typed)
    })
}

// --- Section 4: ClearDenStats ---------------------------------------------------------------------------------------

/// `ClearDenStats()` on `component` (module documentation): `Ok(())` is "nothing". Reads only.
pub fn clear_den_stats(vm: &Vm, component: ObjRef) -> Result<(), VmError> {
    const WHAT: &str = "StatusEffectsComponent.ClearDenStats";
    resident(vm, component)?;
    match read(vm, component, "ActiveStatusEffects", WHAT)? {
        (Value::Array(items), PropKind::Array(_)) if items.is_empty() => Ok(()),
        (Value::Array(_), PropKind::Array(_)) => Err(NotYet::not_read(DEN_CLEAR, RECORD).into()),
        (_, kind) => Err(bad(WHAT, format!("ActiveStatusEffects is declared as {kind:?}, not an array"))),
    }
}

// --- Section 6: AdjustDamage's instigator factors -------------------------------------------------------------------

/// Reads a scalar (`array_dim == 1`) finite float or float-attribute property on `o`, else `VmError::Script`.
fn finite_float(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<f32, VmError> {
    scalar_declared(vm, o, name, "a float attribute", |k| matches!(k, PropKind::Float | PropKind::FloatAttribute), what)?;
    match read(vm, o, name, what)? {
        (Value::Float(f), PropKind::Float | PropKind::FloatAttribute) if f.is_finite() => Ok(f),
        (Value::Float(f), PropKind::Float | PropKind::FloatAttribute) => {
            Err(bad(what, format!("{name} is not finite ({f})")))
        }
        (_, kind) => Err(bad(what, format!("{name} is declared as {kind:?}, not a float attribute"))),
    }
}

/// Load-free, strictly typed health and max-health read for `AdjustDamage` in Off (review of #824, r1 + r2): enforces
/// residency on `victim` and any in-range `HealthPool` manager/pool (an out-of-range index falls back to
/// `HealthVar`/`HealthMaxVar`, matching `pools::resolve`), validates scalar float declarations without coercing
/// non-float values, and rejects non-finite health values.
pub fn victim_health_off(vm: &Vm, victim: ObjRef) -> Result<(f32, f32), VmError> {
    const WHAT: &str = "WillowDamagePipeline.AdjustDamage";
    resident(vm, victim)?;
    let class = vm.space.heap.get(victim)?.class;
    if vm.space.prop(class, "HealthPool").is_some() {
        let (pool_ref, kind) = read(vm, victim, "HealthPool", WHAT)?;
        if !matches!(kind, PropKind::Struct(_)) {
            return Err(bad(WHAT, format!("HealthPool is declared as {kind:?}, not a struct")));
        }
        let r = ow_world::pools::read_ref(&vm.space, &pool_ref)?;
        if let Some(m) = r.manager
            && r.index < ow_world::pools::POOL_SLOTS
        {
            resident(vm, m)?;
            check_resource_pools_decl(&vm.space, m, WHAT)?;
            if let Some(p) = ow_world::pools::slot(&vm.space, m, r.index)? {
                resident(vm, p)?;
                scalar_byte(&vm.space, p, "PoolGUID", WHAT)?;
            }
        }
        return match ow_world::pools::resolve(&vm.space, r)?.1 {
            Some(pool) => Ok((finite_float(vm, pool, "CurrentValue", WHAT)?, finite_float(vm, pool, "MaxValue", WHAT)?)),
            None => Ok((finite_float(vm, victim, "HealthVar", WHAT)?, finite_float(vm, victim, "HealthMaxVar", WHAT)?)),
        };
    }
    if vm.space.prop(class, "HealthVar").is_some() || vm.space.prop(class, "HealthMaxVar").is_some() {
        return Ok((finite_float(vm, victim, "HealthVar", WHAT)?, finite_float(vm, victim, "HealthMaxVar", WHAT)?));
    }
    if class_is(&vm.space, class, "Engine.Pawn") {
        return Err(bad(WHAT, "victim Pawn declares neither HealthPool nor HealthVar"));
    }
    Ok((0.0, 0.0))
}

/// Optional object property read on `&Vm` (load-free): `None` when the class does not declare the property or it holds
/// a non-object / None value.
fn opt_object(vm: &Vm, o: ObjRef, name: &str) -> Result<Option<ObjRef>, VmError> {
    let class = vm.space.heap.get(o)?.class;
    let Some(p) = vm.space.prop(class, name) else { return Ok(None) };
    Ok(match vm.space.read(o, PropAddr::scalar(p))? {
        Value::Object(r) => *r,
        _ => None,
    })
}

/// Optional `ExpLevel` integer read on `&Vm` (load-free), matching `crate::hit::level_of`.
fn opt_exp_level(vm: &Vm, o: ObjRef) -> Result<Option<i32>, VmError> {
    let class = vm.space.heap.get(o)?.class;
    let Some(p) = vm.space.prop(class, "ExpLevel") else { return Ok(None) };
    let v = vm.space.read(o, PropAddr::scalar(p))?;
    Ok(Some(match v {
        Value::Int(i) => *i,
        Value::Byte(b) => i32::from(*b),
        Value::Float(f) => *f as i32,
        _ => 0,
    }))
}

/// Load-free Off version of `crate::hit::level_of` (review of #824, r2): uses class-table lookups (`by_path` /
/// `is_child_of`) instead of `is_player_controller` / `find_class`, so a cold class never loads.
pub fn level_of_off(vm: &Vm, actor: Option<ObjRef>) -> Result<i32, VmError> {
    let Some(actor) = actor else { return Ok(0) };
    let class = vm.space.heap.get(actor)?.class;
    if !class_is(&vm.space, class, WILLOW_PLAYER_CONTROLLER) {
        let ai_pawn = if class_is(&vm.space, class, MIND_CLASS) {
            opt_object(vm, actor, "Pawn")?
        } else if class_is(&vm.space, class, "WillowGame.WillowAIPawn") {
            Some(actor)
        } else {
            None
        };
        if let Some(pawn) = ai_pawn
            && let Some(level) = opt_exp_level(vm, pawn)?
        {
            return Ok(level);
        }
    }
    let mut current = actor;
    if let Some(controller) = opt_object(vm, current, "Controller")?
        && opt_object(vm, current, "MyWillowMind")?.is_none()
    {
        current = controller;
    }
    if let Some(info) = opt_object(vm, current, "PlayerReplicationInfo")?
        && let Some(level) = opt_exp_level(vm, info)?
    {
        return Ok(level);
    }
    let class_differs = vm.space.heap.get(current)?.class != class;
    if let Some(pawn) = opt_object(vm, current, "Pawn")?
        && class_differs
    {
        current = pawn;
    }
    Ok(opt_exp_level(vm, current)?.unwrap_or(0))
}

/// The pipeline's `DamageInstigatorWPC`: `instigator` when its class is a `WillowPlayerController` (the class table's
/// lookup only), resident, else `NotRead`; any other resident instigator, or none, None. Reads only, never loads.
/// Individual factor declarations are validated only by the branch (`gun_factor` / `melee_factor`) that reads them.
pub fn damage_instigator_wpc(vm: &Vm, instigator: Option<ObjRef>) -> Result<Option<ObjRef>, VmError> {
    let Some(inst) = instigator else { return Ok(None) };
    resident(vm, inst)?;
    let class = vm.space.heap.get(inst)?.class;
    if !class_is(&vm.space, class, WILLOW_PLAYER_CONTROLLER) {
        return Ok(None);
    }
    Ok(Some(inst))
}

/// The current finite value of the controller's float attribute `name`.
fn controller_float(vm: &Vm, wpc: ObjRef, name: &str) -> Result<f32, VmError> {
    finite_float(vm, wpc, name, "WillowDamagePipeline.AdjustDamage")
}

/// Multiplies `damage` by `factor`, rejecting non-finite inputs or a non-finite product (`VmError::Script`).
pub fn scale_damage(damage: f32, factor: f32) -> Result<f32, VmError> {
    const WHAT: &str = "WillowDamagePipeline.AdjustDamage";
    if !damage.is_finite() || !factor.is_finite() {
        return Err(bad(WHAT, format!("damage ({damage}) or factor ({factor}) is not finite")));
    }
    let scaled = damage * factor;
    if !scaled.is_finite() {
        return Err(bad(WHAT, format!("damage multiplication overflowed ({damage} * {factor})")));
    }
    Ok(scaled)
}

/// The melee factor: `AttackInjuredMeleeDamageModifier` of `wpc` when it is set and the victim's health is below 30% of
/// its maximum; otherwise 1, reading nothing more. Validates `AttackInjuredMeleeDamageModifier`'s declaration only on
/// this branch and rejects non-finite health or modifier values. Reads only.
pub fn melee_factor(vm: &Vm, wpc: Option<ObjRef>, victim: Option<ObjRef>, health: f32, max_health: f32) -> Result<f32, VmError> {
    const WHAT: &str = "WillowDamagePipeline.AdjustDamage";
    let (Some(wpc), Some(victim)) = (wpc, victim) else { return Ok(1.0) };
    resident(vm, victim)?;
    if !health.is_finite() || !max_health.is_finite() {
        return Err(bad(WHAT, format!("victim health ({health}) or max health ({max_health}) is not finite")));
    }
    let float = |k: &PropKind| matches!(k, PropKind::Float | PropKind::FloatAttribute);
    scalar_declared(vm, wpc, "AttackInjuredMeleeDamageModifier", "a float attribute", float, WHAT)?;
    let threshold = crate::damage::INJURED_SHARE * max_health;
    if !threshold.is_finite() {
        return Err(bad(WHAT, format!("injured threshold ({threshold}) is not finite")));
    }
    if max_health > 0.0 && health < threshold {
        return controller_float(vm, wpc, "AttackInjuredMeleeDamageModifier");
    }
    Ok(1.0)
}

/// The bullet factor: with `wpc` set and the victim's health share above its `TargetMinHealthDamageBoostPercent`,
/// its `TargetOverMinHealthGunDamageMultiplier`; otherwise 1 (with no `wpc` the stage's bullet branch is skipped).
/// Validates the two gun declarations only on this branch and rejects non-finite inputs. Reads only.
pub fn gun_factor(vm: &Vm, wpc: Option<ObjRef>, victim: Option<ObjRef>, health: f32, max_health: f32) -> Result<f32, VmError> {
    const WHAT: &str = "WillowDamagePipeline.AdjustDamage";
    let (Some(wpc), Some(victim)) = (wpc, victim) else { return Ok(1.0) };
    resident(vm, victim)?;
    if !health.is_finite() || !max_health.is_finite() {
        return Err(bad(WHAT, format!("victim health ({health}) or max health ({max_health}) is not finite")));
    }
    let float = |k: &PropKind| matches!(k, PropKind::Float | PropKind::FloatAttribute);
    scalar_declared(vm, wpc, "TargetMinHealthDamageBoostPercent", "a float attribute", float, WHAT)?;
    scalar_declared(vm, wpc, "TargetOverMinHealthGunDamageMultiplier", "a float attribute", float, WHAT)?;
    if max_health > 0.0 {
        let ratio = health / max_health;
        if !ratio.is_finite() {
            return Err(bad(WHAT, format!("victim health share ({health} / {max_health}) is not finite")));
        }
        if ratio > controller_float(vm, wpc, "TargetMinHealthDamageBoostPercent")? {
            return controller_float(vm, wpc, "TargetOverMinHealthGunDamageMultiplier");
        }
    }
    Ok(1.0)
}

// --- Section 7: PlayInjured's telemetry call ------------------------------------------------------------------------

/// The combat world's set-up for the killer's `QueryInterface(IBalancedActor)` (section 7, step 1): the interface
/// entries of [`MIND_CLASS`]'s chain resolved ([`Vm::resolve_interface_tables`], a load), logged as an UNVERIFIED
/// harness input. A class not in the class table resolves nothing (logged). Off only. The number resolved.
pub fn resolve_mind_tables(vm: &mut Vm) -> Result<usize, VmError> {
    if vm.parity != ParityMode::Off {
        return Ok(0);
    }
    let Some(class) = vm.space.classes.by_path(MIND_CLASS) else {
        vm.log.push(format!("{MIND_TABLES_INPUT} ({MIND_CLASS}): the class is not loaded, nothing resolved"));
        return Ok(0);
    };
    let n = vm.resolve_interface_tables(class);
    let left = vm.unresolved_interface_entries(class);
    vm.log.push(format!(
        "{MIND_TABLES_INPUT} ({MIND_CLASS}): {n} entries resolved at set-up, {left} left unresolved (a load; UNVERIFIED \
         stand-in for the game having them resolved)"
    ));
    Ok(n)
}

/// The name `o`'s identifier gives: None for none; a resident object's name (every object of the port's heap is
/// registered, so the engine's "<uninitialized>" text does not arise here). Reads only.
fn identifier_of(vm: &Vm, o: Option<ObjRef>) -> Result<Option<String>, VmError> {
    let Some(o) = o else { return Ok(None) };
    resident(vm, o)?;
    Ok(Some(vm.space.names.text(vm.space.heap.get(o)?.name).into_owned()))
}

/// `GetBalancedActorTypeIdentifier()` (section 7, step 2), dispatched on the receiver's resident class (load-free):
/// `WillowPlayerPawn` (or below) gives the name of its `ObjectArchetype` (declared an object); `WillowPawn` (and
/// `WillowAIPawn`) gives the name of `BalanceDefinitionState.BalanceDefinition` (a struct whose first field,
/// `BalanceDefinition`, is an object); any other class is [`IDENTIFIER_OTHER`] (`NotRead`). Reads only.
pub fn balanced_actor_type_identifier(vm: &Vm, pawn: ObjRef) -> Result<Option<String>, VmError> {
    const WHAT: &str = "WillowPawn.GetBalancedActorTypeIdentifier";
    resident(vm, pawn)?;
    let class = vm.space.heap.get(pawn)?.class;
    if class_is(&vm.space, class, WILLOW_PLAYER_PAWN) {
        // Validate `ObjectArchetype`'s scalar declaration, then prefer the heap's recorded spawn template over the
        // copied slot (review of #824, r1 + r2).
        let slot = scalar_object(vm, pawn, "ObjectArchetype", WHAT)?;
        let archetype = vm.space.heap.get(pawn)?.archetype.or(slot);
        return identifier_of(vm, archetype);
    }
    if !class_is(&vm.space, class, WILLOW_PAWN) {
        return Err(NotYet::not_read(IDENTIFIER_OTHER, RECORD).into());
    }
    let (state, kind) = read(vm, pawn, "BalanceDefinitionState", WHAT)?;
    let PropKind::Struct(ty) = kind else {
        return Err(bad(WHAT, format!("BalanceDefinitionState is declared as {kind:?}, not a struct")));
    };
    let first = vm.space.classes.struct_layout(ty).and_then(|l| l.fields().next().map(|(_, d)| (d.name, d.kind.clone())));
    let fits = first.is_some_and(|(n, k)| vm.space.names.text(n) == "BalanceDefinition" && matches!(k, PropKind::Object { .. }));
    if !fits {
        return Err(bad(WHAT, "BalanceDefinitionState's first field is not an object BalanceDefinition"));
    }
    let (definition, _) = member(vm, &state, "BalanceDefinition", WHAT)?;
    let Value::Object(definition) = definition else {
        return Err(bad(WHAT, "BalanceDefinitionState.BalanceDefinition does not hold an object"));
    };
    identifier_of(vm, definition)
}

/// The answer as the declared function returns it: a name (None as `None`) or a string (None as empty).
fn identifier_value(c: &mut NativeCall<'_>, id: Option<String>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowPawn.GetBalancedActorTypeIdentifier";
    let kind = c.vm.function(c.function).and_then(|d| d.result.as_ref()).map(|r| r.kind.clone());
    match kind {
        Some(PropKind::Name) => Ok(Value::Name(c.vm.space.names.intern(id.as_deref().unwrap_or("None")))),
        Some(PropKind::Str) => Ok(Value::Str(id.unwrap_or_default().into())),
        other => Err(bad(WHAT, format!("the function returns {other:?}, not a name or a string"))),
    }
}

/// The hub's ruling of 2026-12-04 on section 7, step 3: the character-down telemetry call is a logged no-op (a VM
/// service; its presence turns it on). Off only; the slice's combat set-up turns it on.
#[derive(Debug, Clone, Copy, Default)]
pub struct DownTelemetryNoOp;

/// Turns [`DownTelemetryNoOp`] on, logging [`DOWN_INPUT`] (Off only, else a registration refusal; twice is a
/// registration refusal too).
pub fn enable_down_telemetry_no_op(vm: &mut Vm) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Err(VmError::Registration {
            key: "DownTelemetryNoOp".to_string(),
            reason: "the down telemetry no-op is an Off harness setting; Reference binds nothing",
        });
    }
    vm.add_service(DownTelemetryNoOp)?;
    vm.log.push(DOWN_INPUT.to_string());
    Ok(())
}

/// `RecordCharacterDownEventForPlayer(...)` (static): with [`DownTelemetryNoOp`], [`DOWN_LINE`] logged and nothing
/// written; without it [`DOWN_TELEMETRY`] (`NotRead`).
pub fn record_character_down(vm: &mut Vm) -> Result<(), VmError> {
    if vm.service::<DownTelemetryNoOp>().is_none() {
        return Err(NotYet::not_read(DOWN_TELEMETRY, RECORD).into());
    }
    vm.log.push(DOWN_LINE.to_string());
    Ok(())
}

// --- Section 8: the injured state's set-up --------------------------------------------------------------------------

/// `SkillEffectManager.NotifySkillEvent(...)` on `manager` (module documentation): `ActiveSkills` declared an array of
/// objects, else `VmError::Script`; then [`SKILL_EVENT`] (`NotRead`), decided before the dirty-bit write. Reads only.
pub fn notify_skill_event(vm: &Vm, manager: ObjRef) -> Result<(), VmError> {
    const WHAT: &str = "SkillEffectManager.NotifySkillEvent";
    resident(vm, manager)?;
    let is_obj_array = |k: &PropKind| matches!(k, PropKind::Array(inner) if matches!(**inner, PropKind::Object { .. }));
    declared(vm, manager, "ActiveSkills", "an array of objects", is_obj_array, WHAT)?;
    Err(NotYet::not_read(SKILL_EVENT, RECORD).into())
}

/// `e` with the partial-writes prefix decided by #518's counters (section 8): a `NotYet` loses a prefix it carries,
/// then gets it once iff a counter moved since `before`; its kind and record are kept. Any other error as it is.
pub fn counted_prefix(vm: &Vm, before: Counters, e: VmError) -> VmError {
    let VmError::NotYet(n) = e else { return e };
    let bare = match n.what.strip_prefix(PARTIAL_WRITES_PREFIX) {
        Some(rest) => NotYet::new(rest.to_string(), n.missing, n.record),
        None => n,
    };
    let bare: VmError = bare.into();
    ow_world::pools::after_counted_writes(vm, before, bare)
}

/// Binds `AttributeDefinitionBase.ResolveContext` in the combat world (Off only, keep-existing): the shared wrapper
/// (`ow_inventory::equip::natives::resolve_context_native`) with its refusal's prefix decided by [`counted_prefix`].
pub fn bind_resolve_context(vm: &mut Vm) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Ok(());
    }
    use ow_inventory::equip::natives::{RESOLVE_CONTEXT_FUNCTION, resolve_context_native};
    bind_fn(vm, RESOLVE_CONTEXT_FUNCTION, |c| {
        let before = Counters::read(c.vm);
        resolve_context_native(c).map_err(|e| counted_prefix(c.vm, before, e))
    })
}

/// Binds the natives of sections 4, 7 and 8 in Off (keep-existing).
pub fn register(vm: &mut Vm) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Ok(());
    }
    bind_fn(vm, CLEAR_DEN_STATS, |c| {
        clear_den_stats(c.vm, this(c, "ClearDenStats")?)?;
        Ok(Value::None)
    })?;
    for key in IDENTIFIER_KEYS {
        bind_fn(vm, key, |c| {
            let id = balanced_actor_type_identifier(c.vm, this(c, "GetBalancedActorTypeIdentifier")?)?;
            identifier_value(c, id)
        })?;
    }
    bind_fn(vm, RECORD_DOWN, |c| {
        record_character_down(c.vm)?;
        Ok(Value::None)
    })?;
    bind_fn(vm, NOTIFY_SKILL_EVENT, |c| {
        notify_skill_event(c.vm, this(c, "NotifySkillEvent")?)?;
        Ok(Value::None)
    })
}

#[cfg(test)]
#[path = "links5_13_14_tests.rs"]
mod tests;
