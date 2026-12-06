//! `Engine.ObjectPropertyAttributeValueResolver` and `Engine.ReadOnlyObjectPropertyAttributeValueResolver`
//! (`NATIVE_ATTRIBUTES.md` sections 3 and 6; closed by `NATIVE_ATTR_RESOLVER_GAPS.md` section 7, clean room;
//! **UNVERIFIED in the running game**).
//!
//! - **`Engine.ObjectPropertyAttributeValueResolver`:**
//!   - **Superclass walk:** `PropertyName` is resolved over the context's full superclass chain (`bIncludeSuper = true`),
//!     confirmed by native analysis (`NATIVE_ATTR_RESOLVER_GAPS.md` section 7.1).
//!   - **Value / Base / Storage:** a stack attribute reads its value, its base companion, and yields `Storage::Stack`;
//!     a plain attribute reads itself and yields `Storage::Plain`; a plain (non-attribute) property returns `0.0` /
//!     `0.0` / `None`.
//!   - **Missing property (`ParityMode::Off`):** returns `0.0` (value and base) and `None` (storage; writes answer
//!     `false`) once the context's class ancestry is verified complete to `Core.Object`. If the ancestry runs through
//!     an engine-native stand-in or stops short of `Core.Object`, keeps `NotYet { NotRead }`.
//!   - **`ParityMode::Reference`** stays unchanged: a missing property keeps `NotYet { NotRead }`.
//! - **`Engine.ReadOnlyObjectPropertyAttributeValueResolver`** (Off only; Reference keeps the unregistered-class
//!   `NotYet { NotRead }` via [`ValueResolver::availability`]):
//!   - Pure read: write-free and load-free on resolver and context.
//!   - Walks the superclass chain for `PropertyName`; missing property (on a complete ancestry) returns `0.0`;
//!     any `Float`/`FloatAttribute`, `Int`/`IntAttribute`, or `Byte`/`ByteAttribute` (attribute flags not required)
//!     returns its numeric value as `f32`; any other property kind returns `0.0`.
//!   - `base_value` forwards to `value` (even on a stack attribute); `storage` returns `Ok(None)` (writes answer
//!     `false`).

use ow_core::{NotYet, ParityMode};
use ow_object::heap::ObjectSpace;
use ow_object::ids::{ObjRef, PropAddr, PropId};
use ow_object::layout::{AttrCompanions, PropKind};
use ow_object::value::Value;

use super::RECORD;
use crate::api::{AttrError, EvalCx, Storage, ValueResolver, WorldParts};
use crate::eval::{
    check_skipped_prop_off, class_path, ensure_loaded, is_a_complete, name, not_resident, number,
    parity, required, scalar_field,
};
use crate::registry::AttributeSystem;
use crate::stack::NumKind;

/// The read-only object-property resolver class (`NATIVE_ATTR_RESOLVER_GAPS.md` section 7.3; UNVERIFIED in game).
pub(crate) const READ_ONLY_CLASS: &str = "Engine.ReadOnlyObjectPropertyAttributeValueResolver";

const WHO: &str = "ObjectPropertyAttributeValueResolver";
const READ_ONLY_WHO: &str = "ReadOnlyObjectPropertyAttributeValueResolver";
const RECORD_GAPS: &str = "NATIVE_ATTR_RESOLVER_GAPS.md section 7";

pub(crate) struct ObjectProperty;
pub(crate) struct ReadOnlyObjectProperty;

/// What the named property is.
enum Target {
    Stack {
        prop: PropId,
        /// `None`: the companions could not be found (the value is still readable).
        companions: Option<AttrCompanions>,
        kind: NumKind,
    },
    Plain {
        prop: PropId,
        kind: NumKind,
    },
    Neither,
}

fn bad(reason: String) -> AttrError {
    AttrError::BadData {
        reason: reason.into(),
    }
}

fn num_kind(kind: &PropKind, what: &str) -> Result<NumKind, AttrError> {
    match kind {
        PropKind::FloatAttribute | PropKind::Float => Ok(NumKind::Float),
        PropKind::IntAttribute | PropKind::Int => Ok(NumKind::Int),
        PropKind::ByteAttribute { .. } | PropKind::Byte { .. } => Ok(NumKind::Byte),
        other => Err(bad(format!(
            "{what}: an attribute flag on a {} property",
            other.kind_name()
        ))),
    }
}

fn target_reference(cx: &mut EvalCx<'_>, resolver: ObjRef, context: ObjRef) -> Result<Target, AttrError> {
    let property = name("PropertyName", &required(cx, resolver, "PropertyName")?)?;
    ensure_loaded(cx, context)?;
    let space = cx.world.parts().space;
    let class = space.heap.get(context)?.class;
    let Some(prop) = space.classes.prop(class, property) else {
        return Err(NotYet::not_read(
            format!(
                "ObjectPropertyAttributeValueResolver on a {} context, which has no property {}",
                class_path(space, context),
                space.names.text(property)
            ),
            RECORD,
        )
        .into());
    };
    let decl = space.classes.decl(prop).ok_or_else(|| {
        bad(format!("property {prop:?} has no declaration"))
    })?;
    let what = space.names.text(property).into_owned();
    if decl.is_stack_attribute() {
        Ok(Target::Stack {
            prop,
            companions: decl.attr,
            kind: num_kind(&decl.kind, &what)?,
        })
    } else if decl.is_plain_attribute() {
        Ok(Target::Plain {
            prop,
            kind: num_kind(&decl.kind, &what)?,
        })
    } else {
        Ok(Target::Neither)
    }
}

fn target_off(cx: &mut EvalCx<'_>, resolver: ObjRef, context: ObjRef) -> Result<Target, AttrError> {
    ensure_loaded(cx, resolver)?;
    let property = {
        let WorldParts { space, defs, .. } = cx.world.parts();
        match scalar_field(space, defs.as_deref(), resolver, "PropertyName", RECORD_GAPS)? {
            (Value::Name(n), PropKind::Name) => *n,
            _ => return Err(bad(format!("{WHO}: PropertyName is not declared as a scalar name"))),
        }
    };
    // Inspect the class declaration before loading `context` so missing or non-attribute properties
    // (`Target::Neither`, never dereferencing `context`'s slots) trigger zero loads.
    let target = {
        let space = cx.world.parts().space;
        let class = space.heap.get(context)?.class;
        let Some(prop) = space.classes.prop(class, property) else {
            // Missing property returns Target::Neither (0.0 / 0.0 / None) once the class chain is proven complete;
            // if an unknown native stand-in sits on the ancestry, keep NotRead (NATIVE_ATTR_RESOLVER_GAPS.md s7.4).
            is_a_complete(space, class, &[], WHO, RECORD_GAPS)?;
            return Ok(Target::Neither);
        };
        let decl = space.classes.decl(prop).ok_or_else(|| {
            bad(format!("property {prop:?} has no declaration"))
        })?;
        let what = space.names.text(property).into_owned();
        if decl.is_stack_attribute() {
            if decl.array_dim < 1 {
                return Err(bad(format!("{WHO}: {what} has array_dim {}", decl.array_dim)));
            }
            Target::Stack {
                prop,
                companions: decl.attr,
                kind: num_kind(&decl.kind, &what)?,
            }
        } else if decl.is_plain_attribute() {
            if decl.array_dim < 1 {
                return Err(bad(format!("{WHO}: {what} has array_dim {}", decl.array_dim)));
            }
            Target::Plain {
                prop,
                kind: num_kind(&decl.kind, &what)?,
            }
        } else {
            return Ok(Target::Neither);
        }
    };
    ensure_loaded(cx, context)?;
    {
        let WorldParts { space, defs, .. } = cx.world.parts();
        let prop_name = space.names.text(property).into_owned();
        match &target {
            Target::Stack { prop, .. } | Target::Plain { prop, .. } => {
                check_skipped_prop_off(space, defs.as_deref(), context, *prop, &prop_name, RECORD_GAPS)?;
            }
            Target::Neither => {}
        }
    }
    Ok(target)
}

fn target(cx: &mut EvalCx<'_>, resolver: ObjRef, context: ObjRef) -> Result<Target, AttrError> {
    if parity(cx) == ParityMode::Reference {
        return target_reference(cx, resolver, context);
    }
    target_off(cx, resolver, context)
}

/// The companions a base read or a storage needs; their absence is the engine's "Modifier stack not found" data
/// bug.
fn need(
    cx: &mut EvalCx<'_>,
    prop: PropId,
    companions: Option<AttrCompanions>,
) -> Result<AttrCompanions, AttrError> {
    companions.ok_or_else(|| {
        let space = cx.world.parts().space;
        let what = match space.classes.decl(prop) {
            Some(d) => space.names.text(d.name).into_owned(),
            None => format!("{prop:?}"),
        };
        bad(format!("Modifier stack not found for attribute {what}"))
    })
}

fn read(cx: &mut EvalCx<'_>, context: ObjRef, prop: PropId) -> Result<f32, AttrError> {
    let WorldParts { space, defs, .. } = cx.world.parts();
    let prop_name = space
        .classes
        .decl(prop)
        .map(|d| space.names.text(d.name).into_owned())
        .unwrap_or_else(|| format!("{prop:?}"));
    check_skipped_prop_off(space, defs.as_deref(), context, prop, &prop_name, RECORD_GAPS)?;
    number(
        "an attribute property",
        space.read(context, PropAddr::scalar(prop))?,
    )
}

impl ValueResolver for ObjectProperty {
    fn preflight_read_on(
        &self,
        _sys: &AttributeSystem,
        resolver: ObjRef,
        context: ObjRef,
        cx: &mut EvalCx<'_>,
    ) -> Result<(), AttrError> {
        let prop_val = crate::eval::resident_field_strict(cx, resolver, "PropertyName")?;
        let property = name("PropertyName", &prop_val)?;
        crate::eval::resident_strict(cx, context, "an attribute context")?;
        let crate::api::WorldParts { space, defs, .. } = cx.world.parts();
        let class = space.heap.get(context)?.class;
        let Some(prop) = space.classes.prop(class, property) else {
            return Err(NotYet::not_read(
                format!(
                    "ObjectPropertyAttributeValueResolver on a {} context, which has no property {}",
                    class_path(space, context),
                    space.names.text(property)
                ),
                RECORD,
            )
            .into());
        };
        if defs
            .as_deref()
            .is_some_and(|d| d.mode() == ow_core::ParityMode::Off && d.is_skipped_or_inherited(space, context, prop))
        {
            return Err(NotYet::not_read(
                format!(
                    "{}.{} was skipped during decode",
                    class_path(space, context),
                    space.names.text(property)
                ),
                RECORD,
            )
            .into());
        }
        let decl = space.classes.decl(prop).ok_or_else(|| AttrError::BadData {
            reason: format!("property {prop:?} has no declaration").into(),
        })?;
        let what = space.names.text(property).into_owned();
        if decl.is_stack_attribute() || decl.is_plain_attribute() {
            let _ = num_kind(&decl.kind, &what)?;
            let _ = number("an attribute property", space.read(context, PropAddr::scalar(prop))?)?;
        }
        Ok(())
    }

    fn value(
        &self,
        _sys: &AttributeSystem,
        resolver: ObjRef,
        context: ObjRef,
        _previous: f32,
        cx: &mut EvalCx<'_>,
    ) -> Result<f32, AttrError> {
        match target(cx, resolver, context)? {
            Target::Stack { prop, .. } | Target::Plain { prop, .. } => read(cx, context, prop),
            Target::Neither => Ok(0.0),
        }
    }

    fn base_value(
        &self,
        _sys: &AttributeSystem,
        resolver: ObjRef,
        context: ObjRef,
        _previous: f32,
        cx: &mut EvalCx<'_>,
    ) -> Result<f32, AttrError> {
        match target(cx, resolver, context)? {
            Target::Stack {
                prop, companions, ..
            } => {
                let companions = need(cx, prop, companions)?;
                read(cx, context, companions.base)
            }
            Target::Plain { prop, .. } => read(cx, context, prop),
            Target::Neither => Ok(0.0),
        }
    }

    fn storage(
        &self,
        _sys: &AttributeSystem,
        resolver: ObjRef,
        context: ObjRef,
        cx: &mut EvalCx<'_>,
    ) -> Result<Option<Storage>, AttrError> {
        Ok(match target(cx, resolver, context)? {
            Target::Stack {
                prop,
                companions,
                kind,
            } => Some(Storage::Stack {
                owner: context,
                companions: need(cx, prop, companions)?,
                kind,
            }),
            Target::Plain { prop, kind } => Some(Storage::Plain {
                owner: context,
                prop,
                kind,
            }),
            Target::Neither => None,
        })
    }
}

/// Reference's refusal for `ReadOnlyObjectPropertyAttributeValueResolver`: identical to an unregistered class.
fn read_only_reference_refusal(space: &ObjectSpace, resolver: ObjRef) -> AttrError {
    NotYet::not_read(format!("value resolver class {}", class_path(space, resolver)), RECORD).into()
}

/// Off read for `Engine.ReadOnlyObjectPropertyAttributeValueResolver` (`NATIVE_ATTR_RESOLVER_GAPS.md` section 7.3;
/// UNVERIFIED in game). Pure read: writes, loads, and interns nothing.
fn read_only_off(cx: &mut EvalCx<'_>, resolver: ObjRef, context: ObjRef) -> Result<f32, AttrError> {
    let WorldParts { space, defs, .. } = cx.world.parts();
    let (space, defs): (&ObjectSpace, Option<&ow_defs::DefStore>) = (space, defs.as_deref());
    if not_resident(space, defs, resolver)? {
        return Err(NotYet::not_read(
            format!("{READ_ONLY_WHO}: resolver is not loaded (a load is a write)"),
            RECORD_GAPS,
        )
        .into());
    }
    let property = match scalar_field(space, defs, resolver, "PropertyName", RECORD_GAPS)? {
        (Value::Name(n), PropKind::Name) => *n,
        _ => {
            return Err(bad(format!(
                "{READ_ONLY_WHO}: PropertyName is not declared as a scalar name"
            )));
        }
    };
    let class = space.heap.get(context)?.class;
    let Some(prop) = space.classes.prop(class, property) else {
        is_a_complete(space, class, &[], READ_ONLY_WHO, RECORD_GAPS)?;
        return Ok(0.0);
    };
    let decl = space
        .classes
        .decl(prop)
        .ok_or_else(|| bad(format!("{READ_ONLY_WHO}: property {prop:?} has no declaration")))?;
    let numeric = matches!(
        decl.kind,
        PropKind::Float
            | PropKind::FloatAttribute
            | PropKind::Int
            | PropKind::IntAttribute
            | PropKind::Byte { .. }
            | PropKind::ByteAttribute { .. }
    );
    if !numeric {
        return Ok(0.0);
    }
    if decl.array_dim < 1 {
        return Err(bad(format!(
            "{READ_ONLY_WHO}: {} has array_dim {}",
            space.names.text(property),
            decl.array_dim
        )));
    }
    // Check residency only when a numeric property slot on `context` will actually be dereferenced.
    if not_resident(space, defs, context)? {
        return Err(NotYet::not_read(
            format!(
                "{READ_ONLY_WHO}: context {} is not loaded (a load is a write)",
                class_path(space, context)
            ),
            RECORD_GAPS,
        )
        .into());
    }
    let prop_name = space.names.text(property).into_owned();
    check_skipped_prop_off(space, defs, context, prop, &prop_name, RECORD_GAPS)?;
    let val = number(
        "a read-only object property",
        space.read(context, PropAddr::scalar(prop))?,
    )?;
    if !val.is_finite() {
        return Err(bad(format!(
            "{READ_ONLY_WHO}: {} holds a non-finite float ({val})",
            space.names.text(property)
        )));
    }
    Ok(val)
}

impl ValueResolver for ReadOnlyObjectProperty {
    fn availability(
        &self,
        space: &ObjectSpace,
        resolver: ObjRef,
        mode: ParityMode,
    ) -> Result<(), AttrError> {
        match mode {
            ParityMode::Reference => Err(read_only_reference_refusal(space, resolver)),
            _ => Ok(()),
        }
    }

    fn value(
        &self,
        _sys: &AttributeSystem,
        resolver: ObjRef,
        context: ObjRef,
        _previous: f32,
        cx: &mut EvalCx<'_>,
    ) -> Result<f32, AttrError> {
        if parity(cx) == ParityMode::Reference {
            return Err(read_only_reference_refusal(cx.world.parts().space, resolver));
        }
        read_only_off(cx, resolver, context)
    }

    fn storage(
        &self,
        _sys: &AttributeSystem,
        resolver: ObjRef,
        _context: ObjRef,
        cx: &mut EvalCx<'_>,
    ) -> Result<Option<Storage>, AttrError> {
        if parity(cx) == ParityMode::Reference {
            return Err(read_only_reference_refusal(cx.world.parts().space, resolver));
        }
        Ok(None)
    }
}
