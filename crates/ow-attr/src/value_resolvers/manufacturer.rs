//! `WillowGame.ManufacturerAttributeValueResolver` (NATIVE_ATTRIBUTES.md section 6, medium confidence): the
//! `ValueIfMatched` data of the first `Manufacturers` entry whose `AssociatedManufacturerName` is the context item's
//! manufacturer, else `ValueIfNotMatched`; evaluated with the context as the source, ignoring the previous value.
//! This replaces the C++ generator's `Weapon_Is_<Maker>` name match (`weapon_gen.cpp` `Evaluator`): the
//! `D_Attributes.WeaponManufacturer.Weapon_Is_<Maker>` attributes are this resolver behind a weapon context.
//!
//! **The item's manufacturer** is read as the context's `DefinitionData.ManufacturerDefinition` (the field of both
//! `WeaponDefinitionData` and `ItemDefinitionData`), and it matches an entry when the manufacturer definition's
//! object name is the entry's name (FName equality, any case). The native asks `WillowInventory.GetManufacturer()`,
//! a native whose body is not read; the definition-data field and the object-name match are what
//! `tools/weapon_recipe.py` and `weapon_gen.cpp` use, which the golden cards (69/69) and the live name-part check of
//! 2026-10-23 (NATIVE_WEAPON_RULES.md section 5) went through. A context with no `DefinitionData` (not an item) is
//! `NotYet { NotRead }`; an item with no manufacturer matches no entry. Status: UNVERIFIED.

use ow_core::{NotYet, ParityMode};
use ow_object::ids::ObjRef;
use ow_object::heap::ObjectSpace;
use ow_object::value::Value;

use super::RECORD;
use crate::api::{AttrError, EvalCx, ValueResolver};
use crate::context_resolvers::is_a;
use crate::eval::{
    class_path, elements, evaluate_value, field, name, object, parity, preflight_value_on, property,
    read_only_load_free, required, resident_field_strict,
};
use crate::registry::AttributeSystem;

pub(crate) struct Manufacturer;

/// In `ParityMode::Off`, refuses with `NotYet { NotRead }` if `prop` on `obj` (or its archetype/template chain)
/// was skipped by the tag decoder. `ParityMode::Reference` is left untouched.
pub(super) fn check_skipped_off(
    cx: &mut EvalCx<'_>,
    obj: ObjRef,
    prop: &str,
    what: &str,
    record: &'static str,
) -> Result<(), AttrError> {
    let parts = cx.world.parts();
    let Some(defs) = parts.defs else {
        return Ok(());
    };
    if defs.mode() != ParityMode::Off {
        return Ok(());
    }
    let class = parts.space.heap.get(obj)?.class;
    if let Some(p) = parts.space.prop(class, prop)
        && defs.is_skipped_or_inherited(parts.space, obj, p)
    {
        return Err(NotYet::not_read(
            format!("{what}: skipped property {prop} on {}", class_path(parts.space, obj)),
            record,
        )
        .into());
    }
    Ok(())
}

/// The context item's `DefinitionData` field `field_name` (an object reference):
/// - `ParityMode::Off` (`NATIVE_GAMEPLAY_BALANCE_SKILLS_AND_VM_GAPS.md` §1.1, UNVERIFIED in game): checks the expected
///   package-qualified base classes (`expected_classes`: `WillowGame.WillowInventory`/`WillowWeapon`/`WillowItem` for
///   manufacturer, `WillowGame.WillowWeapon` for weapon type) via [`is_a`] (refusing `NotRead` on native stand-in
///   ancestry); returns `Ok(None)` when `context` does not inherit from them or lacks `DefinitionData` (so [`select`]
///   evaluates `ValueIfNotMatched`). When `DefinitionData` IS present on a matching context, malformed data
///   (non-struct, missing field, or `array_dim != 1`) surfaces as [`AttrError::BadData`].
/// - `ParityMode::Reference`: keeps the pre-gaps `NotYet { NotRead }` refusal when `DefinitionData` is absent.
pub(super) fn definition_data_object(
    cx: &mut EvalCx<'_>,
    resolver_class: &str,
    expected_classes: &[&str],
    context: ObjRef,
    field_name: &str,
) -> Result<Option<ObjRef>, AttrError> {
    let mode = parity(cx);
    if mode == ParityMode::Off {
        let space = cx.world.parts().space;
        let mut matched_class = false;
        for &wanted in expected_classes {
            if is_a(space, context, wanted)? {
                matched_class = true;
                break;
            }
        }
        if !matched_class {
            return Ok(None);
        }
        let class = space.heap.get(context)?.class;
        if let Some(p) = space.prop(class, "DefinitionData") {
            let decl = space
                .classes
                .decl(p)
                .ok_or(ow_object::layout::LayoutError::NotAProperty(p))?;
            if decl.array_dim != 1 {
                return Err(AttrError::BadData {
                    reason: format!("DefinitionData has array_dim {}, expected 1", decl.array_dim).into(),
                });
            }
        }
        let Some(data) = property(cx, context, "DefinitionData")? else {
            return Ok(None);
        };
        check_skipped_off(cx, context, "DefinitionData", resolver_class, RECORD)?;
        let space = cx.world.parts().space;
        let Value::Struct(sv) = &data else {
            return Err(AttrError::BadData {
                reason: format!("DefinitionData holds {}, not a struct", data.kind_name()).into(),
            });
        };
        let Some(layout) = space.classes.struct_layout(sv.ty) else {
            return Err(AttrError::BadData {
                reason: "DefinitionData struct has no layout".into(),
            });
        };
        let Some((idx, decl)) = space.names.find(field_name).and_then(|n| layout.field(n)) else {
            return Err(AttrError::BadData {
                reason: format!("DefinitionData struct declares no {field_name}").into(),
            });
        };
        if decl.array_dim != 1 {
            return Err(AttrError::BadData {
                reason: format!("DefinitionData.{field_name} has array_dim {}, expected 1", decl.array_dim).into(),
            });
        }
        let Some(val) = sv.fields.get(idx as usize) else {
            return Err(AttrError::BadData {
                reason: format!("DefinitionData struct missing field {field_name}").into(),
            });
        };
        return object(field_name, val);
    }
    let Some(data) = property(cx, context, "DefinitionData")? else {
        let class = class_path(cx.world.parts().space, context);
        return Err(NotYet::not_read(
            format!("{resolver_class} on a {class} context, which has no DefinitionData"),
            RECORD,
        )
        .into());
    };
    let space = cx.world.parts().space;
    object(field_name, field(space, &data, field_name)?)
}

pub(super) fn evaluate_fallback_off(
    sys: &AttributeSystem,
    resolver: ObjRef,
    context: ObjRef,
    what: &str,
    cx: &mut EvalCx<'_>,
) -> Result<Option<f32>, AttrError> {
    if parity(cx) != ParityMode::Off {
        return Ok(None);
    }
    let data = required(cx, resolver, "ValueIfNotMatched")?;
    check_skipped_off(cx, resolver, "ValueIfNotMatched", what, RECORD)?;
    Ok(Some(evaluate_value(sys, &data, Some(context), None, cx)?))
}

/// Evaluates the `ValueIfMatched` of the first entry of `entries` that `matches`, else the resolver's
/// `ValueIfNotMatched`, with the context as the source.
///
/// In `ParityMode::Off` (`NATIVE_GAMEPLAY_BALANCE_SKILLS_AND_VM_GAPS.md` §1.1, UNVERIFIED in game), callers evaluate
/// `ValueIfNotMatched` once unconditionally before checking the context class or matching entries (via
/// [`evaluate_fallback_off`]) and pass the saved result in `pre_evaluated_fallback`.
/// `ParityMode::Reference` keeps lazy fallback evaluation unchanged.
pub(super) fn select(
    sys: &AttributeSystem,
    resolver: ObjRef,
    context: ObjRef,
    entries: &Value,
    pre_evaluated_fallback: Option<f32>,
    matches: impl Fn(&ObjectSpace, &Value) -> Result<bool, AttrError>,
    cx: &mut EvalCx<'_>,
) -> Result<f32, AttrError> {
    for entry in elements("selector entries", entries)? {
        let chosen = {
            let space = cx.world.parts().space;
            if matches(space, entry)? {
                Some(field(space, entry, "ValueIfMatched")?.clone())
            } else {
                None
            }
        };
        if let Some(data) = chosen {
            return evaluate_value(sys, &data, Some(context), None, cx);
        }
    }
    if let Some(fallback) = pre_evaluated_fallback {
        return Ok(fallback);
    }
    let data = required(cx, resolver, "ValueIfNotMatched")?;
    evaluate_value(sys, &data, Some(context), None, cx)
}

/// Read-only mirror of [`evaluate_fallback_off`]: in `ParityMode::Off`, checks and probes `ValueIfNotMatched`
/// up front (returning `Ok(true)`); in `ParityMode::Reference`, defers fallback probing until no entry matches
/// (`Ok(false)`).
pub(super) fn preflight_fallback_off(
    sys: &AttributeSystem,
    resolver: ObjRef,
    context: ObjRef,
    cx: &mut EvalCx<'_>,
) -> Result<bool, AttrError> {
    if parity(cx) != ParityMode::Off {
        return Ok(false);
    }
    let fallback = resident_field_strict(cx, resolver, "ValueIfNotMatched")?;
    preflight_value_on(sys, &fallback, context, cx)?;
    Ok(true)
}

/// Read-only mirror of [`select`]: matches entries against the live context and probes ONLY the branch that will
/// actually run (`ValueIfMatched` of the first matching entry, or `ValueIfNotMatched` if not already probed and no
/// entry matches). Never probes unmatched entries' `ValueIfMatched`.
pub(super) fn preflight_select_on(
    sys: &AttributeSystem,
    resolver: ObjRef,
    context: ObjRef,
    entries: &Value,
    pre_probed_fallback: bool,
    matches: impl Fn(&ObjectSpace, &Value) -> Result<bool, AttrError>,
    cx: &mut EvalCx<'_>,
) -> Result<(), AttrError> {
    for entry in elements("selector entries", entries)? {
        let chosen = {
            let space = cx.world.parts().space;
            if matches(space, entry)? {
                Some(field(space, entry, "ValueIfMatched")?.clone())
            } else {
                None
            }
        };
        if let Some(data) = chosen {
            return preflight_value_on(sys, &data, context, cx);
        }
    }
    if pre_probed_fallback {
        return Ok(());
    }
    let fallback = resident_field_strict(cx, resolver, "ValueIfNotMatched")?;
    preflight_value_on(sys, &fallback, context, cx)
}

impl ValueResolver for Manufacturer {
    fn preflight_read_on(
        &self,
        sys: &AttributeSystem,
        resolver: ObjRef,
        context: ObjRef,
        cx: &mut EvalCx<'_>,
    ) -> Result<(), AttrError> {
        let entries = resident_field_strict(cx, resolver, "Manufacturers")?;
        let pre_probed_fallback = preflight_fallback_off(sys, resolver, context, cx)?;
        let maker = read_only_load_free("preflight_init_resident_on", || {
            definition_data_object(
                cx,
                "ManufacturerAttributeValueResolver",
                &[
                    "WillowGame.WillowInventory",
                    "WillowGame.WillowWeapon",
                    "WillowGame.WillowItem",
                ],
                context,
                "ManufacturerDefinition",
            )
        })?;
        let maker_name = match maker {
            Some(m) => Some(cx.world.parts().space.heap.get(m)?.name),
            None => {
                if pre_probed_fallback {
                    return Ok(());
                }
                None
            }
        };
        let matches = |space: &ObjectSpace, entry: &Value| -> Result<bool, AttrError> {
            let field = field(space, entry, "AssociatedManufacturerName")?;
            Ok(Some(name("AssociatedManufacturerName", field)?) == maker_name)
        };
        preflight_select_on(sys, resolver, context, &entries, pre_probed_fallback, matches, cx)
    }

    fn value(
        &self,
        sys: &AttributeSystem,
        resolver: ObjRef,
        context: ObjRef,
        _previous: f32,
        cx: &mut EvalCx<'_>,
    ) -> Result<f32, AttrError> {
        let entries = required(cx, resolver, "Manufacturers")?;
        check_skipped_off(
            cx,
            resolver,
            "Manufacturers",
            "ManufacturerAttributeValueResolver",
            RECORD,
        )?;
        let pre_evaluated_fallback = evaluate_fallback_off(
            sys,
            resolver,
            context,
            "ManufacturerAttributeValueResolver",
            cx,
        )?;
        let maker = definition_data_object(
            cx,
            "ManufacturerAttributeValueResolver",
            &[
                "WillowGame.WillowInventory",
                "WillowGame.WillowWeapon",
                "WillowGame.WillowItem",
            ],
            context,
            "ManufacturerDefinition",
        )?;
        let maker_name = match maker {
            Some(m) => Some(cx.world.parts().space.heap.get(m)?.name),
            None => {
                if let Some(fallback) = pre_evaluated_fallback {
                    return Ok(fallback);
                }
                None
            }
        };
        let matches = |space: &ObjectSpace, entry: &Value| -> Result<bool, AttrError> {
            let field = field(space, entry, "AssociatedManufacturerName")?;
            Ok(Some(name("AssociatedManufacturerName", field)?) == maker_name)
        };
        select(sys, resolver, context, &entries, pre_evaluated_fallback, matches, cx)
    }
}
