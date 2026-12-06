//! `WillowGame.AttributeSlotEffectAttributeValueResolver` (`NATIVE_ATTR_RESOLVER_GAPS.md` section 3, clean room;
//! **UNVERIFIED in the running game**): reads the context inventory item's first activated attribute slot matching
//! `SlotName`, returning its `EffectGrade` (`SlotProperty == 0`, `ATTRSLOTEFFECTPROP_Grade`) as float or its stored
//! `ComputedModifierValue` (`SlotProperty == 1`, `ATTRSLOTEFFECTPROP_ComputedModifierValue`).
//!
//! - **`ParityMode::Reference`** stays unchanged: checks `SlotName` and `SlotProperty` (`>= 2` is `BadData`) and
//!   answers `NotYet { NotRead }` ("NATIVE_ATTRIBUTES.md section 9").
//! - **`ParityMode::Off`** (Hub ruling R1 applied): write-free and load-free on resolver, context, and definition.
//!   Validates `SlotName` (scalar `Name`) and `SlotProperty` (scalar `Byte`); returns `0.0` when `SlotProperty >= 2`,
//!   when `SlotName == NAME_None`, when `context` is not an `Engine.WillowInventory` subclass, when the inventory
//!   definition is `None` (including bare `Engine.WillowInventory` / `Engine.Weapon`), or when no activated slot in
//!   `AttributeSlots[0..max_slots]` matches. Refuses unloaded/failed/slotless objects or incomplete class chains with
//!   `NotYet { NotRead }`. `base_value` forwards to `value`; `storage` returns `Ok(None)` (writes answer `false`).

use ow_core::{NotYet, ParityMode};
use ow_object::heap::ObjectSpace;
use ow_object::ids::{ClassId, NameId, ObjRef, PropAddr};
use ow_object::layout::PropKind;
use ow_object::value::Value;

use crate::api::{AttrError, EvalCx, ValueResolver, WorldParts};
use crate::eval::{
    byte, check_skipped_prop_off, class_path, name, not_resident, parity, required, scalar_field,
    scalar_struct_field,
};
use crate::registry::AttributeSystem;

const WHO: &str = "AttributeSlotEffectAttributeValueResolver";
const RECORD_GAPS: &str = "NATIVE_ATTR_RESOLVER_GAPS.md section 3";

const WILLOW_INVENTORY: &str = "Engine.WillowInventory";
const ENGINE_WEAPON: &str = "Engine.Weapon";
const WILLOW_WEAPON: &str = "WillowGame.WillowWeapon";
const WILLOW_ITEM: &str = "WillowGame.WillowItem";

/// Fixed size of `WillowInventory.AttributeSlots` (`NATIVE_ATTR_RESOLVER_GAPS.md` section 3.2; UNVERIFIED in game).
const MAX_SLOTS: i32 = 19;

pub(crate) struct AttributeSlotEffect;

fn bad(reason: String) -> AttrError {
    AttrError::BadData {
        reason: reason.into(),
    }
}

fn value_reference(cx: &mut EvalCx<'_>, resolver: ObjRef) -> Result<f32, AttrError> {
    name("SlotName", &required(cx, resolver, "SlotName")?)?;
    let raw = byte("SlotProperty", &required(cx, resolver, "SlotProperty")?)?;
    let what = match raw {
        0 => "grade",
        1 => "ComputedModifierValue",
        other => {
            return Err(bad(format!(
                "AttributeSlotEffectAttributeValueResolver SlotProperty {other} is outside the enum"
            )));
        }
    };
    Err(NotYet::not_read(
        format!(
            "AttributeSlotEffectAttributeValueResolver: the slot {what} the item's IAttributeSlotEffectProvider answers"
        ),
        "NATIVE_ATTRIBUTES.md section 9",
    )
    .into())
}

/// Reads `DefinitionData.<field_name>` on a resident `WillowWeapon` or `WillowItem` without loading anything.
fn inventory_definition(
    space: &ObjectSpace,
    defs: Option<&ow_defs::DefStore>,
    context: ObjRef,
    field_name: &str,
) -> Result<Option<ObjRef>, AttrError> {
    let def_data = match scalar_field(space, defs, context, "DefinitionData", RECORD_GAPS)? {
        (v, PropKind::Struct(_)) => v,
        _ => {
            return Err(bad(format!(
                "{WHO}: {}.DefinitionData is not declared as a scalar struct",
                class_path(space, context)
            )));
        }
    };
    match scalar_struct_field(space, def_data, field_name)? {
        (Value::Object(r), PropKind::Object { .. }) => Ok(*r),
        _ => Err(bad(format!(
            "{WHO}: DefinitionData.{field_name} is not declared as a scalar object reference"
        ))),
    }
}

/// Classification of a context's `Engine.WillowInventory` ancestry in one child-to-parent walk, stopping before
/// walking above `Engine.WillowInventory` so a known inventory subclass never trips on an ancestor stand-in.
enum InventoryKind {
    NotInventory,
    Bare,
    Weapon,
    Item,
    UnknownSubclass(String),
}

fn classify_inventory(space: &ObjectSpace, class: ClassId) -> Result<InventoryKind, AttrError> {
    let mut cursor = Some(class);
    let mut steps = 0;
    let mut own_path: Option<String> = None;
    while let Some(c) = cursor {
        if steps >= 256 {
            return Err(NotYet::not_read(
                format!("{WHO}: class ancestry longer than 256 classes"),
                RECORD_GAPS,
            )
            .into());
        }
        steps += 1;
        let Some(layout) = space.classes.get_layout(c) else {
            return Err(NotYet::not_read(
                format!("{WHO}: class ancestry hit a class with no layout ({c:?})"),
                RECORD_GAPS,
            )
            .into());
        };
        let path = layout.path().as_str();
        if own_path.is_none() {
            own_path = Some(path.to_string());
        }
        if path.eq_ignore_ascii_case(WILLOW_WEAPON) {
            return Ok(InventoryKind::Weapon);
        }
        if path.eq_ignore_ascii_case(WILLOW_ITEM) {
            return Ok(InventoryKind::Item);
        }
        if path.eq_ignore_ascii_case(WILLOW_INVENTORY) {
            let own = own_path.unwrap_or_default();
            if own.eq_ignore_ascii_case(WILLOW_INVENTORY) || own.eq_ignore_ascii_case(ENGINE_WEAPON) {
                return Ok(InventoryKind::Bare);
            }
            return Ok(InventoryKind::UnknownSubclass(own));
        }
        if space.classes.is_native(c) {
            return Err(NotYet::not_read(
                format!("{WHO}: class ancestry runs through the engine-native stand-in {path}"),
                RECORD_GAPS,
            )
            .into());
        }
        if layout.super_class().is_none() && !path.eq_ignore_ascii_case("Core.Object") {
            return Err(NotYet::not_read(
                format!("{WHO}: class ancestry stops at {path}, whose super class is not known"),
                RECORD_GAPS,
            )
            .into());
        }
        cursor = layout.super_class();
    }
    Ok(InventoryKind::NotInventory)
}

/// Off read (`NATIVE_ATTR_RESOLVER_GAPS.md` section 3.3, Hub ruling R1; UNVERIFIED in game). Pure read: writes, loads,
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
    let slot_name = match scalar_field(space, defs, resolver, "SlotName", RECORD_GAPS)? {
        (Value::Name(n), PropKind::Name) => *n,
        _ => return Err(bad(format!("{WHO}: SlotName is not declared as a scalar name"))),
    };
    let slot_prop = match scalar_field(space, defs, resolver, "SlotProperty", RECORD_GAPS)? {
        (Value::Byte(b), PropKind::Byte { .. }) => *b,
        _ => return Err(bad(format!("{WHO}: SlotProperty is not declared as a scalar byte"))),
    };
    let context_class = space.heap.get(context)?.class;
    // Hub ruling R1: out-of-range SlotProperty (>= 2) matches native Ok(0.0); NAME_None matches native Ok(0.0).
    if slot_prop >= 2 || slot_name == NameId::NONE {
        return Ok(0.0);
    }
    // Classify before checking `context` residency so non-inventory and bare `WillowInventory`/`Engine.Weapon`
    // contexts (which never dereference any slot on `context`) return 0.0 without requiring residency.
    let def_field = match classify_inventory(space, context_class)? {
        InventoryKind::NotInventory | InventoryKind::Bare => return Ok(0.0),
        InventoryKind::Weapon => "WeaponTypeDefinition",
        InventoryKind::Item => "ItemDefinition",
        InventoryKind::UnknownSubclass(path) => {
            return Err(NotYet::not_read(
                format!("{WHO}: GetInventoryDefinition for subclass {path}"),
                RECORD_GAPS,
            )
            .into());
        }
    };
    if not_resident(space, defs, context)? {
        return Err(NotYet::not_read(
            format!("{WHO}: context {} is not loaded (a load is a write)", class_path(space, context)),
            RECORD_GAPS,
        )
        .into());
    }
    // Virtual WillowInventory.GetInventoryDefinition() (UNVERIFIED fitted layout match).
    let def_opt = inventory_definition(space, defs, context, def_field)?;
    let Some(def) = def_opt else {
        return Ok(0.0);
    };
    if not_resident(space, defs, def)? {
        return Err(NotYet::not_read(
            format!("{WHO}: inventory definition {} is not loaded (a load is a write)", class_path(space, def)),
            RECORD_GAPS,
        )
        .into());
    }
    let raw_max = match scalar_field(space, defs, def, "AttributeSlotMaxActivated", RECORD_GAPS)? {
        (Value::Int(n), PropKind::Int) => *n,
        _ => {
            return Err(bad(format!(
                "{WHO}: {}.AttributeSlotMaxActivated is not declared as a scalar int",
                class_path(space, def)
            )));
        }
    };
    let max_slots = if (1..=MAX_SLOTS).contains(&raw_max) {
        u32::try_from(raw_max).unwrap_or(MAX_SLOTS as u32)
    } else {
        MAX_SLOTS as u32
    };
    let slots_prop = space.prop(context_class, "AttributeSlots").ok_or_else(|| {
        bad(format!("{WHO}: {} declares no AttributeSlots", class_path(space, context)))
    })?;
    check_skipped_prop_off(space, defs, context, slots_prop, "AttributeSlots", RECORD_GAPS)?;
    let slots_decl = space
        .classes
        .decl(slots_prop)
        .ok_or_else(|| bad(format!("{WHO}: AttributeSlots has no declaration")))?;
    if !matches!(slots_decl.kind, PropKind::Struct(_)) || slots_decl.array_dim != MAX_SLOTS {
        return Err(bad(format!(
            "{WHO}: {}.AttributeSlots is not a {MAX_SLOTS}-element struct array (kind {}, array_dim {})",
            class_path(space, context),
            slots_decl.kind.kind_name(),
            slots_decl.array_dim
        )));
    }
    for i in 0..max_slots {
        let slot = space.read(context, PropAddr::element(slots_prop, i))?;
        let entry_name = match scalar_struct_field(space, slot, "SlotName")? {
            (Value::Name(n), PropKind::Name) => *n,
            _ => return Err(bad(format!("{WHO}: AttributeSlots[{i}].SlotName is not a scalar name"))),
        };
        let activated = match scalar_struct_field(space, slot, "bActivated")? {
            (Value::Bool(b), PropKind::Bool) => *b,
            _ => return Err(bad(format!("{WHO}: AttributeSlots[{i}].bActivated is not a scalar bool"))),
        };
        if entry_name == slot_name && activated {
            return match slot_prop {
                0 => match scalar_struct_field(space, slot, "EffectGrade")? {
                    (Value::Int(grade), PropKind::Int) => Ok(*grade as f32),
                    _ => Err(bad(format!("{WHO}: AttributeSlots[{i}].EffectGrade is not a scalar int"))),
                },
                1 => match scalar_struct_field(space, slot, "ComputedModifierValue")? {
                    (Value::Float(v), PropKind::Float) if v.is_finite() => Ok(*v),
                    (Value::Float(v), PropKind::Float) => Err(bad(format!(
                        "{WHO}: AttributeSlots[{i}].ComputedModifierValue is not finite ({v})"
                    ))),
                    _ => Err(bad(format!(
                        "{WHO}: AttributeSlots[{i}].ComputedModifierValue is not a scalar float"
                    ))),
                },
                _ => Ok(0.0),
            };
        }
    }
    Ok(0.0)
}

impl ValueResolver for AttributeSlotEffect {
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
