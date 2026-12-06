//! Owner: lane W3-ATTRCTX. The pool resolvers: ResourcePool and WeaponResourcePool (NATIVE_ATTRIBUTES.md section 5,
//! confidence medium). Finding the owner (the resource definition's own owner resolver) and its pool for the resource
//! is the engine's, through [`EngineQuery::ResourcePool`]. UNVERIFIED in the running game.

use ow_core::{NotYet, ParityMode};
use ow_object::ids::ObjRef;
use ow_object::value::Value;

use super::{RECORD, ensure_loaded, is_a, not_declared, object_prop};
use crate::api::{AttrError, ContextResolver, EngineQuery, EvalCx};
use crate::registry::AttributeSystem;

fn load_transitions(cx: &mut EvalCx<'_>) -> u64 {
    cx.world
        .parts()
        .defs
        .as_deref()
        .map_or(0, ow_defs::DefStore::load_transitions)
}

/// In `ParityMode::Off`, if `DefStore` loaded any definition during this resolver call
/// (`load_transitions(cx) != loads_before`), marks any `NotYet` error with `after_partial_writes` so no refusal ever
/// hides a prior store load. When everything was already resident (`loads_before == loads_after`), the refusal stays
/// unmarked (write-free).
fn track_partial_writes<T>(
    cx: &mut EvalCx<'_>,
    loads_before: u64,
    res: Result<T, AttrError>,
) -> Result<T, AttrError> {
    if crate::eval::parity(cx) == ParityMode::Off
        && load_transitions(cx) != loads_before
        && let Err(AttrError::NotYet(n)) = res
    {
        return Err(AttrError::NotYet(n.after_partial_writes()));
    }
    res
}

/// Dispatches `EngineQuery::ResourcePool` for `resource` on `source`, tracking prior `DefStore` loads via
/// [`track_partial_writes`].
fn query_pool_tracked(
    cx: &mut EvalCx<'_>,
    resource: ObjRef,
    source: ObjRef,
    loads_before: u64,
) -> Result<Option<ObjRef>, AttrError> {
    let res = cx
        .world
        .engine_query(EngineQuery::ResourcePool { resource }, source);
    track_partial_writes(cx, loads_before, res)
}

/// The resource the resolver object names in property `name`: `Ok(None)` for a None reference, `NotYet { NotRead }`
/// when the resolver's class declares no such property.
///
/// Uses [`ensure_loaded`] so normal attribute evaluation loads cooked resolver, selected `Resource`, and
/// `Resource.ResourceContextResolver` assets (matching every other resolver in `ow-attr/src/context_resolvers/`),
/// while an active [`crate::eval::load_free`] scope refuses unloaded handles write-free with `NotYet { NotRead }`.
/// `ParityMode::Reference` preserves the prior `ensure_loaded(cx, resolver)`-only behaviour.
fn resource_of(
    cx: &mut EvalCx<'_>,
    resolver: ObjRef,
    name: &str,
    who: &'static str,
    loads_before: u64,
) -> Result<Option<ObjRef>, AttrError> {
    let res = (|| -> Result<Option<ObjRef>, AttrError> {
        ensure_loaded(cx, resolver)?;
        let res = {
            let parts = cx.world.parts();
            match object_prop(parts.space, resolver, name)? {
                Some(r) => r,
                None => return Err(not_declared(parts.space, resolver, name, who)),
            }
        };
        if crate::eval::parity(cx) == ParityMode::Off
            && let Some(r) = res
        {
            ensure_loaded(cx, r)?;
            let owner_res = {
                let parts = cx.world.parts();
                object_prop(parts.space, r, "ResourceContextResolver")?.flatten()
            };
            if let Some(owner_res) = owner_res {
                ensure_loaded(cx, owner_res)?;
            }
        }
        Ok(res)
    })();
    track_partial_writes(cx, loads_before, res)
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
        let loads_before = load_transitions(cx);
        match resource_of(cx, resolver, "Resource", who, loads_before)? {
            Some(resource) => query_pool_tracked(cx, resource, s, loads_before),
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
        let loads_before = load_transitions(cx);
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
            ensure_loaded(cx, s)?;
        }
        let off_hand = {
            let parts = cx.world.parts();
            let space = &*parts.space;
            let class = space.heap.get(s)?.class;
            let Some(prop) = space.prop(class, "bOffHand") else {
                return Err(not_declared(space, s, "bOffHand", WHO));
            };
            crate::eval::check_not_skipped(space, parts.defs.as_deref(), s, prop, "bOffHand")?;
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
        match resource_of(cx, resolver, field, WHO, loads_before)? {
            Some(resource) => query_pool_tracked(cx, resource, s, loads_before),
            None => Ok(None),
        }
    }
}
