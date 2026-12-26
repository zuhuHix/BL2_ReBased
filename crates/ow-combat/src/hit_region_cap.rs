//! Owner: lane IMPL-LINKS-3-4-TAIL, extended by lane IMPL-HIT-REGION-CAP-GAPS. `AdjustDamage`'s hit-region cap
//! (stage 13): the hit-region consumer's `AddDamageToHitRegion`, in `ParityMode::Off`. AI-assisted (Claude Code /
//! Antigravity).
//!
//! **Clean room.** Implemented from `docs/verification/NATIVE_LINKS_3_4_TAIL.md` section 4 (#812) and
//! `docs/verification/NATIVE_COMPONENT_ATTACH_AND_HIT_REGION_CAP_GAPS.md` section 3 (decision `2026-12-05-86`,
//! implemented in decision `2026-12-05-88`) alone; this lane did not read the executable. **Every rule is UNVERIFIED
//! in the running game.**
//!
//! [`cap`] / [`cap_with`] is a plan and a commit. **The plan** reads only, validates scalar (`array_dim == 1`)
//! declarations, and raises every refusal before anything is written:
//! - the region resident, `bTrackDamage` clear: nothing;
//! - **3-family `IHitRegionConsumer` dispatch** (`HR1`): `WillowGame.WillowPawn`, `WillowGame.WillowVehicle`, and
//!   `WillowGame.WillowInteractiveObject` (and all subclasses) are accepted consumers; any other actor class is an
//!   exact write-free no-op (`D` unchanged, zero writes). `MyHitRegionHelper` None: nothing; else helper resident.
//!   **`GetHealthValuesForOwner`:** `Engine.Pawn` (covering `WillowPawn` and `WillowVehicle`) uses `(health, max_health)`;
//!   otherwise a consumer with scalar `bIsWillowInteractiveObject == true` uses `(health, max_health)`, else `(0, 0)`.
//! - the region's share `M` (maximum health, times `HitRegionHealthScaleAttribute` with `bScaleHealthWithAttribute`,
//!   times `OwnerHealthPercent` when independent, else times a positive `PercentOfMaxHealthLimit`), the record's
//!   remainder, and the spent-region, limit, and allowed-type rules on `D`;
//! - **step 8 `SeqEvent_TakeHitRegionDamage.HandleDamage`** (`HR2`): scans `Owner.GeneratedEvents` in array order for
//!   `WillowGame.SeqEvent_TakeHitRegionDamage`, evaluates all 6 write-free early-exit gates (`bEnabled`,
//!   `(int)D < MinDamageAmount`, `IsValidDamageType`, `IsValidDamageTypeDefinition`, `bPlayerOnly && !IsPlayer`),
//!   accumulates `CurrentDamage` cumulatively per event (`UsePercentOfMaxHealthLimit` on `Pawn` vs `DamageThreshold`),
//!   and stops with `NotPorted` ([`KISMET`]) only when `CurrentDamage >= target - 0.001` **and** a `WorldInfo` is
//!   present (without `WorldInfo`, `CheckActivate` does not run and the accumulated `CurrentDamage` is stored);
//! - **step 9 reactions and region death** (`HR3`–`HR5`, with `M > 0`): evaluates `bOnlyTriggeredOnOwnerDeath`
//!   (ignoring `bDamageThreshold` when set), threshold/repeatability, and `DamageTriggers` (`GoreTriggerData`
//!   `HealthPctDamageThreshold`, `DamageTypeTrigger`, `DamageSourceTrigger`). When a reaction fires, classifies by
//!   consumer and reachable effects: refuses with `NotPorted` ([`BEHAVIORS`]) on `bCensored == true`, non-empty
//!   `BehaviorProviderDefinition.BehaviorSequences`, any uncensored `WillowInteractiveObject` reaction, or a
//!   `WillowPawn` reaction that is dying or has non-null `DamageSpecialMove`; commits directly for uncensored
//!   `WillowVehicle` (regardless of `DamageSpecialMove`) and non-dying `WillowPawn` with `DamageSpecialMove == None`
//!   (empty/null `BehaviorProviderDefinition`), planning `LastPctHealthForRunDamageTriggeredBehaviors[i] = after` and
//!   (for authority `WillowPawn`, `Role == ROLE_Authority (3)`) `ReplicatedGoreEffect` + `bNetDirty = true`. On region
//!   death (`left <= 0.001 && !bHasGored`), skips null entries in `RegionDeathBehaviors` (non-null stops with
//!   `NotPorted`), stops with `NotPorted` when `BehaviorProviderDefinition.BehaviorSequences` is non-empty, and
//!   otherwise sets `Damage := M` and `bHasGored := true`;
//! - **step 10 independent region & 12-class `Controller` damage-number dispatch** (`HR6`): when `bUseIndependentHealth`,
//!   `bShowDamageNumbers`, and `InstigatedBy != None`: non-Willow controllers (9 classes) and `WillowMind` without a
//!   `WillowAIPawn` holding a non-null `PlayerMaster` are exact write-free no-ops; `WillowPlayerController` (including
//!   `WillowPendingLevelPlayerController`) and mastered `WillowMind` (forwarding to a `WillowPlayerController`
//!   `PlayerMaster`) refuse write-free with `NotPorted` ([`DAMAGE_NUMBERS`]) until target display eligibility and
//!   multi-match coalesce slot selection are established. Sets `D := 0`.
//!
//! **The commit** dry-runs every pending write in [`check_commit`] and writes any Kismet `CurrentDamage` updates,
//! authority `WillowPawn` `ReplicatedGoreEffect` / `bNetDirty` updates, and `HitRegionDamageList` in [`commit_cap`]
//! (with `after_partial_writes` on any error after the first write).

use ow_core::{NotYet, ParityMode};
use ow_object::ids::{ClassId, ObjRef, PropAddr, PropId, StructId};
use ow_object::layout::PropKind;
use ow_object::value::Value;
use ow_vm::api::Vm;
use ow_vm::error::VmError;

use crate::combat_music::{bad, is_a, path};
use crate::links34_tail::finite;

/// The original record of the rule.
pub const RECORD: &str = "docs/verification/NATIVE_LINKS_3_4_TAIL.md (section 4)";
/// The gaps record closing all 6 `NotRead` stops in this module.
pub const GAPS_RECORD: &str = "docs/verification/NATIVE_COMPONENT_ATTACH_AND_HIT_REGION_CAP_GAPS.md (section 3)";
pub const CONSUMER: &str = "AddDamageToHitRegion: the hit-region consumer of a class other than WillowPawn";
pub const KISMET: &str = "AddDamageToHitRegion: the hit-region Kismet event (SeqEvent_TakeHitRegionDamage)";
pub const BEHAVIORS: &str = "AddDamageToHitRegion: the hit region's behaviours";
pub const DAMAGE_NUMBERS: &str = "AddDamageToHitRegion: the hit region's damage-number notification";

/// Payload passed to [`KismetHitRegionHookOff`] when a `SeqEvent_TakeHitRegionDamage` meets its threshold with
/// a `WorldInfo` present (`NATIVE_COMPONENT_ATTACH_AND_HIT_REGION_CAP_GAPS.md` §3.3, UNVERIFIED in the running game).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HitRegionKismetTrigger {
    pub event: ObjRef,
    pub victim: ObjRef,
    pub world_info: ObjRef,
    pub instigator: Option<ObjRef>,
    pub hit_region: ObjRef,
    pub damage_type: Option<ClassId>,
    pub type_definition: Option<ObjRef>,
    /// Accumulated `CurrentDamage` at threshold crossing (before optional reset to `0.0` on activation).
    pub damage_taken: f32,
}

/// Off-only VM service hook for `SeqEvent_TakeHitRegionDamage` threshold activation (`CheckActivate`) when a
/// `WorldInfo` is present (UNVERIFIED in the running game). Returning `Ok(true)` resets `event.CurrentDamage` to
/// `0.0`; returning `Ok(false)` preserves the accumulated `CurrentDamage`. Without this service registered,
/// threshold crossing with `WorldInfo` retains its strict write-free `NotYet::not_ported(KISMET)` refusal.
#[derive(Clone, Copy)]
pub struct KismetHitRegionHookOff(
    pub fn(&mut Vm, &HitRegionKismetTrigger) -> Result<bool, VmError>,
);

pub(crate) fn kismet_hit_region_hook_off(
    vm: &Vm,
) -> Result<Option<fn(&mut Vm, &HitRegionKismetTrigger) -> Result<bool, VmError>>, VmError> {
    if vm.parity != ParityMode::Off {
        return Ok(None);
    }
    match vm.service::<KismetHitRegionHookOff>() {
        Some(svc) => Ok(Some(
            svc.try_borrow()
                .map_err(|_| VmError::ServiceBorrowed("KismetHitRegionHookOff"))?
                .0,
        )),
        None => Ok(None),
    }
}

const WHAT: &str = "HitRegionHelper.AddDamageToHitRegion";
const KISMET_CLASS: &str = "WillowGame.SeqEvent_TakeHitRegionDamage";
const WILLOW_PAWN: &str = "WillowGame.WillowPawn";
const WILLOW_VEHICLE: &str = "WillowGame.WillowVehicle";
const WILLOW_INTERACTIVE_OBJECT: &str = "WillowGame.WillowInteractiveObject";
const WILLOW_MIND: &str = "WillowGame.WillowMind";
const WILLOW_AI_PAWN: &str = "WillowGame.WillowAIPawn";
const WILLOW_PLAYER_CONTROLLER: &str = "WillowGame.WillowPlayerController";
const ROLE_AUTHORITY: u8 = 3;

/// `o` resident without loading: unloaded, failed, or slotless/no-layout stops with `NotPorted`.
fn resident(vm: &Vm, o: ObjRef) -> Result<(), VmError> {
    let x = vm.space.heap.get(o)?;
    let slotless = vm.space.classes.get_layout(x.class).map_or(true, |l| x.slots.len() < l.slot_count() as usize);
    if vm.defs.is_unloaded(&vm.space, o) || vm.defs.is_failed(&vm.space, o) || slotless {
        let name = vm.defs.handle_path(o).unwrap_or_else(|| path(vm, o));
        return Err(NotYet::not_ported(
            format!("{name}: an object the store has not loaded (a load is a write)"),
            GAPS_RECORD,
        )
        .into());
    }
    Ok(())
}

/// Scalar (`array_dim == 1`) property `name` on `o`: its `PropId` and declared `PropKind` (schema only).
fn read_scalar_schema(vm: &Vm, o: ObjRef, name: &str) -> Result<(PropId, PropKind), VmError> {
    let class = vm.space.heap.get(o)?.class;
    let p = vm.space.prop(class, name).ok_or_else(|| bad(WHAT, format!("{} declares no {name}", path(vm, o))))?;
    let d = vm.space.classes.decl(p).ok_or_else(|| bad(WHAT, format!("{name} undeclared")))?;
    if d.array_dim != 1 {
        return Err(bad(WHAT, format!("{name} is a fixed array of {}, not a scalar property", d.array_dim)));
    }
    Ok((p, d.kind.clone()))
}

fn check_not_skipped(vm: &Vm, o: ObjRef, p: PropId, name: &str) -> Result<(), VmError> {
    if vm.parity == ParityMode::Off && vm.defs.is_skipped_or_inherited(&vm.space, o, p) {
        return Err(NotYet::not_read(
            format!("{WHAT}: {}'s {name} was skipped when decoded", path(vm, o)),
            GAPS_RECORD,
        )
        .into());
    }
    Ok(())
}

/// Scalar (`array_dim == 1`) property `name` on `o`: its `PropId`, value, and declared `PropKind`, guarding against
/// skipped-decode tags in `ParityMode::Off`.
fn read_scalar(vm: &Vm, o: ObjRef, name: &str) -> Result<(PropId, Value, PropKind), VmError> {
    let (p, kind) = read_scalar_schema(vm, o, name)?;
    check_not_skipped(vm, o, p, name)?;
    Ok((p, vm.space.read(o, PropAddr::scalar(p))?.clone(), kind))
}

fn boolean_scalar(vm: &Vm, o: ObjRef, name: &str) -> Result<bool, VmError> {
    match read_scalar(vm, o, name)? {
        (_, Value::Bool(b), PropKind::Bool) => Ok(b),
        (_, _, kind) => Err(bad(WHAT, format!("{name} is declared as {kind:?}, not a bool"))),
    }
}

fn float_scalar(vm: &Vm, o: ObjRef, name: &str) -> Result<(PropId, f32), VmError> {
    match read_scalar(vm, o, name)? {
        (p, Value::Float(f), PropKind::Float) => Ok((p, f)),
        (_, _, kind) => Err(bad(WHAT, format!("{name} is declared as {kind:?}, not a float"))),
    }
}

fn byte_scalar(vm: &Vm, o: ObjRef, name: &str) -> Result<u8, VmError> {
    match read_scalar(vm, o, name)? {
        (_, Value::Byte(b), PropKind::Byte { .. }) => Ok(b),
        (_, _, kind) => Err(bad(WHAT, format!("{name} is declared as {kind:?}, not a byte"))),
    }
}

fn object_scalar(vm: &Vm, o: ObjRef, name: &str) -> Result<Option<ObjRef>, VmError> {
    match read_scalar(vm, o, name)? {
        (_, Value::Object(x), PropKind::Object { .. }) => Ok(x),
        (_, _, kind) => Err(bad(WHAT, format!("{name} is declared as {kind:?}, not an object"))),
    }
}

fn objects(vm: &Vm, o: ObjRef, name: &str) -> Result<Vec<Option<ObjRef>>, VmError> {
    match read_scalar(vm, o, name)? {
        (_, Value::Array(items), PropKind::Array(inner)) if matches!(*inner, PropKind::Object { .. }) => items
            .iter()
            .map(|v| match v {
                Value::Object(x) => Ok(*x),
                other => Err(bad(WHAT, format!("{name} holds {}", other.kind_name()))),
            })
            .collect(),
        (_, _, kind) => Err(bad(WHAT, format!("{name} is declared as {kind:?}, not an array of objects"))),
    }
}

fn classes_array(vm: &Vm, o: ObjRef, name: &str) -> Result<Vec<Option<ClassId>>, VmError> {
    match read_scalar(vm, o, name)? {
        (_, Value::Array(items), PropKind::Array(inner)) if matches!(*inner, PropKind::Class { .. }) => items
            .iter()
            .map(|v| match v {
                Value::Class(c) => Ok(*c),
                other => Err(bad(WHAT, format!("{name} holds {}", other.kind_name()))),
            })
            .collect(),
        (_, _, kind) => Err(bad(WHAT, format!("{name} is declared as {kind:?}, not an array of classes"))),
    }
}

fn structs(vm: &Vm, o: ObjRef, name: &str) -> Result<(Vec<Value>, StructId), VmError> {
    match read_scalar(vm, o, name)? {
        (_, Value::Array(items), PropKind::Array(inner)) => match *inner {
            PropKind::Struct(id) => Ok(((*items).clone(), id)),
            kind => Err(bad(WHAT, format!("{name} is declared as an array of {kind:?}, not of structs"))),
        },
        (_, _, kind) => Err(bad(WHAT, format!("{name} is declared as {kind:?}, not an array of structs"))),
    }
}

/// Scalar (`array_dim == 1`) field `name` of struct `v`: its value and declared `PropKind`.
fn member_scalar(vm: &Vm, v: &Value, name: &str) -> Result<(Value, PropKind), VmError> {
    let s = v.as_struct().ok_or_else(|| bad(WHAT, format!("a {name} holder is not a struct")))?;
    let id = vm.space.names.find(name).ok_or_else(|| bad(WHAT, format!("the struct declares no {name}")))?;
    let (i, d) = vm
        .space
        .classes
        .struct_layout(s.ty)
        .and_then(|l| l.field(id))
        .ok_or_else(|| bad(WHAT, format!("the struct declares no {name}")))?;
    if d.array_dim != 1 {
        return Err(bad(WHAT, format!("{name} is a fixed array of {}, not a scalar field", d.array_dim)));
    }
    let val = s.fields.get(i as usize).cloned().ok_or_else(|| bad(WHAT, format!("no {name} slot")))?;
    Ok((val, d.kind.clone()))
}

fn m_float(vm: &Vm, v: &Value, name: &str) -> Result<f32, VmError> {
    match member_scalar(vm, v, name)? {
        (Value::Float(f), PropKind::Float) => Ok(f),
        (_, kind) => Err(bad(WHAT, format!("{name} is declared as {kind:?}, not a float"))),
    }
}

fn m_bool(vm: &Vm, v: &Value, name: &str) -> Result<bool, VmError> {
    match member_scalar(vm, v, name)? {
        (Value::Bool(b), PropKind::Bool) => Ok(b),
        (_, kind) => Err(bad(WHAT, format!("{name} is declared as {kind:?}, not a bool"))),
    }
}

fn m_int(vm: &Vm, v: &Value, name: &str) -> Result<i32, VmError> {
    match member_scalar(vm, v, name)? {
        (Value::Int(i), PropKind::Int) => Ok(i),
        (_, kind) => Err(bad(WHAT, format!("{name} is declared as {kind:?}, not an int"))),
    }
}

fn m_struct(vm: &Vm, v: &Value, name: &str) -> Result<Value, VmError> {
    match member_scalar(vm, v, name)? {
        (val, PropKind::Struct(_)) => Ok(val),
        (_, kind) => Err(bad(WHAT, format!("{name} is declared as {kind:?}, not a struct"))),
    }
}

fn m_object(vm: &Vm, v: &Value, name: &str) -> Result<Option<ObjRef>, VmError> {
    match member_scalar(vm, v, name)? {
        (Value::Object(o), PropKind::Object { .. }) => Ok(o),
        (_, kind) => Err(bad(WHAT, format!("{name} is declared as {kind:?}, not an object"))),
    }
}

fn m_class(vm: &Vm, v: &Value, name: &str) -> Result<Option<ClassId>, VmError> {
    match member_scalar(vm, v, name)? {
        (Value::Class(c), PropKind::Class { .. }) => Ok(c),
        (_, kind) => Err(bad(WHAT, format!("{name} is declared as {kind:?}, not a class"))),
    }
}

fn m_floats(vm: &Vm, v: &Value, name: &str) -> Result<Vec<f32>, VmError> {
    match member_scalar(vm, v, name)? {
        (Value::Array(items), PropKind::Array(inner)) if matches!(*inner, PropKind::Float) => items
            .iter()
            .map(|x| match x {
                Value::Float(f) => Ok(*f),
                other => Err(bad(WHAT, format!("{name} entry holds {}, not a float", other.kind_name()))),
            })
            .collect(),
        (_, kind) => Err(bad(WHAT, format!("{name} is declared as {kind:?}, not an array of floats"))),
    }
}

fn m_array(vm: &Vm, v: &Value, name: &str) -> Result<Vec<Value>, VmError> {
    match member_scalar(vm, v, name)? {
        (Value::Array(items), PropKind::Array(_)) => Ok((*items).clone()),
        (_, kind) => Err(bad(WHAT, format!("{name} is declared as {kind:?}, not an array"))),
    }
}

/// `v` with scalar (`array_dim == 1`) field `name` set to `x`.
fn with_field(vm: &Vm, v: &mut Value, name: &str, x: Value) -> Result<(), VmError> {
    let id = vm.space.names.find(name).ok_or_else(|| bad(WHAT, format!("no {name}")))?;
    let s = v.struct_mut().ok_or_else(|| bad(WHAT, "a record is not a struct"))?;
    let (i, d) = vm
        .space
        .classes
        .struct_layout(s.ty)
        .and_then(|l| l.field(id))
        .ok_or_else(|| bad(WHAT, format!("no {name}")))?;
    if d.array_dim != 1 {
        return Err(bad(WHAT, format!("{name} is a fixed array of {}, not a scalar field", d.array_dim)));
    }
    let slot = s.fields.get_mut(i as usize).ok_or_else(|| bad(WHAT, format!("no {name} slot")))?;
    *slot = x;
    Ok(())
}

/// `v` is one of the 3 cooked `IHitRegionConsumer` native class families.
fn is_hit_region_consumer(vm: &Vm, victim: ObjRef) -> Result<bool, VmError> {
    Ok(is_a(vm, victim, WILLOW_PAWN)?
        || is_a(vm, victim, WILLOW_VEHICLE)?
        || is_a(vm, victim, WILLOW_INTERACTIVE_OBJECT)?)
}

/// `HitRegionHelper.GetHealthValuesForOwner` (section 3.2): `Pawn` (covering `WillowPawn` and `WillowVehicle`) uses
/// `(health, max_health)`; else `bIsWillowInteractiveObject == true` uses `(health, max_health)`; else `(0, 0)`.
fn owner_health(vm: &Vm, victim: ObjRef, health: f32, max_health: f32) -> Result<(f32, f32), VmError> {
    let health = finite(WHAT, "the owner's health", health)?;
    let max_health = finite(WHAT, "the owner's maximum health", max_health)?;
    if is_a(vm, victim, "Engine.Pawn")? {
        return Ok((health, max_health));
    }
    if boolean_scalar(vm, victim, "bIsWillowInteractiveObject")? {
        return Ok((health, max_health));
    }
    Ok((0.0, 0.0))
}

/// `Actor.IsPlayer()` for `SeqEvent_TakeHitRegionDamage` gate 6 (`bPlayerOnly`).
fn is_player_actor(vm: &Vm, actor: ObjRef) -> Result<bool, VmError> {
    if is_a(vm, actor, "Engine.Controller")? {
        resident(vm, actor)?;
        return boolean_scalar(vm, actor, "bIsPlayer");
    }
    if is_a(vm, actor, "Engine.Pawn")? {
        resident(vm, actor)?;
        if let Some(ctrl) = object_scalar(vm, actor, "Controller")? {
            resident(vm, ctrl)?;
            return boolean_scalar(vm, ctrl, "bIsPlayer");
        }
    }
    Ok(false)
}

/// Resolves the sequence world (`WorldInfo`) without loading: checks `Actors::world_info()`, then
/// `victim.WorldInfo` (if declared), then `event.WorldInfo` (if declared).
fn sequence_world_info(vm: &Vm, victim: ObjRef, event: ObjRef) -> Result<Option<ObjRef>, VmError> {
    if let Some(a) = vm.service::<ow_world::actors::Actors>()
        && let Some(wi) = a.try_borrow().map_err(|_| VmError::ServiceBorrowed("Actors"))?.world_info()
    {
        return Ok(Some(wi));
    }
    for obj in [victim, event] {
        let class = vm.space.heap.get(obj)?.class;
        if vm.space.prop(class, "WorldInfo").is_some()
            && let Some(wi) = object_scalar(vm, obj, "WorldInfo")?
        {
            return Ok(Some(wi));
        }
    }
    Ok(None)
}

/// Returns `true` when `victim.GeneratedEvents` (if declared on `victim`) contains at least one enabled
/// `SeqEvent_TakeHitRegionDamage` listener with a resolvable `WorldInfo`, independent of the outer hit's
/// `MinDamageAmount`, damage type/definition, hit region, and `bPlayerOnly` filters. Used by `AdjustDamage` before
/// `commit_shield` when a synchronous `ShieldPrimedStateChanged` callback will run (spec §3.3), so a nested hit
/// cannot cross `DamageThreshold` after shield/summary state has already been mutated.
pub(crate) fn has_callback_reachable_kismet_with_world(vm: &Vm, victim: ObjRef) -> Result<bool, VmError> {
    resident(vm, victim)?;
    let class = vm.space.heap.get(victim)?.class;
    if vm.space.prop(class, "GeneratedEvents").is_none() {
        return Ok(false);
    }
    let events = objects(vm, victim, "GeneratedEvents")?;
    for e in events.into_iter().flatten() {
        if !is_a(vm, e, KISMET_CLASS)? {
            continue;
        }
        resident(vm, e)?;
        if !boolean_scalar(vm, e, "bEnabled")? {
            continue;
        }
        if sequence_world_info(vm, victim, e)?.is_some() {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Step 8: `SeqEvent_TakeHitRegionDamage.HandleDamage` over `victim.GeneratedEvents` (section 3.3).
/// Returns the `CurrentDamage` writes and (when [`KismetHitRegionHookOff`] is registered in `ParityMode::Off`) the
/// threshold activation triggers to commit; without the hook, stops with `NotPorted(KISMET)` immediately if any
/// matching event meets its threshold while a `WorldInfo` is present.
#[allow(clippy::too_many_arguments)]
fn plan_kismet_events(
    vm: &Vm,
    victim: ObjRef,
    r: ObjRef,
    instigator: Option<ObjRef>,
    damage_type: Option<ClassId>,
    type_definition: Option<ObjRef>,
    d: f32,
    owner_max_health: f32,
    limit: f32,
) -> Result<(Vec<(ObjRef, PropId, f32)>, Vec<(ObjRef, PropId, HitRegionKismetTrigger)>), VmError> {
    let events = objects(vm, victim, "GeneratedEvents")?;
    let victim_is_pawn = is_a(vm, victim, "Engine.Pawn")?;
    let has_hook = kismet_hit_region_hook_off(vm)?.is_some();
    let mut updates: Vec<(ObjRef, PropId, f32)> = Vec::new();
    let mut triggers: Vec<(ObjRef, PropId, HitRegionKismetTrigger)> = Vec::new();
    for e in events.into_iter().flatten() {
        if !is_a(vm, e, KISMET_CLASS)? {
            continue;
        }
        if !d.is_finite() || d < (i32::MIN as f32) || d >= 2_147_483_648.0 {
            return Err(bad(
                WHAT,
                format!("FinalDamage {d} cannot truncate to a 32-bit int for SeqEvent_TakeHitRegionDamage"),
            ));
        }
        let event_damage = (d as i32) as f32;
        resident(vm, e)?;
        // Gate 2: bEnabled.
        if !boolean_scalar(vm, e, "bEnabled")? {
            continue;
        }
        // Gate 3: Damage < MinDamageAmount.
        let min_damage = finite(WHAT, "MinDamageAmount", float_scalar(vm, e, "MinDamageAmount")?.1)?;
        if event_damage < min_damage {
            continue;
        }
        // Gate 4: IsValidDamageType(DamageType, HitRegion).
        let allowed_types = classes_array(vm, e, "DamageTypes")?;
        if !allowed_types.is_empty() && !allowed_types.contains(&damage_type) {
            continue;
        }
        let ignore_types = classes_array(vm, e, "IgnoreDamageTypes")?;
        if !ignore_types.is_empty() && ignore_types.contains(&damage_type) {
            continue;
        }
        let event_region = object_scalar(vm, e, "DamageHitRegion")?;
        if event_region.is_some() && event_region != Some(r) {
            continue;
        }
        // Gate 5: IsValidDamageTypeDefinition(DamageTypeDefinition, HitRegion).
        let allowed_defs = objects(vm, e, "DamageTypeDefinitions")?;
        if !allowed_defs.is_empty() && !allowed_defs.contains(&type_definition) {
            continue;
        }
        let ignore_defs = objects(vm, e, "IgnoreDamageTypeDefinitions")?;
        if !ignore_defs.is_empty() && ignore_defs.contains(&type_definition) {
            continue;
        }
        // Gate 6: bPlayerOnly && (InstigatedBy == None || !InstigatedBy.IsPlayer()).
        if boolean_scalar(vm, e, "bPlayerOnly")? {
            let Some(inst) = instigator else { continue };
            if !is_player_actor(vm, inst)? {
                continue;
            }
        }
        // Step 2: accumulate CurrentDamage and test threshold.
        let (cur_prop, cur_stored) = float_scalar(vm, e, "CurrentDamage")?;
        let current = updates
            .iter()
            .rev()
            .find(|(ev, _, _)| *ev == e)
            .map_or(cur_stored, |(_, _, v)| *v);
        let current = finite(WHAT, "CurrentDamage", current)?;
        let new_current = finite(WHAT, "CurrentDamage + Damage", current + event_damage)?;
        let use_pct = boolean_scalar(vm, e, "UsePercentOfMaxHealthLimit")?;
        let target = if use_pct && victim_is_pawn {
            finite(WHAT, "SeqEvent percent target", owner_max_health * limit)?
        } else {
            finite(WHAT, "DamageThreshold", float_scalar(vm, e, "DamageThreshold")?.1)?
        };
        let world_info = sequence_world_info(vm, victim, e)?;
        if new_current >= target - 0.001
            && let Some(wi) = world_info
        {
            if !has_hook {
                return Err(NotYet::not_ported(KISMET, GAPS_RECORD).into());
            }
            triggers.push((
                e,
                cur_prop,
                HitRegionKismetTrigger {
                    event: e,
                    victim,
                    world_info: wi,
                    instigator,
                    hit_region: r,
                    damage_type,
                    type_definition,
                    damage_taken: new_current,
                },
            ));
        }
        if let Some(existing) = updates.iter_mut().find(|(ev, _, _)| *ev == e) {
            existing.2 = new_current;
        } else {
            updates.push((e, cur_prop, new_current));
        }
    }
    Ok((updates, triggers))
}

/// Evaluates `DamageTriggers` (`GoreTriggerData`) on a reaction (section 3.4.1 step 3).
fn damage_triggers_match(
    vm: &Vm,
    triggers: &[Value],
    recent_fraction: f32,
    damage_type: Option<ClassId>,
    type_definition: Option<ObjRef>,
) -> Result<bool, VmError> {
    if triggers.is_empty() {
        return Ok(true);
    }
    let mut matched = false;
    for entry in triggers {
        let pct_thresh = finite(WHAT, "HealthPctDamageThreshold", m_float(vm, entry, "HealthPctDamageThreshold")?)?;
        let type_trigger = m_object(vm, entry, "DamageTypeTrigger")?;
        let source_trigger = m_class(vm, entry, "DamageSourceTrigger")?;
        if matched {
            continue;
        }
        let pct_ok = pct_thresh <= recent_fraction;
        let type_ok = type_trigger.is_none() || type_trigger == type_definition;
        let source_ok = match source_trigger {
            None => true,
            Some(src) => damage_type.is_some_and(|dt| vm.space.classes.is_child_of(dt, src)),
        };
        if pct_ok && type_ok && source_ok {
            matched = true;
        }
    }
    Ok(matched)
}

/// Pending write to `WillowPawn.ReplicatedGoreEffect` and `bNetDirty = true` (authority `WillowPawn` only,
/// section 3.4 `ReplicateDamageEffect`).
struct GoreEffectWrite {
    victim: ObjRef,
    gore_prop: PropId,
    gore_value: Value,
    net_dirty_prop: PropId,
}

fn read_vector_xyz(vm: &Vm, v: &Value) -> Result<[f32; 3], VmError> {
    let x = finite(WHAT, "Vector.X", m_float(vm, v, "X")?)?;
    let y = finite(WHAT, "Vector.Y", m_float(vm, v, "Y")?)?;
    let z = finite(WHAT, "Vector.Z", m_float(vm, v, "Z")?)?;
    Ok([x, y, z])
}

fn write_vector_xyz(vm: &Vm, v: &mut Value, xyz: [f32; 3]) -> Result<(), VmError> {
    with_field(vm, v, "X", Value::Float(xyz[0]))?;
    with_field(vm, v, "Y", Value::Float(xyz[1]))?;
    with_field(vm, v, "Z", Value::Float(xyz[2]))?;
    Ok(())
}

fn finite_vec3(label: &str, v: Option<[f32; 3]>) -> Result<[f32; 3], VmError> {
    match v {
        Some([x, y, z]) => Ok([
            finite(WHAT, &format!("{label}.X"), x)?,
            finite(WHAT, &format!("{label}.Y"), y)?,
            finite(WHAT, &format!("{label}.Z"), z)?,
        ]),
        None => Ok([0.0, 0.0, 0.0]),
    }
}

/// Checks that `provider` (if present) is resident and has empty `BehaviorSequences`.
fn check_provider_empty(vm: &Vm, provider: Option<ObjRef>, reason: &str) -> Result<(), VmError> {
    let Some(p) = provider else {
        return Ok(());
    };
    resident(vm, p)?;
    let (_, sequences, kind) = read_scalar(vm, p, "BehaviorSequences")?;
    match (sequences, kind) {
        (Value::Array(items), PropKind::Array(_)) if !items.is_empty() => {
            Err(NotYet::not_ported(format!("{BEHAVIORS} ({reason})"), GAPS_RECORD).into())
        }
        (Value::Array(_), PropKind::Array(_)) => Ok(()),
        (_, kind) => Err(bad(WHAT, format!("BehaviorSequences is declared as {kind:?}, not an array"))),
    }
}

/// Plans one `WillowPawn.ReplicateDamageEffect` update for firing reaction `reaction_index` on an authority
/// `WillowPawn` (`Role == ROLE_Authority (3)`, section 3.4). Accumulates into `pending` across multiple firing
/// reactions in the same hit.
#[allow(clippy::too_many_arguments)]
fn plan_pawn_replicate_damage_effect(
    vm: &Vm,
    victim: ObjRef,
    r: ObjRef,
    reaction_index: usize,
    instigator: Option<ObjRef>,
    hit_location: [f32; 3],
    hit_momentum: [f32; 3],
    pending: &mut Option<GoreEffectWrite>,
) -> Result<(), VmError> {
    if byte_scalar(vm, victim, "Role")? != ROLE_AUTHORITY {
        return Ok(());
    }
    let bit = 1u32
        .checked_shl(
            u32::try_from(reaction_index)
                .ok()
                .and_then(|idx| idx.checked_add(1))
                .ok_or_else(|| bad(WHAT, format!("reaction index {reaction_index} overflows GoreDataIndex")))?,
        )
        .ok_or_else(|| bad(WHAT, format!("reaction index {reaction_index} overflows 32-bit GoreDataIndex")))?;

    let (gore_prop, mut gore_val, net_dirty_prop) = match pending.take() {
        Some(existing) => (existing.gore_prop, existing.gore_value, existing.net_dirty_prop),
        None => {
            let (gp, gv, gkind) = read_scalar(vm, victim, "ReplicatedGoreEffect")?;
            if !matches!(gkind, PropKind::Struct(_)) {
                return Err(bad(WHAT, format!("ReplicatedGoreEffect is declared as {gkind:?}, not a struct")));
            }
            let (nd_prop, nd_kind) = read_scalar_schema(vm, victim, "bNetDirty")?;
            if !matches!(nd_kind, PropKind::Bool) {
                return Err(bad(WHAT, format!("bNetDirty is declared as {nd_kind:?}, not a bool")));
            }
            (gp, gv, nd_prop)
        }
    };

    let stored_region = m_object(vm, &gore_val, "HitRegion")?;
    let stored_inst = m_object(vm, &gore_val, "InstigatedBy")?;
    let mut mom_val = m_struct(vm, &gore_val, "Momentum")?;
    let stored_mom = read_vector_xyz(vm, &mom_val)?;
    let mut loc_val = m_struct(vm, &gore_val, "HitLocation")?;
    let _ = read_vector_xyz(vm, &loc_val)?;
    let mut gore_idx = m_int(vm, &gore_val, "GoreDataIndex")?;

    // Reset HitRegion & GoreDataIndex whenever HitRegion, InstigatedBy, Momentum, or bit 0 (heal flag 0 for damage)
    // differs from the stored record (section 3.4).
    if stored_region != Some(r) || stored_inst != instigator || stored_mom != hit_momentum || (gore_idx & 1) != 0 {
        gore_idx = 0;
    }
    gore_idx = ((gore_idx as u32) | bit) as i32;

    write_vector_xyz(vm, &mut loc_val, hit_location)?;
    write_vector_xyz(vm, &mut mom_val, hit_momentum)?;
    with_field(vm, &mut gore_val, "HitRegion", Value::Object(Some(r)))?;
    with_field(vm, &mut gore_val, "GoreDataIndex", Value::Int(gore_idx))?;
    with_field(vm, &mut gore_val, "HitLocation", loc_val)?;
    with_field(vm, &mut gore_val, "InstigatedBy", Value::Object(instigator))?;
    with_field(vm, &mut gore_val, "Momentum", mom_val)?;

    *pending = Some(GoreEffectWrite { victim, gore_prop, gore_value: gore_val, net_dirty_prop });
    Ok(())
}

/// Step 10: exhaustive 12-class `Controller` damage-number dispatch (section 3.6).
/// Non-Willow controllers (9 classes) and `WillowMind` without a `WillowAIPawn` holding a non-null `PlayerMaster` are
/// exact write-free no-ops. `WillowPlayerController` (including `WillowPendingLevelPlayerController`) and mastered
/// `WillowMind` refuse write-free with `NotPorted` until target display eligibility and multi-match coalesce slot
/// selection are established.
fn plan_damage_numbers(vm: &Vm, instigator: ObjRef) -> Result<(), VmError> {
    if is_a(vm, instigator, WILLOW_MIND)? {
        resident(vm, instigator)?;
        let Some(pawn) = object_scalar(vm, instigator, "MyWillowPawn")? else {
            return Ok(());
        };
        if !is_a(vm, pawn, WILLOW_AI_PAWN)? {
            return Ok(());
        }
        resident(vm, pawn)?;
        let Some(master) = object_scalar(vm, pawn, "PlayerMaster")? else {
            return Ok(());
        };
        if is_a(vm, master, WILLOW_PLAYER_CONTROLLER)? {
            return Err(NotYet::not_ported(DAMAGE_NUMBERS, GAPS_RECORD).into());
        }
        return Ok(());
    }
    if is_a(vm, instigator, WILLOW_PLAYER_CONTROLLER)? {
        return Err(NotYet::not_ported(DAMAGE_NUMBERS, GAPS_RECORD).into());
    }
    // All 9 non-Willow Controller classes (and any other actor) share an empty virtual: exact write-free no-op.
    Ok(())
}

/// The region's numbers the plan reads.
struct Region {
    scale_health: bool,
    independent: bool,
    owner_percent: f32,
    limit: f32,
    allowed: Vec<Option<ObjRef>>,
    reactions: Vec<Value>,
    healing_len: usize,
    death_behaviors: Vec<Option<ObjRef>>,
    provider: Option<ObjRef>,
    show_numbers: bool,
}

fn region(vm: &Vm, r: ObjRef) -> Result<Region, VmError> {
    let (reactions, _) = structs(vm, r, "DamageTriggeredReactions")?;
    let (healing, _) = structs(vm, r, "HealingTriggeredReactions")?;
    let death_behaviors = objects(vm, r, "RegionDeathBehaviors")?;
    Ok(Region {
        scale_health: boolean_scalar(vm, r, "bScaleHealthWithAttribute")?,
        independent: boolean_scalar(vm, r, "bUseIndependentHealth")?,
        owner_percent: finite(WHAT, "OwnerHealthPercent", float_scalar(vm, r, "OwnerHealthPercent")?.1)?,
        limit: finite(WHAT, "PercentOfMaxHealthLimit", float_scalar(vm, r, "PercentOfMaxHealthLimit")?.1)?,
        allowed: objects(vm, r, "AllowedDamageTypes")?,
        reactions,
        healing_len: healing.len(),
        death_behaviors,
        provider: object_scalar(vm, r, "BehaviorProviderDefinition")?,
        show_numbers: boolean_scalar(vm, r, "bShowDamageNumbers")?,
    })
}

/// What the commit writes (returned by [`plan_cap`] / [`plan_cap_with`] and written by [`commit_cap`]).
pub struct CapPlan {
    helper: ObjRef,
    list: Vec<Value>,
    kismet_updates: Vec<(ObjRef, PropId, f32)>,
    kismet_triggers: Vec<(ObjRef, PropId, HitRegionKismetTrigger)>,
    gore_effect: Option<GoreEffectWrite>,
    pub d: f32,
}

/// The plan (module documentation) with explicit `damage_type`, `hit_location`, and `hit_momentum`. Reads only;
/// `Ok(None)` is "nothing" (`D` unchanged, nothing written).
#[allow(clippy::too_many_arguments)]
pub fn plan_cap_with(
    vm: &Vm,
    victim: ObjRef,
    r: ObjRef,
    instigator: Option<ObjRef>,
    type_definition: Option<ObjRef>,
    damage_type: Option<ClassId>,
    hit_location: Option<[f32; 3]>,
    hit_momentum: Option<[f32; 3]>,
    d: f32,
    health: f32,
    max_health: f32,
) -> Result<Option<CapPlan>, VmError> {
    resident(vm, r)?;
    if !boolean_scalar(vm, r, "bTrackDamage")? {
        return Ok(None);
    }
    if !is_hit_region_consumer(vm, victim)? {
        return Ok(None);
    }
    resident(vm, victim)?;
    let Some(helper) = object_scalar(vm, victim, "MyHitRegionHelper")? else {
        return Ok(None);
    };
    resident(vm, helper)?;
    let reg = region(vm, r)?;
    // The record.
    let (mut list, record_ty) = structs(vm, helper, "HitRegionDamageList")?;
    let mut found = None;
    for (i, entry) in list.iter().enumerate() {
        match member_scalar(vm, entry, "BodyHitRegion")? {
            (Value::Object(Some(o)), PropKind::Object { .. }) if o == r => {
                found = Some(i);
                break;
            }
            (Value::Object(_), PropKind::Object { .. }) => {}
            _ => return Err(bad(WHAT, "BodyHitRegion is not declared as an object")),
        }
    }
    let at = match found {
        Some(i) => i,
        None => {
            let mut fresh = vm
                .space
                .classes
                .default_value(&PropKind::Struct(record_ty))
                .map_err(|e| bad(WHAT, format!("a new record: {e}")))?;
            with_field(vm, &mut fresh, "BodyHitRegion", Value::Object(Some(r)))?;
            let zeros = |n: usize| Value::array(vec![Value::Float(0.0); n]);
            with_field(vm, &mut fresh, "LastPctHealthForRunDamageTriggeredBehaviors", zeros(reg.reactions.len()))?;
            with_field(vm, &mut fresh, "LastPctHealthForRunHealingTriggeredBehaviors", zeros(reg.healing_len))?;
            list.push(fresh);
            list.len() - 1
        }
    };
    let record = list[at].clone();
    // Every number finite before it is compared or written (review r1 of #822, item 5).
    let d = finite(WHAT, "the damage", d)?;
    let (health, max_health) = owner_health(vm, victim, health, max_health)?;
    let damage0 = finite(WHAT, "the record's Damage", m_float(vm, &record, "Damage")?)?;
    let recent0 = finite(WHAT, "the record's RecentDamage", m_float(vm, &record, "RecentDamage")?)?;
    let gored = m_bool(vm, &record, "bHasGored")?;
    let last = m_floats(vm, &record, "LastPctHealthForRunDamageTriggeredBehaviors")?;
    m_floats(vm, &record, "LastPctHealthForRunHealingTriggeredBehaviors")?;
    // 3. The region's share.
    let mut m = max_health;
    if reg.scale_health {
        let (_, v, kind) = read_scalar(vm, victim, "HitRegionHealthScaleAttribute")?;
        match (v, kind) {
            (Value::Float(s), PropKind::Float | PropKind::FloatAttribute) => {
                m *= finite(WHAT, "HitRegionHealthScaleAttribute", s)?;
            }
            (_, kind) => return Err(bad(WHAT, format!("HitRegionHealthScaleAttribute is declared as {kind:?}, not a float"))),
        }
    }
    if reg.independent {
        m *= reg.owner_percent;
    } else if reg.limit > 0.0 {
        m *= reg.limit;
    }
    let m = finite(WHAT, "the region's share of the health", m)?;
    // 4 to 7.
    let mut left = finite(WHAT, "the remaining region damage", m - damage0)?;
    let unlimited = !reg.independent && reg.limit == 0.0;
    let mut d = d;
    if gored && recent0 == 0.0 && !unlimited {
        d = 0.0;
    }
    if !reg.independent && m > 0.0 && reg.limit > 0.0 {
        if left > 0.01 {
            if finite(WHAT, "the remaining region damage after the hit", left - d)? <= 0.01 {
                d = left;
            }
        } else {
            d = 0.0;
        }
    }
    if !reg.allowed.is_empty() && !reg.allowed.contains(&type_definition) {
        d = 0.0;
    }
    // 8. SeqEvent_TakeHitRegionDamage over victim.GeneratedEvents (section 3.3).
    let (kismet_updates, kismet_triggers) =
        plan_kismet_events(vm, victim, r, instigator, damage_type, type_definition, d, max_health, reg.limit)?;
    // 9. The bookkeeping, the reactions and the region's death (sections 3.4 & 3.5).
    let mut gore_effect: Option<GoreEffectWrite> = None;
    if m > 0.0 {
        let before = finite(WHAT, "the region's fraction before the hit", 1.0 - left / m)?;
        let damage1 = finite(WHAT, "the record's new Damage", damage0 + d)?;
        let recent1 = finite(WHAT, "the record's new RecentDamage", recent0 + d)?;
        left = finite(WHAT, "the remaining region damage after the hit", left - d)?;
        let after = finite(WHAT, "the region's fraction after the hit", 1.0 - left / m)?;
        let dies = finite(WHAT, "the owner's remaining health", health - d)? < 0.01;
        let recent_fraction = finite(WHAT, "the region's recent fraction", recent1 / m)?;
        let mut updated_last = last;
        let mut last_changed = false;
        let mut provider_empty_checked = false;
        for (i, reaction) in reg.reactions.iter().enumerate() {
            let only_death = m_bool(vm, reaction, "bOnlyTriggeredOnOwnerDeath")?;
            let trigger = finite(WHAT, "PercentOfHealthTrigger", m_float(vm, reaction, "PercentOfHealthTrigger")?)?;
            let damage_threshold = m_bool(vm, reaction, "bDamageThreshold")?;
            let repeatable = m_bool(vm, reaction, "bRepeatableEvent")?;
            let triggers = m_array(vm, reaction, "DamageTriggers")?;
            if only_death && !dies {
                continue;
            }
            let threshold_mode = damage_threshold && !only_death;
            let previous = finite(
                WHAT,
                "LastPctHealthForRunDamageTriggeredBehaviors",
                updated_last.get(i).copied().unwrap_or(0.0),
            )?;
            if trigger <= after && (before < trigger || !threshold_mode) && (previous == 0.0 || repeatable) {
                if !damage_triggers_match(vm, &triggers, recent_fraction, damage_type, type_definition)? {
                    continue;
                }
                // Classify the firing reaction by censorship, behavior provider, and consumer (section 3.4).
                if m_bool(vm, reaction, "bCensored")? {
                    return Err(NotYet::not_ported(
                        format!("{BEHAVIORS} (censored damage reaction; ShouldCensorContent unmodeled)"),
                        GAPS_RECORD,
                    )
                    .into());
                }
                if !provider_empty_checked {
                    check_provider_empty(vm, reg.provider, "damage reaction behavior sequences")?;
                    provider_empty_checked = true;
                }
                if is_a(vm, victim, WILLOW_VEHICLE)? {
                    // WillowVehicle.PlayDamageReaction and ReplicateDamageEffect are exact no-ops regardless of
                    // DamageSpecialMove; only LastPctHealthForRunDamageTriggeredBehaviors[i] updates.
                } else if is_a(vm, victim, WILLOW_INTERACTIVE_OBJECT)? {
                    // WillowInteractiveObject.PlayDamageReaction runs its effect hook even when DamageSpecialMove == None.
                    return Err(NotYet::not_ported(
                        format!("{BEHAVIORS} (WillowInteractiveObject damage reaction)"),
                        GAPS_RECORD,
                    )
                    .into());
                } else if is_a(vm, victim, WILLOW_PAWN)? {
                    if dies {
                        return Err(NotYet::not_ported(
                            format!("{BEHAVIORS} (dying WillowPawn damage reaction death-animation fallback)"),
                            GAPS_RECORD,
                        )
                        .into());
                    }
                    if m_object(vm, reaction, "DamageSpecialMove")?.is_some() {
                        return Err(NotYet::not_ported(
                            format!("{BEHAVIORS} (WillowPawn DamageSpecialMove)"),
                            GAPS_RECORD,
                        )
                        .into());
                    }
                    let loc = finite_vec3("HitLocation", hit_location)?;
                    let mom = finite_vec3("HitMomentum", hit_momentum)?;
                    plan_pawn_replicate_damage_effect(vm, victim, r, i, instigator, loc, mom, &mut gore_effect)?;
                }
                if updated_last.len() <= i {
                    updated_last.resize(i + 1, 0.0);
                }
                updated_last[i] = after;
                last_changed = true;
            }
        }
        let mut entry = record;
        with_field(vm, &mut entry, "Damage", Value::Float(damage1))?;
        with_field(vm, &mut entry, "RecentDamage", Value::Float(recent1))?;
        if last_changed {
            with_field(
                vm,
                &mut entry,
                "LastPctHealthForRunDamageTriggeredBehaviors",
                Value::array(updated_last.into_iter().map(Value::Float).collect()),
            )?;
        }
        if left <= 0.001 && !gored {
            if reg.death_behaviors.iter().any(Option::is_some) {
                return Err(NotYet::not_ported(format!("{BEHAVIORS} (RegionDeathBehaviors)"), GAPS_RECORD).into());
            }
            if !provider_empty_checked {
                check_provider_empty(vm, reg.provider, "OnRegionDeath's sequences")?;
            }
            with_field(vm, &mut entry, "Damage", Value::Float(m))?;
            with_field(vm, &mut entry, "bHasGored", Value::Bool(true))?;
        }
        list[at] = entry;
    }
    // 10. An independent region (section 3.6).
    if reg.independent {
        if let Some(inst) = instigator
            && reg.show_numbers
        {
            plan_damage_numbers(vm, inst)?;
        }
        d = 0.0;
    }
    Ok(Some(CapPlan { helper, list, kismet_updates, kismet_triggers, gore_effect, d }))
}

/// The plan (module documentation). Reads only; `Ok(None)` is "nothing" (`D` unchanged, nothing written).
#[allow(clippy::too_many_arguments)]
pub fn plan_cap(
    vm: &Vm,
    victim: ObjRef,
    r: ObjRef,
    instigator: Option<ObjRef>,
    type_definition: Option<ObjRef>,
    d: f32,
    health: f32,
    max_health: f32,
) -> Result<Option<CapPlan>, VmError> {
    plan_cap_with(vm, victim, r, instigator, type_definition, None, None, None, d, health, max_health)
}

/// Dry-runs every pending write (`HitRegionDamageList`, Kismet `CurrentDamage`, and authority `WillowPawn`
/// `ReplicatedGoreEffect` / `bNetDirty`) via `Heap::check_write_in` before any stage commits (review r2 of #822,
/// item 2). Reads only.
pub fn check_commit(vm: &Vm, p: &CapPlan) -> Result<(), VmError> {
    let class = vm.space.heap.get(p.helper)?.class;
    let prop = vm.space.prop(class, "HitRegionDamageList").ok_or_else(|| bad(WHAT, "no HitRegionDamageList"))?;
    let value = Value::array(p.list.clone());
    vm.space.heap.check_write_in(&vm.space.classes, p.helper, PropAddr::scalar(prop), &[], &value)?;
    for &(ev, prop, val) in &p.kismet_updates {
        vm.space.heap.check_write_in(&vm.space.classes, ev, PropAddr::scalar(prop), &[], &Value::Float(val))?;
    }
    for &(ev, prop, _) in &p.kismet_triggers {
        vm.space.heap.check_write_in(&vm.space.classes, ev, PropAddr::scalar(prop), &[], &Value::Float(0.0))?;
    }
    if let Some(g) = &p.gore_effect {
        vm.space.heap.check_write_in(
            &vm.space.classes,
            g.victim,
            PropAddr::scalar(g.gore_prop),
            &[],
            &g.gore_value,
        )?;
        vm.space.heap.check_write_in(
            &vm.space.classes,
            g.victim,
            PropAddr::scalar(g.net_dirty_prop),
            &[],
            &Value::Bool(true),
        )?;
    }
    Ok(())
}

/// Writes [`plan_cap`]'s Kismet `CurrentDamage` updates, invokes any queued [`KismetHitRegionHookOff`] triggers
/// (resetting `CurrentDamage` to `0.0` when activation succeeds), writes authority `WillowPawn`
/// `ReplicatedGoreEffect` / `bNetDirty` updates, and writes `HitRegionDamageList` in spec order.
pub fn commit_cap(vm: &mut Vm, p: CapPlan) -> Result<(), VmError> {
    let before = ow_world::pools::Counters::read(vm);
    let wrap = |vm: &Vm, e: VmError| ow_world::pools::after_counted_writes(vm, before, e);
    for (ev, kprop, val) in p.kismet_updates {
        if let Err(e) = vm.space.write(ev, PropAddr::scalar(kprop), Value::Float(val)).map_err(VmError::from) {
            return Err(wrap(vm, e));
        }
    }
    for (ev, kprop, trigger) in p.kismet_triggers {
        let hook = match kismet_hit_region_hook_off(vm) {
            Ok(Some(h)) => h,
            Ok(None) => return Err(wrap(vm, NotYet::not_ported(KISMET, GAPS_RECORD).into())),
            Err(e) => return Err(wrap(vm, e)),
        };
        let activated = match hook(vm, &trigger) {
            Ok(flag) => flag,
            Err(e) => return Err(wrap(vm, e)),
        };
        if activated
            && let Err(e) = vm.space.write(ev, PropAddr::scalar(kprop), Value::Float(0.0)).map_err(VmError::from)
        {
            return Err(wrap(vm, e));
        }
    }
    if let Some(g) = p.gore_effect {
        if let Err(e) = vm.space.write(g.victim, PropAddr::scalar(g.gore_prop), g.gore_value).map_err(VmError::from) {
            return Err(wrap(vm, e));
        }
        if let Err(e) = vm
            .space
            .write(g.victim, PropAddr::scalar(g.net_dirty_prop), Value::Bool(true))
            .map_err(VmError::from)
        {
            return Err(wrap(vm, e));
        }
    }
    let class = vm.space.heap.get(p.helper)?.class;
    let prop = vm.space.prop(class, "HitRegionDamageList").ok_or_else(|| bad(WHAT, "no HitRegionDamageList"))?;
    if let Err(e) = vm.space.write(p.helper, PropAddr::scalar(prop), Value::array(p.list)).map_err(VmError::from) {
        return Err(wrap(vm, e));
    }
    Ok(())
}

/// Stage 13 for a hit on `victim` in region `r` with explicit `damage_type`, `hit_location`, and `hit_momentum`
/// (module documentation): the capped damage. Off only (the caller's).
#[allow(clippy::too_many_arguments)]
pub fn cap_with(
    vm: &mut Vm,
    victim: ObjRef,
    r: ObjRef,
    instigator: Option<ObjRef>,
    type_definition: Option<ObjRef>,
    damage_type: Option<ClassId>,
    hit_location: Option<[f32; 3]>,
    hit_momentum: Option<[f32; 3]>,
    d: f32,
    health: f32,
    max_health: f32,
) -> Result<f32, VmError> {
    let Some(p) = plan_cap_with(
        vm,
        victim,
        r,
        instigator,
        type_definition,
        damage_type,
        hit_location,
        hit_momentum,
        d,
        health,
        max_health,
    )?
    else {
        return Ok(d);
    };
    check_commit(vm, &p)?;
    let out = p.d;
    commit_cap(vm, p)?;
    Ok(out)
}

/// Stage 13 for a hit on `victim` in region `r` (module documentation): the capped damage. Off only (the caller's).
#[allow(clippy::too_many_arguments)]
pub fn cap(
    vm: &mut Vm,
    victim: ObjRef,
    r: ObjRef,
    instigator: Option<ObjRef>,
    type_definition: Option<ObjRef>,
    d: f32,
    health: f32,
    max_health: f32,
) -> Result<f32, VmError> {
    cap_with(vm, victim, r, instigator, type_definition, None, None, None, d, health, max_health)
}

#[cfg(test)]
#[path = "hit_region_cap_tests.rs"]
mod tests;
