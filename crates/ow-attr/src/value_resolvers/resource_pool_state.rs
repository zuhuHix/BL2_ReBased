//! `WillowGame.ResourcePoolStateAttributeValueResolver` (`NATIVE_ATTR_RESOLVER_GAPS.md` section 4, clean room;
//! **UNVERIFIED in the running game**): `1.0` if the context `Engine.ResourcePool` is in `PoolState`
//! (`EResourcePoolState`: `0` `RPS_Depleted`, `1` `RPS_Filled`, `2` `RPS_Regenerating`), else `0.0`.
//!
//! - **`ParityMode::Reference`** stays unchanged: checks `PoolState` (`>= 3` is `BadData`) and answers
//!   `NotYet { NotRead }` naming the state (`NATIVE_ATTRIBUTES.md section 6`).
//! - **`ParityMode::Off`** (Hub ruling R1 applied): write-free and load-free on resolver, context pool,
//!   `Definition`, and `Definition.Resource`. Validates `PoolState` (scalar `Byte`); returns `0.0` when
//!   `PoolState >= 3` or when `context` is not an `Engine.ResourcePool` subclass. Reads `MaxValue`, `MinValue`,
//!   `CurrentValue`, `IsRegenerating`, and `Definition.Resource.bIntegerOnlyUpdates` (`UNVERIFIED` fitted layout
//!   match), then evaluates `ResourcePool.IsResourcePoolInState` using double-precision tolerance `0.0001`.
//!   `base_value` forwards to `value`; `storage` returns `Ok(None)` (writes answer `false`).

use ow_core::{NotYet, ParityMode};
use ow_object::heap::ObjectSpace;
use ow_object::ids::ObjRef;
use ow_object::layout::PropKind;
use ow_object::value::Value;

use super::RECORD;
use crate::api::{AttrError, EvalCx, ValueResolver, WorldParts};
use crate::eval::{byte, class_path, is_a_complete, not_resident, parity, required, scalar_field};
use crate::registry::AttributeSystem;

const WHO: &str = "ResourcePoolStateAttributeValueResolver";
const RECORD_GAPS: &str = "NATIVE_ATTR_RESOLVER_GAPS.md section 4";
const RESOURCE_POOL: &str = "Engine.ResourcePool";

/// Double-precision comparison tolerance in `ResourcePool.IsResourcePoolInState` (`NATIVE_ATTR_RESOLVER_GAPS.md`
/// section 4.1; UNVERIFIED in game).
const TOLERANCE: f64 = 0.0001;

pub(crate) struct ResourcePoolState;

const STATES: [&str; 3] = ["RPS_Depleted", "RPS_Filled", "RPS_Regenerating"];

fn bad(reason: String) -> AttrError {
    AttrError::BadData {
        reason: reason.into(),
    }
}

fn value_reference(cx: &mut EvalCx<'_>, resolver: ObjRef) -> Result<f32, AttrError> {
    let raw = byte("PoolState", &required(cx, resolver, "PoolState")?)?;
    let state = STATES
        .get(usize::from(raw))
        .ok_or_else(|| {
            bad(format!(
                "ResourcePoolStateAttributeValueResolver PoolState {raw} is outside the enum"
            ))
        })?;
    Err(NotYet::not_read(
        format!("ResourcePoolStateAttributeValueResolver: how a pool is found to be in state {state}"),
        RECORD,
    )
    .into())
}

fn scalar_float(
    space: &ObjectSpace,
    defs: Option<&ow_defs::DefStore>,
    obj: ObjRef,
    name: &str,
) -> Result<f32, AttrError> {
    match scalar_field(space, defs, obj, name, RECORD_GAPS)? {
        (Value::Float(v), PropKind::Float | PropKind::FloatAttribute) => Ok(*v),
        _ => Err(bad(format!(
            "{WHO}: {}.{name} is not declared as a scalar float",
            class_path(space, obj)
        ))),
    }
}

/// Off read (`NATIVE_ATTR_RESOLVER_GAPS.md` section 4.2, Hub ruling R1; UNVERIFIED in game). Pure read: writes, loads,
/// and interns nothing.
fn value_off(cx: &mut EvalCx<'_>, resolver: ObjRef, context: ObjRef) -> Result<f32, AttrError> {
    let WorldParts { space, defs, .. } = cx.world.parts();
    let (space, defs): (&ObjectSpace, Option<&ow_defs::DefStore>) = (space, defs.as_deref());
    if not_resident(space, defs, resolver)? {
        return Err(NotYet::not_read(
            format!("{WHO}: resolver is not loaded (a load is a write)"),
            RECORD_GAPS,
        )
        .into());
    }
    let raw = match scalar_field(space, defs, resolver, "PoolState", RECORD_GAPS)? {
        (Value::Byte(b), PropKind::Byte { .. }) => *b,
        _ => return Err(bad(format!("{WHO}: PoolState is not declared as a scalar byte"))),
    };
    let context_class = space.heap.get(context)?.class;
    // Hub ruling R1: out-of-range PoolState (>= 3) matches native Ok(0.0).
    if raw >= 3 {
        return Ok(0.0);
    }
    if !is_a_complete(space, context_class, &[RESOURCE_POOL], WHO, RECORD_GAPS)? {
        return Ok(0.0);
    }
    if not_resident(space, defs, context)? {
        return Err(NotYet::not_read(
            format!("{WHO}: pool {} is not loaded (a load is a write)", class_path(space, context)),
            RECORD_GAPS,
        )
        .into());
    }
    let max_value = scalar_float(space, defs, context, "MaxValue")?;
    let min_value = scalar_float(space, defs, context, "MinValue")?;
    let current_value = scalar_float(space, defs, context, "CurrentValue")?;
    let is_regenerating = match scalar_field(space, defs, context, "IsRegenerating", RECORD_GAPS)? {
        (Value::Int(n), PropKind::Int | PropKind::IntAttribute) => *n,
        _ => {
            return Err(bad(format!(
                "{WHO}: {}.IsRegenerating is not declared as a scalar int",
                class_path(space, context)
            )));
        }
    };
    // Follow Definition -> Resource -> bIntegerOnlyUpdates unconditionally before the state branch, matching native.
    let def = match scalar_field(space, defs, context, "Definition", RECORD_GAPS)? {
        (Value::Object(Some(d)), PropKind::Object { .. }) => *d,
        (Value::Object(None), PropKind::Object { .. }) => {
            return Err(bad(format!(
                "{WHO}: {}.Definition is None (native dereferences null)",
                class_path(space, context)
            )));
        }
        _ => {
            return Err(bad(format!(
                "{WHO}: {}.Definition is not declared as a scalar object reference",
                class_path(space, context)
            )));
        }
    };
    if not_resident(space, defs, def)? {
        return Err(NotYet::not_read(
            format!("{WHO}: pool Definition {} is not loaded (a load is a write)", class_path(space, def)),
            RECORD_GAPS,
        )
        .into());
    }
    let resource = match scalar_field(space, defs, def, "Resource", RECORD_GAPS)? {
        (Value::Object(Some(r)), PropKind::Object { .. }) => *r,
        (Value::Object(None), PropKind::Object { .. }) => {
            return Err(bad(format!(
                "{WHO}: {}.Resource is None (native dereferences null)",
                class_path(space, def)
            )));
        }
        _ => {
            return Err(bad(format!(
                "{WHO}: {}.Resource is not declared as a scalar object reference",
                class_path(space, def)
            )));
        }
    };
    if not_resident(space, defs, resource)? {
        return Err(NotYet::not_read(
            format!(
                "{WHO}: ResourceDefinition {} is not loaded (a load is a write)",
                class_path(space, resource)
            ),
            RECORD_GAPS,
        )
        .into());
    }
    let int_only = match scalar_field(space, defs, resource, "bIntegerOnlyUpdates", RECORD_GAPS)? {
        (Value::Bool(b), PropKind::Bool) => *b,
        _ => {
            return Err(bad(format!(
                "{WHO}: {}.bIntegerOnlyUpdates is not declared as a scalar bool",
                class_path(space, resource)
            )));
        }
    };
    let effective_max = if int_only {
        if max_value.is_nan() {
            f32::NAN
        } else if max_value.is_finite()
            && max_value >= (i32::MIN as f32)
            && max_value < 2_147_483_648.0_f32
        {
            (max_value as i32) as f32
        } else {
            max_value
        }
    } else {
        max_value
    };
    let in_state = match raw {
        // RPS_Depleted: single-precision diff/abs promoted to double < 0.0001, and CurrentValue < raw MaxValue.
        0 => f64::from((current_value - min_value).abs()) < TOLERANCE && current_value < max_value,
        // RPS_Filled: single-precision diff/abs against effective_max promoted to double < 0.0001.
        1 => f64::from((current_value - effective_max).abs()) < TOLERANCE,
        // RPS_Regenerating: IsRegenerating != 0.
        2 => is_regenerating != 0,
        _ => false,
    };
    Ok(if in_state { 1.0 } else { 0.0 })
}

impl ValueResolver for ResourcePoolState {
    fn value(
        &self,
        _sys: &AttributeSystem,
        resolver: ObjRef,
        context: ObjRef,
        _previous: f32,
        cx: &mut EvalCx<'_>,
    ) -> Result<f32, AttrError> {
        if parity(cx) == ParityMode::Reference {
            return value_reference(cx, resolver);
        }
        value_off(cx, resolver, context)
    }
}
