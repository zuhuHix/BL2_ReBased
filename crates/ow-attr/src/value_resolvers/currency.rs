//! `WillowGame.CurrencyAttributeValueResolver`: an amount of currency on hand as an attribute value (lane
//! FIX-ATTR-RESOLVERS, decision 2026-11-16-73). The class declares `FormOfCurrency` (an `ECurrencyType` byte) and no
//! script function: its get is a native read in NATIVE_ATTR_RESOLVERS.md; the Off implementation below follows
//! that note. The respawn fee (`GlobalsDefinition.TeleportCost`, 0.07 of the cash) reads it through its context
//! resolver chain (decision 2026-11-16-80). **The native reading remains UNVERIFIED in the running game**.
//!
//! **Parity modes** (architecture R3):
//!
//! - `ParityMode::Reference`, the C++ stand-in (`src/progression.cpp`, `CurrencyAttributeValueResolver`): the resolved
//!   context is the replication info, or, when it declares no `Currency` (a controller), its `PlayerReplicationInfo`;
//!   the value is `Currency[FormOfCurrency].CurrentAmount` of that info. A context with neither, a missing slot or a
//!   slot without `CurrentAmount` is what the C++ refuses ("unsupported currency attribute"), here
//!   `NotYet { NotPorted }` naming it. The live fee rows match this arithmetic (COMBAT_DOWN_RESPAWN.md), which says
//!   nothing about the native.
//! - `ParityMode::Off`, the native as `NATIVE_ATTR_RESOLVERS.md` section 2 and
//!   `NATIVE_MISSION_VENDORS_AND_ATTR_RESOLVER_GAPS.md` section 4 read it (decisions 2026-11-16-80 and 2026-12-05-116,
//!   high confidence, UNVERIFIED in the running game): a context that is not a `WillowGame.WillowPlayerReplicationInfo`
//!   (or a subclass) answers `0.0` for reads and `false` (no-op) for writes, **a controller included**. On a
//!   replication info, reads call `GetCurrencyOnHand(FormOfCurrency)`; `AddAttributeModifier` applies `MT_Scale` /
//!   `MT_PreAdd` / `MT_PostAdd` in place via `SetCurrencyOnHand` (no stack entry retained); `SetAttributeBaseValue`
//!   truncates the value to `i32` and calls `SetCurrencyOnHand`; `RemoveAttributeModifier` is a constant-false no-op.
//!
//! [`AttrWorld::currency_on_hand`]: crate::api::AttrWorld::currency_on_hand
//!
//! **Writes** (add, remove, set-base): `NotYet { NotPorted }` in Reference; `SetCurrencyOnHand` / constant-false
//! remove in Off.

use ow_core::{NotYet, ParityMode};
use ow_object::ids::{ObjRef, PropAddr};
use ow_object::layout::PropKind;
use ow_object::value::Value;

use crate::api::{AttrError, EvalCx, ProbeOp, Storage, ValueResolver};
use crate::eval::{byte, ensure_loaded, field, number, object, parity, property};
use crate::registry::AttributeSystem;

/// The C++ stand-in Reference mode follows.
const CPP: &str = "src/progression.cpp (CurrencyAttributeValueResolver)";

pub(crate) struct Currency;

fn refused(what: impl Into<String>) -> AttrError {
    NotYet::not_ported(
        format!(
            "CurrencyAttributeValueResolver (the C++ stand-in): {}",
            what.into()
        ),
        CPP,
    )
    .into()
}

/// Element `index` of `obj`'s property `name` (a static array, or a scalar at 0); `None` when the class does not
/// declare it or the index is past its size.
fn element(
    cx: &mut EvalCx<'_>,
    obj: ObjRef,
    name: &str,
    index: u32,
) -> Result<Option<Value>, AttrError> {
    ensure_loaded(cx, obj)?;
    let crate::api::WorldParts { space, defs, .. } = cx.world.parts();
    let class = space.heap.get(obj)?.class;
    let Some(p) = space.prop(class, name) else {
        return Ok(None);
    };
    crate::eval::check_not_skipped(space, defs.as_deref(), obj, p, name)?;
    let dim = space.classes.decl(p).map_or(1, |d| d.array_dim);
    if index >= u32::try_from(dim).unwrap_or(1) {
        return Ok(None);
    }
    Ok(Some(space.read(obj, PropAddr { prop: p, index })?.clone()))
}

/// The C++ stand-in's value (module documentation).
fn reference(cx: &mut EvalCx<'_>, resolver: ObjRef, context: ObjRef) -> Result<f32, AttrError> {
    let mut info = context;
    if property(cx, info, "Currency")?.is_none()
        && let Some(held) = property(cx, info, "PlayerReplicationInfo")?
        && let Some(held) = object("PlayerReplicationInfo", &held)?
    {
        info = held;
    }
    let form = property(cx, resolver, "FormOfCurrency")?
        .ok_or_else(|| refused("the resolver declares no FormOfCurrency"))?;
    let at = byte("FormOfCurrency", &form)?;
    if property(cx, info, "Currency")?.is_none() {
        return Err(refused(
            "no replication info or no Currency table in the context",
        ));
    }
    let entry = element(cx, info, "Currency", u32::from(at))?
        .ok_or_else(|| refused(format!("no currency slot {at}")))?;
    let space = cx.world.parts().space;
    let amount = field(space, &entry, "CurrentAmount")
        .map_err(|_| refused(format!("slot {at} has no CurrentAmount")))?;
    // The C++ `float(amount->number())`: an int amount to single precision.
    number("CurrentAmount", amount)
}

/// The replication-info class the native's cast names (`NATIVE_MISSION_VENDORS_AND_ATTR_RESOLVER_GAPS.md` §4.1,
/// high confidence, UNVERIFIED in game).
pub(crate) const REPLICATION_INFO: &str = "WillowGame.WillowPlayerReplicationInfo";

fn read_form_of_currency(cx: &mut EvalCx<'_>, resolver: ObjRef, allow_load: bool) -> Result<u8, AttrError> {
    if allow_load {
        ensure_loaded(cx, resolver)?;
    } else {
        let parts = cx.world.parts();
        let entry = parts.space.heap.get(resolver)?;
        let not_ready = match parts.space.classes.get_layout(entry.class) {
            Some(l) => !l.is_defined() || entry.slots.len() < l.slot_count() as usize,
            None => true,
        };
        let unloaded = parts
            .defs
            .as_ref()
            .is_some_and(|d| d.is_unloaded(parts.space, resolver) || d.is_failed(parts.space, resolver));
        if unloaded || not_ready {
            return Err(NotYet::not_read(
                "CurrencyAttributeValueResolver: resolver is not loaded (a load is a write)",
                "NATIVE_MISSION_VENDORS_AND_ATTR_RESOLVER_GAPS.md section 4.2",
            )
            .into());
        }
    }
    let parts = cx.world.parts();
    let space = parts.space;
    let class = space.heap.get(resolver)?.class;
    let p = space.prop(class, "FormOfCurrency").ok_or_else(|| AttrError::BadData {
        reason: "CurrencyAttributeValueResolver declares no FormOfCurrency".into(),
    })?;
    if let Some(defs) = parts.defs
        && defs.is_skipped_or_inherited(space, resolver, p)
    {
        return Err(NotYet::not_read(
            "CurrencyAttributeValueResolver: FormOfCurrency was skipped when loading this object or its archetype",
            "NATIVE_MISSION_VENDORS_AND_ATTR_RESOLVER_GAPS.md section 4.2",
        )
        .into());
    }
    match space.classes.decl(p) {
        Some(d) if d.array_dim == 1 && matches!(d.kind, PropKind::Byte { .. }) => {}
        _ => {
            return Err(AttrError::BadData {
                reason: "CurrencyAttributeValueResolver.FormOfCurrency is not a scalar byte property".into(),
            });
        }
    }
    let val = space.read(resolver, PropAddr::scalar(p))?.clone();
    byte("FormOfCurrency", &val)
}

/// The native's value (module documentation).
fn native(cx: &mut EvalCx<'_>, resolver: ObjRef, context: ObjRef) -> Result<f32, AttrError> {
    if !crate::context_resolvers::is_a(cx.world.parts().space, context, REPLICATION_INFO)? {
        return Ok(0.0);
    }
    let form = read_form_of_currency(cx, resolver, true)?;
    let amount = cx.world.currency_on_hand(context, form)?;
    // The int to single precision (the note: "the int converted to a float"); an amount past 2^24 rounds, as a
    // float conversion does.
    Ok(amount as f32)
}

fn read(cx: &mut EvalCx<'_>, resolver: ObjRef, context: ObjRef) -> Result<f32, AttrError> {
    match parity(cx) {
        ParityMode::Reference => reference(cx, resolver, context),
        _ => native(cx, resolver, context),
    }
}

impl ValueResolver for Currency {
    fn value(
        &self,
        _sys: &AttributeSystem,
        resolver: ObjRef,
        context: ObjRef,
        _previous: f32,
        cx: &mut EvalCx<'_>,
    ) -> Result<f32, AttrError> {
        read(cx, resolver, context)
    }

    fn storage(
        &self,
        _sys: &AttributeSystem,
        resolver: ObjRef,
        context: ObjRef,
        cx: &mut EvalCx<'_>,
    ) -> Result<Option<Storage>, AttrError> {
        if parity(cx) == ParityMode::Reference {
            return Err(NotYet::not_ported(
                "CurrencyAttributeValueResolver add, remove or set-base: the C++ has no write for this class",
                CPP,
            )
            .into());
        }
        if !crate::context_resolvers::is_a(cx.world.parts().space, context, REPLICATION_INFO)? {
            return Ok(None);
        }
        let form = read_form_of_currency(cx, resolver, true)?;
        Ok(Some(Storage::Currency { info: context, form }))
    }

    fn probe_storage(
        &self,
        sys: &AttributeSystem,
        resolver: ObjRef,
        context: ObjRef,
        op: ProbeOp,
        cx: &mut EvalCx<'_>,
    ) -> Result<(), AttrError> {
        if parity(cx) == ParityMode::Reference {
            return self.storage(sys, resolver, context, cx).map(|_| ());
        }
        if matches!(op, ProbeOp::Remove(_)) {
            return Ok(());
        }
        if !crate::context_resolvers::is_a(cx.world.parts().space, context, REPLICATION_INFO)? {
            return Ok(());
        }
        let form = read_form_of_currency(cx, resolver, false)?;
        cx.world.check_currency_write(context, form, matches!(op, ProbeOp::Add))
    }
}
