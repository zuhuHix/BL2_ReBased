//! Owner: lane W3-ATTRCTX; the Off rules were started by lane IMPL-INVENTORY-CONTEXT (decision 2026-11-19-67) from
//! NATIVE_INVENTORY_CONTEXT.md and closed by lane IMPL-ATTR-RESOLVER-GAPS (NATIVE_ATTR_RESOLVER_GAPS.md section 2,
//! clean room). The inventory resolvers: EquippedInventory and Inventory. **UNVERIFIED in the running game.**
//!
//! - **`ParityMode::Off`.** `InventoryAttributeContextResolver.GetAttributeContext` is script
//!   (`NATIVE_INVENTORY_CONTEXT.md` section 2), so Off runs it through the world (`AttrWorld::script_context`), a None
//!   source included; what it reaches, the manager's `ItemActors` iterator among it, answers as the VM answers any
//!   call. The equipped resolver has no script override: [`equipped_off`] implements its native `IBodyPawn` rule
//!   (`NATIVE_ATTR_RESOLVER_GAPS.md` section 2):
//!   - `None` source -> `Ok(None)`;
//!   - `WillowGame.WillowEquipAbleItem` subclass -> `Ok(Some(source))` without reading `EquipmentLocation`;
//!   - native `WillowGame.IBodyPawn` cast by class ancestry (`WillowGame.WillowPawn` or
//!     `WillowGame.WillowVehicleBase`): `WillowPawn` resolves to itself, `WillowVehicleBase` forwards through `Driver`
//!     with a cycle guard (16 hops max) without loading the vehicle, driver, or pawn;
//!   - reads scalar byte `EquipmentLocation` (`>= 4` is `BadData`), then `EquippedItems[location]` on the resolved
//!     `WillowPawn`.
//! - **`ParityMode::Reference`** stays unchanged: the inventory resolver answers `NotYet { NotRead }` for a source and
//!   None for a None source, and the equipped resolver asks the world's [`EngineQuery::EquippedInventory`].

use ow_core::{NotYet, ParityMode};
use ow_object::heap::ObjectSpace;
use ow_object::ids::{ObjRef, PropAddr};
use ow_object::layout::PropKind;
use ow_object::value::Value;

use super::{RECORD, ensure_loaded, native_stand_in, not_declared};
use crate::api::{AttrError, ContextResolver, EngineQuery, EvalCx, WorldParts};
use crate::eval::{check_skipped_prop_off, class_path, not_resident, scalar_field};
use crate::registry::AttributeSystem;

/// The record of the Off rules.
pub const RECORD_INVENTORY_CONTEXT: &str = "NATIVE_INVENTORY_CONTEXT.md section 4";

/// The record of the `IBodyPawn` accessor and hierarchy rules (`UNVERIFIED` in the running game).
pub const RECORD_BODY_PAWN: &str = "NATIVE_ATTR_RESOLVER_GAPS.md section 2";

/// The interface the equipped resolver asks a source for (`WillowGame.upk` exports the interface class `IBodyPawn`).
pub const BODY_PAWN_INTERFACE: &str = "WillowGame.IBodyPawn";

/// The class whose objects the equipped resolver answers as themselves.
pub const EQUIP_ABLE_ITEM: &str = "WillowGame.WillowEquipAbleItem";

/// The native `IBodyPawn` pawn hierarchy (`GetAWillowPawn` returns self).
pub const WILLOW_PAWN: &str = "WillowGame.WillowPawn";

/// The native `IBodyPawn` vehicle hierarchy (`GetAWillowPawn` forwards through `Driver`).
pub const WILLOW_VEHICLE_BASE: &str = "WillowGame.WillowVehicleBase";

/// The slots of `WillowPawn.EquippedItems` (a static array of four); a location of this or more is a data error.
pub const EQUIPPED_SLOTS: u8 = 4;

/// Maximum `Vehicle.Driver` hops allowed before refusing as a cycle (`BadData`).
const MAX_DRIVER_HOPS: usize = 16;

const WHO: &str = "EquippedInventoryAttributeContextResolver";

/// `EquippedInventoryAttributeContextResolver` (module documentation). Registered as
/// `WillowGame.EquippedInventoryAttributeContextResolver` ([`super::READ_FROM_PACKAGES`]).
#[derive(Debug, Clone, Copy, Default)]
pub struct EquippedInventory;

fn bad(reason: String) -> AttrError {
    AttrError::BadData {
        reason: reason.into(),
    }
}

/// The resolver's `EquipmentLocation` byte (Reference path, kept unchanged).
fn equipment_location(cx: &mut EvalCx<'_>, resolver: ObjRef) -> Result<u8, AttrError> {
    let parts = cx.world.parts();
    let space = &*parts.space;
    let class = space.heap.get(resolver)?.class;
    let Some(prop) = space.prop(class, "EquipmentLocation") else {
        return Err(not_declared(space, resolver, "EquipmentLocation", WHO));
    };
    crate::eval::check_not_skipped(space, parts.defs.as_deref(), resolver, prop, "EquipmentLocation")?;
    match space.read(resolver, prop.into())? {
        Value::Byte(b) => Ok(*b),
        other => Err(bad(format!(
            "EquipmentLocation holds {}, not a byte",
            other.kind_name()
        ))),
    }
}

/// Which native `WillowGame.IBodyPawn` hierarchy `obj` belongs to (`NATIVE_ATTR_RESOLVER_GAPS.md` section 2.2).
/// Pure class-table check: loads nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BodyPawnKind {
    Pawn,
    Vehicle,
    None,
}

fn body_pawn_kind(space: &ObjectSpace, obj: ObjRef) -> Result<BodyPawnKind, AttrError> {
    let class = space.heap.get(obj)?.class;
    if space.classes.by_path(WILLOW_PAWN).is_some_and(|b| space.classes.is_child_of(class, b)) {
        return Ok(BodyPawnKind::Pawn);
    }
    if space
        .classes
        .by_path(WILLOW_VEHICLE_BASE)
        .is_some_and(|b| space.classes.is_child_of(class, b))
    {
        return Ok(BodyPawnKind::Vehicle);
    }
    if let Some(path) = native_stand_in(space, class) {
        return Err(NotYet::not_read(
            format!("{WHO}: whether the native stand-in class {path} implements IBodyPawn"),
            RECORD_BODY_PAWN,
        )
        .into());
    }
    Ok(BodyPawnKind::None)
}

/// Resolves `IBodyPawn.GetAWillowPawn()` for `source` without loading the source, any vehicle, or any driver
/// (`NATIVE_ATTR_RESOLVER_GAPS.md` section 2.4, UNVERIFIED in game).
fn get_a_willow_pawn(
    space: &ObjectSpace,
    defs: Option<&ow_defs::DefStore>,
    source: ObjRef,
) -> Result<Option<ObjRef>, AttrError> {
    let mut cur = source;
    let mut visited = Vec::new();
    loop {
        match body_pawn_kind(space, cur)? {
            BodyPawnKind::Pawn => return Ok(Some(cur)),
            BodyPawnKind::None => return Ok(None),
            BodyPawnKind::Vehicle => {
                if not_resident(space, defs, cur)? {
                    return Err(NotYet::not_read(
                        format!(
                            "{WHO}: vehicle {} is not loaded (a load is a write)",
                            class_path(space, cur)
                        ),
                        RECORD_BODY_PAWN,
                    )
                    .into());
                }
                visited.push(cur);
                let driver = match scalar_field(space, defs, cur, "Driver", RECORD_BODY_PAWN)? {
                    (Value::Object(r), PropKind::Object { .. }) => *r,
                    _ => {
                        return Err(bad(format!(
                            "{WHO}: {}.Driver is not declared as an object reference",
                            class_path(space, cur)
                        )));
                    }
                };
                let Some(next) = driver else {
                    return Ok(None);
                };
                if visited.contains(&next) || visited.len() >= MAX_DRIVER_HOPS {
                    return Err(bad(format!(
                        "{WHO}: vehicle Driver chain cycled or exceeded {MAX_DRIVER_HOPS} hops"
                    )));
                }
                // Non-IBodyPawn drivers are never dereferenced, so check their class before requiring residency.
                if matches!(body_pawn_kind(space, next)?, BodyPawnKind::None) {
                    return Ok(None);
                }
                if not_resident(space, defs, next)? {
                    return Err(NotYet::not_read(
                        format!(
                            "{WHO}: vehicle driver {} is not loaded (a load is a write)",
                            class_path(space, next)
                        ),
                        RECORD_BODY_PAWN,
                    )
                    .into());
                }
                cur = next;
            }
        }
    }
}

/// The Off rule (`NATIVE_ATTR_RESOLVER_GAPS.md` section 2.4; **UNVERIFIED in the running game**):
/// - `None` source -> `Ok(None)`;
/// - `WillowEquipAbleItem` (or subclass) -> `Ok(Some(source))` without reading `EquipmentLocation`;
/// - `WillowPawn` or `WillowVehicleBase` -> resolves `IBodyPawn.GetAWillowPawn()` (following `Vehicle.Driver` with a
///   cycle guard and no loads), reads scalar byte `EquipmentLocation` (`>= 4` is `BadData`), then reads
///   `EquippedItems[location]` on the resolved resident `WillowPawn`;
/// - any other non-`IBodyPawn` class -> `Ok(None)`.
pub fn equipped_off(
    resolver: ObjRef,
    source: Option<ObjRef>,
    cx: &mut EvalCx<'_>,
) -> Result<Option<ObjRef>, AttrError> {
    let Some(s) = source else { return Ok(None) };
    ensure_loaded(cx, resolver)?;
    let WorldParts { space, defs, .. } = cx.world.parts();
    let (space, defs): (&ObjectSpace, Option<&ow_defs::DefStore>) = (space, defs.as_deref());
    let src_class = space.heap.get(s)?.class;
    if space
        .classes
        .by_path(EQUIP_ABLE_ITEM)
        .is_some_and(|b| space.classes.is_child_of(src_class, b))
    {
        return Ok(Some(s));
    }
    let Some(pawn) = get_a_willow_pawn(space, defs, s)? else {
        return Ok(None);
    };
    if not_resident(space, defs, resolver)? {
        return Err(NotYet::not_read(
            format!("{WHO}: resolver is not loaded (a load is a write)"),
            RECORD_BODY_PAWN,
        )
        .into());
    }
    let location = match scalar_field(space, defs, resolver, "EquipmentLocation", RECORD_BODY_PAWN)? {
        (Value::Byte(b), PropKind::Byte { .. }) => *b,
        _ => {
            return Err(bad(format!(
                "{WHO}: EquipmentLocation is not declared as a byte"
            )));
        }
    };
    if location >= EQUIPPED_SLOTS {
        return Err(bad(format!(
            "{WHO}: EquipmentLocation {location} is past WillowPawn.EquippedItems' {EQUIPPED_SLOTS} slots"
        )));
    }
    if not_resident(space, defs, pawn)? {
        return Err(NotYet::not_read(
            format!(
                "{WHO}: resolved pawn {} is not loaded (a load is a write)",
                class_path(space, pawn)
            ),
            RECORD_BODY_PAWN,
        )
        .into());
    }
    let pawn_class = space.heap.get(pawn)?.class;
    if space.classes.get_layout(pawn_class).is_some_and(|l| !l.is_defined()) {
        return Err(NotYet::not_read(
            format!("{WHO}: {} is not defined (reading EquippedItems)", class_path(space, pawn)),
            RECORD_BODY_PAWN,
        )
        .into());
    }
    let prop = space.prop(pawn_class, "EquippedItems").ok_or_else(|| {
        bad(format!(
            "{WHO}: {} declares no EquippedItems",
            class_path(space, pawn)
        ))
    })?;
    check_skipped_prop_off(space, defs, pawn, prop, "EquippedItems", RECORD_BODY_PAWN)?;
    let decl = space
        .classes
        .decl(prop)
        .ok_or_else(|| bad(format!("{WHO}: EquippedItems has no declaration")))?;
    if !matches!(decl.kind, PropKind::Object { .. })
        || decl.array_dim != i32::from(EQUIPPED_SLOTS)
    {
        return Err(bad(format!(
            "{WHO}: {}.EquippedItems is not a {EQUIPPED_SLOTS}-element object array (kind {}, array_dim {})",
            class_path(space, pawn),
            decl.kind.kind_name(),
            decl.array_dim
        )));
    }
    match space.read(pawn, PropAddr::element(prop, u32::from(location)))? {
        Value::Object(item) => Ok(*item),
        other => Err(bad(format!(
            "{WHO}: EquippedItems[{location}] holds {}, not an object reference",
            other.kind_name()
        ))),
    }
}

impl ContextResolver for EquippedInventory {
    fn resolve(
        &self,
        _sys: &AttributeSystem,
        resolver: ObjRef,
        _attr: ObjRef,
        source: Option<ObjRef>,
        cx: &mut EvalCx<'_>,
    ) -> Result<Option<ObjRef>, AttrError> {
        if crate::eval::parity(cx) == ParityMode::Off {
            return equipped_off(resolver, source, cx);
        }
        let Some(s) = source else { return Ok(None) };
        ensure_loaded(cx, resolver)?;
        let location = equipment_location(cx, resolver)?;
        cx.world
            .engine_query(EngineQuery::EquippedInventory { location }, s)
    }
}

/// `InventoryAttributeContextResolver` (module documentation): Off runs the class's script; Reference answers
/// `NotYet { NotRead }` for a source and None for a None source, as before.
#[derive(Debug, Clone, Copy, Default)]
pub struct Inventory;

impl ContextResolver for Inventory {
    fn resolve(
        &self,
        _sys: &AttributeSystem,
        resolver: ObjRef,
        attr: ObjRef,
        source: Option<ObjRef>,
        cx: &mut EvalCx<'_>,
    ) -> Result<Option<ObjRef>, AttrError> {
        if crate::eval::parity(cx) == ParityMode::Off {
            crate::eval::no_script_refusal(cx.world.parts().space, resolver)?;
            return cx.world.script_context(resolver, attr, source);
        }
        match source {
            None => Ok(None),
            Some(_) => Err(NotYet::not_read(
                "InventoryAttributeContextResolver: the property of its equipped-only flag",
                RECORD,
            )
            .into()),
        }
    }
}
