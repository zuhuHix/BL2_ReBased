//! Owner: lane W3-ATTRCTX. The pool resolvers: ResourcePool and WeaponResourcePool (NATIVE_ATTRIBUTES.md section 5,
//! confidence medium). Finding the owner (the resource definition's own owner resolver) and its pool for the resource
//! is the engine's, through [`EngineQuery::ResourcePool`]. UNVERIFIED in the running game.

use ow_core::{NotYet, ParityMode};
use ow_object::ids::ObjRef;
use ow_object::value::Value;

use super::{RECORD, ensure_loaded, is_a, not_declared, object_prop};
use crate::api::{AttrError, ContextResolver, EngineQuery, EvalCx};
use crate::registry::AttributeSystem;

const GAPS_RECORD: &str = "docs/verification/NATIVE_RESOURCE_POOL_GAPS.md";

/// Load-free residency check for Off pool resolvers (`NATIVE_RESOURCE_POOL_GAPS.md` section 3.2): refuses unloaded or
/// failed store handles with `NotYet { NotRead }` without mutating `DefStore`, and delegates slotless stand-ins to
/// [`crate::eval::slotless_refusal`] (preserving `LayerAbsent("ow-defs")` without a store and `"stays a stand-in"`
/// with an empty store).
fn require_resident_off(cx: &mut EvalCx<'_>, o: ObjRef, who: &'static str) -> Result<(), AttrError> {
    let parts = cx.world.parts();
    let space = &*parts.space;
    if let Some(defs) = parts.defs.as_deref()
        && (defs.is_unloaded(space, o) || defs.is_failed(space, o))
    {
        return Err(NotYet::not_read(
            format!("{who}: unloaded handle {o:?} (a load is a write)"),
            GAPS_RECORD,
        )
        .into());
    }
    crate::eval::slotless_refusal(space, parts.defs.is_some(), o)?;
    let entry = space.heap.get(o)?;
    let slotless = space
        .classes
        .get_layout(entry.class)
        .is_some_and(|l| entry.slots.len() < l.slot_count() as usize);
    if slotless {
        return Err(NotYet::not_read(format!("{who}: slotless object {o:?}"), GAPS_RECORD).into());
    }
    Ok(())
}

/// The resource the resolver object names in property `name`: `Ok(None)` for a None reference, `NotYet { NotRead }`
/// when the resolver's class declares no such property. In `ParityMode::Off`, verifies residency load-free (zero
/// `ensure_loaded` calls) on both `resolver` and any returned resource; `ParityMode::Reference` preserves the prior
/// `ensure_loaded(cx, resolver)` behaviour.
fn resource_of(
    cx: &mut EvalCx<'_>,
    resolver: ObjRef,
    name: &str,
    who: &'static str,
) -> Result<Option<ObjRef>, AttrError> {
    let off = crate::eval::parity(cx) == ParityMode::Off;
    if off {
        require_resident_off(cx, resolver, who)?;
    } else {
        ensure_loaded(cx, resolver)?;
    }
    let res = {
        let parts = cx.world.parts();
        match object_prop(parts.space, resolver, name)? {
            Some(r) => r,
            None => return Err(not_declared(parts.space, resolver, name, who)),
        }
    };
    if off
        && let Some(r) = res
    {
        require_resident_off(cx, r, who)?;
    }
    Ok(res)
}

/// `ResourcePoolAttributeContextResolver`: the source's pool for the resolver's `Resource`
/// ([`EngineQuery::ResourcePool`]); None for a None source, a None `Resource` (as the C++ oracle,
/// `src/progression.cpp`) or no such pool.
#[derive(Debug, Clone, Copy, Default)]
pub struct ResourcePool;

impl ContextResolver for ResourcePool {
    fn resolve(
        &self,
        _sys: &AttributeSystem,
        resolver: ObjRef,
        _attr: ObjRef,
        source: Option<ObjRef>,
        cx: &mut EvalCx<'_>,
    ) -> Result<Option<ObjRef>, AttrError> {
        let Some(s) = source else { return Ok(None) };
        let who = "ResourcePoolAttributeContextResolver";
        match resource_of(cx, resolver, "Resource", who)? {
            Some(resource) => cx
                .world
                .engine_query(EngineQuery::ResourcePool { resource }, s),
            None => Ok(None),
        }
    }
}

/// `WeaponResourcePoolAttributeContextResolver`: as [`ResourcePool`] with the resolver's `PrimaryHandResource`, or
/// its `OffHandResource` when the source weapon's `bOffHand` is set. That the two resources are the resolver's
/// fields is this port's reading of the record. A source that is not a weapon is `NotYet { NotRead }`.
/// Registered as `Engine.WeaponResourcePoolAttributeContextResolver` ([`super::READ_FROM_PACKAGES`]).
#[derive(Debug, Clone, Copy, Default)]
pub struct WeaponResourcePool;

impl ContextResolver for WeaponResourcePool {
    fn resolve(
        &self,
        _sys: &AttributeSystem,
        resolver: ObjRef,
        _attr: ObjRef,
        source: Option<ObjRef>,
        cx: &mut EvalCx<'_>,
    ) -> Result<Option<ObjRef>, AttrError> {
        const WHO: &str = "WeaponResourcePoolAttributeContextResolver";
        let Some(s) = source else { return Ok(None) };
        let is_weapon = {
            let parts = cx.world.parts();
            is_a(parts.space, s, "Engine.Weapon")?
        };
        if !is_weapon {
            return Err(NotYet::not_read(
                format!("{WHO} on a source that is not a weapon"),
                RECORD,
            )
            .into());
        }
        if crate::eval::parity(cx) == ParityMode::Off {
            require_resident_off(cx, s, WHO)?;
        }
        let off_hand = {
            let parts = cx.world.parts();
            let space = &*parts.space;
            let class = space.heap.get(s)?.class;
            let Some(prop) = space.prop(class, "bOffHand") else {
                return Err(not_declared(space, s, "bOffHand", WHO));
            };
            // The installed `Engine.Weapon` declares `bOffHand` as a byte, and its script only compares it with 0
            // (lane FIX-EQUIP-NATIVES): nonzero is the off hand. A bool is taken too (an invented class may declare
            // one).
            match space.read(s, prop.into())? {
                Value::Bool(b) => *b,
                Value::Byte(b) => *b != 0,
                other => {
                    return Err(AttrError::BadData {
                        reason: format!("bOffHand holds {}, not a byte or bool", other.kind_name()).into(),
                    });
                }
            }
        };
        let field = if off_hand {
            "OffHandResource"
        } else {
            "PrimaryHandResource"
        };
        match resource_of(cx, resolver, field, WHO)? {
            Some(resource) => cx
                .world
                .engine_query(EngineQuery::ResourcePool { resource }, s),
            None => Ok(None),
        }
    }
}
