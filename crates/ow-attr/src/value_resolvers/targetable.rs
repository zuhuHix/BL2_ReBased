//! `WillowGame.TargetableAttributeValueResolver`, a target's own property as an attribute value (lane
//! W6-COMBAT-RUN2, decision 2026-11-16-54; lane IMPL-TARGETABLE-RESOLVER, decision 2026-11-26-44; lane
//! IMPL-TARGETABLE-RESOLVER-GAPS, decision 2026-12-05-64). AI-assisted (Claude Code, Antigravity).
//!
//! **Clean room.** Implemented strictly from `docs/verification/NATIVE_TARGETABLE_RESOLVER.md` and
//! `docs/verification/NATIVE_TARGETABLE_RESOLVER_GAPS.md` (decision `2026-12-05-61`); this lane did not read the
//! executable. **Every behavioral rule here is UNVERIFIED in the running game.**
//!
//! **Parity modes** (architecture R3):
//!
//! - `ParityMode::Reference`, the C++ stand-in: `src/progression.cpp` `operandValue` answers an expression operand
//!   whose attribute path ends in `Targetable_Is_Champion` with `AttributeContext::champion`, which is false
//!   ("not a champion", `src/progression.hpp`) and which nothing sets. So **0.0**, whatever the context and the field,
//!   for a resolver that serves an attribute named that way. Every other attribute this class may serve, or an outer
//!   that is not an attribute definition listing this resolver in its `ValueResolverChain`, is `NotYet { NotPorted }`
//!   (C++ Reference stand-in boundary). Writes are `NotYet { NotPorted }`.
//! - `ParityMode::Off` (`NATIVE_TARGETABLE_RESOLVER.md` section 5 + `NATIVE_TARGETABLE_RESOLVER_GAPS.md` sections
//!   1–3; **UNVERIFIED in the running game**). Pure read: writes, loads, interns, and draws nothing. Get and get-base
//!   answer the same, in order:
//!   0. a resolver the store has not loaded (or a slotless stand-in): `NotPorted` ([`RESOLVER_NOT_LOADED`]);
//!   1. `ValueToResolve` declared as a scalar byte (`array_dim == 1`), else `BadData`; not `0`
//!      (`TARGETABLE_IsChampion`): **0.0**;
//!   2. no context: **0.0**; a context the store has not loaded (or a slotless stand-in): `NotPorted`
//!      ([`CONTEXT_NOT_LOADED`]);
//!   3. `ITargetable` cast and `IsChampion` dispatch across all 37 cooked `ITargetable` classes via the class chain
//!      (capped at 256 steps; missing layout, import-only chain short of `Core.Object`, or > 256 classes ->
//!      `NotPorted`):
//!      - non-targetable classes (reaching `Core.Object` without hitting [`TARGETABLE_CLASSES`]): **0.0**;
//!      - all `WillowInteractiveObject` (13), `WillowProjectile` (3), and non-`WillowAIPawn`/non-`WillowVehicle`
//!        `Engine.Pawn` classes (12, including `WillowWeaponPawn`): **0.0** without reading `BalanceDefinitionState`;
//!      - `WillowGame.WillowAIPawn` (3) and `WillowGame.WillowVehicle` (6) subtrees: read scalar struct
//!        `BalanceDefinitionState` and its scalar object field `BalanceDefinition` (`None` -> **0.0**; non-resident
//!        -> `NotPorted` [`BALANCE_NOT_LOADED`]);
//!   4. `BaseBalanceDefinition.DoesSpawnChampion()` across all 9 cooked balance classes via the class chain (capped at
//!      256 steps; missing layout, import-only chain short of `Core.Object`, or > 256 classes -> `NotPorted`):
//!      - `WillowGame.AIPawnBalanceDefinition` and `WillowGame.VehicleBalanceDefinition`: read scalar bool `Champion`
//!        (`array_dim == 1`, else `BadData`) -> **1.0** or **0.0**;
//!      - any other `Engine.BaseBalanceDefinition` subclass (including `InteractiveObjectBalanceDefinition` and the 6
//!        base/inventory/item/class-mod/weapon balance classes): **0.0** (in `ParityMode::Off`, deliberately omits the
//!        native pure-virtual diagnostic warning on the 6 base-body balance classes and returns `false` silently);
//!      - any non-`Engine.BaseBalanceDefinition` object: `BadData`.
//!   5. decode-skipped property guard (`DefStore::is_skipped_or_inherited` on `ValueToResolve`,
//!      `BalanceDefinitionState`, and `Champion`): refuses write-free with `NotYet { NotRead }` (the only remaining
//!      `NotRead` in this module; all residency, incomplete/capped class-table, and Reference stand-in refusals are
//!      `NotYet { NotPorted }`).
//!
//! **Writes** (add, remove, set-base): `Targetable::storage` returns `Ok(None)` (no storage; read-only no-op
//! returning `false`) in `ParityMode::Off`, and keeps `NotYet { NotPorted }` in `ParityMode::Reference`.

use ow_core::{NotYet, ParityMode};
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{ClassId, ObjRef, PropAddr, StructId};
use ow_object::layout::PropKind;
use ow_object::value::Value;

use crate::api::{AttrError, EvalCx, Storage, ValueResolver, WorldParts};
use crate::eval::{class_path, elements, ensure_loaded, object, property};
use crate::registry::AttributeSystem;

/// The C++ stand-in Reference mode follows.
const CPP: &str = "src/progression.cpp operandValue (AttributeContext::champion, false)";
/// The attribute name the C++ stand-in answers for (a path suffix there).
const CHAMPION: &str = "Targetable_Is_Champion";
/// The C++ stand-in's value: not a champion.
const NOT_A_CHAMPION: f32 = 0.0;

/// The follow-up gaps record closing all remaining `NotRead` sites in this module.
pub(crate) const RECORD_GAPS: &str = "docs/verification/NATIVE_TARGETABLE_RESOLVER_GAPS.md";
/// The Off residency refusals (`NotPorted` under load-free reads; module documentation).
pub const RESOLVER_NOT_LOADED: &str =
    "TargetableAttributeValueResolver: a resolver the store has not loaded (a load is a write)";
pub const CONTEXT_NOT_LOADED: &str =
    "TargetableAttributeValueResolver: a context the store has not loaded (a load is a write)";
pub const BALANCE_NOT_LOADED: &str = "TargetableAttributeValueResolver: a balance definition the store has not loaded";
/// The classes with a native `ITargetable` table (section 1.1).
pub const TARGETABLE_CLASSES: [&str; 3] =
    ["Engine.Pawn", "WillowGame.WillowInteractiveObject", "WillowGame.WillowProjectile"];
/// The two `Pawn` subtrees whose `IsChampion()` delegates to `BalanceDefinitionState.BalanceDefinition` (section 1.1).
const BALANCE_PAWN_CLASSES: [&str; 2] = ["WillowGame.WillowAIPawn", "WillowGame.WillowVehicle"];
/// The two `BaseBalanceDefinition` subtrees whose `DoesSpawnChampion()` reads scalar bool `Champion` (section 1.2).
const CHAMPION_BALANCE_CLASSES: [&str; 2] =
    ["WillowGame.AIPawnBalanceDefinition", "WillowGame.VehicleBalanceDefinition"];
const BASE_BALANCE_CLASS: &str = "Engine.BaseBalanceDefinition";

pub(crate) struct Targetable;

fn bad(reason: String) -> AttrError {
    AttrError::BadData { reason: reason.into() }
}

/// Whether `o` is not resident: a store handle not loaded (or failed), an uninstantiated `Origin::Resource` stand-in
/// (including zero-property classes), or an object with missing/short slots.
fn not_resident(space: &ObjectSpace, defs: Option<&ow_defs::DefStore>, o: ObjRef) -> Result<bool, AttrError> {
    let x = space.heap.get(o)?;
    let short_slots = space
        .classes
        .get_layout(x.class)
        .map_or(true, |l| x.slots.len() < l.slot_count() as usize);
    let resource_stand_in = matches!(x.origin, Origin::Resource { .. }) && !defs.is_some_and(|d| d.is_loaded(space, o));
    Ok(short_slots || resource_stand_in || defs.is_some_and(|d| d.is_unloaded(space, o) || d.is_failed(space, o)))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TargetableKind {
    /// Does not derive from any of [`TARGETABLE_CLASSES`].
    NotTargetable,
    /// Derives from [`TARGETABLE_CLASSES`] but neither `WillowAIPawn` nor `WillowVehicle` (28 classes: always `false`).
    AlwaysFalse,
    /// Derives from `WillowGame.WillowAIPawn` or `WillowGame.WillowVehicle` (9 classes: delegates to balance).
    BalancePawn,
}

/// Walks `class`'s inheritance chain (capped at 256 steps) to classify both the native `ITargetable` cast and
/// `IsChampion()` dispatch (`NATIVE_TARGETABLE_RESOLVER_GAPS.md` section 2.1 steps 2–3; UNVERIFIED).
fn classify_targetable(space: &ObjectSpace, class: ClassId) -> Result<TargetableKind, AttrError> {
    let mut cursor = Some(class);
    let mut steps = 0;
    let mut saw_balance_pawn = false;
    let unknown = |what: String| -> AttrError {
        NotYet::not_ported(format!("TargetableAttributeValueResolver: the ITargetable cast over {what}"), RECORD_GAPS)
            .into()
    };
    while let Some(c) = cursor {
        if steps >= 256 {
            return Err(unknown("a class chain longer than 256 classes".to_string()));
        }
        steps += 1;
        let Some(layout) = space.classes.get_layout(c) else {
            return Err(unknown(format!("a class with no layout ({c:?})")));
        };
        let path = layout.path().as_str();
        if !layout.is_defined() {
            return Err(NotYet::not_ported(
                format!("TargetableAttributeValueResolver: class {path} layout is not defined"),
                RECORD_GAPS,
            )
            .into());
        }
        if BALANCE_PAWN_CLASSES.iter().any(|b| b.eq_ignore_ascii_case(path)) {
            saw_balance_pawn = true;
        }
        if TARGETABLE_CLASSES.iter().any(|t| t.eq_ignore_ascii_case(path)) {
            return Ok(if saw_balance_pawn { TargetableKind::BalancePawn } else { TargetableKind::AlwaysFalse });
        }
        if layout.super_class().is_none() && !path.eq_ignore_ascii_case("Core.Object") {
            return Err(NotYet::not_ported(
                format!(
                    "TargetableAttributeValueResolver: the ITargetable cast over the class {path}, whose super class \
                     is not known"
                ),
                RECORD_GAPS,
            )
            .into());
        }
        cursor = layout.super_class();
    }
    Ok(TargetableKind::NotTargetable)
}

/// The `ITargetable` cast by the class chain (module documentation, step 3).
#[cfg(test)]
pub(super) fn targetable(space: &ObjectSpace, class: ClassId) -> Result<bool, AttrError> {
    Ok(classify_targetable(space, class)? != TargetableKind::NotTargetable)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BalanceKind {
    /// `WillowGame.AIPawnBalanceDefinition` or `WillowGame.VehicleBalanceDefinition`: reads scalar bool `Champion`.
    ReadsChampion,
    /// Any other `Engine.BaseBalanceDefinition` subclass: returns `false`.
    AlwaysFalse,
}

/// Walks `balance_class`'s inheritance chain (capped at 256 steps) to classify `DoesSpawnChampion()`
/// (`NATIVE_TARGETABLE_RESOLVER_GAPS.md` section 2.1 step 4; UNVERIFIED).
fn classify_balance(space: &ObjectSpace, balance_class: ClassId) -> Result<BalanceKind, AttrError> {
    let mut cursor = Some(balance_class);
    let mut steps = 0;
    let mut saw_champion_balance = false;
    let unknown = |what: String| -> AttrError {
        NotYet::not_ported(format!("TargetableAttributeValueResolver: DoesSpawnChampion over {what}"), RECORD_GAPS)
            .into()
    };
    while let Some(c) = cursor {
        if steps >= 256 {
            return Err(unknown("a class chain longer than 256 classes".to_string()));
        }
        steps += 1;
        let Some(layout) = space.classes.get_layout(c) else {
            return Err(unknown(format!("a class with no layout ({c:?})")));
        };
        let path = layout.path().as_str();
        if !layout.is_defined() {
            return Err(NotYet::not_ported(
                format!("TargetableAttributeValueResolver: class {path} layout is not defined"),
                RECORD_GAPS,
            )
            .into());
        }
        if CHAMPION_BALANCE_CLASSES.iter().any(|b| b.eq_ignore_ascii_case(path)) {
            saw_champion_balance = true;
        }
        if path.eq_ignore_ascii_case(BASE_BALANCE_CLASS) {
            return Ok(if saw_champion_balance { BalanceKind::ReadsChampion } else { BalanceKind::AlwaysFalse });
        }
        if layout.super_class().is_none() {
            if path.eq_ignore_ascii_case("Core.Object") {
                let leaf = space
                    .classes
                    .get_layout(balance_class)
                    .map_or_else(|| format!("{balance_class:?}"), |l| l.path().as_str().to_string());
                return Err(bad(format!(
                    "BalanceDefinitionState.BalanceDefinition holds {leaf}, which is not an {BASE_BALANCE_CLASS}"
                )));
            }
            return Err(NotYet::not_ported(
                format!(
                    "TargetableAttributeValueResolver: DoesSpawnChampion over the class {path}, whose super class is \
                     not known"
                ),
                RECORD_GAPS,
            )
            .into());
        }
        cursor = layout.super_class();
    }
    let leaf = space
        .classes
        .get_layout(balance_class)
        .map_or_else(|| format!("{balance_class:?}"), |l| l.path().as_str().to_string());
    Err(bad(format!(
        "BalanceDefinitionState.BalanceDefinition holds {leaf}, which is not an {BASE_BALANCE_CLASS}"
    )))
}

/// The `BaseBalanceDefinition.DoesSpawnChampion()` class-chain dispatch (module documentation, step 4).
#[cfg(test)]
pub(super) fn balance_reads_champion(space: &ObjectSpace, class: ClassId) -> Result<bool, AttrError> {
    Ok(classify_balance(space, class)? == BalanceKind::ReadsChampion)
}

/// Scalar `name` of `o` with its declared kind (`BadData` when undeclared or fixed-array; `NotYet { NotRead }` when
/// skipped directly or inherited from an archetype/class default).
fn field(
    space: &ObjectSpace,
    defs: Option<&ow_defs::DefStore>,
    o: ObjRef,
    name: &str,
) -> Result<(Value, PropKind), AttrError> {
    let class = space.heap.get(o)?.class;
    let p = space.prop(class, name).ok_or_else(|| bad(format!("{} declares no {name}", class_path(space, o))))?;
    let decl = space.classes.decl(p).ok_or_else(|| bad(format!("{name} has no declaration")))?;
    if decl.array_dim != 1 {
        return Err(bad(format!("{name} is not a scalar property (array_dim == {})", decl.array_dim)));
    }
    if defs.is_some_and(|d| d.is_skipped_or_inherited(space, o, p)) {
        return Err(NotYet::not_read(
            format!("TargetableAttributeValueResolver: {}.{name} was skipped during decode", class_path(space, o)),
            RECORD_GAPS,
        )
        .into());
    }
    Ok((space.read(o, PropAddr::scalar(p))?.clone(), decl.kind.clone()))
}

/// Scalar object field `name` of the struct value `v` (whose runtime type must match `expected_ty`), by its layout
/// (`None` when mismatched, missing, non-object, or fixed-array).
fn struct_object_field(
    space: &ObjectSpace,
    v: &Value,
    expected_ty: StructId,
    name: &str,
) -> Option<Option<ObjRef>> {
    let s = v.as_struct()?;
    if s.ty != expected_ty {
        return None;
    }
    let id = space.names.find(name)?;
    let (i, decl) = space.classes.struct_layout(s.ty)?.field(id)?;
    if decl.array_dim != 1 || !matches!(decl.kind, PropKind::Object { .. }) {
        return None;
    }
    match s.fields.get(usize::try_from(i).ok()?) {
        Some(Value::Object(o)) => Some(*o),
        _ => None,
    }
}

/// `ITargetable.IsChampion()` in `ParityMode::Off` (`NATIVE_TARGETABLE_RESOLVER.md` section 3,
/// `NATIVE_L3_DEATH_TAIL.md` section 3, `NATIVE_TARGETABLE_RESOLVER_GAPS.md` section 2.1; UNVERIFIED in the running
/// game). Pure read: writes, loads, interns, and draws nothing.
pub fn is_champion_off(
    space: &ObjectSpace,
    defs: Option<&ow_defs::DefStore>,
    context: ObjRef,
) -> Result<bool, AttrError> {
    if not_resident(space, defs, context)? {
        return Err(NotYet::not_ported(CONTEXT_NOT_LOADED, RECORD_GAPS).into());
    }
    let class = space.heap.get(context)?.class;
    match classify_targetable(space, class)? {
        TargetableKind::NotTargetable | TargetableKind::AlwaysFalse => return Ok(false),
        TargetableKind::BalancePawn => {}
    }
    let (state, state_ty) = match field(space, defs, context, "BalanceDefinitionState")? {
        (v, PropKind::Struct(ty)) => (v, ty),
        _ => return Err(bad("BalanceDefinitionState is not declared as a struct".into())),
    };
    let balance = struct_object_field(space, &state, state_ty, "BalanceDefinition")
        .ok_or_else(|| bad("BalanceDefinitionState does not hold its declared struct with scalar object BalanceDefinition".into()))?;
    let Some(balance) = balance else { return Ok(false) };
    if not_resident(space, defs, balance)? {
        return Err(NotYet::not_ported(BALANCE_NOT_LOADED, RECORD_GAPS).into());
    }
    let balance_class = space.heap.get(balance)?.class;
    match classify_balance(space, balance_class)? {
        BalanceKind::AlwaysFalse => Ok(false),
        BalanceKind::ReadsChampion => match field(space, defs, balance, "Champion")? {
            (Value::Bool(b), PropKind::Bool) => Ok(b),
            _ => Err(bad("Champion is not declared as a bool".into())),
        },
    }
}

/// The Off get (module documentation). Reads only.
pub(super) fn read_off(cx: &mut EvalCx<'_>, resolver: ObjRef, context: Option<ObjRef>) -> Result<f32, AttrError> {
    let WorldParts { space, defs, .. } = cx.world.parts();
    let (space, defs): (&ObjectSpace, Option<&ow_defs::DefStore>) = (space, defs.as_deref());
    // Step 0 (the hub's ruling on review of #783): the get does not load its resolver.
    if not_resident(space, defs, resolver)? {
        return Err(NotYet::not_ported(RESOLVER_NOT_LOADED, RECORD_GAPS).into());
    }
    match field(space, defs, resolver, "ValueToResolve")? {
        (Value::Byte(0), PropKind::Byte { .. }) => {}
        (Value::Byte(_), PropKind::Byte { .. }) => return Ok(0.0),
        _ => return Err(bad("ValueToResolve is not declared as a byte".into())),
    }
    let Some(context) = context else { return Ok(0.0) };
    Ok(if is_champion_off(space, defs, context)? { 1.0 } else { 0.0 })
}

/// The world's parity mode: its store's. A world without a store runs the Rust rules (`Off`).
fn mode(cx: &mut EvalCx<'_>) -> ParityMode {
    cx.world.parts().defs.map_or(ParityMode::Off, |d| d.mode())
}

/// The attribute this resolver serves: its outer, which must be an attribute definition whose `ValueResolverChain`
/// lists it (the installed shape). `None` otherwise.
fn attribute(cx: &mut EvalCx<'_>, resolver: ObjRef) -> Result<Option<ObjRef>, AttrError> {
    ensure_loaded(cx, resolver)?;
    let owner = cx.world.parts().space.heap.get(resolver)?.outer;
    if let Some(a) = owner
        && let Some(chain) = property(cx, a, "ValueResolverChain")?
    {
        for entry in elements("ValueResolverChain", &chain)? {
            if object("ValueResolverChain entry", entry)? == Some(resolver) {
                return Ok(Some(a));
            }
        }
    }
    Ok(None)
}

/// Get and get-base (module documentation).
fn read(cx: &mut EvalCx<'_>, resolver: ObjRef, context: Option<ObjRef>) -> Result<f32, AttrError> {
    if mode(cx) != ParityMode::Reference {
        return read_off(cx, resolver, context);
    }
    let Some(attr) = attribute(cx, resolver)? else {
        let space = cx.world.parts().space;
        let owner = space.heap.get(resolver)?.outer;
        return Err(NotYet::not_ported(
            format!(
                "TargetableAttributeValueResolver (the C++ stand-in) whose outer {} is not an attribute definition \
                 listing it in its ValueResolverChain: the stand-in is keyed by the attribute",
                owner.map_or_else(|| "None".to_string(), |o| class_path(space, o))
            ),
            CPP,
        )
        .into());
    };
    let space = cx.world.parts().space;
    let name = space.heap.get(attr)?.name;
    if space.names.text(name).as_ref() == CHAMPION {
        Ok(NOT_A_CHAMPION)
    } else {
        Err(NotYet::not_ported(
            format!(
                "TargetableAttributeValueResolver for the attribute {}: the C++ stands in only {CHAMPION}",
                space.names.text(name)
            ),
            CPP,
        )
        .into())
    }
}

impl ValueResolver for Targetable {
    fn value(
        &self,
        _sys: &AttributeSystem,
        resolver: ObjRef,
        context: ObjRef,
        _previous: f32,
        cx: &mut EvalCx<'_>,
    ) -> Result<f32, AttrError> {
        read(cx, resolver, Some(context))
    }

    fn base_value(
        &self,
        _sys: &AttributeSystem,
        resolver: ObjRef,
        context: ObjRef,
        _previous: f32,
        cx: &mut EvalCx<'_>,
    ) -> Result<f32, AttrError> {
        read(cx, resolver, Some(context))
    }

    fn storage(
        &self,
        _sys: &AttributeSystem,
        _resolver: ObjRef,
        _context: ObjRef,
        cx: &mut EvalCx<'_>,
    ) -> Result<Option<Storage>, AttrError> {
        match mode(cx) {
            ParityMode::Reference => Err(NotYet::not_ported(
                "TargetableAttributeValueResolver add, remove or set-base: the C++ has no write for this class",
                CPP,
            )
            .into()),
            _ => Ok(None),
        }
    }
}
