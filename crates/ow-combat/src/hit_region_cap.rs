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
//! declarations (or fixed-size `[6]` for `RecentDamageEvents`), and raises every refusal before anything is written:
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
//!   accumulates sub-threshold `CurrentDamage` in the commit plan (`UsePercentOfMaxHealthLimit` on `Pawn` vs
//!   `DamageThreshold`), and stops with `NotPorted` ([`KISMET`]) only when `CurrentDamage >= target - 0.001`;
//! - **step 9 reactions and region death** (`HR3`–`HR5`, with `M > 0`): evaluates `bOnlyTriggeredOnOwnerDeath`
//!   (ignoring `bDamageThreshold` when set), threshold/repeatability, and `DamageTriggers` (`GoreTriggerData`
//!   `HealthPctDamageThreshold`, `DamageTypeTrigger`, `DamageSourceTrigger`) before stopping with `NotPorted`
//!   ([`BEHAVIORS`]) on a firing reaction; on region death (`left <= 0.001 && !bHasGored`), skips null entries in
//!   `RegionDeathBehaviors` (non-null stops with `NotPorted`), stops with `NotPorted` when
//!   `BehaviorProviderDefinition.BehaviorSequences` is non-empty, and otherwise sets `Damage := M` and `bHasGored := true`;
//! - **step 10 independent region & 12-class `Controller` damage-number dispatch** (`HR6`): when `bUseIndependentHealth`,
//!   `bShowDamageNumbers`, and `InstigatedBy != None`: non-Willow controllers (9 classes) and `WillowMind` without a
//!   `WillowAIPawn` with non-null `PlayerMaster` are exact write-free no-ops; `WillowPlayerController` (including
//!   `WillowPendingLevelPlayerController`, or forwarded via `WillowMind.MyWillowPawn.PlayerMaster`) updates the
//!   `RecentDamageEvents[6]` ring buffer (coalescing within `0.2s` or inserting and advancing
//!   `CurrentPlayerRecentDamageEventIndex = (idx + 1) % 6`, setting `bNetDirty = true`, dropping when full) when
//!   `WorldInfo` and `RecentDamageEvents` are wired, else stops with `NotPorted` ([`DAMAGE_NUMBERS`]). Sets `D := 0`.
//!
//! **The commit** dry-runs every pending write in [`check_commit`] and writes `HitRegionDamageList`, any sub-threshold
//! `SeqEvent_TakeHitRegionDamage.CurrentDamage` updates, and any `WillowPlayerController` `RecentDamageEvents` /
//! `CurrentPlayerRecentDamageEventIndex` / `bNetDirty` updates in [`commit_cap`] (with `after_partial_writes` on any
//! error after the first write).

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

const WHAT: &str = "HitRegionHelper.AddDamageToHitRegion";
const KISMET_CLASS: &str = "WillowGame.SeqEvent_TakeHitRegionDamage";
const WILLOW_PAWN: &str = "WillowGame.WillowPawn";
const WILLOW_VEHICLE: &str = "WillowGame.WillowVehicle";
const WILLOW_INTERACTIVE_OBJECT: &str = "WillowGame.WillowInteractiveObject";
const WILLOW_MIND: &str = "WillowGame.WillowMind";
const WILLOW_AI_PAWN: &str = "WillowGame.WillowAIPawn";
const WILLOW_PLAYER_CONTROLLER: &str = "WillowGame.WillowPlayerController";
const WILLOW_DAMAGE_TYPE_DEF: &str = "WillowGame.WillowDamageTypeDefinition";
const RECENT_DAMAGE_SLOTS: usize = 6;
const COALESCE_WINDOW_SECONDS: f32 = 0.2;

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

fn int_scalar(vm: &Vm, o: ObjRef, name: &str) -> Result<(PropId, i32), VmError> {
    match read_scalar(vm, o, name)? {
        (p, Value::Int(i), PropKind::Int) => Ok((p, i)),
        (_, _, kind) => Err(bad(WHAT, format!("{name} is declared as {kind:?}, not an int"))),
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

fn m_byte(vm: &Vm, v: &Value, name: &str) -> Result<u8, VmError> {
    match member_scalar(vm, v, name)? {
        (Value::Byte(b), PropKind::Byte { .. }) => Ok(b),
        (_, kind) => Err(bad(WHAT, format!("{name} is declared as {kind:?}, not a byte"))),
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

/// Step 8: `SeqEvent_TakeHitRegionDamage.HandleDamage` over `victim.GeneratedEvents` (section 3.3).
/// Returns sub-threshold `CurrentDamage` updates to commit, or `NotPorted(KISMET)` if any event meets its threshold.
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
) -> Result<Vec<(ObjRef, PropId, f32)>, VmError> {
    let events = objects(vm, victim, "GeneratedEvents")?;
    let victim_is_pawn = is_a(vm, victim, "Engine.Pawn")?;
    let mut updates: Vec<(ObjRef, PropId, f32)> = Vec::new();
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
        if new_current >= target - 0.001 {
            return Err(NotYet::not_ported(KISMET, GAPS_RECORD).into());
        }
        if let Some(existing) = updates.iter_mut().find(|(ev, _, _)| *ev == e) {
            existing.2 = new_current;
        } else {
            updates.push((e, cur_prop, new_current));
        }
    }
    Ok(updates)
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

/// Pending write to `WillowPlayerController.RecentDamageEvents[slot]`, optional `CurrentPlayerRecentDamageEventIndex`,
/// and `bNetDirty = true`.
struct DamageEventWrite {
    controller: ObjRef,
    recent_prop: PropId,
    slot_index: u32,
    slot_value: Value,
    next_index: Option<(PropId, i32)>,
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

/// Resolves `WorldInfo` for `WillowPlayerController.RecentDamageEvents`: checks `Actors::world_info()`, else
/// `ctrl.WorldInfo` if declared.
fn world_info_for(vm: &Vm, ctrl: ObjRef) -> Result<Option<ObjRef>, VmError> {
    let from_service = match vm.service::<ow_world::actors::Actors>() {
        Some(a) => a.try_borrow().map_err(|_| VmError::ServiceBorrowed("Actors"))?.world_info(),
        None => None,
    };
    if let Some(wi) = from_service {
        return Ok(Some(wi));
    }
    let class = vm.space.heap.get(ctrl)?.class;
    if vm.space.prop(class, "WorldInfo").is_some() {
        return object_scalar(vm, ctrl, "WorldInfo");
    }
    Ok(None)
}

/// Plans the `WillowPlayerController` `RecentDamageEvents[6]` ring-buffer write (section 3.6 item 3).
fn plan_wpc_damage_number(
    vm: &Vm,
    ctrl: ObjRef,
    victim: ObjRef,
    type_definition: Option<ObjRef>,
    hit_location: Option<[f32; 3]>,
    d: f32,
) -> Result<Option<DamageEventWrite>, VmError> {
    resident(vm, ctrl)?;
    let Some(wi) = world_info_for(vm, ctrl)? else {
        return Err(NotYet::not_ported(DAMAGE_NUMBERS, GAPS_RECORD).into());
    };
    resident(vm, wi)?;
    let now = finite(WHAT, "TimeSeconds", float_scalar(vm, wi, "TimeSeconds")?.1)?;
    let class = vm.space.heap.get(ctrl)?.class;
    let Some(recent_prop) = vm.space.prop(class, "RecentDamageEvents") else {
        return Err(NotYet::not_ported(DAMAGE_NUMBERS, GAPS_RECORD).into());
    };
    let recent_decl = vm.space.classes.decl(recent_prop).ok_or_else(|| bad(WHAT, "RecentDamageEvents undeclared"))?;
    if recent_decl.array_dim != RECENT_DAMAGE_SLOTS as i32 || !matches!(recent_decl.kind, PropKind::Struct(_)) {
        return Err(bad(
            WHAT,
            format!(
                "RecentDamageEvents is declared as {:?}[{}], not a {RECENT_DAMAGE_SLOTS}-element struct array",
                recent_decl.kind, recent_decl.array_dim
            ),
        ));
    }
    let (idx_prop, idx_raw) = int_scalar(vm, ctrl, "CurrentPlayerRecentDamageEventIndex")?;
    let idx = usize::try_from(idx_raw)
        .ok()
        .filter(|&i| i < RECENT_DAMAGE_SLOTS)
        .ok_or_else(|| bad(WHAT, format!("CurrentPlayerRecentDamageEventIndex {idx_raw} out of range 0..{RECENT_DAMAGE_SLOTS}")))?;
    let (net_dirty_prop, net_dirty_kind) = read_scalar_schema(vm, ctrl, "bNetDirty")?;
    if !matches!(net_dirty_kind, PropKind::Bool) {
        return Err(bad(WHAT, format!("bNetDirty is declared as {net_dirty_kind:?}, not a bool")));
    }

    let cast_dtd = match type_definition {
        Some(td) if is_a(vm, td, WILLOW_DAMAGE_TYPE_DEF)? => Some(td),
        _ => None,
    };

    let mut loc = match hit_location {
        Some([x, y, z]) => [
            finite(WHAT, "HitLocation.X", x)?,
            finite(WHAT, "HitLocation.Y", y)?,
            finite(WHAT, "HitLocation.Z", z)?,
        ],
        None => [0.0, 0.0, 0.0],
    };
    if loc == [0.0, 0.0, 0.0] {
        let v_class = vm.space.heap.get(victim)?.class;
        if vm.space.prop(v_class, "Location").is_some() {
            let (_, loc_val, loc_kind) = read_scalar(vm, victim, "Location")?;
            if !matches!(loc_kind, PropKind::Struct(_)) {
                return Err(bad(WHAT, format!("Owner.Location is declared as {loc_kind:?}, not a struct")));
            }
            loc = read_vector_xyz(vm, &loc_val)?;
        }
    }

    check_not_skipped(vm, ctrl, recent_prop, "RecentDamageEvents")?;
    let mut slots: Vec<Value> = Vec::with_capacity(RECENT_DAMAGE_SLOTS);
    for i in 0..RECENT_DAMAGE_SLOTS {
        slots.push(vm.space.read(ctrl, PropAddr::element(recent_prop, i as u32))?.clone());
    }

    // Coalescing pass: scan all 6 slots for a matching dirty slot within 0.2s.
    for (i, slot) in slots.iter().enumerate() {
        let b_dirty = m_bool(vm, slot, "bDirty")?;
        let slot_dtd = m_object(vm, slot, "DamageTypeDefinition")?;
        let slot_actor = m_object(vm, slot, "DamagedActor")?;
        let slot_time = finite(WHAT, "DamageTime", m_float(vm, slot, "DamageTime")?)?;
        let slot_total = finite(WHAT, "TotalDamageForDamageType", m_float(vm, slot, "TotalDamageForDamageType")?)?;
        let slot_flags = m_byte(vm, slot, "DamageEventFlags")?;
        if b_dirty
            && slot_dtd == cast_dtd
            && slot_actor == Some(victim)
            && finite(WHAT, "TimeSeconds - DamageTime", now - slot_time)? <= COALESCE_WINDOW_SECONDS
        {
            let new_total = finite(WHAT, "TotalDamageForDamageType + FinalDamage", slot_total + d)?;
            let mut updated = slot.clone();
            with_field(vm, &mut updated, "TotalDamageForDamageType", Value::Float(new_total))?;
            with_field(vm, &mut updated, "DamageEventFlags", Value::Byte(slot_flags))?;
            return Ok(Some(DamageEventWrite {
                controller: ctrl,
                recent_prop,
                slot_index: i as u32,
                slot_value: updated,
                next_index: None,
                net_dirty_prop,
            }));
        }
    }

    // Insert pass at CurrentPlayerRecentDamageEventIndex.
    let slot = &slots[idx];
    if m_bool(vm, slot, "bDirty")? {
        // Ring buffer full: native logs dropped-damage-number message and writes nothing.
        return Ok(None);
    }
    let mut updated = slot.clone();
    let (mut dmg_loc, dmg_loc_kind) = member_scalar(vm, &updated, "DamageLocation")?;
    if !matches!(dmg_loc_kind, PropKind::Struct(_)) {
        return Err(bad(WHAT, format!("DamageLocation is declared as {dmg_loc_kind:?}, not a struct")));
    }
    write_vector_xyz(vm, &mut dmg_loc, loc)?;
    with_field(vm, &mut updated, "DamageTypeDefinition", Value::Object(cast_dtd))?;
    with_field(vm, &mut updated, "DamageLocation", dmg_loc)?;
    with_field(vm, &mut updated, "TotalDamageForDamageType", Value::Float(d))?;
    with_field(vm, &mut updated, "DamageTime", Value::Float(now))?;
    with_field(vm, &mut updated, "DamagedActor", Value::Object(Some(victim)))?;
    with_field(vm, &mut updated, "DamageEventFlags", Value::Byte(0))?;
    with_field(vm, &mut updated, "bDirty", Value::Bool(true))?;
    let next = ((idx + 1) % RECENT_DAMAGE_SLOTS) as i32;
    Ok(Some(DamageEventWrite {
        controller: ctrl,
        recent_prop,
        slot_index: idx as u32,
        slot_value: updated,
        next_index: Some((idx_prop, next)),
        net_dirty_prop,
    }))
}

/// Step 10: exhaustive 12-class `Controller` damage-number dispatch (section 3.6).
fn plan_damage_numbers(
    vm: &Vm,
    instigator: ObjRef,
    victim: ObjRef,
    type_definition: Option<ObjRef>,
    hit_location: Option<[f32; 3]>,
    d: f32,
) -> Result<Option<DamageEventWrite>, VmError> {
    if is_a(vm, instigator, WILLOW_MIND)? {
        resident(vm, instigator)?;
        let Some(pawn) = object_scalar(vm, instigator, "MyWillowPawn")? else {
            return Ok(None);
        };
        if !is_a(vm, pawn, WILLOW_AI_PAWN)? {
            return Ok(None);
        }
        resident(vm, pawn)?;
        let Some(master) = object_scalar(vm, pawn, "PlayerMaster")? else {
            return Ok(None);
        };
        if is_a(vm, master, WILLOW_PLAYER_CONTROLLER)? {
            return plan_wpc_damage_number(vm, master, victim, type_definition, hit_location, d);
        }
        return Ok(None);
    }
    if is_a(vm, instigator, WILLOW_PLAYER_CONTROLLER)? {
        return plan_wpc_damage_number(vm, instigator, victim, type_definition, hit_location, d);
    }
    // All 9 non-Willow Controller classes (and any other actor) share an empty virtual: exact write-free no-op.
    Ok(None)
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
    damage_event: Option<DamageEventWrite>,
    pub d: f32,
}

/// The plan (module documentation) with explicit `damage_type` and `hit_location`. Reads only; `Ok(None)` is
/// "nothing" (`D` unchanged, nothing written).
#[allow(clippy::too_many_arguments)]
pub fn plan_cap_with(
    vm: &Vm,
    victim: ObjRef,
    r: ObjRef,
    instigator: Option<ObjRef>,
    type_definition: Option<ObjRef>,
    damage_type: Option<ClassId>,
    hit_location: Option<[f32; 3]>,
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
    let kismet_updates = plan_kismet_events(vm, victim, r, instigator, damage_type, type_definition, d, max_health, reg.limit)?;
    // 9. The bookkeeping, the reactions and the region's death (sections 3.4 & 3.5).
    if m > 0.0 {
        let before = finite(WHAT, "the region's fraction before the hit", 1.0 - left / m)?;
        let damage1 = finite(WHAT, "the record's new Damage", damage0 + d)?;
        let recent1 = finite(WHAT, "the record's new RecentDamage", recent0 + d)?;
        left = finite(WHAT, "the remaining region damage after the hit", left - d)?;
        let after = finite(WHAT, "the region's fraction after the hit", 1.0 - left / m)?;
        let dies = finite(WHAT, "the owner's remaining health", health - d)? < 0.01;
        let recent_fraction = finite(WHAT, "the region's recent fraction", recent1 / m)?;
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
                last.get(i).copied().unwrap_or(0.0),
            )?;
            if trigger <= after && (before < trigger || !threshold_mode) && (previous == 0.0 || repeatable) {
                if !damage_triggers_match(vm, &triggers, recent_fraction, damage_type, type_definition)? {
                    continue;
                }
                return Err(NotYet::not_ported(format!("{BEHAVIORS} (a damage reaction that would fire)"), GAPS_RECORD).into());
            }
        }
        let mut entry = record;
        with_field(vm, &mut entry, "Damage", Value::Float(damage1))?;
        with_field(vm, &mut entry, "RecentDamage", Value::Float(recent1))?;
        if left <= 0.001 && !gored {
            if reg.death_behaviors.iter().any(Option::is_some) {
                return Err(NotYet::not_ported(format!("{BEHAVIORS} (RegionDeathBehaviors)"), GAPS_RECORD).into());
            }
            if let Some(p) = reg.provider {
                resident(vm, p)?;
                let (_, sequences, kind) = read_scalar(vm, p, "BehaviorSequences")?;
                match (sequences, kind) {
                    (Value::Array(items), PropKind::Array(_)) if !items.is_empty() => {
                        return Err(NotYet::not_ported(format!("{BEHAVIORS} (OnRegionDeath's sequences)"), GAPS_RECORD).into());
                    }
                    (Value::Array(_), PropKind::Array(_)) => {}
                    (_, kind) => return Err(bad(WHAT, format!("BehaviorSequences is declared as {kind:?}, not an array"))),
                }
            }
            with_field(vm, &mut entry, "Damage", Value::Float(m))?;
            with_field(vm, &mut entry, "bHasGored", Value::Bool(true))?;
        }
        list[at] = entry;
    }
    // 10. An independent region (section 3.6).
    let mut damage_event = None;
    if reg.independent {
        if let Some(inst) = instigator
            && reg.show_numbers
        {
            damage_event = plan_damage_numbers(vm, inst, victim, type_definition, hit_location, d)?;
        }
        d = 0.0;
    }
    Ok(Some(CapPlan { helper, list, kismet_updates, damage_event, d }))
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
    plan_cap_with(vm, victim, r, instigator, type_definition, None, None, d, health, max_health)
}

/// Dry-runs every pending write (`HitRegionDamageList`, sub-threshold Kismet `CurrentDamage`, and
/// `WillowPlayerController` `RecentDamageEvents` / index / `bNetDirty`) via `Heap::check_write_in` before any stage
/// commits (review r2 of #822, item 2). Reads only.
pub fn check_commit(vm: &Vm, p: &CapPlan) -> Result<(), VmError> {
    let class = vm.space.heap.get(p.helper)?.class;
    let prop = vm.space.prop(class, "HitRegionDamageList").ok_or_else(|| bad(WHAT, "no HitRegionDamageList"))?;
    let value = Value::array(p.list.clone());
    vm.space.heap.check_write_in(&vm.space.classes, p.helper, PropAddr::scalar(prop), &[], &value)?;
    for &(ev, prop, val) in &p.kismet_updates {
        vm.space.heap.check_write_in(&vm.space.classes, ev, PropAddr::scalar(prop), &[], &Value::Float(val))?;
    }
    if let Some(w) = &p.damage_event {
        vm.space.heap.check_write_in(
            &vm.space.classes,
            w.controller,
            PropAddr::element(w.recent_prop, w.slot_index),
            &[],
            &w.slot_value,
        )?;
        if let Some((idx_prop, next_idx)) = w.next_index {
            vm.space.heap.check_write_in(
                &vm.space.classes,
                w.controller,
                PropAddr::scalar(idx_prop),
                &[],
                &Value::Int(next_idx),
            )?;
        }
        vm.space.heap.check_write_in(
            &vm.space.classes,
            w.controller,
            PropAddr::scalar(w.net_dirty_prop),
            &[],
            &Value::Bool(true),
        )?;
    }
    Ok(())
}

/// Writes [`plan_cap`]'s record list, any sub-threshold Kismet `CurrentDamage` updates, and any
/// `WillowPlayerController` `RecentDamageEvents` ring-buffer update.
pub fn commit_cap(vm: &mut Vm, p: CapPlan) -> Result<(), VmError> {
    let before = vm.space.heap.committed_writes();
    let wrap = |vm: &Vm, e: VmError| {
        if vm.space.heap.committed_writes() != before {
            ow_world::pools::after_partial_writes(e)
        } else {
            e
        }
    };
    let class = vm.space.heap.get(p.helper)?.class;
    let prop = vm.space.prop(class, "HitRegionDamageList").ok_or_else(|| bad(WHAT, "no HitRegionDamageList"))?;
    vm.space.write(p.helper, PropAddr::scalar(prop), Value::array(p.list))?;
    for (ev, kprop, val) in p.kismet_updates {
        if let Err(e) = vm.space.write(ev, PropAddr::scalar(kprop), Value::Float(val)).map_err(VmError::from) {
            return Err(wrap(vm, e));
        }
    }
    if let Some(w) = p.damage_event {
        if let Err(e) = vm
            .space
            .write(w.controller, PropAddr::element(w.recent_prop, w.slot_index), w.slot_value)
            .map_err(VmError::from)
        {
            return Err(wrap(vm, e));
        }
        if let Some((idx_prop, next_idx)) = w.next_index {
            if let Err(e) = vm.space.write(w.controller, PropAddr::scalar(idx_prop), Value::Int(next_idx)).map_err(VmError::from) {
                return Err(wrap(vm, e));
            }
        }
        if let Err(e) = vm.space.write(w.controller, PropAddr::scalar(w.net_dirty_prop), Value::Bool(true)).map_err(VmError::from) {
            return Err(wrap(vm, e));
        }
    }
    Ok(())
}

/// Stage 13 for a hit on `victim` in region `r` with explicit `damage_type` and `hit_location` (module documentation):
/// the capped damage. Off only (the caller's).
#[allow(clippy::too_many_arguments)]
pub fn cap_with(
    vm: &mut Vm,
    victim: ObjRef,
    r: ObjRef,
    instigator: Option<ObjRef>,
    type_definition: Option<ObjRef>,
    damage_type: Option<ClassId>,
    hit_location: Option<[f32; 3]>,
    d: f32,
    health: f32,
    max_health: f32,
) -> Result<f32, VmError> {
    let Some(p) = plan_cap_with(vm, victim, r, instigator, type_definition, damage_type, hit_location, d, health, max_health)?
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
    cap_with(vm, victim, r, instigator, type_definition, None, None, d, health, max_health)
}

#[cfg(test)]
#[path = "hit_region_cap_tests.rs"]
mod tests;
