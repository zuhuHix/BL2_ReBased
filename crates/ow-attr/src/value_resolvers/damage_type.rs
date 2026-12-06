//! `WillowGame.DamageTypeAttributeValueResolver` (NATIVE_WEAPON_RULES.md section 5, "Name-part expressions", confirmed
//! live once for the name-part outcome on 2026-10-23; complete native read in
//! `NATIVE_ATTR_DAMAGE_TYPE_AND_STORAGE_GAPS.md` section 2, UNVERIFIED in the running game):
//!
//! - Evaluates `ValueIfNotMatched` first (unconditionally, matching native evaluation order).
//! - Tests whether `Context` is a `WillowWeapon` (`IsA(WillowWeapon)` over its class inheritance chain). Any
//!   non-weapon context (including `WillowItem`, `Pawn`, `Controller`, or `Object`) returns `ValueIfNotMatched`
//!   cleanly.
//! - Resolves the weapon's damage type via `WillowWeapon.StaticGetWeaponDamageType`
//!   (`NATIVE_STATIC_GET_WEAPON_DAMAGE_TYPE.md`): a weapon with no `DefinitionData.WeaponTypeDefinition` has none;
//!   otherwise the type's `DefaultDamageTypeDefinition`, replaced by the `DefinitionData.ElementalPartDefinition`'s
//!   `CustomDamageTypeDefinition` when that part and its custom type are set.
//! - Scans `DamageTypes` in ascending order for the first entry whose `AssociatedDamageTypeName` equals the damage
//!   type's exact object name, returning that entry's `ValueIfMatched` (else `ValueIfNotMatched`). The damage type handle
//!   itself is never loaded: only its object name is compared.
//! - `GetBaseValue` delegates to `GetValue`; `Add`/`Remove`/`SetBase` return false (`storage` answers `Ok(None)`).
//!
//! **Modes:** Off only. `ParityMode::Reference` remains policy-gated (`NotYet { NotPorted }`) until live-confirmed,
//! for the preflight, a value, a base value and the storage alike.
//!
//! **Read only what is resident** (a load is a write; native `DamageTypeAttributeValueResolver` performs zero lazy
//! object loads). An unloaded resolver, weapon context, weapon type definition, elemental part, or slotless stand-in
//! is a host residency boundary (`NotYet { NotPorted }`); a failed load is `BadData`. Only constant
//! `AttributeInitializationData` (`BaseValueConstant * BaseValueScaleConstant`) is evaluated read-only; one carrying
//! `BaseValueAttribute` or `InitializationDefinition` is `NotYet { NotPorted }` before it is touched.

use ow_core::{NotYet, ParityMode};
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{ObjRef, PropAddr};
use ow_object::value::Value;

use super::RECORD;
use crate::api::{AttrError, EvalCx, Storage, ValueResolver, WorldParts};
use crate::eval::{class_path, elements, init_data, name, object, parity};
use crate::registry::AttributeSystem;

/// The resolver class.
pub(crate) const CLASS: &str = "WillowGame.DamageTypeAttributeValueResolver";

/// The record the weapon's damage type comes from.
pub(crate) const DAMAGE_TYPE_RECORD: &str = "NATIVE_STATIC_GET_WEAPON_DAMAGE_TYPE.md";

const RESOLVER: &str = "DamageTypeAttributeValueResolver";

pub(crate) struct DamageType;

/// Reference's parity-policy refusal (native behavior is decoded; `Reference` remains disabled until live-confirmed).
fn reference_refusal(space: &ObjectSpace, resolver: ObjRef) -> AttrError {
    NotYet::not_ported(format!("value resolver class {}", class_path(space, resolver)), RECORD).into()
}

/// Checks whether a `Origin::Resource` object has no slots: without a store it is `LayerAbsent("ow-defs")`; with a
/// store, a stand-in whose class declares fields is a host definition-store boundary (`NotPorted`).
fn slotless_boundary(space: &ObjectSpace, with_store: bool, obj: ObjRef) -> Result<(), AttrError> {
    let o = space.heap.get(obj)?;
    if !matches!(o.origin, Origin::Resource { .. }) || !o.slots.is_empty() {
        return Ok(());
    }
    if !with_store {
        return Err(
            NotYet::layer_absent(format!("loading the unloaded definition {obj:?}"), "ow-defs", DAMAGE_TYPE_RECORD)
                .into(),
        );
    }
    let fields = space.classes.get_layout(o.class).map_or(0, |l| l.slot_count());
    if fields > 0 {
        let path = format!("{} {}", class_path(space, obj), space.names.text(o.name));
        return Err(NotYet::not_ported(
            format!(
                "the reference ({path}) stays a stand-in the definition store does not load (an object inside a \
                 class default object is one), so its fields cannot be read"
            ),
            DAMAGE_TYPE_RECORD,
        )
        .into());
    }
    Ok(())
}

/// `obj` must be resident, checked without a load: an unloaded store handle or slotless stand-in is a host residency
/// boundary (`NotYet { NotPorted }`), a failed load is `BadData`, and a slotless handle with no store is
/// `NotYet { LayerAbsent("ow-defs") }`.
fn loaded(cx: &mut EvalCx<'_>, obj: ObjRef, what: &str) -> Result<(), AttrError> {
    let WorldParts { space, defs, .. } = cx.world.parts();
    let Some(defs) = defs else { return slotless_boundary(space, false, obj) };
    let named = || {
        let n = space.heap.get(obj).map_or_else(|_| "?".into(), |o| space.names.text(o.name).into_owned());
        format!("{} {n}", class_path(space, obj))
    };
    if defs.is_failed(space, obj) {
        return Err(AttrError::BadData { reason: format!("{RESOLVER}: {what} ({}) failed to load", named()).into() });
    }
    if defs.is_unloaded(space, obj) {
        return Err(NotYet::not_ported(
            format!("{RESOLVER}: {what} ({}) is not loaded (a load is a write)", named()),
            DAMAGE_TYPE_RECORD,
        )
        .into());
    }
    slotless_boundary(space, true, obj)
}

/// Whether `obj`'s class chain contains `WillowWeapon` (case-insensitive on class name, matching `storage.rs`).
/// Refuses with `NotPorted` if any hop along the chain is an undefined class stub or the chain exceeds 256 links.
fn is_willow_weapon(space: &ObjectSpace, obj: ObjRef) -> Result<bool, AttrError> {
    let mut cursor = Some(space.heap.get(obj)?.class);
    for _ in 0..256 {
        let Some(c) = cursor else {
            return Ok(false);
        };
        let Some(layout) = space.classes.get_layout(c).filter(|l| l.is_defined()) else {
            return Err(NotYet::not_ported(
                format!("{RESOLVER}: context class {} is not defined (a load is a write)", class_path(space, obj)),
                DAMAGE_TYPE_RECORD,
            )
            .into());
        };
        if layout.path().name().eq_ignore_ascii_case("WillowWeapon") {
            return Ok(true);
        }
        cursor = layout.super_class();
    }
    Err(NotYet::not_ported(
        format!("{RESOLVER}: context class chain for {} exceeded 256 links", class_path(space, obj)),
        DAMAGE_TYPE_RECORD,
    )
    .into())
}

/// Scalar property `prop_name` (`array_dim == 1`) of the resident `obj`, read without a load (`BadData` when missing
/// or a fixed-size array; `NotRead` when skipped during package decode on `obj` or any archetype/CDO ancestor).
fn resident_scalar_field(cx: &mut EvalCx<'_>, obj: ObjRef, prop_name: &str) -> Result<Value, AttrError> {
    let WorldParts { space, defs, .. } = cx.world.parts();
    let class = space.heap.get(obj)?.class;
    let Some(p) = space.prop(class, prop_name) else {
        return Err(AttrError::BadData {
            reason: format!("{} has no property {prop_name}", class_path(space, obj)).into(),
        });
    };
    let decl = space.classes.decl(p).ok_or_else(|| AttrError::BadData {
        reason: format!("property {prop_name} on {} has no declaration", class_path(space, obj)).into(),
    })?;
    if decl.array_dim != 1 {
        return Err(AttrError::BadData {
            reason: format!(
                "{}.{prop_name} has array_dim {}, expected scalar (1)",
                class_path(space, obj),
                decl.array_dim
            )
            .into(),
        });
    }
    if defs.is_some_and(|d| d.is_skipped_or_inherited(space, obj, p)) {
        return Err(NotYet::not_read(
            format!("{RESOLVER}: {prop_name} was skipped during decode"),
            RECORD,
        )
        .into());
    }
    Ok(space.read(obj, PropAddr::scalar(p))?.clone())
}

/// Scalar field `field_name` (`array_dim == 1`) of struct value `v`.
fn struct_scalar_field<'v>(space: &ObjectSpace, v: &'v Value, field_name: &str) -> Result<&'v Value, AttrError> {
    let bad = |reason: String| AttrError::BadData { reason: reason.into() };
    let s = v.as_struct().ok_or_else(|| {
        bad(format!("expected a struct with field {field_name}, found {}", v.kind_name()))
    })?;
    let layout = space
        .classes
        .struct_layout(s.ty)
        .ok_or_else(|| bad(format!("struct {:?} has no layout", s.ty)))?;
    let (entry, decl) = space
        .names
        .find(field_name)
        .and_then(|n| layout.field(n))
        .ok_or_else(|| bad(format!("struct {} has no field {field_name}", layout.path().as_str())))?;
    if decl.array_dim != 1 {
        return Err(bad(format!(
            "struct {}.{} has array_dim {}, expected scalar (1)",
            layout.path().as_str(),
            field_name,
            decl.array_dim
        )));
    }
    usize::try_from(entry)
        .ok()
        .and_then(|i| s.fields.get(i))
        .ok_or_else(|| bad(format!("struct {} value lacks field {field_name}", layout.path().as_str())))
}

/// The resident weapon context's `DefinitionData` object field `field_name`, read without a load.
fn definition_data_object(cx: &mut EvalCx<'_>, context: ObjRef, field_name: &str) -> Result<Option<ObjRef>, AttrError> {
    let data = resident_scalar_field(cx, context, "DefinitionData")?;
    object(field_name, struct_scalar_field(cx.world.parts().space, &data, field_name)?)
}

/// The context weapon's damage type by `StaticGetWeaponDamageType` (#576), reading only resident objects.
pub(crate) fn weapon_damage_type(cx: &mut EvalCx<'_>, context: ObjRef) -> Result<Option<ObjRef>, AttrError> {
    loaded(cx, context, "the context")?;
    let Some(weapon_type) = definition_data_object(cx, context, "WeaponTypeDefinition")? else {
        return Ok(None);
    };
    loaded(cx, weapon_type, "the weapon type definition")?;
    let default = object(
        "DefaultDamageTypeDefinition",
        &resident_scalar_field(cx, weapon_type, "DefaultDamageTypeDefinition")?,
    )?;
    let Some(part) = definition_data_object(cx, context, "ElementalPartDefinition")? else {
        return Ok(default);
    };
    loaded(cx, part, "the elemental part definition")?;
    let custom = object(
        "CustomDamageTypeDefinition",
        &resident_scalar_field(cx, part, "CustomDamageTypeDefinition")?,
    )?;
    Ok(custom.or(default))
}

/// The constant value of `AttributeInitializationData` `v`, refusing one whose evaluation could load or write.
fn constant(space: &ObjectSpace, v: &Value, what: &str) -> Result<f32, AttrError> {
    let data = init_data(space, v)?;
    if data.base_value_attribute.is_some() || data.initialization_definition.is_some() {
        return Err(NotYet::not_ported(
            format!(
                "{RESOLVER}: a {what} with a BaseValueAttribute or an InitializationDefinition (its evaluation can \
                 load or write; only constants are evaluated read-only)"
            ),
            RECORD,
        )
        .into());
    }
    Ok(data.base_value_constant * data.base_value_scale_constant)
}

/// The Off read (module documentation).
fn read(cx: &mut EvalCx<'_>, resolver: ObjRef, context: ObjRef) -> Result<f32, AttrError> {
    if parity(cx) == ParityMode::Reference {
        return Err(reference_refusal(cx.world.parts().space, resolver));
    }
    loaded(cx, resolver, "the resolver")?;
    // Step 1 (native order): evaluate `ValueIfNotMatched` unconditionally before inspecting `Context` or `DamageTypes`.
    let fallback_val = resident_scalar_field(cx, resolver, "ValueIfNotMatched")?;
    let fallback = constant(cx.world.parts().space, &fallback_val, "ValueIfNotMatched")?;
    // Step 2 (weapon cast): any non-WillowWeapon context immediately returns `ValueIfNotMatched`.
    if !is_willow_weapon(cx.world.parts().space, context)? {
        return Ok(fallback);
    }
    // Step 3: resolve the weapon's damage type via `StaticGetWeaponDamageType`.
    let damage_type = weapon_damage_type(cx, context)?;
    // Step 4: validate and scan `DamageTypes` in ascending index order; first exact object-name match wins.
    let entries = resident_scalar_field(cx, resolver, "DamageTypes")?;
    let space = cx.world.parts().space;
    let mut names = Vec::new();
    for entry in elements("DamageTypes", &entries)? {
        names.push(name(
            "AssociatedDamageTypeName",
            struct_scalar_field(space, entry, "AssociatedDamageTypeName")?,
        )?);
    }
    if let Some(t) = damage_type {
        let type_name = space.heap.get(t)?.name;
        if let Some(i) = names.iter().position(|n| *n == type_name) {
            let entry = &elements("DamageTypes", &entries)?[i];
            return constant(space, struct_scalar_field(space, entry, "ValueIfMatched")?, "ValueIfMatched");
        }
    }
    Ok(fallback)
}

impl ValueResolver for DamageType {
    /// Reference refuses at the preflight until live-confirmed (parity-policy boundary).
    fn availability(&self, space: &ObjectSpace, resolver: ObjRef, mode: ParityMode) -> Result<(), AttrError> {
        match mode {
            ParityMode::Reference => Err(reference_refusal(space, resolver)),
            _ => Ok(()),
        }
    }

    fn preflight_read_on(
        &self,
        _sys: &AttributeSystem,
        resolver: ObjRef,
        context: ObjRef,
        cx: &mut EvalCx<'_>,
    ) -> Result<(), AttrError> {
        crate::eval::read_only_load_free("preflight_init_resident_on", || {
            read(cx, resolver, context).map(|_| ())
        })
    }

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
        _context: ObjRef,
        cx: &mut EvalCx<'_>,
    ) -> Result<Option<Storage>, AttrError> {
        match parity(cx) {
            ParityMode::Reference => Err(reference_refusal(cx.world.parts().space, resolver)),
            _ => Ok(None),
        }
    }
}
