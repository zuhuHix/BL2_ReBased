//! Owner: lane IMPL-MAYA9-NATIVES (decision 2026-11-26-39; entry evaluation, resolver setup, flag setters, and
//! playthrough balance modifier application completed by lane IMPL-LOOT-MAYA9-EQUIP-LOCALIZE-AND-BMU-GAPS, decision
//! 2026-12-05-117). Two static natives `maya:8`'s class defaults reach, in `ParityMode::Off`. AI-assisted (Antigravity).
//!
//! **Clean room.** Implemented from `docs/verification/NATIVE_MAYA9_AND_AFTER.md` sections 3.3 and 3.4 (#776) and
//! `docs/verification/NATIVE_LOOT_MAYA9_EQUIP_LOCALIZE_AND_BMU_GAPS.md` section 3 alone; this lane did not read the
//! executable, `local/analysis/`, Ghidra or REA output. **Every rule is UNVERIFIED in the running game.** Reference
//! binds nothing (the stub policy answers).
//!
//! **`FlagDefinition.ApplyFlagInitializationData(FlagsToSet, ContextSource)`** (section 3.1 of the gaps note):
//! - `FlagsToSet` must be declared as an array of a struct (`VmError::Script`); a store-skipped source property
//!   refuses with [`FLAG_SKIPPED`] (`LayerAbsent`) before reading its value; an empty array or `None` context is a
//!   no-op.
//! - Each entry reads `FlagToSet`, `ChanceTrue`, and `Duration` (`ProbabilityTrue` is ignored). Entries with `None`
//!   `FlagToSet`, empty `ContextResolverChain`, `None` `ValueResolver`, or `None` resolved context are skipped.
//! - Runs the `FlagValueResolver` setup step (only `RuleEngineFlagValueResolver` registers `FlagToSet` on its resolved
//!   `RuleEngine` / `IFlagProvider`; the other 5 concrete subclasses and base `FlagValueResolver` are empty no-ops),
//!   evaluates `ChanceTrue`, draws `roll = rand15() * (1.0f32 / 32767.0f32)` on [`CrtStream::AttributeVariance`]
//!   (counted and UNVERIFIED), always evaluates `Duration`, and calls `SetValue(..., false)` if `chance < roll`,
//!   `SetValueWithDuration(..., duration)` if `(duration as f64) > 0.0001`, else `SetValue(..., true)`.
//!
//! **`BalanceModifierDefinition.ApplyPlayThroughBasedPlayerAttributeEffects(Object)`** (section 3.2 of the gaps note):
//! - A `None` target, missing `WorldInfo`, missing/non-`WillowGameReplicationInfo` `GRI`, or `CurrentPlaythrough <= 1`
//!   is a no-op; missing `Actors` service is `LayerAbsent`.
//! - Computes raw effective level (`OverpowerLevelModifier <= 0` -> max `ExpLevel` across exact
//!   `WillowPlayerReplicationInfo` entries in `GRI.PRIArray` capped at `80`, or `1` if none `> 0`; else `80 + op`),
//!   upper cap (`50` unless `CurrentPlaythrough == 2` with `BalanceState` DLC caps in `[50, 80]` plus `min(op, 10)`
//!   when cap is `80` and `op >= 0`), clamps to `[50, max_effective_cap]`, selects
//!   `WillowGlobals.PlayThroughBasedBalanceModifiers[CurrentPlaythrough]`, scans `BalanceModifiers` backwards for the
//!   last entry with `MinEffectiveLevel <= effective_level`, and applies `AttributeEffectsForPlayers` via
//!   `AttributeSystem::apply_effects`. Missing `WillowGlobals`, empty `PlayThroughBasedBalanceModifiers`, or missing
//!   `BalanceState` on playthrough 2 refuses with `LayerAbsent("DLC content manager")`.

use ow_attr::api::{EffectData, EvalCx, InitData};
use ow_attr::stack::ModifierType;
use ow_core::rand::{CrtStream, Rand15};
use ow_core::{DetSet, NotYet, ParityMode};
use ow_object::ids::{ObjRef, PropAddr, PropId, StructId};
use ow_object::layout::{ClassTable, PropKind, PropertyDecl};
use ow_object::value::Value;
use ow_vm::api::{NativeCall, Vm};
use ow_vm::error::VmError;
use ow_world::pools::{Counters, after_counted_writes};

/// The original record of the rules.
pub const RECORD: &str = "docs/verification/NATIVE_MAYA9_AND_AFTER.md (sections 3.3 and 3.4)";
/// The follow-up gaps record closing `FLAG_ENTRY` and `PLAYTHROUGH_TABLE`.
pub const GAPS_RECORD: &str = "docs/verification/NATIVE_LOOT_MAYA9_EQUIP_LOCALIZE_AND_BMU_GAPS.md (section 3)";

pub const APPLY_FLAG_INITIALIZATION: &str = "GearboxFramework.FlagDefinition.ApplyFlagInitializationData";
pub const APPLY_PLAYTHROUGH_EFFECTS: &str =
    "WillowGame.BalanceModifierDefinition.ApplyPlayThroughBasedPlayerAttributeEffects";
pub const FLAG_SKIPPED: &str =
    "flag initialization: the flags array's property was skipped when the store decoded it (its struct layout)";
/// The layer [`FLAG_SKIPPED`] waits on.
pub const FLAG_SKIPPED_LAYER: &str = "ow-defs: the decode of an array of a struct the store skipped";
pub const PLAYTHROUGH_TABLE: &str =
    "ApplyPlayThroughBasedPlayerAttributeEffects above playthrough 1: DLC balance modifier table or cap state absent";
pub const DLC_MANAGER_LAYER: &str = "DLC content manager";

const WHAT_FLAG: &str = "FlagDefinition.ApplyFlagInitializationData";
const WHAT_PT: &str = "BalanceModifierDefinition.ApplyPlayThroughBasedPlayerAttributeEffects";

const MAX_POSSIBLE_PLAYER_LEVEL_CAP: i32 = 80;
const BASE_PLAYER_LEVEL_CAP: i32 = 50;
const MAX_OVERPOWER_CAP: i32 = 10;

const FLAG_RESOLVER_BASE: &str = "GearboxFramework.FlagValueResolver";
const FLAG_RESOLVER_MULTIPLE: &str = "GearboxFramework.MultipleFlagValueResolver";
const FLAG_RESOLVER_TRANSFORMED: &str = "WillowGame.TransformedFlagValueResolver";
const FLAG_RESOLVER_RULE_ENGINE: &str = "GearboxFramework.RuleEngineFlagValueResolver";
const FLAG_RESOLVER_OBJECT_FUNC: &str = "GearboxFramework.ObjectFunctionFlagValueResolver";
const FLAG_RESOLVER_OBJECT_PROP: &str = "GearboxFramework.ObjectPropertyFlagValueResolver";
const FLAG_RESOLVER_FROM_CONTEXT: &str = "WillowGame.FromContextFlagValueResolver";

const RULE_ENGINE: &str = "GearboxFramework.RuleEngine";
const FLAG_PROVIDER: &str = "GearboxFramework.IFlagProvider";
const WILLOW_GRI: &str = "WillowGame.WillowGameReplicationInfo";
const WILLOW_PRI: &str = "WillowGame.WillowPlayerReplicationInfo";

fn bad(function: &str, message: impl Into<String>) -> VmError {
    VmError::Script { function: function.to_string(), message: message.into() }
}

fn resident(vm: &Vm, o: ObjRef) -> Result<(), VmError> {
    let x = vm.space.heap.get(o)?;
    let short = vm.space.classes.get_layout(x.class).is_some_and(|l| x.slots.len() < l.slot_count() as usize);
    if vm.defs.is_unloaded(&vm.space, o) || vm.defs.is_failed(&vm.space, o) || short {
        let name = vm.defs.handle_path(o).unwrap_or_else(|| crate::combat_music::path(vm, o));
        return Err(NotYet::layer_absent(
            format!("{name}: an object the store has not loaded (a load is a write)"),
            "ow-defs",
            GAPS_RECORD,
        )
        .into());
    }
    Ok(())
}

fn is_a(vm: &Vm, o: ObjRef, path: &str, what: &str) -> Result<bool, VmError> {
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
        if !l.is_defined() {
            return Err(NotYet::layer_absent(
                format!("{what}: class {} is not defined (ancestry cannot be resolved)", l.path().as_str()),
                "ow-defs",
                GAPS_RECORD,
            )
            .into());
        }
        cursor = l.super_class();
    }
    Ok(false)
}

fn is_skipped_chain(vm: &Vm, o: ObjRef, prop: PropId) -> bool {
    let mut cur = Some(o);
    let mut hops = 0usize;
    while let Some(at) = cur {
        if vm.defs.is_skipped_or_inherited(&vm.space, at, prop) {
            return true;
        }
        hops += 1;
        if hops >= 64 {
            break;
        }
        cur = vm.space.heap.get(at).ok().and_then(|x| x.archetype);
    }
    false
}

fn check_not_skipped(vm: &Vm, o: ObjRef, prop: PropId, name: &str, what: &str) -> Result<(), VmError> {
    if is_skipped_chain(vm, o, prop) {
        return Err(NotYet::not_read(
            format!("{what}: {name} on {} was skipped when decoded", crate::combat_music::path(vm, o)),
            GAPS_RECORD,
        )
        .into());
    }
    Ok(())
}

fn exact_class_is(vm: &Vm, o: ObjRef, path: &str) -> Result<bool, VmError> {
    let c = vm.space.heap.get(o)?.class;
    Ok(vm.space.classes.get_layout(c).is_some_and(|l| l.path().as_str().eq_ignore_ascii_case(path)))
}

fn scalar_prop(
    vm: &Vm,
    o: ObjRef,
    name: &str,
    want: &str,
    fits: fn(&PropKind) -> bool,
    what: &str,
) -> Result<PropId, VmError> {
    let class = vm.space.heap.get(o)?.class;
    let p = vm.space.prop(class, name).ok_or_else(|| bad(what, format!("declares no {name}")))?;
    match vm.space.classes.decl(p) {
        Some(d) if d.array_dim == 1 && fits(&d.kind) => Ok(p),
        other => Err(bad(what, format!("{name} is declared as {other:?}, not a scalar {want}"))),
    }
}

fn scalar_int(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<i32, VmError> {
    let p = scalar_prop(vm, o, name, "int", |k| matches!(k, PropKind::Int), what)?;
    check_not_skipped(vm, o, p, name, what)?;
    match vm.space.read(o, PropAddr::scalar(p))? {
        Value::Int(i) => Ok(*i),
        other => Err(bad(what, format!("{name} holds {}, not an int", other.kind_name()))),
    }
}

fn optional_scalar_int(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<Option<i32>, VmError> {
    let class = vm.space.heap.get(o)?.class;
    let Some(p) = vm.space.prop(class, name) else {
        return Ok(None);
    };
    match vm.space.classes.decl(p) {
        Some(d) if d.array_dim == 1 && matches!(d.kind, PropKind::Int) => {}
        other => return Err(bad(what, format!("{name} is declared as {other:?}, not a scalar int"))),
    }
    check_not_skipped(vm, o, p, name, what)?;
    match vm.space.read(o, PropAddr::scalar(p))? {
        Value::Int(i) => Ok(Some(*i)),
        other => Err(bad(what, format!("{name} holds {}, not an int", other.kind_name()))),
    }
}

fn scalar_object(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<Option<ObjRef>, VmError> {
    let p = scalar_prop(vm, o, name, "object", |k| matches!(k, PropKind::Object { .. }), what)?;
    check_not_skipped(vm, o, p, name, what)?;
    match vm.space.read(o, PropAddr::scalar(p))? {
        Value::Object(r) => Ok(*r),
        other => Err(bad(what, format!("{name} holds {}, not an object", other.kind_name()))),
    }
}

fn optional_scalar_object(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<Option<ObjRef>, VmError> {
    let class = vm.space.heap.get(o)?.class;
    let Some(p) = vm.space.prop(class, name) else {
        return Ok(None);
    };
    match vm.space.classes.decl(p) {
        Some(d) if d.array_dim == 1 && matches!(d.kind, PropKind::Object { .. }) => {}
        other => return Err(bad(what, format!("{name} is declared as {other:?}, not a scalar object"))),
    }
    check_not_skipped(vm, o, p, name, what)?;
    match vm.space.read(o, PropAddr::scalar(p))? {
        Value::Object(r) => Ok(*r),
        other => Err(bad(what, format!("{name} holds {}, not an object", other.kind_name()))),
    }
}

fn object_array(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<(PropId, Vec<Option<ObjRef>>), VmError> {
    let p = scalar_prop(
        vm,
        o,
        name,
        "array of objects",
        |k| matches!(k, PropKind::Array(inner) if matches!(**inner, PropKind::Object { .. })),
        what,
    )?;
    check_not_skipped(vm, o, p, name, what)?;
    let v = vm.space.read(o, PropAddr::scalar(p))?;
    let items = v.elements().ok_or_else(|| bad(what, format!("{name} holds {}, not an array", v.kind_name())))?;
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        match item {
            Value::Object(r) => out.push(*r),
            other => return Err(bad(what, format!("{name} element holds {}, not an object", other.kind_name()))),
        }
    }
    Ok((p, out))
}

fn optional_object_array(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<Option<Vec<Option<ObjRef>>>, VmError> {
    let class = vm.space.heap.get(o)?.class;
    if vm.space.prop(class, name).is_none() {
        return Ok(None);
    }
    Ok(Some(object_array(vm, o, name, what)?.1))
}

fn struct_array(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<(PropId, StructId, Vec<Value>), VmError> {
    let class = vm.space.heap.get(o)?.class;
    let p = vm.space.prop(class, name).ok_or_else(|| bad(what, format!("declares no {name}")))?;
    let sid = match vm.space.classes.decl(p) {
        Some(d) if d.array_dim == 1 => match &d.kind {
            PropKind::Array(inner) => match **inner {
                PropKind::Struct(sid) => sid,
                _ => return Err(bad(what, format!("{name} is not declared as an array of structs"))),
            },
            _ => return Err(bad(what, format!("{name} is not declared as an array of structs"))),
        },
        other => return Err(bad(what, format!("{name} is declared as {other:?}, not a scalar array of structs"))),
    };
    check_not_skipped(vm, o, p, name, what)?;
    let v = vm.space.read(o, PropAddr::scalar(p))?;
    let items = v.elements().ok_or_else(|| bad(what, format!("{name} holds {}, not an array", v.kind_name())))?;
    Ok((p, sid, items.to_vec()))
}

fn struct_field<'a>(vm: &'a Vm, v: &'a Value, name: &str, what: &str) -> Result<(usize, &'a PropertyDecl, &'a Value), VmError> {
    let s = v.as_struct().ok_or_else(|| bad(what, format!("expected a struct holding {name}, found {}", v.kind_name())))?;
    let layout = vm
        .space
        .classes
        .struct_layout(s.ty)
        .ok_or_else(|| bad(what, format!("struct for {name} has no defined layout")))?;
    let (idx, decl) = vm
        .space
        .names
        .find(name)
        .and_then(|id| layout.field(id))
        .ok_or_else(|| bad(what, format!("struct {} declares no {name}", layout.path().as_str())))?;
    if decl.array_dim != 1 {
        return Err(bad(what, format!("struct field {name} has array_dim {}, expected scalar (1)", decl.array_dim)));
    }
    let idx = idx as usize;
    let val = s.fields.get(idx).ok_or_else(|| bad(what, format!("struct field {name} index out of bounds")))?;
    Ok((idx, decl, val))
}

fn optional_struct_field<'a>(
    vm: &'a Vm,
    v: &'a Value,
    name: &str,
    what: &str,
) -> Result<Option<(usize, &'a PropertyDecl, &'a Value)>, VmError> {
    let s = v.as_struct().ok_or_else(|| bad(what, format!("expected a struct holding {name}, found {}", v.kind_name())))?;
    let layout = vm
        .space
        .classes
        .struct_layout(s.ty)
        .ok_or_else(|| bad(what, format!("struct for {name} has no defined layout")))?;
    let Some((idx, decl)) = vm.space.names.find(name).and_then(|id| layout.field(id)) else {
        return Ok(None);
    };
    if decl.array_dim != 1 {
        return Err(bad(what, format!("struct field {name} has array_dim {}, expected scalar (1)", decl.array_dim)));
    }
    let idx = idx as usize;
    let val = s.fields.get(idx).ok_or_else(|| bad(what, format!("struct field {name} index out of bounds")))?;
    Ok(Some((idx, decl, val)))
}

fn check_struct_defined(classes: &ClassTable, sid: StructId, visited: &mut Vec<StructId>) -> bool {
    if visited.contains(&sid) {
        return true;
    }
    let Some(layout) = classes.struct_layout(sid) else {
        return false;
    };
    visited.push(sid);
    for (_, decl) in layout.fields() {
        if let PropKind::Struct(nested) = decl.kind
            && !check_struct_defined(classes, nested, visited)
        {
            return false;
        }
    }
    true
}

fn finite_f32(what: &str, label: &str, v: f32) -> Result<f32, VmError> {
    if v.is_finite() {
        Ok(v)
    } else {
        Err(bad(what, format!("{label} is non-finite ({v})")))
    }
}

// ---------------------------------------------------------------------------------------------------------------
// §3.1 GearboxFramework.FlagDefinition.ApplyFlagInitializationData
// ---------------------------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ResolverKind {
    NoOp,
    RuleEngine,
    ObjectProperty,
    ObjectFunction,
    FromContext,
}

fn classify_resolver(vm: &Vm, resolver: ObjRef) -> Result<ResolverKind, VmError> {
    if is_a(vm, resolver, FLAG_RESOLVER_RULE_ENGINE, WHAT_FLAG)? {
        Ok(ResolverKind::RuleEngine)
    } else if is_a(vm, resolver, FLAG_RESOLVER_OBJECT_PROP, WHAT_FLAG)? {
        Ok(ResolverKind::ObjectProperty)
    } else if is_a(vm, resolver, FLAG_RESOLVER_OBJECT_FUNC, WHAT_FLAG)? {
        Ok(ResolverKind::ObjectFunction)
    } else if is_a(vm, resolver, FLAG_RESOLVER_FROM_CONTEXT, WHAT_FLAG)? {
        Ok(ResolverKind::FromContext)
    } else if is_a(vm, resolver, FLAG_RESOLVER_MULTIPLE, WHAT_FLAG)?
        || is_a(vm, resolver, FLAG_RESOLVER_TRANSFORMED, WHAT_FLAG)?
        || exact_class_is(vm, resolver, FLAG_RESOLVER_BASE)?
    {
        Ok(ResolverKind::NoOp)
    } else if is_a(vm, resolver, FLAG_RESOLVER_BASE, WHAT_FLAG)? {
        Err(NotYet::not_ported(
            format!("{WHAT_FLAG}: unknown FlagValueResolver subclass {}", crate::combat_music::path(vm, resolver)),
            GAPS_RECORD,
        )
        .into())
    } else {
        Err(bad(
            WHAT_FLAG,
            format!("ValueResolver {} is not a {FLAG_RESOLVER_BASE}", crate::combat_music::path(vm, resolver)),
        ))
    }
}

struct ParsedFlagInitEntry {
    flag_to_set: ObjRef,
    resolver: ObjRef,
    resolver_kind: ResolverKind,
    chance_true: InitData,
    duration: InitData,
}

enum FlagSet {
    Bool(bool),
    Duration(f32),
}

fn world_time_seconds(vm: &Vm) -> Result<f32, VmError> {
    if let Some(actors) = vm.service::<ow_world::actors::Actors>() {
        let wi = actors.try_borrow().map_err(|_| VmError::ServiceBorrowed("Actors"))?.world_info();
        if let Some(wi) = wi {
            resident(vm, wi)?;
            let class = vm.space.heap.get(wi)?.class;
            if let Some(p) = vm.space.prop(class, "TimeSeconds") {
                match vm.space.classes.decl(p) {
                    Some(d) if d.array_dim == 1 && matches!(d.kind, PropKind::Float) => {}
                    other => return Err(bad(WHAT_FLAG, format!("WorldInfo.TimeSeconds is declared as {other:?}, not a scalar float"))),
                }
                check_not_skipped(vm, wi, p, "TimeSeconds", WHAT_FLAG)?;
                if let Value::Float(t) = vm.space.read(wi, PropAddr::scalar(p))? {
                    return finite_f32(WHAT_FLAG, "WorldInfo.TimeSeconds", *t);
                }
            }
        }
    }
    finite_f32(WHAT_FLAG, "VmClock.time_seconds", vm.clock.time_seconds())
}

fn resolve_chain(
    vm: &mut Vm,
    definition: ObjRef,
    chain: &[Option<ObjRef>],
    source: ObjRef,
    keep_on_none: bool,
) -> Result<Option<ObjRef>, VmError> {
    let mut current = source;
    let attrs = vm.attrs.clone();
    for entry in chain {
        let Some(resolver) = *entry else {
            continue;
        };
        resident(vm, resolver)?;
        let r = attrs.context_resolver(&vm.space, resolver).map_err(VmError::from)?;
        match r
            .resolve(&attrs, resolver, definition, Some(current), &mut EvalCx::new(vm))
            .map_err(VmError::from)?
        {
            Some(next) => {
                resident(vm, next)?;
                current = next;
            }
            None if keep_on_none => break,
            None => return Ok(None),
        }
    }
    Ok(Some(current))
}

/// Walks `FlagDefinition.ContextResolverChain` (`NATIVE_RESOLVE_CONTEXT.md` §3, UNVERIFIED): an empty chain
/// yields `None`, while a `None` answer from a resolver stops the chain and keeps the context so far.
fn resolve_flag_context(vm: &mut Vm, flag_def: ObjRef, source: ObjRef) -> Result<Option<ObjRef>, VmError> {
    let (_, chain) = object_array(vm, flag_def, "ContextResolverChain", WHAT_FLAG)?;
    if chain.is_empty() {
        return Ok(None);
    }
    resolve_chain(vm, flag_def, &chain, source, true)
}

fn implements_flag_provider(vm: &Vm, obj: ObjRef) -> Result<bool, VmError> {
    let Some(iface) = vm.space.classes.by_path(FLAG_PROVIDER) else {
        return Ok(false);
    };
    let class = vm.space.heap.get(obj)?.class;
    match vm.implements_read_only(class, iface) {
        Ok(Some(yes)) => Ok(yes),
        Ok(None) => Err(NotYet::layer_absent(
            format!("{WHAT_FLAG}: interface table of {} is not loaded", crate::combat_music::path(vm, obj)),
            "ow-defs",
            GAPS_RECORD,
        )
        .into()),
        Err(e) => Err(e),
    }
}

/// Resolves the `IFlagProvider` / `RuleEngine` from `resolved_ctx` (`NATIVE_LOOT_MAYA9_EQUIP_LOCALIZE_AND_BMU_GAPS.md`
/// section 3.1, UNVERIFIED in game).
fn resolve_rule_engine_provider(vm: &Vm, resolved_ctx: ObjRef) -> Result<Option<ObjRef>, VmError> {
    if is_a(vm, resolved_ctx, RULE_ENGINE, WHAT_FLAG)? || implements_flag_provider(vm, resolved_ctx)? {
        resident(vm, resolved_ctx)?;
        return Ok(Some(resolved_ctx));
    }
    resident(vm, resolved_ctx)?;
    if let Some(re) = optional_scalar_object(vm, resolved_ctx, "MyRuleEngine", WHAT_FLAG)? {
        resident(vm, re)?;
        return Ok(Some(re));
    }
    if is_a(vm, resolved_ctx, "Engine.Pawn", WHAT_FLAG)?
        && let Some(ctrl) = optional_scalar_object(vm, resolved_ctx, "Controller", WHAT_FLAG)?
    {
        if is_a(vm, ctrl, RULE_ENGINE, WHAT_FLAG)? || implements_flag_provider(vm, ctrl)? {
            resident(vm, ctrl)?;
            return Ok(Some(ctrl));
        }
        resident(vm, ctrl)?;
        if let Some(re) = optional_scalar_object(vm, ctrl, "MyRuleEngine", WHAT_FLAG)? {
            resident(vm, re)?;
            return Ok(Some(re));
        }
    }
    Ok(None)
}

/// Applies `SetValue(val, bResetTimer = false)` or `SetValueForDuration(dur)` in place on an `Object.Flag` struct
/// value (supporting both canonical `Value`/`Raised`/`Lowered`/`RaisedTime`/`LoweredTime`/`Duration` and
/// `bValue`/`bChangedToTrue`/`bChangedToFalse`/`LastTrueTime`/`LastFalseTime`/`Duration` field spellings).
fn apply_flag_mutation(vm: &Vm, flag_struct: &mut Value, op: FlagSet, now: f32) -> Result<(), VmError> {
    let read_flag_bool = |vm: &Vm, v: &Value, primary: &str, alias: &str| -> Result<(usize, bool, bool), VmError> {
        let (idx, decl, val) = match optional_struct_field(vm, v, primary, WHAT_FLAG)? {
            Some(found) => found,
            None => struct_field(vm, v, alias, WHAT_FLAG)?,
        };
        match (&decl.kind, val) {
            (PropKind::Byte { .. } | PropKind::ByteAttribute { .. }, Value::Byte(b)) => Ok((idx, true, *b != 0)),
            (PropKind::Bool, Value::Bool(b)) => Ok((idx, false, *b)),
            _ => Err(bad(WHAT_FLAG, format!("Object.Flag.{primary} holds {}, expected byte or bool", val.kind_name()))),
        }
    };
    let read_flag_float_idx = |vm: &Vm, v: &Value, primary: &str, alias: &str| -> Result<usize, VmError> {
        let (idx, decl, val) = match optional_struct_field(vm, v, primary, WHAT_FLAG)? {
            Some(found) => found,
            None => struct_field(vm, v, alias, WHAT_FLAG)?,
        };
        if !matches!(decl.kind, PropKind::Float) || !matches!(val, Value::Float(_)) {
            return Err(bad(WHAT_FLAG, format!("Object.Flag.{primary} is not a scalar float")));
        }
        Ok(idx)
    };

    let (val_idx, val_is_byte, was) = read_flag_bool(vm, flag_struct, "Value", "bValue")?;
    let (raised_idx, raised_is_byte, _) = read_flag_bool(vm, flag_struct, "Raised", "bChangedToTrue")?;
    let (lowered_idx, lowered_is_byte, _) = read_flag_bool(vm, flag_struct, "Lowered", "bChangedToFalse")?;
    let raised_time_idx = read_flag_float_idx(vm, flag_struct, "RaisedTime", "LastTrueTime")?;
    let lowered_time_idx = read_flag_float_idx(vm, flag_struct, "LoweredTime", "LastFalseTime")?;
    let dur_idx = read_flag_float_idx(vm, flag_struct, "Duration", "Duration")?;

    let mk = |is_byte: bool, b: bool| if is_byte { Value::Byte(u8::from(b)) } else { Value::Bool(b) };
    let fields = &mut flag_struct
        .struct_mut()
        .ok_or_else(|| bad(WHAT_FLAG, "Object.Flag value is not a struct"))?
        .fields;

    match op {
        FlagSet::Bool(new_val) => {
            if new_val != was {
                fields[val_idx] = mk(val_is_byte, new_val);
                fields[raised_idx] = mk(raised_is_byte, new_val);
                fields[lowered_idx] = mk(lowered_is_byte, !new_val);
                if new_val {
                    fields[raised_time_idx] = Value::Float(now);
                    fields[lowered_time_idx] = Value::Float(0.0);
                } else {
                    fields[raised_time_idx] = Value::Float(0.0);
                    fields[lowered_time_idx] = Value::Float(now);
                }
            }
            // bResetTimer is false for ApplyFlagInitializationData; always clears Duration = 0.0.
            fields[dur_idx] = Value::Float(0.0);
        }
        FlagSet::Duration(dur) => {
            fields[val_idx] = mk(val_is_byte, true);
            fields[dur_idx] = Value::Float(dur);
            if !was {
                fields[raised_idx] = mk(raised_is_byte, true);
                fields[lowered_idx] = mk(lowered_is_byte, false);
                fields[raised_time_idx] = Value::Float(now);
                fields[lowered_time_idx] = Value::Float(0.0);
            } else {
                fields[raised_time_idx] = Value::Float(now);
            }
        }
    }
    Ok(())
}

/// `RuleEngine.AddFlag(flag_def)`: registers `flag_def` on `provider` if absent, returning its index in
/// `DynamicFlagDefinitions` / `DynamicFlags` (`NATIVE_LOOT_MAYA9_EQUIP_LOCALIZE_AND_BMU_GAPS.md` §3.1, UNVERIFIED).
fn rule_engine_add_flag(vm: &mut Vm, provider: ObjRef, flag_def: ObjRef) -> Result<usize, VmError> {
    resident(vm, provider)?;
    let (p_defs, defs) = object_array(vm, provider, "DynamicFlagDefinitions", WHAT_FLAG)?;
    let (p_flags, entry_sid, entries) = struct_array(vm, provider, "DynamicFlags", WHAT_FLAG)?;
    if defs.len() != entries.len() {
        return Err(bad(
            WHAT_FLAG,
            format!(
                "RuleEngine DynamicFlagDefinitions ({}) and DynamicFlags ({}) lengths differ",
                defs.len(),
                entries.len()
            ),
        ));
    }
    if let Some(idx) = defs.iter().position(|d| *d == Some(flag_def)) {
        return Ok(idx);
    }
    let mut visited = Vec::new();
    if !check_struct_defined(&vm.space.classes, entry_sid, &mut visited) {
        return Err(bad(WHAT_FLAG, "RuleEngine DynamicFlags entry struct has no defined layout"));
    }
    let zero_entry = vm.space.classes.zero_value(&PropKind::Struct(entry_sid));
    let mut new_defs: Vec<Value> = defs.into_iter().map(Value::Object).collect();
    new_defs.push(Value::Object(Some(flag_def)));
    let mut new_entries = entries;
    new_entries.push(zero_entry);
    let idx = new_defs.len() - 1;
    let defs_val = Value::array(new_defs);
    let entries_val = Value::array(new_entries);
    vm.space
        .heap
        .check_write_in(&vm.space.classes, provider, PropAddr::scalar(p_defs), &[], &defs_val)
        .map_err(|e| bad(WHAT_FLAG, e.to_string()))?;
    vm.space
        .heap
        .check_write_in(&vm.space.classes, provider, PropAddr::scalar(p_flags), &[], &entries_val)
        .map_err(|e| bad(WHAT_FLAG, e.to_string()))?;
    vm.space.write(provider, PropAddr::scalar(p_defs), defs_val)?;
    vm.space.write(provider, PropAddr::scalar(p_flags), entries_val)?;
    Ok(idx)
}

fn rule_engine_set_flag(vm: &mut Vm, provider: ObjRef, flag_def: ObjRef, op: FlagSet, now: f32) -> Result<(), VmError> {
    let idx = rule_engine_add_flag(vm, provider, flag_def)?;
    let (p_flags, _, mut entries) = struct_array(vm, provider, "DynamicFlags", WHAT_FLAG)?;
    let entry = entries.get_mut(idx).ok_or_else(|| bad(WHAT_FLAG, "DynamicFlags entry index out of bounds"))?;
    // DynamicFlags entries either wrap `DynamicFlag` (RuleEngine.DynamicFlagInstanceData) or are `Object.Flag` directly.
    if let Some((df_idx, _, _)) = optional_struct_field(vm, entry, "DynamicFlag", WHAT_FLAG)? {
        let mut updated_flag = entry
            .as_struct()
            .and_then(|s| s.fields.get(df_idx))
            .cloned()
            .ok_or_else(|| bad(WHAT_FLAG, "DynamicFlag slot out of bounds"))?;
        apply_flag_mutation(vm, &mut updated_flag, op, now)?;
        entry
            .struct_mut()
            .ok_or_else(|| bad(WHAT_FLAG, "DynamicFlags entry is not a struct"))?
            .fields[df_idx] = updated_flag;
    } else {
        apply_flag_mutation(vm, entry, op, now)?;
    }
    let arr_val = Value::array(entries);
    vm.space
        .heap
        .check_write_in(&vm.space.classes, provider, PropAddr::scalar(p_flags), &[], &arr_val)
        .map_err(|e| bad(WHAT_FLAG, e.to_string()))?;
    vm.space.write(provider, PropAddr::scalar(p_flags), arr_val)?;
    Ok(())
}

fn preflight_flag_resolver(
    vm: &Vm,
    flag_def: ObjRef,
    resolver: ObjRef,
    visited: &mut DetSet<ObjRef>,
) -> Result<ResolverKind, VmError> {
    if !visited.insert(flag_def) {
        return Err(bad(WHAT_FLAG, "cyclic FromContextFlagValueResolver chain"));
    }
    let kind = classify_resolver(vm, resolver)?;
    match kind {
        ResolverKind::ObjectFunction => {
            return Err(NotYet::not_ported(
                format!("{WHAT_FLAG}: ObjectFunctionFlagValueResolver by-reference flag setter is not ported"),
                GAPS_RECORD,
            )
            .into());
        }
        ResolverKind::FromContext => {
            resident(vm, resolver)?;
            if let Some(inner_flag) = optional_scalar_object(vm, resolver, "InnerFlag", WHAT_FLAG)? {
                resident(vm, inner_flag)?;
                if let Some(chain) = optional_object_array(vm, resolver, "ContextResolverChain", WHAT_FLAG)? {
                    for r in chain.into_iter().flatten() {
                        resident(vm, r)?;
                    }
                }
                if let Some(inner_resolver) = scalar_object(vm, inner_flag, "ValueResolver", WHAT_FLAG)? {
                    let _ = preflight_flag_resolver(vm, inner_flag, inner_resolver, visited)?;
                }
            }
        }
        ResolverKind::ObjectProperty => {
            resident(vm, resolver)?;
        }
        ResolverKind::NoOp | ResolverKind::RuleEngine => {}
    }
    Ok(kind)
}

fn set_flag_on_definition(
    vm: &mut Vm,
    flag_def: ObjRef,
    context_source: ObjRef,
    op: FlagSet,
    now: f32,
) -> Result<(), VmError> {
    resident(vm, flag_def)?;
    let Some(resolver) = scalar_object(vm, flag_def, "ValueResolver", WHAT_FLAG)? else {
        return Ok(());
    };
    let Some(resolved_ctx) = resolve_flag_context(vm, flag_def, context_source)? else {
        return Ok(());
    };
    let mut visited_flags = DetSet::new();
    set_flag_on_value_resolver(vm, flag_def, resolver, resolved_ctx, op, now, &mut visited_flags)
}

fn set_flag_on_value_resolver(
    vm: &mut Vm,
    flag_def: ObjRef,
    resolver: ObjRef,
    resolved_ctx: ObjRef,
    op: FlagSet,
    now: f32,
    visited_flags: &mut DetSet<ObjRef>,
) -> Result<(), VmError> {
    if !visited_flags.insert(flag_def) {
        return Err(bad(WHAT_FLAG, "cyclic FromContextFlagValueResolver chain"));
    }
    resident(vm, flag_def)?;
    let kind = classify_resolver(vm, resolver)?;
    match kind {
        ResolverKind::NoOp => Ok(()),
        ResolverKind::RuleEngine => {
            if let Some(provider) = resolve_rule_engine_provider(vm, resolved_ctx)? {
                rule_engine_set_flag(vm, provider, flag_def, op, now)?;
            }
            Ok(())
        }
        ResolverKind::ObjectProperty => {
            resident(vm, resolver)?;
            let prop_name = {
                let p = scalar_prop(
                    vm,
                    resolver,
                    "PropertyName",
                    "name or string",
                    |k| matches!(k, PropKind::Name | PropKind::Str),
                    WHAT_FLAG,
                )?;
                check_not_skipped(vm, resolver, p, "PropertyName", WHAT_FLAG)?;
                match vm.space.read(resolver, PropAddr::scalar(p))? {
                    Value::Name(id) => vm.space.names.text(*id).into_owned(),
                    Value::Str(s) => s.to_string(),
                    other => return Err(bad(WHAT_FLAG, format!("PropertyName holds {}, not a name/string", other.kind_name()))),
                }
            };
            if prop_name.is_empty() || prop_name.eq_ignore_ascii_case("None") {
                return Ok(());
            }
            resident(vm, resolved_ctx)?;
            let prop = scalar_prop(
                vm,
                resolved_ctx,
                &prop_name,
                "struct",
                |k| matches!(k, PropKind::Struct(_)),
                WHAT_FLAG,
            )?;
            check_not_skipped(vm, resolved_ctx, prop, &prop_name, WHAT_FLAG)?;
            let mut flag_val = vm.space.read(resolved_ctx, PropAddr::scalar(prop))?.clone();
            apply_flag_mutation(vm, &mut flag_val, op, now)?;
            vm.space
                .heap
                .check_write_in(&vm.space.classes, resolved_ctx, PropAddr::scalar(prop), &[], &flag_val)
                .map_err(|e| bad(WHAT_FLAG, e.to_string()))?;
            vm.space.write(resolved_ctx, PropAddr::scalar(prop), flag_val)?;
            Ok(())
        }
        ResolverKind::FromContext => {
            resident(vm, resolver)?;
            let Some(inner_flag) = optional_scalar_object(vm, resolver, "InnerFlag", WHAT_FLAG)? else {
                return Ok(());
            };
            resident(vm, inner_flag)?;
            let inner_ctx = match optional_object_array(vm, resolver, "ContextResolverChain", WHAT_FLAG)? {
                Some(chain) if !chain.is_empty() => match resolve_chain(vm, inner_flag, &chain, resolved_ctx, false)? {
                    Some(c) => c,
                    None => return Ok(()),
                },
                _ => resolved_ctx,
            };
            // Section 3.1: FromContextFlagValueResolver delegates directly to InnerFlag.ValueResolver's
            // SetValue / SetValueForDuration with `inner_ctx` (do not re-run InnerFlag.ContextResolverChain).
            let Some(inner_resolver) = scalar_object(vm, inner_flag, "ValueResolver", WHAT_FLAG)? else {
                return Ok(());
            };
            set_flag_on_value_resolver(vm, inner_flag, inner_resolver, inner_ctx, op, now, visited_flags)
        }
        ResolverKind::ObjectFunction => Err(NotYet::not_ported(
            format!("{WHAT_FLAG}: ObjectFunctionFlagValueResolver by-reference flag setter is not ported"),
            GAPS_RECORD,
        )
        .into()),
    }
}

/// Section 3.1 of `NATIVE_LOOT_MAYA9_EQUIP_LOCALIZE_AND_BMU_GAPS.md` (UNVERIFIED in game).
pub fn apply_flag_initialization(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let declared = c.vm.function(c.function).and_then(|d| d.params.first()).map(|p| p.kind.clone());
    if !matches!(&declared, Some(PropKind::Array(inner)) if matches!(**inner, PropKind::Struct(_))) {
        return Err(bad(WHAT_FLAG, "FlagsToSet is not declared as an array of a struct"));
    }
    // A skipped source array (module documentation): asked of the store's mark across cooked and runtime archetypes,
    // before the value is trusted.
    if let Some((owner, at)) = c.arg_property(0)
        && is_skipped_chain(c.vm, owner, at.prop)
    {
        return Err(NotYet::layer_absent(FLAG_SKIPPED, FLAG_SKIPPED_LAYER, RECORD).into());
    }
    let entries_slice = c.arg(0)?.elements().map(<[Value]>::to_vec).unwrap_or_default();
    let context_source = if c.arg_count() > 1 {
        match c.arg(1)? {
            Value::Object(o) => *o,
            Value::None => None,
            other => return Err(bad(WHAT_FLAG, format!("ContextSource holds {}, not an object", other.kind_name()))),
        }
    } else {
        None
    };
    let Some(context_source) = context_source else {
        return Ok(Value::None);
    };
    if entries_slice.is_empty() {
        return Ok(Value::None);
    }

    // Write-free, draw-free preflight over all entries before mutating any state or drawing RNG.
    resident(c.vm, context_source)?;
    let mut parsed: Vec<ParsedFlagInitEntry> = Vec::with_capacity(entries_slice.len());
    for entry in &entries_slice {
        let (_, flag_decl, flag_val) = struct_field(c.vm, entry, "FlagToSet", WHAT_FLAG)?;
        if !matches!(flag_decl.kind, PropKind::Object { .. }) {
            return Err(bad(WHAT_FLAG, "FlagDefinitionInitialization.FlagToSet is not an object field"));
        }
        let flag_to_set = match flag_val {
            Value::Object(o) => *o,
            other => return Err(bad(WHAT_FLAG, format!("FlagToSet holds {}, not an object", other.kind_name()))),
        };
        let (_, chance_decl, chance_val) = struct_field(c.vm, entry, "ChanceTrue", WHAT_FLAG)?;
        if !matches!(chance_decl.kind, PropKind::Struct(_)) {
            return Err(bad(WHAT_FLAG, "FlagDefinitionInitialization.ChanceTrue is not a struct field"));
        }
        let chance_true = ow_attr::eval::init_data(&c.vm.space, chance_val).map_err(VmError::from)?;
        let (_, dur_decl, dur_val) = struct_field(c.vm, entry, "Duration", WHAT_FLAG)?;
        if !matches!(dur_decl.kind, PropKind::Struct(_)) {
            return Err(bad(WHAT_FLAG, "FlagDefinitionInitialization.Duration is not a struct field"));
        }
        let duration = ow_attr::eval::init_data(&c.vm.space, dur_val).map_err(VmError::from)?;
        // ProbabilityTrue is intentionally ignored by the native implementation (§3.1).

        let Some(flag_to_set) = flag_to_set else {
            continue;
        };
        resident(c.vm, flag_to_set)?;
        let (_, chain) = object_array(c.vm, flag_to_set, "ContextResolverChain", WHAT_FLAG)?;
        let resolver = scalar_object(c.vm, flag_to_set, "ValueResolver", WHAT_FLAG)?;
        if chain.is_empty() {
            continue;
        }
        let Some(resolver) = resolver else {
            continue;
        };
        for r in chain.iter().copied().flatten() {
            resident(c.vm, r)?;
        }
        let mut preflight_visited = DetSet::new();
        let resolver_kind = preflight_flag_resolver(c.vm, flag_to_set, resolver, &mut preflight_visited)?;
        parsed.push(ParsedFlagInitEntry {
            flag_to_set,
            resolver,
            resolver_kind,
            chance_true,
            duration,
        });
    }

    if parsed.is_empty() {
        return Ok(Value::None);
    }

    let now = world_time_seconds(c.vm)?;
    let before = Counters::read(c.vm);
    let attrs = c.vm.attrs.clone();
    let run: Result<(), VmError> = (|| {
        for item in parsed {
            let Some(resolved_ctx) = resolve_flag_context(c.vm, item.flag_to_set, context_source)? else {
                continue;
            };
            // Pre-roll setup virtual: only RuleEngineFlagValueResolver registers FlagToSet on its provider.
            if item.resolver_kind == ResolverKind::RuleEngine
                && let Some(provider) = resolve_rule_engine_provider(c.vm, resolved_ctx)?
            {
                let _ = rule_engine_add_flag(c.vm, provider, item.flag_to_set)?;
            }
            let _ = item.resolver;
            let chance = finite_f32(
                WHAT_FLAG,
                "ChanceTrue",
                attrs
                    .evaluate_init(&item.chance_true, Some(resolved_ctx), None, &mut EvalCx::new(c.vm))
                    .map_err(VmError::from)?,
            )?;
            let roll = f32::from(c.vm.rng.crt(CrtStream::AttributeVariance).rand15()) * (1.0_f32 / 32_767.0_f32);
            // Duration is ALWAYS evaluated even when chance < roll (§3.1 step 2).
            let duration = finite_f32(
                WHAT_FLAG,
                "Duration",
                attrs
                    .evaluate_init(&item.duration, Some(resolved_ctx), None, &mut EvalCx::new(c.vm))
                    .map_err(VmError::from)?,
            )?;
            let op = if chance < roll {
                FlagSet::Bool(false)
            } else if f64::from(duration) > 0.0001 {
                FlagSet::Duration(duration)
            } else {
                FlagSet::Bool(true)
            };
            set_flag_on_definition(c.vm, item.flag_to_set, context_source, op, now)?;
        }
        Ok(())
    })();
    run.map_err(|e| after_counted_writes(c.vm, before, e))?;
    Ok(Value::None)
}

// ---------------------------------------------------------------------------------------------------------------
// §3.2 WillowGame.BalanceModifierDefinition.ApplyPlayThroughBasedPlayerAttributeEffects
// ---------------------------------------------------------------------------------------------------------------

fn parse_effect_data(vm: &Vm, entry: &Value) -> Result<EffectData, VmError> {
    let (_, attr_decl, attr_val) = struct_field(vm, entry, "AttributeToModify", WHAT_PT)?;
    if !matches!(attr_decl.kind, PropKind::Object { .. }) {
        return Err(bad(WHAT_PT, "AttributeEffectData.AttributeToModify is not an object field"));
    }
    let attr = match attr_val {
        Value::Object(o) => *o,
        other => return Err(bad(WHAT_PT, format!("AttributeToModify holds {}, not an object", other.kind_name()))),
    };
    let (_, mod_decl, mod_val) = struct_field(vm, entry, "ModifierType", WHAT_PT)?;
    if !matches!(mod_decl.kind, PropKind::Byte { .. } | PropKind::ByteAttribute { .. }) {
        return Err(bad(WHAT_PT, "AttributeEffectData.ModifierType is not a byte field"));
    }
    let raw_mod = match mod_val {
        Value::Byte(b) => *b,
        other => return Err(bad(WHAT_PT, format!("ModifierType holds {}, not a byte", other.kind_name()))),
    };
    let modifier_type = ModifierType::from_raw(i64::from(raw_mod))
        .ok_or_else(|| bad(WHAT_PT, format!("AttributeEffectData.ModifierType {raw_mod} is outside EModifierType")))?;
    let (_, val_decl, val_v) = struct_field(vm, entry, "BaseModifierValue", WHAT_PT)?;
    if !matches!(val_decl.kind, PropKind::Struct(_)) {
        return Err(bad(WHAT_PT, "AttributeEffectData.BaseModifierValue is not a struct field"));
    }
    let base_modifier_value = ow_attr::eval::init_data(&vm.space, val_v).map_err(VmError::from)?;
    Ok(EffectData::new(attr, modifier_type, base_modifier_value))
}

/// Section 3.2 of `NATIVE_LOOT_MAYA9_EQUIP_LOCALIZE_AND_BMU_GAPS.md` (UNVERIFIED in game).
pub fn apply_playthrough_effects(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let target_obj = match c.arg(0)? {
        Value::Object(Some(o)) => *o,
        Value::Object(None) | Value::None => return Ok(Value::None),
        other => return Err(bad(WHAT_PT, format!("TargetObject holds {}, not an object", other.kind_name()))),
    };
    // No world is the world layer's absence (`LayerAbsent`); a world without its `WorldInfo` has no GRI: nothing.
    let actors = ow_world::actors::actors_of(c.vm)?;
    let world = actors.try_borrow().map_err(|_| VmError::ServiceBorrowed("Actors"))?.world_info();
    let Some(world) = world else {
        return Ok(Value::None);
    };
    resident(c.vm, world)?;
    let Some(gri) = scalar_object(c.vm, world, "GRI", WHAT_PT)? else {
        return Ok(Value::None);
    };
    if !is_a(c.vm, gri, WILLOW_GRI, WHAT_PT)? {
        return Ok(Value::None);
    }
    resident(c.vm, gri)?;
    let playthrough = scalar_int(c.vm, gri, "CurrentPlaythrough", WHAT_PT)?;
    if playthrough <= 1 {
        return Ok(Value::None);
    }
    resident(c.vm, target_obj)?;

    // Fetch WillowGlobals.PlayThroughBasedBalanceModifiers; if globals or table is absent/empty, refuse with
    // LayerAbsent("DLC content manager") since lazy population requires WillowDownloadableContentManager (§3.2).
    let wg = match c.vm.service::<ow_world::query::WorldQuery>() {
        Some(q) => q.try_borrow().map_err(|_| VmError::ServiceBorrowed("WorldQuery"))?.globals(),
        None => None,
    };
    let Some(wg) = wg else {
        return Err(NotYet::layer_absent(PLAYTHROUGH_TABLE, DLC_MANAGER_LAYER, GAPS_RECORD).into());
    };
    resident(c.vm, wg)?;
    let (_, mods) = object_array(c.vm, wg, "PlayThroughBasedBalanceModifiers", WHAT_PT)?;
    if mods.is_empty() {
        return Err(NotYet::layer_absent(PLAYTHROUGH_TABLE, DLC_MANAGER_LAYER, GAPS_RECORD).into());
    }

    let op = optional_scalar_int(c.vm, gri, "OverpowerLevelModifier", WHAT_PT)?.unwrap_or(0);

    // Upper bound `max_effective_cap`: 50 unless playthrough == 2, where owned DLC level caps apply (§3.2).
    let max_effective_cap = if playthrough != 2 {
        BASE_PLAYER_LEVEL_CAP
    } else {
        let Some(balance) = c.vm.service::<ow_world::world::BalanceState>() else {
            return Err(NotYet::layer_absent(PLAYTHROUGH_TABLE, DLC_MANAGER_LAYER, GAPS_RECORD).into());
        };
        let upgrades = balance
            .try_borrow()
            .map_err(|_| VmError::ServiceBorrowed("BalanceState"))?
            .snapshot
            .level_cap_packs;
        let owned_cap = ow_balance::cap::max_exp_level(upgrades)
            .get()
            .clamp(BASE_PLAYER_LEVEL_CAP, MAX_POSSIBLE_PLAYER_LEVEL_CAP);
        if owned_cap == MAX_POSSIBLE_PLAYER_LEVEL_CAP && op >= 0 {
            owned_cap.saturating_add(op.min(MAX_OVERPOWER_CAP))
        } else {
            owned_cap
        }
    };

    // Raw effective level (§3.2).
    let raw_effective = if op <= 0 {
        let mut max_exp: i32 = 0;
        if let Some(pri_array) = optional_object_array(c.vm, gri, "PRIArray", WHAT_PT)? {
            for entry in pri_array.into_iter().flatten() {
                if exact_class_is(c.vm, entry, WILLOW_PRI)? {
                    resident(c.vm, entry)?;
                    let lvl = scalar_int(c.vm, entry, "ExpLevel", WHAT_PT)?;
                    if lvl > max_exp {
                        max_exp = lvl;
                    }
                }
            }
        }
        if max_exp > 0 {
            max_exp.min(MAX_POSSIBLE_PLAYER_LEVEL_CAP)
        } else {
            1
        }
    } else {
        MAX_POSSIBLE_PLAYER_LEVEL_CAP.saturating_add(op)
    };

    let effective_level = raw_effective.min(max_effective_cap).max(BASE_PLAYER_LEVEL_CAP);

    let pt_idx = usize::try_from(playthrough).map_err(|_| bad(WHAT_PT, format!("invalid playthrough {playthrough}")))?;
    let Some(def) = mods.get(pt_idx).copied().flatten() else {
        return Ok(Value::None);
    };
    resident(c.vm, def)?;
    let (_, _, balance_mods) = struct_array(c.vm, def, "BalanceModifiers", WHAT_PT)?;

    // Scan BalanceModifiers backwards from the last element down to 0, stopping at the first match (§3.2).
    let mut matched_effects: Option<Vec<EffectData>> = None;
    for entry in balance_mods.iter().rev() {
        let (_, min_decl, min_val) = struct_field(c.vm, entry, "MinEffectiveLevel", WHAT_PT)?;
        let min_level = match (&min_decl.kind, min_val) {
            (PropKind::Byte { .. } | PropKind::ByteAttribute { .. }, Value::Byte(b)) => i32::from(*b),
            (PropKind::Int, Value::Int(i)) => *i,
            _ => {
                return Err(bad(
                    WHAT_PT,
                    format!("BalanceModifiers.MinEffectiveLevel holds {}, expected byte or int", min_val.kind_name()),
                ));
            }
        };
        if min_level <= effective_level {
            let (_, eff_decl, eff_val) = struct_field(c.vm, entry, "AttributeEffectsForPlayers", WHAT_PT)?;
            if !matches!(&eff_decl.kind, PropKind::Array(inner) if matches!(**inner, PropKind::Struct(_))) {
                return Err(bad(
                    WHAT_PT,
                    "BalanceModifiers.AttributeEffectsForPlayers is not declared as an array of structs",
                ));
            }
            let items = eff_val
                .elements()
                .ok_or_else(|| bad(WHAT_PT, "AttributeEffectsForPlayers is not an array"))?;
            let mut effects = Vec::with_capacity(items.len());
            for item in items {
                effects.push(parse_effect_data(c.vm, item)?);
            }
            matched_effects = Some(effects);
            break;
        }
    }

    let Some(effects) = matched_effects else {
        return Ok(Value::None);
    };
    if effects.is_empty() {
        return Ok(Value::None);
    }

    let before = Counters::read(c.vm);
    let attrs = c.vm.attrs.clone();
    attrs
        .apply_effects(&effects, Some(target_obj), None, &mut EvalCx::new(c.vm))
        .map_err(|e| after_counted_writes(c.vm, before, VmError::from(e)))?;
    Ok(Value::None)
}

/// Binds both in Off (keep-existing).
pub fn register(vm: &mut Vm) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Ok(());
    }
    crate::hit::bind_fn(vm, APPLY_FLAG_INITIALIZATION, apply_flag_initialization)?;
    crate::hit::bind_fn(vm, APPLY_PLAYTHROUGH_EFFECTS, apply_playthrough_effects)?;
    Ok(())
}

#[cfg(test)]
#[path = "maya9_tests.rs"]
mod tests;
