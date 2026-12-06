//! Owner: lane W3-ATTREFFECTS. The property-level rules (NATIVE_ATTRIBUTES.md section 3): what an add, a remove and
//! a set-base do to the stored numbers of a stack or plain attribute, the change notification that follows
//! (section 4), the by-name `Object` natives (section 1) and the script VM's typed let (opcode 0x5F).
//!
//! Every rule here is read from native code and is **UNVERIFIED in the running game**.
//!
//! # The stored numbers
//!
//! A **stack attribute** is a triple of properties on its owner: the value (`X`, the property with the stack flag),
//! its base (`XBaseValue`) and its modifier stack (`XModifierStack`, an array of `Core.AttributeModifier`
//! references). The value is always the base combined with the whole stack ([`crate::stack::combine`]), recomputed
//! after every change here; nothing recomputes it lazily. Each modifier object's `Type` and `Value` are read at each
//! recompute, as the C++ recompute reads them (`interp.cpp:546-561`).
//!
//! A **plain attribute** (the plain flag, no stack) is one number edited in place: an add changes it permanently
//! ([`crate::stack::plain_apply`]), a remove is a successful no-op, a set-base writes it.
//!
//! Every operation computes its result first and writes after, so an error (a modifier object without `Type`, a
//! stale reference in a stack) leaves the owner as it was.

use std::rc::Rc;

use ow_core::NotYet;
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{NameId, ObjRef, PropAddr, PropId};
use ow_object::layout::{AttrCompanions, PropKind, PropertyDecl};
use ow_object::value::Value;

use crate::api::{
    AddModifierOutcome, AttrError, EvalCx, Refusal, RemoveModifierOutcome, Storage, modifier_id_of,
};
use crate::registry::AttributeSystem;
use crate::stack::{
    CombineForm, Combined, Modifier, ModifierType, NumKind, combine, plain_apply, store_as,
};
use crate::value_resolvers::noun;

/// The class of the modifier objects a stack holds and `ApplyAttributeEffects` creates (NATIVE_WEAPON_RULES.md
/// section 1, NATIVE_SKILLS.md section 4).
pub const ATTRIBUTE_MODIFIER_CLASS: &str = "Core.AttributeModifier";

fn bad(reason: String) -> AttrError {
    AttrError::BadData {
        reason: reason.into(),
    }
}

/// The text of name `n`, for messages.
fn name_text(space: &ObjectSpace, n: NameId) -> String {
    space.names.text(n).into_owned()
}

/// The declaration `p` names, or a layout error.
fn decl_of(space: &ObjectSpace, p: PropId) -> Result<&PropertyDecl, AttrError> {
    space
        .classes
        .decl(p)
        .ok_or_else(|| ow_object::layout::LayoutError::NotAProperty(p).into())
}

/// The numeric kind of an attribute property's stored number, from its declared kind. `None` for a kind that holds
/// no number (a plain-flagged bool, a struct).
fn num_kind(kind: &PropKind) -> Option<NumKind> {
    match kind {
        PropKind::Float | PropKind::FloatAttribute => Some(NumKind::Float),
        PropKind::Int | PropKind::IntAttribute => Some(NumKind::Int),
        PropKind::Byte { .. } | PropKind::ByteAttribute { .. } => Some(NumKind::Byte),
        _ => None,
    }
}

fn to_value(c: Combined) -> Value {
    match c {
        Combined::Float(x) => Value::Float(x),
        Combined::Int(i) => Value::Int(i),
        Combined::Byte(b) => Value::Byte(b),
    }
}

/// A stored number as a float, as the game's "read value" gives it (int and byte converted).
fn number(v: &Value, what: &str) -> Result<f32, AttrError> {
    match v {
        Value::Float(x) => Ok(*x),
        Value::Int(i) => Ok(Combined::Int(*i).to_f32()),
        Value::Byte(b) => Ok(f32::from(*b)),
        other => Err(bad(format!(
            "{what} holds a {}, not a number",
            other.kind_name()
        ))),
    }
}

fn read_number(
    space: &ObjectSpace,
    owner: ObjRef,
    p: PropId,
    what: &str,
) -> Result<f32, AttrError> {
    number(space.read(owner, PropAddr::scalar(p))?, what)
}

/// The property `name` (any case) on the class of `o`, own or inherited.
fn prop_named(space: &ObjectSpace, o: ObjRef, name: &str) -> Result<Option<PropId>, AttrError> {
    let class = space.heap.get(o)?.class;
    Ok(space.prop(class, name))
}

/// Ensures `p` is declared as a scalar property (`array_dim == 1`).
fn check_scalar_decl<'a>(
    space: &'a ObjectSpace,
    p: PropId,
    what: &str,
) -> Result<&'a PropertyDecl, AttrError> {
    let decl = decl_of(space, p)?;
    if decl.array_dim != 1 {
        return Err(bad(format!(
            "{what} ({}) has array_dim {}, expected scalar (1)",
            name_text(space, decl.name),
            decl.array_dim
        )));
    }
    Ok(decl)
}

/// The modifier object `m` as the stack sums see it: its `Type` and `Value`. `Ok(None)` for a type outside 0..=2,
/// which the recompute ignores (`interp.cpp`, "anything else ignored") and the plain add does nothing with. An object
/// without `Type` or `Value` is refused (the C++ logs and skips it; a modifier object of another class is a data bug).
fn read_modifier(space: &ObjectSpace, m: ObjRef) -> Result<Option<Modifier>, AttrError> {
    let missing = || {
        bad(format!(
            "attribute modifier {m:?} has no Type or Value property"
        ))
    };
    let type_prop = prop_named(space, m, "Type")?.ok_or_else(missing)?;
    let value_prop = prop_named(space, m, "Value")?.ok_or_else(missing)?;
    check_scalar_decl(space, type_prop, "attribute modifier Type")?;
    check_scalar_decl(space, value_prop, "attribute modifier Value")?;
    let raw = match space.read(m, PropAddr::scalar(type_prop))? {
        Value::Byte(b) => i64::from(*b),
        Value::Int(i) => i64::from(*i),
        other => {
            return Err(bad(format!(
                "attribute modifier {m:?} has a {} Type",
                other.kind_name()
            )));
        }
    };
    let value = match space.read(m, PropAddr::scalar(value_prop))? {
        Value::Float(x) => *x,
        other => {
            return Err(bad(format!(
                "attribute modifier {m:?} has a {} Value",
                other.kind_name()
            )));
        }
    };
    Ok(ModifierType::from_raw(raw).map(|kind| Modifier {
        kind,
        value,
        id: modifier_id_of(m),
    }))
}

/// The stack array's elements on `owner`.
fn stack_items(
    space: &ObjectSpace,
    owner: ObjRef,
    stack: PropId,
) -> Result<Rc<Vec<Value>>, AttrError> {
    match space.read(owner, PropAddr::scalar(stack))? {
        Value::Array(items) => Ok(items.clone()),
        other => Err(bad(format!(
            "modifier stack holds a {}, not an array",
            other.kind_name()
        ))),
    }
}

/// The value of a stack attribute with base `base` and stack `items`, in `kind` and `form`. A null element is
/// skipped, as the C++ recompute skips it. The noun store recomputes with it too (`value_resolvers::noun`).
pub(crate) fn stack_value(
    space: &ObjectSpace,
    base: f32,
    items: &[Value],
    form: CombineForm,
    kind: NumKind,
) -> Result<Value, AttrError> {
    let mut mods = Vec::with_capacity(items.len());
    for item in items {
        match item {
            Value::Object(Some(m)) => mods.extend(read_modifier(space, *m)?),
            Value::Object(None) => {}
            other => {
                return Err(bad(format!(
                    "modifier stack element is a {}, not an object",
                    other.kind_name()
                )));
            }
        }
    }
    Ok(to_value(combine(base, &mods, form, kind)))
}

/// Writes a new stack (when given) and the recomputed value; both are computed before anything is written.
fn write_stack(
    space: &mut ObjectSpace,
    owner: ObjRef,
    c: AttrCompanions,
    kind: NumKind,
    items: Option<Vec<Value>>,
    form: CombineForm,
) -> Result<(), AttrError> {
    let base = read_number(space, owner, c.base, "the base companion")?;
    let value = match &items {
        Some(new) => stack_value(space, base, new, form, kind)?,
        None => stack_value(
            space,
            base,
            &stack_items(space, owner, c.stack)?,
            form,
            kind,
        )?,
    };
    if let Some(new) = items {
        space.write(owner, PropAddr::scalar(c.stack), Value::array(new))?;
    }
    space.write(owner, PropAddr::scalar(c.value), value)?;
    Ok(())
}

/// Fires the change notification for `prop` on `owner` when it was not suppressed and the property carries the
/// notify flag (NATIVE_ATTRIBUTES.md section 4; checklist item 5 of section 3).
fn notify(
    owner: ObjRef,
    prop: PropId,
    suppress_notify: bool,
    cx: &mut EvalCx<'_>,
) -> Result<(), AttrError> {
    if suppress_notify {
        return Ok(());
    }
    let notifies = decl_of(cx.world.parts().space, prop)?.notifies();
    if notifies {
        cx.world.attribute_changed(owner, prop, cx.forms)?;
    }
    Ok(())
}

/// The property a storage notifies for: a stack attribute's value property, or the plain / non-numeric property.
fn notify_prop(s: Storage) -> Option<(ObjRef, PropId)> {
    match s {
        Storage::Stack {
            owner, companions, ..
        } => Some((owner, companions.value)),
        Storage::Plain { owner, prop, .. } | Storage::NonNumeric { owner, prop } => {
            Some((owner, prop))
        }
        // A noun is not a property: no notification (NATIVE_NOUN_ATTRIBUTES.md section 5).
        // Currency writes notify via `SetCurrencyOnHand` -> `NotifyCurrencyDelegates`.
        Storage::Noun { .. } | Storage::Currency { .. } => None,
    }
}

/// The notification after a success on `s`, where `s` has one.
fn notify_storage(s: Storage, suppress_notify: bool, cx: &mut EvalCx<'_>) -> Result<(), AttrError> {
    match notify_prop(s) {
        Some((owner, prop)) => notify(owner, prop, suppress_notify, cx),
        None => Ok(()),
    }
}

/// The property-level add (section 3) on `s`: a stack attribute refuses a modifier object already on it, else
/// appends it and recomputes; a plain attribute is edited in place (a type outside 0..=2 changes nothing and still
/// succeeds, UNVERIFIED). Notifies after every success, that one included (section 4 as read: the notification
/// follows a successful add, remove or set-base; whether a no-change success notifies in the game is UNVERIFIED,
/// decision 2026-11-15-13).
pub(crate) fn add_to(
    s: Storage,
    modifier: ObjRef,
    suppress_notify: bool,
    cx: &mut EvalCx<'_>,
) -> Result<AddModifierOutcome, AttrError> {
    if let Storage::Currency { info, form } = s {
        let m = read_modifier(cx.world.parts().space, modifier)?;
        let mut amount = cx.world.currency_on_hand(info, form)?;
        if let Some(m) = m {
            amount = match m.kind {
                ModifierType::Scale => ow_core::num::trunc_i32((amount as f32) * m.value),
                ModifierType::PreAdd | ModifierType::PostAdd => ow_core::num::trunc_i32((amount as f32) + m.value),
            };
        }
        cx.world.set_currency_on_hand(info, form, amount)?;
        cx.note_writes();
        return Ok(AddModifierOutcome::AppliedInPlace);
    }
    let forms = cx.forms;
    let mut pending = None;
    let outcome = {
        let space: &mut ObjectSpace = cx.world.parts().space;
        let m = read_modifier(space, modifier)?;
        match s {
            Storage::Stack {
                owner,
                companions,
                kind,
            } => {
                let items = stack_items(space, owner, companions.stack)?;
                let held = Value::Object(Some(modifier));
                if items.contains(&held) {
                    AddModifierOutcome::Duplicate
                } else {
                    let mut new = (*items).clone();
                    new.push(held);
                    write_stack(space, owner, companions, kind, Some(new), forms.combine)?;
                    AddModifierOutcome::Added
                }
            }
            Storage::Plain { owner, prop, kind } => {
                if let Some(m) = m {
                    let stored = read_number(space, owner, prop, "the plain attribute")?;
                    let edited = to_value(store_as(plain_apply(stored, &m), kind));
                    space.write(owner, PropAddr::scalar(prop), edited)?;
                }
                AddModifierOutcome::AppliedInPlace
            }
            Storage::NonNumeric { .. } => {
                // Non-numeric Property subclasses inherit an empty apply virtual: zero bytes modified,
                // returns true, and notifies if flagged (`NATIVE_ATTR_DAMAGE_TYPE_AND_STORAGE_GAPS.md` §3.1).
                AddModifierOutcome::AppliedInPlace
            }
            Storage::Noun {
                owner,
                state,
                index,
            } => {
                let (outcome, w) = noun::add(space, owner, state, index, modifier)?;
                pending = w;
                outcome
            }
            Storage::Currency { .. } => unreachable!("handled above"),
        }
    };
    // A noun write is planned and checked first, then signalled and made (NATIVE_NOUN_ATTRIBUTES.md section 10.5).
    if let Some(w) = pending {
        cx.note_writes();
        noun::commit(cx.world.parts().space, w)?;
    }
    if outcome.succeeded() {
        notify_storage(s, suppress_notify, cx)?;
    }
    Ok(outcome)
}

/// The property-level remove (section 3) on `s`: a stack attribute loses **every** copy of the modifier object and
/// is recomputed (not present: false); a plain attribute answers true and changes nothing. Notifies after every
/// success, the plain no-op included (UNVERIFIED, decision 2026-11-15-13).
pub(crate) fn remove_from(
    s: Storage,
    modifier: ObjRef,
    suppress_notify: bool,
    cx: &mut EvalCx<'_>,
) -> Result<RemoveModifierOutcome, AttrError> {
    let forms = cx.forms;
    let (owner, companions, kind) = match s {
        Storage::Stack {
            owner,
            companions,
            kind,
        } => (owner, companions, kind),
        Storage::Plain { .. } => {
            notify_storage(s, suppress_notify, cx)?;
            return Ok(RemoveModifierOutcome::PlainNoOp);
        }
        Storage::NonNumeric { .. } => {
            // Non-numeric remove skips all modification and skips `OnAttributeValueChanged`, returning true
            // (`NATIVE_ATTR_DAMAGE_TYPE_AND_STORAGE_GAPS.md` §3.1).
            return Ok(RemoveModifierOutcome::PlainNoOp);
        }
        Storage::Noun {
            owner,
            state,
            index,
        } => {
            let (outcome, w) = noun::remove(cx.world.parts().space, owner, state, index, modifier)?;
            if let Some(w) = w {
                cx.note_writes();
                noun::commit(cx.world.parts().space, w)?;
            }
            return Ok(outcome);
        }
        // CurrencyAttributeValueResolver.RemoveAttributeModifier is the constant-false no-op stub
        // (NATIVE_MISSION_VENDORS_AND_ATTR_RESOLVER_GAPS.md §4.2, UNVERIFIED in game).
        Storage::Currency { .. } => {
            return Ok(RemoveModifierOutcome::Refused(Refusal::NotWritable));
        }
    };
    let count = {
        let space: &mut ObjectSpace = cx.world.parts().space;
        let items = stack_items(space, owner, companions.stack)?;
        let held = Value::Object(Some(modifier));
        let kept: Vec<Value> = items.iter().filter(|v| **v != held).cloned().collect();
        let count = items.len() - kept.len();
        if count > 0 {
            write_stack(space, owner, companions, kind, Some(kept), forms.combine)?;
        }
        count
    };
    if count == 0 {
        return Ok(RemoveModifierOutcome::NotPresent);
    }
    notify(owner, companions.value, suppress_notify, cx)?;
    Ok(RemoveModifierOutcome::Removed { count })
}

/// The property-level set-base (section 3) on `s`: a stack attribute's base companion is written (converted to its
/// kind as a store converts, [`store_as`]) and the value recomputed from the stack; a plain attribute's number is
/// written. Notifies.
pub(crate) fn set_base_of(
    s: Storage,
    v: f32,
    suppress_notify: bool,
    cx: &mut EvalCx<'_>,
) -> Result<(), AttrError> {
    if let Storage::Currency { info, form } = s {
        cx.world.set_currency_on_hand(info, form, ow_core::num::trunc_i32(v))?;
        cx.note_writes();
        return Ok(());
    }
    let forms = cx.forms;
    let mut pending = None;
    {
        let space: &mut ObjectSpace = cx.world.parts().space;
        match s {
            Storage::Stack {
                owner,
                companions,
                kind,
            } => {
                let base_kind = num_kind(&decl_of(space, companions.base)?.kind)
                    .ok_or_else(|| bad("the base companion does not hold a number".to_string()))?;
                let base = to_value(store_as(v, base_kind));
                let items = stack_items(space, owner, companions.stack)?;
                let value =
                    stack_value(space, number(&base, "base")?, &items, forms.combine, kind)?;
                space.write(owner, PropAddr::scalar(companions.base), base)?;
                space.write(owner, PropAddr::scalar(companions.value), value)?;
            }
            Storage::Plain { owner, prop, kind } => {
                space.write(owner, PropAddr::scalar(prop), to_value(store_as(v, kind)))?;
            }
            Storage::NonNumeric { .. } => {
                // Non-numeric SetAttributeBaseValue skips all write branches, notifies if flagged, returns true.
            }
            Storage::Noun {
                owner,
                state,
                index,
            } => pending = Some(noun::set_base(space, owner, state, index, v)?),
            Storage::Currency { .. } => unreachable!("handled above"),
        }
    }
    if let Some(w) = pending {
        cx.note_writes();
        noun::commit(cx.world.parts().space, w)?;
    }
    notify_storage(s, suppress_notify, cx)
}

/// Where the attribute property `p` of `owner` keeps its number: a stack attribute (the stack flag, with its
/// companions), a plain attribute (the plain flag), a non-numeric attribute no-op (`Storage::NonNumeric`), or `None`
/// for a property that is neither (every operation then answers false). Used by the by-name natives; a value
/// resolver that names a property may use it too.
///
/// A stack-flagged property without companions is the record's "Modifier stack not found for attribute", a data
/// bug: [`AttrError::BadData`]. Non-numeric properties carrying attribute flags (such as the four plain-flagged
/// `Core.Object.Flag` struct properties, `NATIVE_ATTR_DAMAGE_TYPE_AND_STORAGE_GAPS.md` section 3.1) map to
/// [`Storage::NonNumeric`]: reads return `0.0` and writes are no-ops returning true.
pub fn storage_of(
    space: &ObjectSpace,
    owner: ObjRef,
    p: PropId,
) -> Result<Option<Storage>, AttrError> {
    let decl = decl_of(space, p)?;
    if decl.is_stack_attribute() {
        let companions = match decl.attr {
            Some(c) if c.value == p => c,
            _ => {
                return Err(bad(format!(
                    "Modifier stack not found for attribute {}",
                    name_text(space, decl.name)
                )));
            }
        };
        check_scalar_decl(space, p, "stack attribute")?;
        return match num_kind(&decl.kind) {
            Some(kind) => {
                check_scalar_decl(space, companions.base, "stack base companion")?;
                check_scalar_decl(space, companions.stack, "modifier stack companion")?;
                Ok(Some(Storage::Stack {
                    owner,
                    companions,
                    kind,
                }))
            }
            None => Ok(Some(Storage::NonNumeric {
                owner,
                prop: companions.value,
            })),
        };
    }
    if decl.is_plain_attribute() {
        check_scalar_decl(space, p, "plain attribute")?;
        return match num_kind(&decl.kind) {
            Some(kind) => Ok(Some(Storage::Plain {
                owner,
                prop: p,
                kind,
            })),
            None => Ok(Some(Storage::NonNumeric { owner, prop: p })),
        };
    }
    Ok(None)
}

/// The storage of `object`'s property `name`. The lookup walks the class chain, nearest declaration first: the
/// record read the helper on the object's own class and notes that the data needs inherited properties (its Open
/// item), so the inherited walk is UNVERIFIED.
fn storage_by_name(
    space: &ObjectSpace,
    object: ObjRef,
    name: NameId,
) -> Result<Option<Storage>, AttrError> {
    let class = space.heap.get(object)?.class;
    match space.classes.prop(class, name) {
        Some(p) => storage_of(space, object, p),
        None => Ok(None),
    }
}

/// [`AttributeSystem::add_modifier_by_name`]: the property-level add on `object`'s property, no definition, no
/// chains. A name that is not an attribute: `Refused(NotAnAttribute)`, the native's false.
pub(crate) fn add_modifier_by_name(
    sys: &AttributeSystem,
    object: ObjRef,
    modifier: ObjRef,
    attribute_name: NameId,
    suppress_notify: bool,
    cx: &mut EvalCx<'_>,
) -> Result<AddModifierOutcome, AttrError> {
    let _ = sys;
    match storage_by_name(cx.world.parts().space, object, attribute_name)? {
        Some(s) => add_to(s, modifier, suppress_notify, cx),
        None => Ok(AddModifierOutcome::Refused(Refusal::NotAnAttribute)),
    }
}

/// [`AttributeSystem::remove_modifier_by_name`].
pub(crate) fn remove_modifier_by_name(
    sys: &AttributeSystem,
    object: ObjRef,
    modifier: ObjRef,
    attribute_name: NameId,
    suppress_notify: bool,
    cx: &mut EvalCx<'_>,
) -> Result<RemoveModifierOutcome, AttrError> {
    let _ = sys;
    match storage_by_name(cx.world.parts().space, object, attribute_name)? {
        Some(s) => remove_from(s, modifier, suppress_notify, cx),
        None => Ok(RemoveModifierOutcome::Refused(Refusal::NotAnAttribute)),
    }
}

/// [`AttributeSystem::attribute_value_by_name`]: the stored number (a stack attribute's value property, a plain
/// attribute's own), 0.0 when the name is not an attribute.
pub(crate) fn attribute_value_by_name(
    sys: &AttributeSystem,
    object: ObjRef,
    attribute_name: NameId,
    cx: &mut EvalCx<'_>,
) -> Result<f32, AttrError> {
    let _ = sys;
    let space = cx.world.parts().space;
    match storage_by_name(space, object, attribute_name)? {
        Some(Storage::Stack {
            owner, companions, ..
        }) => read_number(space, owner, companions.value, "the attribute value"),
        Some(Storage::Plain { owner, prop, .. }) => {
            read_number(space, owner, prop, "the plain attribute")
        }
        Some(Storage::NonNumeric { .. }) => Ok(0.0),
        Some(Storage::Noun {
            owner,
            state,
            index,
        }) => noun::entry_number(space, owner, state, index, "Value"),
        Some(Storage::Currency { info, form }) => cx.world.currency_on_hand(info, form).map(|n| n as f32),
        None => Ok(0.0),
    }
}

/// [`crate::registry::let_base`]: refuses an `rhs` whose kind differs from the base companion's
/// (`AttrError::BadData`), converts nothing, keeps an integer exact. The value is recomputed from the new base and the
/// stack in `form`; nothing notifies. Both are computed before either is written.
pub(crate) fn let_base(
    space: &mut ObjectSpace,
    owner: ObjRef,
    companions: AttrCompanions,
    rhs: Value,
    form: CombineForm,
) -> Result<(), AttrError> {
    let value_decl = check_scalar_decl(space, companions.value, "let attribute value")?;
    let kind = match (value_decl.kind.is_attribute(), num_kind(&value_decl.kind)) {
        (true, Some(k)) => k,
        _ => {
            return Err(bad(format!(
                "let attribute: {} is not an attribute value property",
                name_text(space, value_decl.name)
            )));
        }
    };
    let base_decl = check_scalar_decl(space, companions.base, "let attribute base")?;
    check_scalar_decl(space, companions.stack, "let attribute modifier stack")?;
    let fits = matches!(
        (num_kind(&base_decl.kind), &rhs),
        (Some(NumKind::Float), Value::Float(_))
            | (Some(NumKind::Int), Value::Int(_))
            | (Some(NumKind::Byte), Value::Byte(_))
    );
    if !fits {
        return Err(bad(format!(
            "let attribute: a {} value for the {} base {}; the VM converts the right side first",
            rhs.kind_name(),
            base_decl.kind.kind_name(),
            name_text(space, base_decl.name)
        )));
    }
    let items = stack_items(space, owner, companions.stack)?;
    // interp.cpp:557 reads the base as float(base.number()): an int above 2^24 rounds here, not in the base.
    let value = stack_value(space, number(&rhs, "base")?, &items, form, kind)?;
    space.write(owner, PropAddr::scalar(companions.base), rhs)?;
    space.write(owner, PropAddr::scalar(companions.value), value)?;
    Ok(())
}

// ---------------------------------------------------------------------------------------------------------------
// The owner's notification override (NATIVE_ATTRIBUTES.md §4, NATIVE_ATTR_DAMAGE_TYPE_AND_STORAGE_GAPS.md §3.2)
// ---------------------------------------------------------------------------------------------------------------

const GAPS_RECORD: &str = "NATIVE_ATTR_DAMAGE_TYPE_AND_STORAGE_GAPS.md";

/// Resource pool manager fixed slot count (`Engine.ResourcePoolManager.ResourcePools[16]`).
const POOL_SLOTS: u8 = 16;

/// The five `WillowPlayerReplicationInfo` team-buff counter properties that trigger recomputing
/// `bClassModIsBuffingTeam`.
const PRI_TEAM_BUFF_PROPS: [&str; 5] = [
    "bClassModIsBuffingTeamHealth",
    "bClassModIsBuffingTeamShields",
    "bClassModIsBuffingTeamGuns",
    "bClassModIsBuffingTeamAmmo",
    "bClassModIsBuffingTeamActionSkill",
];

/// What [`owner_notification`] did.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Notified {
    /// `Engine.ResourcePool` (`CurrentValue`): clamped to `[MinValue, MaxValue]`, min test first
    /// (`before` and `after` equal when it was inside).
    PoolCurrentValue { before: f32, after: f32 },
    /// `WillowGame.Skill` (`Grade`): `bForceRefreshModifiersNextTick` is now set.
    SkillRefreshFlagged,
    /// `WillowGame.WillowWeapon` (`ClipSize`): `ReloadCnt` clamped downward to
    /// `min(ReloadCnt, min(GetRemainingAmmo(), ClipSize))` (`before` and `after` equal when already at or below the
    /// limit).
    WeaponClipSize { before: i32, after: i32 },
    /// `WillowGame.WillowInteractiveObject` (`MaxHealth`): when `abs(Health - float(LastMaxHealth)) <= 0.0001` or
    /// `float(MaxHealth) < Health`, `bNetDirty = true` and `Health = float(MaxHealth)`; `LastMaxHealth` is always
    /// updated to `MaxHealth`.
    InteractiveObjectMaxHealth {
        health_before: f32,
        health_after: f32,
        synced: bool,
    },
    /// `WillowGame.WillowPlayerReplicationInfo` (`bClassModIsBuffingTeam*`): `bClassModIsBuffingTeam` updated to the
    /// 32-bit integer sum of all five `bClassModIsBuffingTeam*` counters.
    PriTeamBuffCount { total: i32 },
    /// `WillowGame.WillowGameInfo` (`ShopTimerRate`): copied `ShopTimerRate` and `SecondsUntilShopsReset` onto
    /// `WillowGameReplicationInfo` and reset `SecondsUntilShopTimerResend = 10.0`.
    GameInfoShopTimerSynced {
        rate: f32,
        seconds_until_reset: f32,
    },
    /// `WillowGame.WillowInventoryManager` (`WeaponReadyMax`): host action required above `ow-attr` (`ow-vm` must
    /// dispatch UnrealScript `UnreadyExcessWeapons()` on the manager, or refuse `NotPorted` if unavailable).
    InventoryManagerUnreadyExcessWeapons,
    /// `WillowGame.WillowInventoryManager` (`InventorySlotMax_Misc`) with a player-controlled `WillowPawn` owner:
    /// host action required above `ow-attr` (evaluate achievement event type `12` with `inventory_slot_max_misc` and
    /// call `ClientUnlockAchievement` on `controller`, or refuse `NotPorted` without the achievement layer).
    InventoryManagerAchievementCheck {
        controller: ObjRef,
        inventory_slot_max_misc: i32,
    },
    /// `WillowGame.WillowPlayerPawn` (`UseInjuredDefinitionOverride`) with `Mesh != None`: host action required above
    /// `ow-attr` (set `DesiredSwitch = ChildSwitches[0]` when `use_injured_override` else `ChildSwitches[1]` on every
    /// `WillowAnimNodeBlendSwitch` named `"InjuredOverride"` in `mesh`'s animation tree, or refuse `NotPorted`
    /// without the animation layer).
    PlayerPawnInjuredOverride {
        mesh: ObjRef,
        use_injured_override: bool,
    },
    /// A non-matching property on one of the 8 overriding classes, a no-op guard on one of them (no
    /// `WillowGameReplicationInfo`, no player-controlled `WillowPawn` owner, or `Mesh == None`), or any of the other
    /// 2,328 `Object` / `Actor` classes that inherit `Object`'s empty no-op.
    NoEffect,
}

/// Whether a class in `o`'s class chain (its own included) is named `name`, any case (bounded at 256 hops).
fn class_chain_has(space: &ObjectSpace, o: ObjRef, name: &str) -> Result<bool, AttrError> {
    let mut cursor = Some(space.heap.get(o)?.class);
    for _ in 0..256 {
        let Some(c) = cursor else {
            break;
        };
        let Some(layout) = space.classes.get_layout(c) else {
            break;
        };
        if layout.path().name().eq_ignore_ascii_case(name) {
            return Ok(true);
        }
        cursor = layout.super_class();
    }
    Ok(false)
}

/// Refuses a slotless `Origin::Resource` stand-in whose class declares fields as `NotYet { NotPorted }`
/// (host residency boundary; native `OnAttributeValueChanged` performs zero lazy loads).
fn ensure_resident(space: &ObjectSpace, obj: ObjRef, what: &str) -> Result<(), AttrError> {
    let o = space.heap.get(obj)?;
    if matches!(o.origin, Origin::Resource { .. }) && o.slots.is_empty() {
        let fields = space.classes.get_layout(o.class).map_or(0, |l| l.slot_count());
        if fields > 0 {
            let class = space
                .classes
                .get_layout(o.class)
                .map_or_else(|| "?".to_string(), |l| l.path().as_str().to_string());
            let name = space.names.text(o.name);
            return Err(NotYet::not_ported(
                format!("{what} ({class} {name}) is not resident (slotless resource stand-in)"),
                GAPS_RECORD,
            )
            .into());
        }
    }
    Ok(())
}

/// Looks up a scalar (`array_dim == 1`) property `name` on `owner`.
fn scalar_prop<'a>(
    space: &'a ObjectSpace,
    owner: ObjRef,
    name: &str,
    owner_label: &str,
) -> Result<(PropId, &'a PropertyDecl), AttrError> {
    let p = prop_named(space, owner, name)?
        .ok_or_else(|| bad(format!("{owner_label} without {name}")))?;
    let decl = decl_of(space, p)?;
    if decl.array_dim != 1 {
        return Err(bad(format!(
            "{owner_label}.{name} has array_dim {}, expected scalar (1)",
            decl.array_dim
        )));
    }
    Ok((p, decl))
}

fn scalar_bool(
    space: &ObjectSpace,
    owner: ObjRef,
    name: &str,
    owner_label: &str,
) -> Result<(PropId, bool), AttrError> {
    let (p, decl) = scalar_prop(space, owner, name, owner_label)?;
    if !matches!(decl.kind, PropKind::Bool) {
        return Err(bad(format!(
            "{owner_label}.{name} is declared as {}, expected Bool",
            decl.kind.kind_name()
        )));
    }
    match space.read(owner, PropAddr::scalar(p))? {
        Value::Bool(b) => Ok((p, *b)),
        other => Err(bad(format!(
            "{owner_label}.{name} holds a {}, expected Bool",
            other.kind_name()
        ))),
    }
}

fn scalar_object(
    space: &ObjectSpace,
    owner: ObjRef,
    name: &str,
    owner_label: &str,
) -> Result<Option<ObjRef>, AttrError> {
    let (p, decl) = scalar_prop(space, owner, name, owner_label)?;
    if !matches!(decl.kind, PropKind::Object { .. } | PropKind::Class { .. }) {
        return Err(bad(format!(
            "{owner_label}.{name} is declared as {}, expected Object",
            decl.kind.kind_name()
        )));
    }
    match space.read(owner, PropAddr::scalar(p))? {
        Value::Object(o) => Ok(*o),
        other => Err(bad(format!(
            "{owner_label}.{name} holds a {}, expected Object",
            other.kind_name()
        ))),
    }
}

fn scalar_int(
    space: &ObjectSpace,
    owner: ObjRef,
    name: &str,
    owner_label: &str,
) -> Result<(PropId, i32), AttrError> {
    let (p, decl) = scalar_prop(space, owner, name, owner_label)?;
    if !matches!(decl.kind, PropKind::Int | PropKind::IntAttribute) {
        return Err(bad(format!(
            "{owner_label}.{name} is declared as {}, expected Int",
            decl.kind.kind_name()
        )));
    }
    match space.read(owner, PropAddr::scalar(p))? {
        Value::Int(i) => Ok((p, *i)),
        other => Err(bad(format!(
            "{owner_label}.{name} holds a {}, expected Int",
            other.kind_name()
        ))),
    }
}

fn scalar_byte(
    space: &ObjectSpace,
    owner: ObjRef,
    name: &str,
    owner_label: &str,
) -> Result<u8, AttrError> {
    let (p, decl) = scalar_prop(space, owner, name, owner_label)?;
    if !matches!(
        decl.kind,
        PropKind::Byte { .. } | PropKind::ByteAttribute { .. }
    ) {
        return Err(bad(format!(
            "{owner_label}.{name} is declared as {}, expected Byte",
            decl.kind.kind_name()
        )));
    }
    match space.read(owner, PropAddr::scalar(p))? {
        Value::Byte(b) => Ok(*b),
        other => Err(bad(format!(
            "{owner_label}.{name} holds a {}, expected Byte",
            other.kind_name()
        ))),
    }
}

fn scalar_number(
    space: &ObjectSpace,
    owner: ObjRef,
    name: &str,
    owner_label: &str,
) -> Result<(PropId, NumKind, f32, Value), AttrError> {
    let (p, decl) = scalar_prop(space, owner, name, owner_label)?;
    let kind = num_kind(&decl.kind).ok_or_else(|| {
        bad(format!(
            "{owner_label}.{name} is declared as {}, expected a number",
            decl.kind.kind_name()
        ))
    })?;
    let val = space.read(owner, PropAddr::scalar(p))?.clone();
    let f = number(&val, name)?;
    Ok((p, kind, f, val))
}

/// Reads a scalar numeric property as an `i32` (truncating floats toward zero, keeping ints/bytes exact).
fn scalar_int_trunc(
    space: &ObjectSpace,
    owner: ObjRef,
    name: &str,
    owner_label: &str,
) -> Result<(PropId, NumKind, i32), AttrError> {
    let (p, decl) = scalar_prop(space, owner, name, owner_label)?;
    let kind = num_kind(&decl.kind).ok_or_else(|| {
        bad(format!(
            "{owner_label}.{name} is declared as {}, expected a number",
            decl.kind.kind_name()
        ))
    })?;
    let i = match space.read(owner, PropAddr::scalar(p))? {
        Value::Int(i) => *i,
        Value::Byte(b) => i32::from(*b),
        Value::Float(x) => {
            if !x.is_finite() || !(-2_147_483_648.0..2_147_483_648.0).contains(x) {
                return Err(bad(format!(
                    "{owner_label}.{name} holds non-finite or out-of-range float {x}, expected finite i32-range number"
                )));
            }
            *x as i32
        }
        other => {
            return Err(bad(format!(
                "{owner_label}.{name} holds a {}, expected a number",
                other.kind_name()
            )));
        }
    };
    Ok((p, kind, i))
}

fn struct_scalar_field<'a>(
    space: &'a ObjectSpace,
    v: &'a Value,
    field_name: &str,
    what: &str,
) -> Result<(&'a PropertyDecl, &'a Value), AttrError> {
    let s = v.as_struct().ok_or_else(|| {
        bad(format!(
            "{what} holds a {}, expected a struct",
            v.kind_name()
        ))
    })?;
    let layout = space
        .classes
        .struct_layout(s.ty)
        .ok_or_else(|| bad(format!("{what}: struct {:?} has no layout", s.ty)))?;
    let (entry, decl) = space
        .names
        .find(field_name)
        .and_then(|n| layout.field(n))
        .ok_or_else(|| {
            bad(format!(
                "{what}: struct {} has no field {field_name}",
                layout.path().as_str()
            ))
        })?;
    if decl.array_dim != 1 {
        return Err(bad(format!(
            "{what}: struct {}.{} has array_dim {}, expected scalar (1)",
            layout.path().as_str(),
            field_name,
            decl.array_dim
        )));
    }
    let val = usize::try_from(entry)
        .ok()
        .and_then(|i| s.fields.get(i))
        .ok_or_else(|| {
            bad(format!(
                "{what}: struct {} value lacks field {field_name}",
                layout.path().as_str()
            ))
        })?;
    Ok((decl, val))
}

/// `WillowWeapon.GetRemainingAmmo()` helper called by `WillowWeapon.OnAttributeValueChanged('ClipSize')`
/// (`NATIVE_ATTR_DAMAGE_TYPE_AND_STORAGE_GAPS.md` section 3.2 note 1; UNVERIFIED in game).
fn weapon_remaining_ammo(
    space: &ObjectSpace,
    weapon: ObjRef,
    clip_size: i32,
) -> Result<i32, AttrError> {
    if let Some(inv_mgr) = scalar_object(space, weapon, "InvManager", "a WillowWeapon")? {
        ensure_resident(space, inv_mgr, "WillowWeapon.InvManager")?;
        let (_, infinite) = scalar_bool(space, inv_mgr, "bInfiniteAmmo", "WillowWeapon.InvManager")?;
        if infinite {
            return Ok(clip_size);
        }
    }
    let (ammo_prop, ammo_decl) = scalar_prop(space, weapon, "AmmoPool", "a WillowWeapon")?;
    if !matches!(ammo_decl.kind, PropKind::Struct(_)) {
        return Err(bad(format!(
            "a WillowWeapon.AmmoPool is declared as {}, expected Struct",
            ammo_decl.kind.kind_name()
        )));
    }
    let ammo_ref = space.read(weapon, PropAddr::scalar(ammo_prop))?;
    let (mgr_decl, mgr_val) =
        struct_scalar_field(space, ammo_ref, "PoolManager", "WillowWeapon.AmmoPool")?;
    if !matches!(mgr_decl.kind, PropKind::Object { .. }) {
        return Err(bad(format!(
            "WillowWeapon.AmmoPool.PoolManager is declared as {}, expected Object",
            mgr_decl.kind.kind_name()
        )));
    }
    let pool_mgr = match mgr_val {
        Value::Object(o) => *o,
        other => {
            return Err(bad(format!(
                "WillowWeapon.AmmoPool.PoolManager holds a {}, expected Object",
                other.kind_name()
            )));
        }
    };
    let (idx_decl, idx_val) =
        struct_scalar_field(space, ammo_ref, "PoolIndexInManager", "WillowWeapon.AmmoPool")?;
    if !matches!(idx_decl.kind, PropKind::Byte { .. }) {
        return Err(bad(format!(
            "WillowWeapon.AmmoPool.PoolIndexInManager is declared as {}, expected Byte",
            idx_decl.kind.kind_name()
        )));
    }
    let pool_idx = match idx_val {
        Value::Byte(b) => *b,
        other => {
            return Err(bad(format!(
                "WillowWeapon.AmmoPool.PoolIndexInManager holds a {}, expected Byte",
                other.kind_name()
            )));
        }
    };
    let (guid_decl, guid_val) =
        struct_scalar_field(space, ammo_ref, "PoolGUID", "WillowWeapon.AmmoPool")?;
    if !matches!(guid_decl.kind, PropKind::Byte { .. }) {
        return Err(bad(format!(
            "WillowWeapon.AmmoPool.PoolGUID is declared as {}, expected Byte",
            guid_decl.kind.kind_name()
        )));
    }
    let ref_guid = match guid_val {
        Value::Byte(b) => *b,
        other => {
            return Err(bad(format!(
                "WillowWeapon.AmmoPool.PoolGUID holds a {}, expected Byte",
                other.kind_name()
            )));
        }
    };
    if let Some(mgr) = pool_mgr
        && pool_idx < POOL_SLOTS
    {
        ensure_resident(space, mgr, "WillowWeapon.AmmoPool.PoolManager")?;
        let pools_prop = prop_named(space, mgr, "ResourcePools")?
            .ok_or_else(|| bad("a ResourcePoolManager without ResourcePools".to_string()))?;
        let pools_decl = decl_of(space, pools_prop)?;
        if !matches!(pools_decl.kind, PropKind::Object { .. })
            || pools_decl.array_dim != i32::from(POOL_SLOTS)
        {
            return Err(bad(format!(
                "ResourcePoolManager.ResourcePools is declared as {}[{}], expected Object[{POOL_SLOTS}]",
                pools_decl.kind.kind_name(),
                pools_decl.array_dim
            )));
        }
        let slot_val = space.read(
            mgr,
            PropAddr {
                prop: pools_prop,
                index: u32::from(pool_idx),
            },
        )?;
        let slot_pool = match slot_val {
            Value::Object(o) => *o,
            other => {
                return Err(bad(format!(
                    "ResourcePoolManager.ResourcePools[{pool_idx}] holds a {}, expected Object",
                    other.kind_name()
                )));
            }
        };
        if let Some(pool) = slot_pool {
            ensure_resident(space, pool, "WillowWeapon.AmmoPool")?;
            if scalar_byte(space, pool, "PoolGUID", "a ResourcePool")? == ref_guid {
                let (_, _, current) =
                    scalar_int_trunc(space, pool, "CurrentValue", "a ResourcePool")?;
                return Ok(current);
            }
        }
    }
    let (_, overheat) = scalar_bool(space, weapon, "bUseOverheatBehavior", "a WillowWeapon")?;
    if overheat {
        let (_, _, v) = scalar_int_trunc(space, weapon, "OverheatAmmo", "a WillowWeapon")?;
        Ok(v)
    } else {
        let (_, _, v) = scalar_int_trunc(space, weapon, "StoredAmmo", "a WillowWeapon")?;
        Ok(v)
    }
}

/// All 8 `OnAttributeValueChanged` virtual overrides in `Borderlands2.exe` (exhaustive across all 2,355 `Object` and
/// `Actor` class vtables, `NATIVE_ATTR_DAMAGE_TYPE_AND_STORAGE_GAPS.md` section 3.2; UNVERIFIED in the running game),
/// for an [`crate::api::AttrWorld::attribute_changed`] implementation to call: the rule lives here, below the VM
/// (architecture R2), and the world decides how to execute cross-layer actions (script events, achievements,
/// animation-tree switches).
///
/// 1. `ResourcePool` (and its 4 native subclasses), `CurrentValue`: clamps to `[MinValue, MaxValue]`, min test first.
/// 2. `Skill`, `Grade`: sets `bForceRefreshModifiersNextTick = true`.
/// 3. `WillowWeapon` (and subclasses), `ClipSize`: clamps `ReloadCnt = min(ReloadCnt, min(GetRemainingAmmo(), ClipSize))`.
/// 4. `WillowInteractiveObject` (and subclasses), `MaxHealth`: if `abs(Health - float(LastMaxHealth)) <= 0.0001` or
///    `float(MaxHealth) < Health`, sets `bNetDirty = true` and `Health = float(MaxHealth)`; unconditionally sets
///    `LastMaxHealth = MaxHealth`.
/// 5. `WillowPlayerReplicationInfo`, any of the 5 `bClassModIsBuffingTeam*` counters: sets `bClassModIsBuffingTeam` to
///    their 32-bit integer sum.
/// 6. `WillowGameInfo` (`WillowCoopGameInfo`), `ShopTimerRate`: if `GameReplicationInfo` is a
///    `WillowGameReplicationInfo`, copies `ShopTimerRate` and `SecondsUntilShopsReset` onto it and resets
///    `SecondsUntilShopTimerResend = 10.0`.
/// 7. `WillowInventoryManager`, `WeaponReadyMax` (host action `InventoryManagerUnreadyExcessWeapons`) or
///    `InventorySlotMax_Misc` (no-op unless `Owner` is a `WillowPawn` with a `WillowPlayerController`, else
///    `InventoryManagerAchievementCheck`).
/// 8. `WillowPlayerPawn`, `UseInjuredDefinitionOverride`: no-op when `Mesh == None`, else host action
///    `PlayerPawnInjuredOverride`.
/// - Every other class (all remaining 2,328 `Object` / `Actor` vtables) inherits `Object`'s empty no-op:
///   [`Notified::NoEffect`].
///
/// Classes are matched by class name, not package, so the package each lives in need not be assumed. Every branch
/// validates and computes before writing, so an error writes nothing; writes made here do not notify again.
pub fn owner_notification(
    space: &mut ObjectSpace,
    owner: ObjRef,
    value_prop: PropId,
) -> Result<Notified, AttrError> {
    let changed = decl_of(space, value_prop)?.name;
    let changed = space.names.text(changed).into_owned();
    if class_chain_has(space, owner, "ResourcePool")? {
        if !changed.eq_ignore_ascii_case("CurrentValue") {
            return Ok(Notified::NoEffect);
        }
        ensure_resident(space, owner, "a ResourcePool")?;
        let (current, kind, before, _) =
            scalar_number(space, owner, "CurrentValue", "a ResourcePool")?;
        let (_, _, low, _) = scalar_number(space, owner, "MinValue", "a ResourcePool")?;
        let (_, _, high, _) = scalar_number(space, owner, "MaxValue", "a ResourcePool")?;
        let after = if before < low {
            low
        } else if before >= high {
            high
        } else {
            before
        };
        if after.to_bits() != before.to_bits() {
            space.write(
                owner,
                PropAddr::scalar(current),
                to_value(store_as(after, kind)),
            )?;
        }
        return Ok(Notified::PoolCurrentValue { before, after });
    }
    if class_chain_has(space, owner, "Skill")? {
        if !changed.eq_ignore_ascii_case("Grade") {
            return Ok(Notified::NoEffect);
        }
        ensure_resident(space, owner, "a Skill")?;
        let (flag, _) = scalar_bool(space, owner, "bForceRefreshModifiersNextTick", "a Skill")?;
        space.write(owner, PropAddr::scalar(flag), Value::Bool(true))?;
        return Ok(Notified::SkillRefreshFlagged);
    }
    if class_chain_has(space, owner, "WillowWeapon")? {
        if !changed.eq_ignore_ascii_case("ClipSize") {
            return Ok(Notified::NoEffect);
        }
        ensure_resident(space, owner, "a WillowWeapon")?;
        let (_, _, clip_size) = scalar_int_trunc(space, owner, "ClipSize", "a WillowWeapon")?;
        let (reload_prop, reload_kind, before) =
            scalar_int_trunc(space, owner, "ReloadCnt", "a WillowWeapon")?;
        let avail = weapon_remaining_ammo(space, owner, clip_size)?;
        let limit = clip_size.min(avail);
        let after = before.min(limit);
        if after != before {
            let new_val = match reload_kind {
                NumKind::Int => Value::Int(after),
                NumKind::Float => Value::Float(after as f32),
                NumKind::Byte => to_value(store_as(after as f32, NumKind::Byte)),
            };
            space.write(owner, PropAddr::scalar(reload_prop), new_val)?;
        }
        return Ok(Notified::WeaponClipSize { before, after });
    }
    if class_chain_has(space, owner, "WillowInteractiveObject")? {
        if !changed.eq_ignore_ascii_case("MaxHealth") {
            return Ok(Notified::NoEffect);
        }
        ensure_resident(space, owner, "a WillowInteractiveObject")?;
        let (health_prop, health_kind, health_before, _) =
            scalar_number(space, owner, "Health", "a WillowInteractiveObject")?;
        let (_, _, max_health_f, max_health_val) =
            scalar_number(space, owner, "MaxHealth", "a WillowInteractiveObject")?;
        let (last_max_prop, last_max_kind, last_max_f, _) =
            scalar_number(space, owner, "LastMaxHealth", "a WillowInteractiveObject")?;
        let (dirty_prop, _) = scalar_bool(space, owner, "bNetDirty", "a WillowInteractiveObject")?;
        let synced = (health_before - last_max_f).abs() <= 0.0001_f32
            || max_health_f < health_before;
        let new_health = to_value(store_as(max_health_f, health_kind));
        let health_after = if synced {
            number(&new_health, "Health")?
        } else {
            health_before
        };
        let new_last_max = match (&max_health_val, last_max_kind) {
            (Value::Int(i), NumKind::Int) => Value::Int(*i),
            (Value::Byte(b), NumKind::Byte) => Value::Byte(*b),
            _ => to_value(store_as(max_health_f, last_max_kind)),
        };
        if synced {
            space.write(owner, PropAddr::scalar(dirty_prop), Value::Bool(true))?;
            space.write(owner, PropAddr::scalar(health_prop), new_health)?;
        }
        space.write(owner, PropAddr::scalar(last_max_prop), new_last_max)?;
        return Ok(Notified::InteractiveObjectMaxHealth {
            health_before,
            health_after,
            synced,
        });
    }
    if class_chain_has(space, owner, "WillowPlayerReplicationInfo")? {
        if !PRI_TEAM_BUFF_PROPS
            .iter()
            .any(|p| changed.eq_ignore_ascii_case(p))
        {
            return Ok(Notified::NoEffect);
        }
        ensure_resident(space, owner, "a WillowPlayerReplicationInfo")?;
        let mut total: i32 = 0;
        for name in PRI_TEAM_BUFF_PROPS {
            let (_, v) = scalar_int(space, owner, name, "a WillowPlayerReplicationInfo")?;
            total = total.wrapping_add(v);
        }
        let (target_prop, _) = scalar_int(
            space,
            owner,
            "bClassModIsBuffingTeam",
            "a WillowPlayerReplicationInfo",
        )?;
        space.write(owner, PropAddr::scalar(target_prop), Value::Int(total))?;
        return Ok(Notified::PriTeamBuffCount { total });
    }
    if class_chain_has(space, owner, "WillowGameInfo")? {
        if !changed.eq_ignore_ascii_case("ShopTimerRate") {
            return Ok(Notified::NoEffect);
        }
        ensure_resident(space, owner, "a WillowGameInfo")?;
        let Some(gri) = scalar_object(space, owner, "GameReplicationInfo", "a WillowGameInfo")?
        else {
            return Ok(Notified::NoEffect);
        };
        if !class_chain_has(space, gri, "WillowGameReplicationInfo")? {
            return Ok(Notified::NoEffect);
        }
        ensure_resident(space, gri, "WillowGameInfo.GameReplicationInfo")?;
        let (_, _, rate, _) = scalar_number(space, owner, "ShopTimerRate", "a WillowGameInfo")?;
        let (_, _, reset, _) =
            scalar_number(space, owner, "SecondsUntilShopsReset", "a WillowGameInfo")?;
        let (resend_prop, resend_kind, _, _) = scalar_number(
            space,
            owner,
            "SecondsUntilShopTimerResend",
            "a WillowGameInfo",
        )?;
        let (gri_rate_prop, gri_rate_kind, _, _) =
            scalar_number(space, gri, "ShopTimerRate", "a WillowGameReplicationInfo")?;
        let (gri_reset_prop, gri_reset_kind, _, _) = scalar_number(
            space,
            gri,
            "SecondsUntilShopsReset",
            "a WillowGameReplicationInfo",
        )?;
        space.write(
            gri,
            PropAddr::scalar(gri_rate_prop),
            to_value(store_as(rate, gri_rate_kind)),
        )?;
        space.write(
            gri,
            PropAddr::scalar(gri_reset_prop),
            to_value(store_as(reset, gri_reset_kind)),
        )?;
        space.write(
            owner,
            PropAddr::scalar(resend_prop),
            to_value(store_as(10.0, resend_kind)),
        )?;
        return Ok(Notified::GameInfoShopTimerSynced {
            rate,
            seconds_until_reset: reset,
        });
    }
    if class_chain_has(space, owner, "WillowInventoryManager")? {
        if changed.eq_ignore_ascii_case("WeaponReadyMax") {
            ensure_resident(space, owner, "a WillowInventoryManager")?;
            return Ok(Notified::InventoryManagerUnreadyExcessWeapons);
        }
        if changed.eq_ignore_ascii_case("InventorySlotMax_Misc") {
            ensure_resident(space, owner, "a WillowInventoryManager")?;
            let Some(pawn) = scalar_object(space, owner, "Owner", "a WillowInventoryManager")?
            else {
                return Ok(Notified::NoEffect);
            };
            if !class_chain_has(space, pawn, "WillowPawn")? {
                return Ok(Notified::NoEffect);
            }
            ensure_resident(space, pawn, "WillowInventoryManager.Owner")?;
            let Some(controller) = scalar_object(space, pawn, "Controller", "a WillowPawn")? else {
                return Ok(Notified::NoEffect);
            };
            if !class_chain_has(space, controller, "WillowPlayerController")? {
                return Ok(Notified::NoEffect);
            }
            let (_, inventory_slot_max_misc) = scalar_int(
                space,
                owner,
                "InventorySlotMax_Misc",
                "a WillowInventoryManager",
            )?;
            return Ok(Notified::InventoryManagerAchievementCheck {
                controller,
                inventory_slot_max_misc,
            });
        }
        return Ok(Notified::NoEffect);
    }
    if class_chain_has(space, owner, "WillowPlayerPawn")? {
        if !changed.eq_ignore_ascii_case("UseInjuredDefinitionOverride") {
            return Ok(Notified::NoEffect);
        }
        ensure_resident(space, owner, "a WillowPlayerPawn")?;
        let Some(mesh) = scalar_object(space, owner, "Mesh", "a WillowPlayerPawn")? else {
            return Ok(Notified::NoEffect);
        };
        let (_, val) = scalar_int(
            space,
            owner,
            "UseInjuredDefinitionOverride",
            "a WillowPlayerPawn",
        )?;
        return Ok(Notified::PlayerPawnInjuredOverride {
            mesh,
            use_injured_override: val >= 1,
        });
    }
    Ok(Notified::NoEffect)
}

#[cfg(test)]
mod tests {
    use ow_object::layout::AttrCompanions;
    use ow_object::value::Value;

    use super::*;
    use crate::effects::fixture::{World, system, world};

    const PRE: u8 = 1;
    const POST: u8 = 2;

    fn companions(w: &World, o: ObjRef, prop: &str) -> AttrCompanions {
        let class = w.space.heap.get(o).unwrap().class;
        let p = w.space.prop(class, prop).unwrap();
        w.space.classes.decl(p).unwrap().attr.unwrap()
    }

    #[test]
    fn the_by_name_natives_reach_the_property_without_a_definition() {
        let (mut w, c) = world();
        let gun = w.obj(c.weapon, "Gun");
        w.base(gun, "InstantHitDamage", Value::Float(10.0));
        let m = w.modifier(&c, PRE, 2.0);
        let name = |w: &mut World, s: &str| w.space.names.intern(s);
        let (damage, spread, nope) = (
            name(&mut w, "InstantHitDamage"),
            name(&mut w, "Spread"),
            name(&mut w, "NoSuchProperty"),
        );
        let sys = system();
        let mut cx = EvalCx::new(&mut w);
        let added = sys
            .add_modifier_by_name(gun, m, damage, false, &mut cx)
            .unwrap();
        assert_eq!(added, AddModifierOutcome::Added);
        assert_eq!(sys.attribute_value_by_name(gun, damage, &mut cx), Ok(12.0));
        let again = sys
            .add_modifier_by_name(gun, m, damage, false, &mut cx)
            .unwrap();
        assert_eq!(again, AddModifierOutcome::Duplicate);
        let removed = sys
            .remove_modifier_by_name(gun, m, damage, false, &mut cx)
            .unwrap();
        assert_eq!(removed, RemoveModifierOutcome::Removed { count: 1 });
        assert_eq!(sys.attribute_value_by_name(gun, damage, &mut cx), Ok(10.0));
        // Not an attribute, or no property of that name: false, and a read of 0.
        for n in [spread, nope] {
            let refused = AddModifierOutcome::Refused(Refusal::NotAnAttribute);
            assert_eq!(
                sys.add_modifier_by_name(gun, m, n, false, &mut cx),
                Ok(refused)
            );
            let refused = RemoveModifierOutcome::Refused(Refusal::NotAnAttribute);
            assert_eq!(
                sys.remove_modifier_by_name(gun, m, n, false, &mut cx),
                Ok(refused)
            );
            assert_eq!(sys.attribute_value_by_name(gun, n, &mut cx), Ok(0.0));
        }
    }

    /// The base companion carries the plain flag, so by name it is a plain attribute: an add edits it in place and
    /// does not recompute the value (section 3 read literally; UNVERIFIED that any caller does this).
    #[test]
    fn by_name_the_base_companion_is_a_plain_attribute() {
        let (mut w, c) = world();
        let gun = w.obj(c.weapon, "Gun");
        w.base(gun, "InstantHitDamage", Value::Float(10.0));
        let m = w.modifier(&c, POST, 1.0);
        let base = w.space.names.intern("InstantHitDamageBaseValue");
        let sys = system();
        let mut cx = EvalCx::new(&mut w);
        let added = sys
            .add_modifier_by_name(gun, m, base, false, &mut cx)
            .unwrap();
        assert_eq!(added, AddModifierOutcome::AppliedInPlace);
        assert_eq!(sys.attribute_value_by_name(gun, base, &mut cx), Ok(11.0));
        assert_eq!(w.get(gun, "InstantHitDamage"), Value::Float(10.0));
    }

    /// `NATIVE_ATTR_DAMAGE_TYPE_AND_STORAGE_GAPS.md` §3.1 (STG1, STG2): non-numeric properties carrying attribute
    /// flags read as `0.0` and succeed as write-free no-ops on add/remove/set-base; stack-flagged non-numeric
    /// properties without companions return `BadData`.
    #[test]
    fn non_numeric_attribute_flags_read_zero_and_succeed_without_writes() {
        let (mut w, c) = world();
        let gun = w.obj(c.weapon, "Gun");
        w.set(gun, "Flagged", Value::Bool(true));
        let m = w.modifier(&c, PRE, 1.0);
        let flagged = w.space.names.intern("Flagged");
        let sys = system();
        let mut cx = EvalCx::new(&mut w);
        assert_eq!(sys.attribute_value_by_name(gun, flagged, &mut cx), Ok(0.0));
        let writes = cx.world.parts().space.heap.committed_writes();
        assert_eq!(
            sys.add_modifier_by_name(gun, m, flagged, false, &mut cx),
            Ok(AddModifierOutcome::AppliedInPlace)
        );
        assert_eq!(
            sys.remove_modifier_by_name(gun, m, flagged, false, &mut cx),
            Ok(RemoveModifierOutcome::PlainNoOp)
        );
        let p = cx.world.parts().space.prop(c.weapon, "Flagged").unwrap();
        let s = storage_of(cx.world.parts().space, gun, p).unwrap().unwrap();
        set_base_of(s, 42.0, false, &mut cx).unwrap();
        assert_eq!(cx.world.parts().space.heap.committed_writes(), writes);
        assert_eq!(w.get(gun, "Flagged"), Value::Bool(true));

        // Plain-flagged StructProperty (like `Core.Object.Flag`) with NOTIFY flag: add and set-base notify, remove
        // does not notify, read is 0.0, zero struct bytes written.
        let flag_st = w
            .space
            .classes
            .define_struct(
                "Core.Object.Flag",
                None,
                vec![PropertyDecl::new(
                    w.space.names.intern("Value"),
                    PropKind::Int,
                )],
            )
            .unwrap();
        let n_flag = w.space.names.intern("LookAtPlayer");
        let n_stack_bad = w.space.names.intern("StackFlagNoCompanions");
        let mind_cls = w
            .space
            .classes
            .define(
                "Test.FlagHolder",
                Some(c.object),
                vec![
                    PropertyDecl::new(n_flag, PropKind::Struct(flag_st))
                        .with_flags(PropertyDecl::PLAIN_ATTRIBUTE | PropertyDecl::NOTIFY),
                    PropertyDecl::new(n_stack_bad, PropKind::Bool)
                        .with_flags(PropertyDecl::STACK_ATTRIBUTE),
                ],
            )
            .unwrap();
        let holder = w.obj(mind_cls, "Holder");
        let mut cx = EvalCx::new(&mut w);
        assert_eq!(sys.attribute_value_by_name(holder, n_flag, &mut cx), Ok(0.0));
        let writes = cx.world.parts().space.heap.committed_writes();
        assert_eq!(
            sys.add_modifier_by_name(holder, m, n_flag, false, &mut cx),
            Ok(AddModifierOutcome::AppliedInPlace)
        );
        assert_eq!(
            sys.remove_modifier_by_name(holder, m, n_flag, false, &mut cx),
            Ok(RemoveModifierOutcome::PlainNoOp)
        );
        let p_flag = cx.world.parts().space.prop(mind_cls, "LookAtPlayer").unwrap();
        let s_flag = storage_of(cx.world.parts().space, holder, p_flag)
            .unwrap()
            .unwrap();
        set_base_of(s_flag, 3.0, false, &mut cx).unwrap();
        assert_eq!(cx.world.parts().space.heap.committed_writes(), writes);
        // Stack-flagged non-numeric without companions: BadData ("Modifier stack not found").
        let err = sys
            .add_modifier_by_name(holder, m, n_stack_bad, false, &mut cx)
            .unwrap_err();
        assert!(matches!(err, AttrError::BadData { .. }), "{err:?}");
        // Plain non-numeric add + set-base notified twice, remove skipped notification.
        assert_eq!(w.notified.len(), 2);
        assert!(w.notified.iter().all(|(_, _, n)| *n == Notified::NoEffect));
    }

    #[test]
    fn let_base_keeps_an_int_exact_and_recomputes_without_notifying() {
        let (mut w, c) = world();
        let gun = w.obj(c.weapon, "Gun");
        let clip = companions(&w, gun, "ClipSize");
        let rhs = Value::Int(16_777_217);
        let_base(&mut w.space, gun, clip, rhs, CombineForm::Vm5F).unwrap();
        assert_eq!(w.get(gun, "ClipSizeBaseValue"), Value::Int(16_777_217));
        // The recompute reads the base as a float: 2^24 + 1 rounds to 2^24 there, not in the base.
        assert_eq!(w.get(gun, "ClipSize"), Value::Int(16_777_216));
        // ClipSize carries the notify flag; the typed let does not notify.
        assert!(w.notified.is_empty());

        let damage = companions(&w, gun, "InstantHitDamage");
        let m = w.modifier(&c, PRE, 2.0);
        w.set(
            gun,
            "InstantHitDamageModifierStack",
            Value::array(vec![Value::Object(Some(m))]),
        );
        let_base(
            &mut w.space,
            gun,
            damage,
            Value::Float(5.0),
            CombineForm::WeaponGen,
        )
        .unwrap();
        assert_eq!(w.get(gun, "InstantHitDamageBaseValue"), Value::Float(5.0));
        assert_eq!(w.get(gun, "InstantHitDamage"), Value::Float(7.0));
    }

    #[test]
    fn let_base_refuses_another_kind_and_writes_nothing() {
        let (mut w, c) = world();
        let gun = w.obj(c.weapon, "Gun");
        w.base(gun, "ClipSize", Value::Int(12));
        let clip = companions(&w, gun, "ClipSize");
        for rhs in [Value::Float(3.0), Value::Byte(3), Value::Bool(true)] {
            let e = let_base(&mut w.space, gun, clip, rhs, CombineForm::Vm5F).unwrap_err();
            assert!(matches!(e, AttrError::BadData { .. }), "{e:?}");
        }
        assert_eq!(w.get(gun, "ClipSizeBaseValue"), Value::Int(12));
        assert_eq!(w.get(gun, "ClipSize"), Value::Int(12));
        // Companions whose value side is not an attribute value property.
        let spread = w.space.prop(c.weapon, "Spread").unwrap();
        let wrong = AttrCompanions {
            value: spread,
            ..clip
        };
        let e = let_base(&mut w.space, gun, wrong, Value::Int(1), CombineForm::Vm5F).unwrap_err();
        assert!(matches!(e, AttrError::BadData { .. }));
    }

    #[test]
    fn non_overriding_classes_and_other_properties_return_no_effect() {
        let (mut w, c) = world();
        // `Test.Weapon` is not one of the 8 overriding classes -> `NoEffect`.
        let gun = w.obj(c.weapon, "Gun");
        let clip = w.space.prop(c.weapon, "ClipSize").unwrap();
        assert_eq!(
            owner_notification(&mut w.space, gun, clip),
            Ok(Notified::NoEffect)
        );
        // A pool's other property: known owner, no effect.
        let pool = w.obj(c.pool, "Pool");
        let max = w.space.prop(c.pool, "MaxValue").unwrap();
        assert_eq!(
            owner_notification(&mut w.space, pool, max),
            Ok(Notified::NoEffect)
        );
        // Exactly at the maximum: stays the maximum, unchanged.
        w.base(pool, "MaxValue", Value::Float(50.0));
        w.set(pool, "CurrentValue", Value::Float(50.0));
        let current = w.space.prop(c.pool, "CurrentValue").unwrap();
        let at_max = Notified::PoolCurrentValue {
            before: 50.0,
            after: 50.0,
        };
        assert_eq!(owner_notification(&mut w.space, pool, current), Ok(at_max));
    }

    fn prop_decl(space: &mut ObjectSpace, name: &str, kind: PropKind) -> PropertyDecl {
        PropertyDecl::new(space.names.intern(name), kind)
    }

    fn define_class(
        w: &mut World,
        path: &str,
        sup: ow_object::ids::ClassId,
        props: Vec<(&str, PropKind)>,
    ) -> ow_object::ids::ClassId {
        let decls = props
            .into_iter()
            .map(|(n, k)| prop_decl(&mut w.space, n, k))
            .collect();
        w.space.classes.define(path, Some(sup), decls).unwrap()
    }

    #[test]
    fn willow_weapon_clip_size_clamps_reload_cnt_across_all_ammo_sources() {
        let (mut w, c) = world();
        let obj = PropKind::Object { class: c.object };
        let byte = PropKind::Byte { enum_: None };
        let ref_decls = vec![
            prop_decl(&mut w.space, "PoolManager", obj.clone()),
            prop_decl(&mut w.space, "PoolIndexInManager", byte.clone()),
            prop_decl(&mut w.space, "PoolGUID", byte.clone()),
            prop_decl(&mut w.space, "Data", obj.clone()),
        ];
        let pool_ref_ty = w
            .space
            .classes
            .define_struct("Engine.Actor.ResourcePoolReference", None, ref_decls)
            .unwrap();
        let inv_mgr_cls = define_class(
            &mut w,
            "WillowGame.WillowInventoryManager",
            c.object,
            vec![("bInfiniteAmmo", PropKind::Bool)],
        );
        let pm_decls = vec![prop_decl(&mut w.space, "ResourcePools", obj.clone()).with_array_dim(16)];
        let pool_mgr_cls = w
            .space
            .classes
            .define("Engine.ResourcePoolManager", Some(c.object), pm_decls)
            .unwrap();
        let ammo_pool_cls = define_class(
            &mut w,
            "Engine.AmmoResourcePool",
            c.pool,
            vec![("PoolGUID", byte)],
        );
        let weapon_cls = define_class(
            &mut w,
            "WillowGame.WillowWeapon",
            c.weapon,
            vec![
                ("InvManager", obj),
                ("AmmoPool", PropKind::Struct(pool_ref_ty)),
                ("bUseOverheatBehavior", PropKind::Bool),
                ("StoredAmmo", PropKind::Int),
                ("OverheatAmmo", PropKind::Int),
            ],
        );
        let sub_weapon_cls = define_class(&mut w, "WillowGame.WillowSpecialWeapon", weapon_cls, vec![]);
        let gun = w.obj(sub_weapon_cls, "SubGun");
        let clip_prop = w.space.prop(sub_weapon_cls, "ClipSize").unwrap();
        let spread_prop = w.space.prop(sub_weapon_cls, "Spread").unwrap();

        // Non-ClipSize property on WillowWeapon -> NoEffect.
        assert_eq!(
            owner_notification(&mut w.space, gun, spread_prop),
            Ok(Notified::NoEffect)
        );

        // 1. StoredAmmo path: clamps ReloadCnt down to min(StoredAmmo, ClipSize).
        w.base(gun, "ClipSize", Value::Int(10));
        w.set(gun, "StoredAmmo", Value::Int(7));
        w.set(gun, "ReloadCnt", Value::Int(12));
        assert_eq!(
            owner_notification(&mut w.space, gun, clip_prop),
            Ok(Notified::WeaponClipSize {
                before: 12,
                after: 7,
            })
        );
        assert_eq!(w.get(gun, "ReloadCnt"), Value::Int(7));

        // Growing ClipSize never increases ReloadCnt and performs zero writes.
        w.base(gun, "ClipSize", Value::Int(20));
        w.set(gun, "StoredAmmo", Value::Int(30));
        let writes = w.space.heap.committed_writes();
        assert_eq!(
            owner_notification(&mut w.space, gun, clip_prop),
            Ok(Notified::WeaponClipSize {
                before: 7,
                after: 7,
            })
        );
        assert_eq!(w.space.heap.committed_writes(), writes);

        // 2. OverheatAmmo path (`bUseOverheatBehavior = true`).
        w.set(gun, "bUseOverheatBehavior", Value::Bool(true));
        w.set(gun, "OverheatAmmo", Value::Int(4));
        w.set(gun, "ReloadCnt", Value::Int(9));
        assert_eq!(
            owner_notification(&mut w.space, gun, clip_prop),
            Ok(Notified::WeaponClipSize {
                before: 9,
                after: 4,
            })
        );
        assert_eq!(w.get(gun, "ReloadCnt"), Value::Int(4));
        w.set(gun, "bUseOverheatBehavior", Value::Bool(false));

        // 3. Live AmmoPool path (matching PoolGUID, float CurrentValue truncated toward zero).
        let pm = w.obj(pool_mgr_cls, "PoolMgr");
        let pool = w.obj(ammo_pool_cls, "AmmoPoolObj");
        w.set(pool, "PoolGUID", Value::Byte(9));
        w.set(pool, "CurrentValue", Value::Float(5.9));
        let pools_p = w.space.prop(pool_mgr_cls, "ResourcePools").unwrap();
        w.space
            .write(pm, PropAddr { prop: pools_p, index: 3 }, Value::Object(Some(pool)))
            .unwrap();
        let set_ammo_ref = |w: &mut World, mgr: Option<ObjRef>, idx: u8, guid: u8| {
            let p = w.space.prop(sub_weapon_cls, "AmmoPool").unwrap();
            let mut val = w.space.read(gun, PropAddr::scalar(p)).unwrap().clone();
            let layout = w.space.classes.struct_layout(pool_ref_ty).unwrap();
            let f_mgr = layout.field(w.space.names.find("PoolManager").unwrap()).unwrap().0 as usize;
            let f_idx = layout
                .field(w.space.names.find("PoolIndexInManager").unwrap())
                .unwrap()
                .0 as usize;
            let f_guid = layout.field(w.space.names.find("PoolGUID").unwrap()).unwrap().0 as usize;
            let fields = &mut val.struct_mut().unwrap().fields;
            fields[f_mgr] = Value::Object(mgr);
            fields[f_idx] = Value::Byte(idx);
            fields[f_guid] = Value::Byte(guid);
            w.space.write(gun, PropAddr::scalar(p), val).unwrap();
        };
        set_ammo_ref(&mut w, Some(pm), 3, 9);
        w.base(gun, "ClipSize", Value::Int(12));
        w.set(gun, "StoredAmmo", Value::Int(50));
        w.set(gun, "ReloadCnt", Value::Int(10));
        assert_eq!(
            owner_notification(&mut w.space, gun, clip_prop),
            Ok(Notified::WeaponClipSize {
                before: 10,
                after: 5,
            })
        );
        assert_eq!(w.get(gun, "ReloadCnt"), Value::Int(5));

        // Stale PoolGUID falls back to StoredAmmo.
        set_ammo_ref(&mut w, Some(pm), 3, 10);
        w.set(gun, "StoredAmmo", Value::Int(8));
        w.set(gun, "ReloadCnt", Value::Int(11));
        assert_eq!(
            owner_notification(&mut w.space, gun, clip_prop),
            Ok(Notified::WeaponClipSize {
                before: 11,
                after: 8,
            })
        );
        // Out-of-range PoolIndexInManager (>= 16) also falls back to StoredAmmo.
        set_ammo_ref(&mut w, Some(pm), 16, 9);
        w.set(gun, "StoredAmmo", Value::Int(6));
        w.set(gun, "ReloadCnt", Value::Int(11));
        assert_eq!(
            owner_notification(&mut w.space, gun, clip_prop),
            Ok(Notified::WeaponClipSize {
                before: 11,
                after: 6,
            })
        );

        // 4. InvManager.bInfiniteAmmo = true: uses ClipSize even when StoredAmmo / AmmoPool is lower.
        let im = w.obj(inv_mgr_cls, "InvMgr");
        w.set(im, "bInfiniteAmmo", Value::Bool(true));
        w.set(gun, "InvManager", Value::Object(Some(im)));
        w.base(gun, "ClipSize", Value::Int(9));
        w.set(gun, "StoredAmmo", Value::Int(1));
        w.set(gun, "ReloadCnt", Value::Int(15));
        assert_eq!(
            owner_notification(&mut w.space, gun, clip_prop),
            Ok(Notified::WeaponClipSize {
                before: 15,
                after: 9,
            })
        );
        assert_eq!(w.get(gun, "ReloadCnt"), Value::Int(9));
    }

    #[test]
    fn willow_interactive_object_max_health_syncs_health_and_updates_last_max() {
        let (mut w, c) = world();
        let io_cls = define_class(
            &mut w,
            "WillowGame.WillowInteractiveObject",
            c.object,
            vec![
                ("Health", PropKind::Float),
                ("MaxHealth", PropKind::IntAttribute),
                ("LastMaxHealth", PropKind::Int),
                ("bNetDirty", PropKind::Bool),
                ("OtherProp", PropKind::Float),
            ],
        );
        let sub_cls = define_class(&mut w, "WillowGame.WillowVendingMachine", io_cls, vec![]);
        let io = w.obj(sub_cls, "Crate");
        let max_p = w.space.prop(sub_cls, "MaxHealth").unwrap();
        let other_p = w.space.prop(sub_cls, "OtherProp").unwrap();
        assert_eq!(
            owner_notification(&mut w.space, io, other_p),
            Ok(Notified::NoEffect)
        );

        // Case 1: full health (within 0.0001 of LastMaxHealth) -> syncs Health & bNetDirty & LastMaxHealth.
        w.set(io, "Health", Value::Float(100.0));
        w.set(io, "LastMaxHealth", Value::Int(100));
        w.set(io, "MaxHealth", Value::Int(150));
        w.set(io, "bNetDirty", Value::Bool(false));
        assert_eq!(
            owner_notification(&mut w.space, io, max_p),
            Ok(Notified::InteractiveObjectMaxHealth {
                health_before: 100.0,
                health_after: 150.0,
                synced: true,
            })
        );
        assert_eq!(w.get(io, "Health"), Value::Float(150.0));
        assert_eq!(w.get(io, "bNetDirty"), Value::Bool(true));
        assert_eq!(w.get(io, "LastMaxHealth"), Value::Int(150));

        // Case 2: damaged (Health < LastMaxHealth - 0.0001) and new MaxHealth >= Health -> Health/bNetDirty unchanged.
        w.set(io, "Health", Value::Float(80.0));
        w.set(io, "LastMaxHealth", Value::Int(150));
        w.set(io, "MaxHealth", Value::Int(200));
        w.set(io, "bNetDirty", Value::Bool(false));
        assert_eq!(
            owner_notification(&mut w.space, io, max_p),
            Ok(Notified::InteractiveObjectMaxHealth {
                health_before: 80.0,
                health_after: 80.0,
                synced: false,
            })
        );
        assert_eq!(w.get(io, "Health"), Value::Float(80.0));
        assert_eq!(w.get(io, "bNetDirty"), Value::Bool(false));
        assert_eq!(w.get(io, "LastMaxHealth"), Value::Int(200));

        // Case 3: damaged, but new MaxHealth < Health -> clamps Health down, sets bNetDirty, updates LastMaxHealth.
        w.set(io, "MaxHealth", Value::Int(50));
        assert_eq!(
            owner_notification(&mut w.space, io, max_p),
            Ok(Notified::InteractiveObjectMaxHealth {
                health_before: 80.0,
                health_after: 50.0,
                synced: true,
            })
        );
        assert_eq!(w.get(io, "Health"), Value::Float(50.0));
        assert_eq!(w.get(io, "bNetDirty"), Value::Bool(true));
        assert_eq!(w.get(io, "LastMaxHealth"), Value::Int(50));
    }

    #[test]
    fn willow_pri_sums_all_five_team_buff_counters() {
        let (mut w, c) = world();
        let pri_cls = define_class(
            &mut w,
            "WillowGame.WillowPlayerReplicationInfo",
            c.object,
            vec![
                ("bClassModIsBuffingTeam", PropKind::Int),
                ("bClassModIsBuffingTeamHealth", PropKind::Int),
                ("bClassModIsBuffingTeamShields", PropKind::Int),
                ("bClassModIsBuffingTeamGuns", PropKind::Int),
                ("bClassModIsBuffingTeamAmmo", PropKind::Int),
                ("bClassModIsBuffingTeamActionSkill", PropKind::Int),
                ("Unrelated", PropKind::Int),
            ],
        );
        let pri = w.obj(pri_cls, "PRI");
        w.set(pri, "bClassModIsBuffingTeamHealth", Value::Int(1));
        w.set(pri, "bClassModIsBuffingTeamShields", Value::Int(2));
        w.set(pri, "bClassModIsBuffingTeamGuns", Value::Int(0));
        w.set(pri, "bClassModIsBuffingTeamAmmo", Value::Int(3));
        w.set(pri, "bClassModIsBuffingTeamActionSkill", Value::Int(1));
        for name in PRI_TEAM_BUFF_PROPS {
            let p = w.space.prop(pri_cls, name).unwrap();
            assert_eq!(
                owner_notification(&mut w.space, pri, p),
                Ok(Notified::PriTeamBuffCount { total: 7 }),
                "{name}"
            );
            assert_eq!(w.get(pri, "bClassModIsBuffingTeam"), Value::Int(7));
        }
        let other = w.space.prop(pri_cls, "Unrelated").unwrap();
        assert_eq!(
            owner_notification(&mut w.space, pri, other),
            Ok(Notified::NoEffect)
        );
    }

    #[test]
    fn willow_game_info_shop_timer_rate_syncs_gri_and_resets_resend_timer() {
        let (mut w, c) = world();
        let obj = PropKind::Object { class: c.object };
        let gri_cls = define_class(
            &mut w,
            "WillowGame.WillowGameReplicationInfo",
            c.object,
            vec![
                ("ShopTimerRate", PropKind::Float),
                ("SecondsUntilShopsReset", PropKind::Float),
            ],
        );
        let gi_cls = define_class(
            &mut w,
            "WillowGame.WillowGameInfo",
            c.object,
            vec![
                ("GameReplicationInfo", obj),
                ("ShopTimerRate", PropKind::FloatAttribute),
                ("SecondsUntilShopsReset", PropKind::Float),
                ("SecondsUntilShopTimerResend", PropKind::Float),
                ("OtherProp", PropKind::Float),
            ],
        );
        let coop_cls = define_class(&mut w, "WillowGame.WillowCoopGameInfo", gi_cls, vec![]);
        let gi = w.obj(coop_cls, "CoopGI");
        let rate_p = w.space.prop(coop_cls, "ShopTimerRate").unwrap();
        let other_p = w.space.prop(coop_cls, "OtherProp").unwrap();
        assert_eq!(
            owner_notification(&mut w.space, gi, other_p),
            Ok(Notified::NoEffect)
        );

        // No GRI -> NoEffect, zero writes.
        w.set(gi, "ShopTimerRate", Value::Float(1.5));
        w.set(gi, "SecondsUntilShopsReset", Value::Float(420.0));
        w.set(gi, "SecondsUntilShopTimerResend", Value::Float(2.0));
        assert_eq!(
            owner_notification(&mut w.space, gi, rate_p),
            Ok(Notified::NoEffect)
        );
        assert_eq!(w.get(gi, "SecondsUntilShopTimerResend"), Value::Float(2.0));

        // Non-WillowGameReplicationInfo GRI -> NoEffect.
        let wrong_gri = w.obj(c.object, "WrongGRI");
        w.set(gi, "GameReplicationInfo", Value::Object(Some(wrong_gri)));
        assert_eq!(
            owner_notification(&mut w.space, gi, rate_p),
            Ok(Notified::NoEffect)
        );

        // WillowGameReplicationInfo -> copies rate & reset and resets resend timer to 10.0.
        let gri = w.obj(gri_cls, "WillowGRI");
        w.set(gi, "GameReplicationInfo", Value::Object(Some(gri)));
        assert_eq!(
            owner_notification(&mut w.space, gi, rate_p),
            Ok(Notified::GameInfoShopTimerSynced {
                rate: 1.5,
                seconds_until_reset: 420.0,
            })
        );
        assert_eq!(w.get(gri, "ShopTimerRate"), Value::Float(1.5));
        assert_eq!(w.get(gri, "SecondsUntilShopsReset"), Value::Float(420.0));
        assert_eq!(w.get(gi, "SecondsUntilShopTimerResend"), Value::Float(10.0));
    }

    #[test]
    fn willow_inventory_manager_and_player_pawn_notifications() {
        let (mut w, c) = world();
        let obj = PropKind::Object { class: c.object };
        let pc_cls = define_class(&mut w, "WillowGame.WillowPlayerController", c.object, vec![]);
        let pawn_cls = define_class(
            &mut w,
            "WillowGame.WillowPawn",
            c.object,
            vec![("Controller", obj.clone())],
        );
        let player_pawn_cls = define_class(
            &mut w,
            "WillowGame.WillowPlayerPawn",
            pawn_cls,
            vec![
                ("Mesh", obj.clone()),
                ("UseInjuredDefinitionOverride", PropKind::Int),
                ("OtherProp", PropKind::Int),
            ],
        );
        let inv_cls = define_class(
            &mut w,
            "WillowGame.WillowInventoryManager",
            c.object,
            vec![
                ("Owner", obj),
                ("WeaponReadyMax", PropKind::IntAttribute),
                ("InventorySlotMax_Misc", PropKind::IntAttribute),
                ("OtherProp", PropKind::Int),
            ],
        );

        let im = w.obj(inv_cls, "InvMgr");
        let ready_p = w.space.prop(inv_cls, "WeaponReadyMax").unwrap();
        let misc_p = w.space.prop(inv_cls, "InventorySlotMax_Misc").unwrap();
        let inv_other_p = w.space.prop(inv_cls, "OtherProp").unwrap();
        assert_eq!(
            owner_notification(&mut w.space, im, inv_other_p),
            Ok(Notified::NoEffect)
        );
        assert_eq!(
            owner_notification(&mut w.space, im, ready_p),
            Ok(Notified::InventoryManagerUnreadyExcessWeapons)
        );

        // InventorySlotMax_Misc no-op guards: None owner, non-WillowPawn owner, None controller, non-WPC controller.
        assert_eq!(
            owner_notification(&mut w.space, im, misc_p),
            Ok(Notified::NoEffect)
        );
        let non_pawn = w.obj(c.object, "Other");
        w.set(im, "Owner", Value::Object(Some(non_pawn)));
        assert_eq!(
            owner_notification(&mut w.space, im, misc_p),
            Ok(Notified::NoEffect)
        );
        let pawn = w.obj(player_pawn_cls, "Maya");
        w.set(im, "Owner", Value::Object(Some(pawn)));
        assert_eq!(
            owner_notification(&mut w.space, im, misc_p),
            Ok(Notified::NoEffect)
        );
        w.set(pawn, "Controller", Value::Object(Some(non_pawn)));
        assert_eq!(
            owner_notification(&mut w.space, im, misc_p),
            Ok(Notified::NoEffect)
        );
        // With WillowPawn + WillowPlayerController -> typed achievement host action.
        let pc = w.obj(pc_cls, "PC");
        w.set(pawn, "Controller", Value::Object(Some(pc)));
        w.set(im, "InventorySlotMax_Misc", Value::Int(27));
        assert_eq!(
            owner_notification(&mut w.space, im, misc_p),
            Ok(Notified::InventoryManagerAchievementCheck {
                controller: pc,
                inventory_slot_max_misc: 27,
            })
        );

        // WillowPlayerPawn.UseInjuredDefinitionOverride: Mesh == None -> NoEffect; Mesh != None -> typed action.
        let injured_p = w
            .space
            .prop(player_pawn_cls, "UseInjuredDefinitionOverride")
            .unwrap();
        let pawn_other_p = w.space.prop(player_pawn_cls, "OtherProp").unwrap();
        assert_eq!(
            owner_notification(&mut w.space, pawn, pawn_other_p),
            Ok(Notified::NoEffect)
        );
        assert_eq!(
            owner_notification(&mut w.space, pawn, injured_p),
            Ok(Notified::NoEffect)
        );
        let mesh = w.obj(c.object, "SkeletalMesh");
        w.set(pawn, "Mesh", Value::Object(Some(mesh)));
        w.set(pawn, "UseInjuredDefinitionOverride", Value::Int(0));
        assert_eq!(
            owner_notification(&mut w.space, pawn, injured_p),
            Ok(Notified::PlayerPawnInjuredOverride {
                mesh,
                use_injured_override: false,
            })
        );
        w.set(pawn, "UseInjuredDefinitionOverride", Value::Int(1));
        assert_eq!(
            owner_notification(&mut w.space, pawn, injured_p),
            Ok(Notified::PlayerPawnInjuredOverride {
                mesh,
                use_injured_override: true,
            })
        );
    }

    #[test]
    fn owner_notification_enforces_scalar_residency_and_write_free_errors() {
        let (mut w, c) = world();
        // Fixed-size array MaxHealth on a WillowInteractiveObject -> BadData, zero writes.
        let bad_io_decls = vec![
            prop_decl(&mut w.space, "Health", PropKind::Float),
            prop_decl(&mut w.space, "MaxHealth", PropKind::IntAttribute).with_array_dim(2),
            prop_decl(&mut w.space, "LastMaxHealth", PropKind::Int),
            prop_decl(&mut w.space, "bNetDirty", PropKind::Bool),
        ];
        let bad_io_cls = w
            .space
            .classes
            .define("WillowGame.WillowInteractiveObject", Some(c.object), bad_io_decls)
            .unwrap();
        let bad_io = w.obj(bad_io_cls, "BadIO");
        let max_p = w.space.prop(bad_io_cls, "MaxHealth").unwrap();
        let writes = w.space.heap.committed_writes();
        let err = owner_notification(&mut w.space, bad_io, max_p).unwrap_err();
        assert!(matches!(err, AttrError::BadData { .. }), "{err:?}");
        assert_eq!(w.space.heap.committed_writes(), writes);

        // Slotless resource stand-in Skill -> NotYet { NotPorted }, zero writes.
        let stand_in = w
            .space
            .alloc_stand_in(c.skill, "StandInSkill", Origin::Resource { package: 0, index: 1 })
            .unwrap();
        let grade_p = w.space.prop(c.skill, "Grade").unwrap();
        let writes = w.space.heap.committed_writes();
        let err = owner_notification(&mut w.space, stand_in, grade_p).unwrap_err();
        assert!(
            matches!(err, AttrError::NotYet(ref n) if n.missing == ow_core::Missing::NotPorted),
            "{err:?}"
        );
        assert_eq!(w.space.heap.committed_writes(), writes);

        // Fixed-size array plain attribute -> BadData in storage_of.
        let bad_attr_decls = vec![
            PropertyDecl::new(w.space.names.intern("ArrAttr"), PropKind::Float)
                .with_flags(PropertyDecl::PLAIN_ATTRIBUTE)
                .with_array_dim(3),
        ];
        let bad_attr_cls = w
            .space
            .classes
            .define("Test.ArrayDimAttr", Some(c.object), bad_attr_decls)
            .unwrap();
        let holder = w.obj(bad_attr_cls, "Holder");
        let arr_p = w.space.prop(bad_attr_cls, "ArrAttr").unwrap();
        let err = storage_of(&w.space, holder, arr_p).unwrap_err();
        assert!(matches!(err, AttrError::BadData { .. }), "{err:?}");
    }

    #[test]
    fn scalar_int_trunc_rejects_non_finite_and_out_of_range_floats_write_free() {
        let (mut w, c) = world();
        let weap_decls = vec![
            prop_decl(&mut w.space, "ClipSize", PropKind::Float),
            prop_decl(&mut w.space, "ReloadCnt", PropKind::Float),
            prop_decl(&mut w.space, "bWeaponUsesAmmoPool", PropKind::Bool),
            prop_decl(&mut w.space, "AmmoResourcePool", PropKind::Object { class: c.object }),
            prop_decl(&mut w.space, "bUseOverheat", PropKind::Bool),
            prop_decl(&mut w.space, "OverheatAmmo", PropKind::Int),
            prop_decl(&mut w.space, "StoredAmmo", PropKind::Int),
        ];
        let weap_cls = w
            .space
            .classes
            .define("WillowGame.WillowWeapon", Some(c.object), weap_decls)
            .unwrap();
        let weapon = w.obj(weap_cls, "BadFloatWeapon");
        let clip_p = w.space.prop(weap_cls, "ClipSize").unwrap();
        w.set(weapon, "ReloadCnt", Value::Float(10.0));
        w.set(weapon, "StoredAmmo", Value::Int(100));

        for bad_f in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 2_147_483_648.0_f32, -3.0e9_f32] {
            w.set(weapon, "ClipSize", Value::Float(bad_f));
            let writes = w.space.heap.committed_writes();
            let err = owner_notification(&mut w.space, weapon, clip_p).unwrap_err();
            assert!(matches!(err, AttrError::BadData { .. }), "for {bad_f}: {err:?}");
            assert_eq!(w.space.heap.committed_writes(), writes, "for {bad_f} must be write-free");
        }
        // Out-of-range ReloadCnt is also rejected write-free.
        w.set(weapon, "ClipSize", Value::Float(12.0));
        w.set(weapon, "ReloadCnt", Value::Float(f32::NAN));
        let writes = w.space.heap.committed_writes();
        let err = owner_notification(&mut w.space, weapon, clip_p).unwrap_err();
        assert!(matches!(err, AttrError::BadData { .. }), "{err:?}");
        assert_eq!(w.space.heap.committed_writes(), writes, "NaN ReloadCnt must be write-free");
    }
}
