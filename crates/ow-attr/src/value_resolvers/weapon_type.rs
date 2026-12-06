//! `WillowGame.WeaponTypeAttributeValueResolver` (NATIVE_ATTRIBUTES.md section 6, medium confidence): as the
//! manufacturer resolver, keyed by the weapon type byte: the `ValueIfMatched` of the first `WeaponTypes` entry whose
//! `WeaponType` is the context weapon's type, else `ValueIfNotMatched`, with the context as the source.
//!
//! **The weapon's type** is read as `DefinitionData.WeaponTypeDefinition`'s `WeaponType` byte (`EWeaponType`), the
//! type definition loaded first. How the native reaches the type is not read; the field path is the item tools'.
//! A context with no `DefinitionData` is `NotYet { NotRead }`; a weapon with no type definition matches no entry.
//! Status: UNVERIFIED.

use ow_object::heap::ObjectSpace;
use ow_object::ids::ObjRef;
use ow_object::value::Value;

use super::RECORD;
use super::manufacturer::{
    check_skipped_off, definition_data_object, evaluate_fallback_off, preflight_fallback_off,
    preflight_select_on, select,
};
use crate::api::{AttrError, EvalCx, ValueResolver};
use crate::eval::{byte, field, read_only_load_free, required, resident_field_strict};
use crate::registry::AttributeSystem;

pub(crate) struct WeaponType;

impl ValueResolver for WeaponType {
    fn preflight_read_on(
        &self,
        sys: &AttributeSystem,
        resolver: ObjRef,
        context: ObjRef,
        cx: &mut EvalCx<'_>,
    ) -> Result<(), AttrError> {
        let entries = resident_field_strict(cx, resolver, "WeaponTypes")?;
        let pre_probed_fallback = preflight_fallback_off(sys, resolver, context, cx)?;
        let definition = read_only_load_free("preflight_init_resident_on", || {
            definition_data_object(
                cx,
                "WeaponTypeAttributeValueResolver",
                &["WillowGame.WillowWeapon"],
                context,
                "WeaponTypeDefinition",
            )
        })?;
        let weapon_type = match definition {
            Some(d) => {
                let raw = read_only_load_free("preflight_init_resident_on", || {
                    required(cx, d, "WeaponType")
                })?;
                check_skipped_off(cx, d, "WeaponType", "WeaponTypeAttributeValueResolver", RECORD)?;
                Some(byte("WeaponType", &raw)?)
            }
            None => {
                if pre_probed_fallback {
                    return Ok(());
                }
                None
            }
        };
        let matches = |space: &ObjectSpace, entry: &Value| -> Result<bool, AttrError> {
            Ok(Some(byte("WeaponType", field(space, entry, "WeaponType")?)?) == weapon_type)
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
        let entries = required(cx, resolver, "WeaponTypes")?;
        check_skipped_off(
            cx,
            resolver,
            "WeaponTypes",
            "WeaponTypeAttributeValueResolver",
            RECORD,
        )?;
        let pre_evaluated_fallback = evaluate_fallback_off(
            sys,
            resolver,
            context,
            "WeaponTypeAttributeValueResolver",
            cx,
        )?;
        let definition = definition_data_object(
            cx,
            "WeaponTypeAttributeValueResolver",
            &["WillowGame.WillowWeapon"],
            context,
            "WeaponTypeDefinition",
        )?;
        let weapon_type = match definition {
            Some(d) => {
                let raw = required(cx, d, "WeaponType")?;
                check_skipped_off(cx, d, "WeaponType", "WeaponTypeAttributeValueResolver", RECORD)?;
                Some(byte("WeaponType", &raw)?)
            }
            None => {
                if let Some(fallback) = pre_evaluated_fallback {
                    return Ok(fallback);
                }
                None
            }
        };
        let matches = |space: &ObjectSpace, entry: &Value| -> Result<bool, AttrError> {
            Ok(Some(byte("WeaponType", field(space, entry, "WeaponType")?)?) == weapon_type)
        };
        select(sys, resolver, context, &entries, pre_evaluated_fallback, matches, cx)
    }
}
