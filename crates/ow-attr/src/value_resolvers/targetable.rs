//! `WillowGame.TargetableAttributeValueResolver`, a target's own property as an attribute value (lane
//! W6-COMBAT-RUN2, decision 2026-11-16-54). The class declares one field, `ValueToResolve` (a byte of its enum
//! `ETargetableValue`), and no script functions: its get is the inherited native, which no record has read
//! (NATIVE_ATTRIBUTES.md, "Not read yet"). The installed data has one such resolver, the only value resolver of
//! `D_Attributes.Targetable.Targetable_Is_Champion` and a subobject of it (counted locally in the export table of
//! `Startup.upk`). **Nothing here is a rule of the game**, and nothing is verified in the running game.
//!
//! **Parity modes** (architecture R3):
//!
//! - `ParityMode::Reference`, the C++ stand-in: `src/progression.cpp` `operandValue` answers an expression operand
//!   whose attribute path ends in `Targetable_Is_Champion` with `AttributeContext::champion`, which is false
//!   ("not a champion", `src/progression.hpp`) and which nothing sets. So **0.0**, whatever the context and the field,
//!   for a resolver that serves an attribute named that way. The C++ matches the attribute by path and never runs its
//!   chain; the port runs the chain and answers here. Every other attribute this class may serve is refused by the C++
//!   ("unsupported condition attribute"), so it is `NotYet { NotRead }` here too. The attribute is the resolver's
//!   outer, checked as the Noun resolver checks it: an outer that is not an attribute definition listing this
//!   resolver in its `ValueResolverChain` is `NotYet { NotRead }`.
//! - `ParityMode::Off` (lane IMPL-TARGETABLE-RESOLVER, decision 2026-11-26-44, closed by lane IMPL-ATTR-RESOLVER-GAPS
//!   from `NATIVE_ATTR_RESOLVER_GAPS.md` section 5; clean room; **UNVERIFIED in the running game**). Get and get-base
//!   answer the same, in order, the first answer met:
//!   0. a resolver the store has not loaded: [`RESOLVER_NOT_LOADED`] (the hub's ruling on review of #783: the get
//!      does not load it);
//!   1. `ValueToResolve` declared as a scalar byte, else `BadData`; not 0 (`TARGETABLE_IsChampion`): **0.0**;
//!   2. no context: **0.0**; a context the store has not loaded (a handle, or a stand-in without its slots):
//!      [`CONTEXT_NOT_LOADED`];
//!   3. the `ITargetable` cast by the context's class chain (the class table only): none of [`TARGETABLE_CLASSES`] on
//!      it: **0.0**; a chain it cannot walk to its end cannot answer: an ancestry that ends, short of
//!      `Core.Object`, at a class with no super class, a class with no layout, or more than 256 classes: `NotRead`;
//!   4. `IsChampion` by the context's first native class: every cooked `NEVER_CHAMPION` class (`Pawn`, `GamePawn`,
//!      `GearboxPawn`, `WillowPawn`, `WillowPlayerPawn`, `Vehicle`, `SVehicle`, `WillowVehicleBase`,
//!      `WillowWeaponPawn`, `WillowInteractiveObject` and its 12 subclasses, `WillowProjectile` and
//!      `WillowServerSideProjectile`) -> **0.0**; every cooked `BALANCE_CHAMPION` class (`WillowAIPawn`,
//!      `WillowAICranePawn`, `DeployableTurretActor`, `WillowVehicle` and its 4 native subclasses) -> reads
//!      `BalanceDefinitionState.BalanceDefinition` (`None` -> **0.0**; not loaded -> [`BALANCE_NOT_LOADED`]; first
//!      native class `WillowGame.AIPawnBalanceDefinition` or `WillowGame.VehicleBalanceDefinition` -> its `Champion`
//!      bool, **1.0 or 0.0**; `WillowGame.InteractiveObjectBalanceDefinition`, `Engine.BaseBalanceDefinition`, or any
//!      of the 5 inventory/item/weapon/class-mod balance subclasses -> **0.0** per Hub ruling R2; any unknown synthetic
//!      balance class -> [`DOES_SPAWN_CHAMPION`] naming it); any unknown synthetic native targetable class ->
//!      [`IS_CHAMPION`] naming it.
//!
//!   It writes, loads and interns nothing. The first native class: a class with code in the store by its decoded
//!   body's native bit (a body that did not decode counts as native, as `ow-world`'s `first_native` does), a class
//!   without code by the class table's native mark.
//!
//! **Writes** (add, remove, set-base): `NotYet { NotPorted }` in Reference (the C++ has no write); `Ok(None)` in Off
//! (all three native write virtuals point to the shared return-false stub, `NATIVE_ATTR_RESOLVER_GAPS.md` section 5.1).

use ow_core::{NotYet, ParityMode};
use ow_object::heap::ObjectSpace;
use ow_object::ids::{ClassId, ObjRef};
use ow_object::layout::PropKind;
use ow_object::value::Value;

use crate::api::{AttrError, EvalCx, Storage, ValueResolver, WorldParts};
use crate::eval::{class_path, elements, ensure_loaded, not_resident, object, property, scalar_field, scalar_struct_field};
use crate::registry::AttributeSystem;

/// The C++ stand-in Reference mode follows.
const CPP: &str = "src/progression.cpp operandValue (AttributeContext::champion, false)";
/// The attribute name the C++ stand-in answers for (a path suffix there).
const CHAMPION: &str = "Targetable_Is_Champion";
/// The C++ stand-in's value: not a champion.
const NOT_A_CHAMPION: f32 = 0.0;

/// The Off rule's record.
pub(crate) const RECORD_OFF: &str = "docs/verification/NATIVE_TARGETABLE_RESOLVER.md (section 5)";
/// The Off refusals (module documentation).
pub const RESOLVER_NOT_LOADED: &str =
    "TargetableAttributeValueResolver: a resolver the store has not loaded (a load is a write)";
pub const CONTEXT_NOT_LOADED: &str =
    "TargetableAttributeValueResolver: a context the store has not loaded (a load is a write)";
pub const BALANCE_NOT_LOADED: &str = "TargetableAttributeValueResolver: a balance definition the store has not loaded";
pub const IS_CHAMPION: &str = "TargetableAttributeValueResolver: IsChampion of";
pub const DOES_SPAWN_CHAMPION: &str = "TargetableAttributeValueResolver: DoesSpawnChampion of";
/// The classes with a native `ITargetable` table (the note's section 1).
pub const TARGETABLE_CLASSES: [&str; 3] =
    ["Engine.Pawn", "WillowGame.WillowInteractiveObject", "WillowGame.WillowProjectile"];
/// Every cooked native `ITargetable` class whose `IsChampion` always returns `false`
/// (`NATIVE_TARGETABLE_RESOLVER.md` section 3, `NATIVE_ATTR_RESOLVER_GAPS.md` section 5.2; UNVERIFIED in game).
const NEVER_CHAMPION: [&str; 24] = [
    "Engine.Pawn",
    "GameFramework.GamePawn",
    "GearboxFramework.GearboxPawn",
    "WillowGame.WillowPawn",
    "WillowGame.WillowPlayerPawn",
    "Engine.Vehicle",
    "Engine.SVehicle",
    "WillowGame.WillowVehicleBase",
    "WillowGame.WillowWeaponPawn",
    "WillowGame.WillowInteractiveObject",
    "WillowGame.WillowPropObject",
    "WillowGame.WillowInteractiveSwitch",
    "WillowGame.WillowElevatorButton",
    "WillowGame.WillowVendingMachineBase",
    "WillowGame.WillowVendingMachine",
    "WillowGame.WillowVendingMachineBlackMarket",
    "WillowGame.TravelStation",
    "WillowGame.FastTravelStation",
    "WillowGame.LevelTravelStation",
    "WillowGame.ResurrectTravelStation",
    "WillowGame.VehicleSpawnStationPlatform",
    "WillowGame.VehicleSpawnStationTerminal",
    "WillowGame.WillowProjectile",
    "WillowGame.WillowServerSideProjectile",
];
/// Every cooked native `ITargetable` class whose `IsChampion` delegates to
/// `BalanceDefinitionState.BalanceDefinition.DoesSpawnChampion()` (`NATIVE_ATTR_RESOLVER_GAPS.md` section 5.2;
/// UNVERIFIED in game).
const BALANCE_CHAMPION: [&str; 8] = [
    "WillowGame.WillowAIPawn",
    "WillowGame.WillowAICranePawn",
    "WillowGame.DeployableTurretActor",
    "WillowGame.WillowVehicle",
    "WillowGame.WillowVehicle_WheeledVehicle",
    "WillowGame.WillowVehicle_ChopperVehicle",
    "WillowGame.WillowVehicle_FlyingVehicle",
    "WillowGame.WillowVehicle_Tank",
];
/// Balance classes whose `DoesSpawnChampion()` returns their `Champion` bool (`NATIVE_ATTR_RESOLVER_GAPS.md`
/// section 5.3; UNVERIFIED in game; `VehicleBalanceDefinition.Champion` is a fitted layout match).
const CHAMPION_BALANCE_CLASSES: [&str; 2] = [
    "WillowGame.AIPawnBalanceDefinition",
    "WillowGame.VehicleBalanceDefinition",
];
/// Balance classes whose `DoesSpawnChampion()` returns `false` (`InteractiveObjectBalanceDefinition` shared false
/// stub; `BaseBalanceDefinition` and the five inventory/item/weapon/class-mod balance subclasses per Hub ruling R2,
/// `NATIVE_ATTR_RESOLVER_GAPS.md` section 5.3; UNVERIFIED in game).
const FALSE_BALANCE_CLASSES: [&str; 7] = [
    "WillowGame.InteractiveObjectBalanceDefinition",
    "Engine.BaseBalanceDefinition",
    "WillowGame.InventoryBalanceDefinition",
    "WillowGame.ItemBalanceDefinition",
    "WillowGame.WeaponBalanceDefinition",
    "WillowGame.ClassModBalanceDefinition",
    "WillowGame.MissionWeaponBalanceDefinition",
];

pub(crate) struct Targetable;

fn bad(reason: String) -> AttrError {
    AttrError::BadData { reason: reason.into() }
}

/// The path of the first native class on `class`'s chain, itself included (module documentation).
fn first_native(space: &ObjectSpace, defs: Option<&ow_defs::DefStore>, class: ClassId) -> Option<String> {
    let code = defs.map(|d| d.code());
    let mut cursor = Some(class);
    let mut steps = 0;
    while let Some(c) = cursor.filter(|_| steps < 256) {
        steps += 1;
        let layout = space.classes.get_layout(c)?;
        let native = match code.and_then(|code| code.key_of(c).map(|k| (code, k))) {
            Some((code, k)) => code.class(k).body.as_ref().map_or(true, |b| b.is_native()),
            None => space.classes.is_native(c),
        };
        if native {
            return Some(layout.path().as_str().to_string());
        }
        cursor = layout.super_class();
    }
    None
}

/// The `ITargetable` cast by the class chain (module documentation, step 3).
pub(super) fn targetable(space: &ObjectSpace, class: ClassId) -> Result<bool, AttrError> {
    let mut cursor = Some(class);
    let mut steps = 0;
    // A chain that cannot be walked to its end cannot prove "no" (review of #786, items 4 and 5): a class with no
    // layout, an ancestry that stops short of `Core.Object`, and a chain past 256 classes are each `NotRead`.
    let unknown = |what: String| -> AttrError {
        NotYet::not_read(format!("TargetableAttributeValueResolver: the ITargetable cast over {what}"), RECORD_OFF).into()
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
        if TARGETABLE_CLASSES.iter().any(|t| t.eq_ignore_ascii_case(path)) {
            return Ok(true);
        }
        if layout.super_class().is_none() && !path.eq_ignore_ascii_case("Core.Object") {
            return Err(NotYet::not_read(
                format!(
                    "TargetableAttributeValueResolver: the ITargetable cast over the class {path}, whose super class \
                     is not known"
                ),
                RECORD_OFF,
            )
            .into());
        }
        cursor = layout.super_class();
    }
    Ok(false)
}

/// `ITargetable.IsChampion()` in `ParityMode::Off` (`NATIVE_TARGETABLE_RESOLVER.md` section 3,
/// `NATIVE_ATTR_RESOLVER_GAPS.md` section 5; UNVERIFIED in the running game). Pure read: writes, loads, and interns
/// nothing.
pub fn is_champion_off(
    space: &ObjectSpace,
    defs: Option<&ow_defs::DefStore>,
    context: ObjRef,
) -> Result<bool, AttrError> {
    if not_resident(space, defs, context)? {
        return Err(NotYet::not_read(CONTEXT_NOT_LOADED, RECORD_OFF).into());
    }
    let class = space.heap.get(context)?.class;
    if !targetable(space, class)? {
        return Ok(false);
    }
    let native = first_native(space, defs, class).unwrap_or_else(|| class_path(space, context));
    if NEVER_CHAMPION.iter().any(|n| n.eq_ignore_ascii_case(&native)) {
        return Ok(false);
    }
    if !BALANCE_CHAMPION.iter().any(|n| n.eq_ignore_ascii_case(&native)) {
        return Err(NotYet::not_read(format!("{IS_CHAMPION} {native}"), RECORD_OFF).into());
    }
    let state = match scalar_field(space, defs, context, "BalanceDefinitionState", RECORD_OFF)? {
        (v, PropKind::Struct(_)) => v,
        _ => return Err(bad("BalanceDefinitionState is not declared as a struct".into())),
    };
    let balance = match scalar_struct_field(space, state, "BalanceDefinition") {
        Ok((Value::Object(b), PropKind::Object { .. })) => *b,
        _ => return Err(bad("BalanceDefinitionState declares no object BalanceDefinition".into())),
    };
    let Some(balance) = balance else { return Ok(false) };
    if not_resident(space, defs, balance)? {
        return Err(NotYet::not_read(BALANCE_NOT_LOADED, RECORD_OFF).into());
    }
    let balance_class = space.heap.get(balance)?.class;
    let balance_native = first_native(space, defs, balance_class).unwrap_or_else(|| class_path(space, balance));
    if CHAMPION_BALANCE_CLASSES.iter().any(|n| n.eq_ignore_ascii_case(&balance_native)) {
        return match scalar_field(space, defs, balance, "Champion", RECORD_OFF)? {
            (Value::Bool(b), PropKind::Bool) => Ok(*b),
            _ => Err(bad("Champion is not declared as a bool".into())),
        };
    }
    if FALSE_BALANCE_CLASSES.iter().any(|n| n.eq_ignore_ascii_case(&balance_native)) {
        return Ok(false);
    }
    Err(NotYet::not_read(format!("{DOES_SPAWN_CHAMPION} {balance_native}"), RECORD_OFF).into())
}

/// The Off get (module documentation). Reads only.
pub(super) fn read_off(cx: &mut EvalCx<'_>, resolver: ObjRef, context: Option<ObjRef>) -> Result<f32, AttrError> {
    let WorldParts { space, defs, .. } = cx.world.parts();
    let (space, defs): (&ObjectSpace, Option<&ow_defs::DefStore>) = (space, defs.as_deref());
    // Step 0 (the hub's ruling on review of #783): the get does not load its resolver.
    if not_resident(space, defs, resolver)? {
        return Err(NotYet::not_read(RESOLVER_NOT_LOADED, RECORD_OFF).into());
    }
    match scalar_field(space, defs, resolver, "ValueToResolve", RECORD_OFF)? {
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
        return Err(NotYet::not_read(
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
        Err(NotYet::not_read(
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
