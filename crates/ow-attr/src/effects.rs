//! Owner: lane W3-ATTREFFECTS, extended by lane IMPL-ATTR-EFFECTS-AND-ADD-NATIVE-GAPS (decision `2026-12-05-98`,
//! `docs/verification/NATIVE_ATTR_EFFECTS_AND_ADD_NATIVE_GAPS.md` §2). Modifiers through a definition's value chain,
//! set-base, and `AttributeEffect.ApplyAttributeEffects` / `RemoveAttributeEffects` (NATIVE_ATTRIBUTES.md sections 1
//! and 7). What each step does to the stored numbers is `storage.rs`'s. AI-assisted (Claude Code; Antigravity).
//!
//! Every rule here is read from native code or script and is **UNVERIFIED in the running game**.
//!
//! # The chain rule (architecture section 3.5)
//!
//! The value resolvers of the definition's `ValueResolverChain` are asked in order, each only while the previous one
//! succeeded; a null entry is a failure; the outcome is the last resolver asked. In `ParityMode::Off`, the exhaustive
//! 35-class write audit (`NATIVE_ATTR_EFFECTS_AND_ADD_NATIVE_GAPS.md` §2; UNVERIFIED) classifies every cooked
//! `AttributeValueResolver`: the abstract base and 28 concrete subclasses always answer false (`NotWritable`) for add,
//! remove and set-base; only 6 concrete subclasses ever override any write virtual (`ObjectProperty`, `Noun`,
//! `AmmoResourceUpgrade`, `Badass`, `Currency`, `ShopTimerRate`). `ParityMode::Reference` keeps the prior registered
//! `ValueResolver::storage` dispatch unchanged. Nothing is rolled back: a later failure leaves an earlier resolver's
//! change in place.

use ow_core::{NotYet, ParityMode};
use ow_object::heap::ObjectSpace;
use ow_object::ids::{ObjRef, PropAddr};
use ow_object::layout::PropKind;
use ow_object::value::Value;

use crate::api::{
    AddModifierOutcome, Applied, AppliedEffect, AttrError, EffectData, EvalCx, InitData, ProbeOp, Refusal,
    RemoveModifierOutcome, Storage, ValueResolver, WorldParts,
};
use crate::eval;
use crate::registry::AttributeSystem;
use crate::stack::ModifierType;
use crate::storage::{self, ATTRIBUTE_MODIFIER_CLASS};

/// Verification note for the exhaustive 35-class write table and residency rules.
pub(crate) const RECORD_GAPS: &str = "NATIVE_ATTR_EFFECTS_AND_ADD_NATIVE_GAPS.md section 2";

/// The write operation being checked or dispatched through a `ValueResolverChain` entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WriteOp {
    Add,
    Remove,
    SetBase,
}

impl From<ProbeOp> for WriteOp {
    fn from(op: ProbeOp) -> Self {
        match op {
            ProbeOp::Add => WriteOp::Add,
            ProbeOp::Remove(_) => WriteOp::Remove,
        }
    }
}

/// Abstract base (`Engine.AttributeValueResolver`) + all 28 cooked concrete `AttributeValueResolver` subclasses whose
/// `AddAttributeModifier`, `RemoveAttributeModifier`, and `SetAttributeBaseValue` virtuals all share the refuse stub
/// returning `false` (`NATIVE_ATTR_EFFECTS_AND_ADD_NATIVE_GAPS.md` §2.1, UNVERIFIED in game).
pub(crate) const COOKED_READ_ONLY_WRITE_CLASSES: [&str; 29] = [
    // Abstract base (1)
    "Engine.AttributeValueResolver",
    // 16 registered concrete read-only subclasses
    "GearboxFramework.ConditionalAttributeValueResolver",
    "GearboxFramework.ConstantAttributeValueResolver",
    "GearboxFramework.ConstraintAttributeValueResolver",
    "GearboxFramework.RandomAttributeValueResolver",
    "GearboxFramework.SimpleMathValueResolver",
    "WillowGame.AmmoDropWeightAttributeValueResolver",
    "WillowGame.AttributeSlotEffectAttributeValueResolver",
    "WillowGame.BlackMarketUpgradeAttributeValueResolver",
    "WillowGame.DamageTypeAttributeValueResolver",
    "WillowGame.GlobalAttributeValueResolver",
    "WillowGame.ManufacturerAttributeValueResolver",
    "WillowGame.PlayThroughCountAttributeValueResolver",
    "WillowGame.PlayerSkillAttributeValueResolver",
    "WillowGame.ResourcePoolStateAttributeValueResolver",
    "WillowGame.TargetableAttributeValueResolver",
    "WillowGame.WeaponTypeAttributeValueResolver",
    // 12 unregistered concrete read-only subclasses
    "Engine.ReadOnlyObjectPropertyAttributeValueResolver",
    "GearboxFramework.ObjectFunctionAttributeValueResolver",
    "GearboxFramework.StateAttributeResolver",
    "GearboxFramework.TimeValueResolver",
    "WillowGame.AIResourceAttributeValueResolver",
    "WillowGame.ClassDropWeightValueResolver",
    "WillowGame.LevelNameAttributeValueResolver",
    "WillowGame.PlayerClassAttributeValueResolver",
    "WillowGame.PlayerClassCountAttributeValueResolver",
    "WillowGame.PlayerStatAttributeValueResolver",
    "WillowGame.TargetMetaInfoValueResolver",
    "WillowGame.WeaponAmmoResourceAttributeValueResolver",
];

const AMMO_RESOURCE_UPGRADE_CLASS: &str = "WillowGame.AmmoResourceUpgradeAttributeValueResolver";
const BADASS_CLASS: &str = "WillowGame.BadassAttributeValueResolver";
const CURRENCY_CLASS: &str = "WillowGame.CurrencyAttributeValueResolver";
const SHOP_TIMER_RATE_CLASS: &str = "WillowGame.ShopTimerRateValueResolver";

/// Result of classifying one `ValueResolverChain` entry for a write operation in `ParityMode::Off`.
pub(crate) enum WriteResolver<'a> {
    /// Class returns `false` (`NotWritable`) for this write operation.
    NotWritable,
    /// Class is a permanent-upgrade no-op returning `true` for this write operation
    /// (`AmmoResourceUpgradeAttributeValueResolver.RemoveAttributeModifier`).
    PlainNoOp,
    /// Class delegates to its registered `ValueResolver` (`ObjectProperty`, `Noun`, or synthetic test resolver).
    Registered(&'a dyn ValueResolver),
}

/// Target resolved for one `ValueResolverChain` entry on a write operation.
enum WriteTarget {
    NotWritable,
    PlainNoOp,
    Storage(Storage),
}

fn resolver_class_path<'a>(space: &'a ObjectSpace, r: ObjRef) -> Result<&'a str, AttrError> {
    let class = space.heap.get(r)?.class;
    space
        .classes
        .get_layout(class)
        .map(|l| l.path().as_str())
        .ok_or_else(|| bad(format!("resolver object {r:?} has a class the table did not make")))
}

/// Classifies `r` for `op` under `ParityMode::Off` using the exhaustive 35-class write table
/// (`NATIVE_ATTR_EFFECTS_AND_ADD_NATIVE_GAPS.md` §2; UNVERIFIED in game).
///
/// - 29 read-only cooked classes (abstract base + 28 concrete) -> `WriteResolver::NotWritable` for all ops;
/// - `BadassAttributeValueResolver`: `Add`/`Remove` -> `NotWritable`, `SetBase` -> `NotPorted`;
/// - `CurrencyAttributeValueResolver`: `Remove` -> `NotWritable`, `Add`/`SetBase` -> `WriteResolver::Registered`
///   (or `NotPorted` when unregistered);
/// - `AmmoResourceUpgradeAttributeValueResolver`: `Remove` -> `PlainNoOp` (`true`), `Add`/`SetBase` -> `NotPorted`;
/// - `ShopTimerRateValueResolver`: `SetBase` -> `NotWritable`, `Add`/`Remove` -> `NotPorted`;
/// - `ObjectProperty`, `Noun`, or any custom registered test resolver -> `WriteResolver::Registered`;
/// - any other unregistered non-cooked class -> `NotYet { NotPorted }` (never `NotRead`).
pub(crate) fn check_write_resolver<'a>(
    sys: &'a AttributeSystem,
    space: &ObjectSpace,
    r: ObjRef,
    op: WriteOp,
) -> Result<WriteResolver<'a>, AttrError> {
    let path = resolver_class_path(space, r)?;
    if COOKED_READ_ONLY_WRITE_CLASSES
        .iter()
        .any(|c| c.eq_ignore_ascii_case(path))
    {
        return Ok(WriteResolver::NotWritable);
    }
    if path.eq_ignore_ascii_case(AMMO_RESOURCE_UPGRADE_CLASS) {
        return match op {
            WriteOp::Remove => Ok(WriteResolver::PlainNoOp),
            WriteOp::Add => Err(NotYet::not_ported(
                "AmmoResourceUpgradeAttributeValueResolver.AddAttributeModifier: WillowPlayerController ammo-upgrade storage and ResourcePool.CalculateBaseValues dispatch are not ported",
                RECORD_GAPS,
            )
            .into()),
            WriteOp::SetBase => Err(NotYet::not_ported(
                "AmmoResourceUpgradeAttributeValueResolver.SetAttributeBaseValue: WillowPlayerController ammo-upgrade storage and ResourcePool.CalculateBaseValues dispatch are not ported",
                RECORD_GAPS,
            )
            .into()),
        };
    }
    if path.eq_ignore_ascii_case(BADASS_CLASS) {
        return match op {
            WriteOp::Add | WriteOp::Remove => Ok(WriteResolver::NotWritable),
            WriteOp::SetBase => Err(NotYet::not_ported(
                "BadassAttributeValueResolver.SetAttributeBaseValue: player profile badass reward rank setter is not ported",
                RECORD_GAPS,
            )
            .into()),
        };
    }
    if path.eq_ignore_ascii_case(CURRENCY_CLASS) {
        return match op {
            WriteOp::Remove => Ok(WriteResolver::NotWritable),
            WriteOp::Add | WriteOp::SetBase => match sys.value_resolver(space, r) {
                Ok(res) => Ok(WriteResolver::Registered(res)),
                Err(AttrError::NotYet(_)) => Err(NotYet::not_ported(
                    "CurrencyAttributeValueResolver: WillowPlayerReplicationInfo currency setter is not registered",
                    RECORD_GAPS,
                )
                .into()),
                Err(e) => Err(e),
            },
        };
    }
    if path.eq_ignore_ascii_case(SHOP_TIMER_RATE_CLASS) {
        return match op {
            WriteOp::SetBase => Ok(WriteResolver::NotWritable),
            WriteOp::Add => Err(NotYet::not_ported(
                "ShopTimerRateValueResolver.AddAttributeModifier: WillowGameInfo.AddModifier('ShopTimerRate') dispatch is not ported",
                RECORD_GAPS,
            )
            .into()),
            WriteOp::Remove => Err(NotYet::not_ported(
                "ShopTimerRateValueResolver.RemoveAttributeModifier: WillowGameInfo.RemoveModifier('ShopTimerRate') dispatch is not ported",
                RECORD_GAPS,
            )
            .into()),
        };
    }
    match sys.value_resolver(space, r) {
        Ok(res) => Ok(WriteResolver::Registered(res)),
        Err(AttrError::NotYet(_)) => Err(NotYet::not_ported(
            format!("value resolver class {path} (unregistered for writes)"),
            RECORD_GAPS,
        )
        .into()),
        Err(e) => Err(e),
    }
}

fn bad(reason: String) -> AttrError {
    AttrError::BadData {
        reason: reason.into(),
    }
}

/// The attribute definition `attr`'s `ValueResolverChain`, in order (a null entry kept as `None`), read with the
/// evaluator's helpers (W3-ATTREVAL's `eval.rs`), which load a definition handle first. Enforces scalar
/// (`array_dim == 1`) `Array<Object>` declaration. A class without the property or with a wrong declaration is
/// `BadData`.
fn value_chain(cx: &mut EvalCx<'_>, attr: ObjRef) -> Result<Vec<Option<ObjRef>>, AttrError> {
    eval::ensure_loaded(cx, attr)?;
    let off = eval::parity(cx) != ParityMode::Reference;
    let chain = {
        let WorldParts { space, defs, .. } = cx.world.parts();
        let class = space.heap.get(attr)?.class;
        if off && !space.classes.get_layout(class).is_some_and(|l| l.is_defined()) {
            return Err(NotYet::not_read(
                format!("{} has an undefined class layout", eval::class_path(space, attr)),
                RECORD_GAPS,
            )
            .into());
        }
        let Some(prop) = space.prop(class, "ValueResolverChain") else {
            return Err(bad(format!("{} has no property ValueResolverChain", eval::class_path(space, attr))));
        };
        let valid = space.classes.decl(prop).is_some_and(|d| {
            d.array_dim == 1 && matches!(&d.kind, PropKind::Array(inner) if matches!(**inner, PropKind::Object { .. }))
        });
        if !valid {
            return Err(bad(format!(
                "{}.ValueResolverChain is not declared as a scalar array of object references",
                eval::class_path(space, attr)
            )));
        }
        if off && defs.is_some_and(|d| d.is_skipped_or_inherited(space, attr, prop)) {
            return Err(NotYet::not_read(
                format!("{}.ValueResolverChain was skipped during decode", eval::class_path(space, attr)),
                RECORD_GAPS,
            )
            .into());
        }
        space.read(attr, PropAddr::scalar(prop))?.clone()
    };
    eval::elements("ValueResolverChain", &chain)?
        .iter()
        .map(|entry| eval::object("ValueResolverChain entry", entry))
        .collect()
}

/// The write target resolver `r` names on `context` for `op`.
///
/// In `ParityMode::Reference`, preserves the prior registered `ValueResolver::storage` dispatch unchanged.
/// In `ParityMode::Off`, uses the exhaustive 35-class write table ([`check_write_resolver`]).
fn write_target_at(
    sys: &AttributeSystem,
    r: ObjRef,
    context: ObjRef,
    op: WriteOp,
    cx: &mut EvalCx<'_>,
) -> Result<WriteTarget, AttrError> {
    eval::ensure_loaded(cx, r)?;
    if eval::parity(cx) == ParityMode::Reference {
        let resolver = sys.value_resolver(cx.world.parts().space, r)?;
        return Ok(match resolver.storage(sys, r, context, cx)? {
            Some(s) => WriteTarget::Storage(s),
            None => WriteTarget::NotWritable,
        });
    }
    match check_write_resolver(sys, cx.world.parts().space, r, op)? {
        WriteResolver::NotWritable => Ok(WriteTarget::NotWritable),
        WriteResolver::PlainNoOp => Ok(WriteTarget::PlainNoOp),
        WriteResolver::Registered(resolver) => Ok(match resolver.storage(sys, r, context, cx)? {
            Some(s) => WriteTarget::Storage(s),
            None => WriteTarget::NotWritable,
        }),
    }
}

/// The chain check of the operation `op` (an add, or a remove of its modifier) through `attr`'s value chain on
/// `context`, writing nothing (lane IMPL-APPLY-SLOT-EFFECT-MODIFIERS, decision 2026-11-19-97; its note's P9; lane
/// FIX-483-FOLLOWUP). Every entry is checked, whether or not the operation will reach it: an entry's value resolver
/// class must be known and its read-only storage probe ([`crate::api::ValueResolver::probe_storage`]) must answer, so
/// an unknown class, a lookup `NotYet`, or a refusal the operation's write itself would give (a noun entry's replicated
/// slot, when the operation changes the entry) comes back here. A None entry ends the check (the
/// operation stops there in any order); a "not writable" lookup does not. It predicts no outcome. A resolver handle
/// that is not loaded is loaded by the probe; by #518's rule that load counts as a write, and the caller tracks it
/// with `DefStore::load_transitions`.
pub(crate) fn check_modifier_chain(
    sys: &AttributeSystem,
    attr: ObjRef,
    context: ObjRef,
    op: ProbeOp,
    cx: &mut EvalCx<'_>,
) -> Result<(), AttrError> {
    // #518's rule (kept when #523 was rebased onto it): the probe may load a resolver handle, and the caller that
    // counts loads as writes tracks them with #518's counters (`DefStore::load_transitions`).
    let reference = eval::parity(cx) == ParityMode::Reference;
    let write_op = WriteOp::from(op);
    for entry in value_chain(cx, attr)? {
        let Some(r) = entry else { break };
        eval::ensure_loaded(cx, r)?;
        if reference {
            let resolver = sys.value_resolver(cx.world.parts().space, r)?;
            resolver.probe_storage(sys, r, context, op, cx)?;
        } else {
            match check_write_resolver(sys, cx.world.parts().space, r, write_op)? {
                WriteResolver::NotWritable | WriteResolver::PlainNoOp => {}
                WriteResolver::Registered(resolver) => {
                    resolver.probe_storage(sys, r, context, op, cx)?;
                }
            }
        }
    }
    Ok(())
}

/// The caller-side write scope of an Off add, remove or set-base (review r1 of #523, item 4; review r2: the one
/// tracker of [`eval::tracked`], shared with the read fold).
fn write_scope<T>(
    cx: &mut EvalCx<'_>,
    op: impl FnOnce(&mut EvalCx<'_>) -> Result<T, AttrError>,
) -> Result<T, AttrError> {
    eval::tracked(cx, op)
}

/// [`new_modifier`] for a caller outside this crate (the slot natives make their own modifiers).
pub(crate) fn make_modifier(
    cx: &mut EvalCx<'_>,
    outer: Option<ObjRef>,
    kind: ModifierType,
    value: f32,
) -> Result<ObjRef, AttrError> {
    new_modifier(cx, outer, kind, value)
}

/// The add through the chain. `on_stack` is set once a stack attribute's add was asked for the modifier, so a
/// stack may hold it from then on (also when that add or a later step failed); a plain edit keeps no reference.
fn add_chain(
    sys: &AttributeSystem,
    attr: ObjRef,
    context: Option<ObjRef>,
    modifier: ObjRef,
    suppress_notify: bool,
    cx: &mut EvalCx<'_>,
    on_stack: &mut bool,
) -> Result<AddModifierOutcome, AttrError> {
    let Some(context) = context else {
        return Ok(AddModifierOutcome::Refused(Refusal::NoContext));
    };
    let chain = value_chain(cx, attr)?;
    let mut outcome = AddModifierOutcome::Refused(Refusal::NoValueResolvers);
    for entry in chain {
        outcome = match entry {
            None => AddModifierOutcome::Refused(Refusal::NullResolver),
            Some(r) => match write_target_at(sys, r, context, WriteOp::Add, cx)? {
                WriteTarget::NotWritable => AddModifierOutcome::Refused(Refusal::NotWritable),
                WriteTarget::PlainNoOp => AddModifierOutcome::AppliedInPlace,
                WriteTarget::Storage(s) => {
                    // A noun entry's modifier stack holds the object too.
                    if matches!(s, Storage::Stack { .. } | Storage::Noun { .. }) {
                        *on_stack = true;
                    }
                    storage::add_to(s, modifier, suppress_notify, cx)?
                }
            },
        };
        if !outcome.succeeded() {
            break;
        }
    }
    Ok(outcome)
}

/// [`AttributeSystem::add_modifier`].
pub(crate) fn add_modifier(
    sys: &AttributeSystem,
    attr: ObjRef,
    context: Option<ObjRef>,
    modifier: ObjRef,
    suppress_notify: bool,
    cx: &mut EvalCx<'_>,
) -> Result<AddModifierOutcome, AttrError> {
    write_scope(cx, |cx| add_chain(sys, attr, context, modifier, suppress_notify, cx, &mut false))
}

/// [`AttributeSystem::remove_modifier`].
pub(crate) fn remove_modifier(
    sys: &AttributeSystem,
    attr: ObjRef,
    context: Option<ObjRef>,
    modifier: ObjRef,
    suppress_notify: bool,
    cx: &mut EvalCx<'_>,
) -> Result<RemoveModifierOutcome, AttrError> {
    write_scope(cx, |cx| remove_chain(sys, attr, context, modifier, suppress_notify, cx))
}

/// The remove through the chain ([`remove_modifier`]).
fn remove_chain(
    sys: &AttributeSystem,
    attr: ObjRef,
    context: Option<ObjRef>,
    modifier: ObjRef,
    suppress_notify: bool,
    cx: &mut EvalCx<'_>,
) -> Result<RemoveModifierOutcome, AttrError> {
    let Some(context) = context else {
        return Ok(RemoveModifierOutcome::Refused(Refusal::NoContext));
    };
    let chain = value_chain(cx, attr)?;
    let mut outcome = RemoveModifierOutcome::Refused(Refusal::NoValueResolvers);
    for entry in chain {
        outcome = match entry {
            None => RemoveModifierOutcome::Refused(Refusal::NullResolver),
            Some(r) => match write_target_at(sys, r, context, WriteOp::Remove, cx)? {
                WriteTarget::NotWritable => RemoveModifierOutcome::Refused(Refusal::NotWritable),
                WriteTarget::PlainNoOp => RemoveModifierOutcome::PlainNoOp,
                WriteTarget::Storage(s) => storage::remove_from(s, modifier, suppress_notify, cx)?,
            },
        };
        if !outcome.succeeded() {
            break;
        }
    }
    Ok(outcome)
}

/// [`AttributeSystem::set_base`]: the contexts first (`ResolveContexts`), then for each value resolver and each
/// context one set. True only with at least one context and one resolver and every set succeeding; the first failure
/// stops the calls, and earlier sets stay.
pub(crate) fn set_base(
    sys: &AttributeSystem,
    attr: ObjRef,
    source: Option<ObjRef>,
    value: f32,
    suppress_notify: bool,
    cx: &mut EvalCx<'_>,
) -> Result<bool, AttrError> {
    write_scope(cx, |cx| {
        let contexts = sys.resolve_contexts(attr, source, cx)?;
        set_base_in(sys, attr, &contexts, value, suppress_notify, cx)
    })
}

/// The sets of [`set_base`] on contexts already resolved.
fn set_base_in(
    sys: &AttributeSystem,
    attr: ObjRef,
    contexts: &[ObjRef],
    value: f32,
    suppress_notify: bool,
    cx: &mut EvalCx<'_>,
) -> Result<bool, AttrError> {
    let chain = value_chain(cx, attr)?;
    if contexts.is_empty() || chain.is_empty() {
        return Ok(false);
    }
    for entry in chain {
        let Some(r) = entry else {
            return Ok(false);
        };
        for &context in contexts {
            match write_target_at(sys, r, context, WriteOp::SetBase, cx)? {
                WriteTarget::NotWritable => return Ok(false),
                WriteTarget::PlainNoOp => {}
                WriteTarget::Storage(s) => storage::set_base_of(s, value, suppress_notify, cx)?,
            }
        }
    }
    Ok(true)
}

/// The two steps of the apply loop that belong to the evaluator (W3-ATTREVAL): the value of an effect's
/// initialization data, and an attribute's context. Production code uses [`Chains`] only; the seam lets the loop be
/// tested on its own.
trait EvalSteps {
    fn value(
        &self,
        sys: &AttributeSystem,
        data: &InitData,
        source: Option<ObjRef>,
        override_source: Option<ObjRef>,
        cx: &mut EvalCx<'_>,
    ) -> Result<f32, AttrError>;

    fn context(
        &self,
        sys: &AttributeSystem,
        attr: ObjRef,
        source: Option<ObjRef>,
        cx: &mut EvalCx<'_>,
    ) -> Result<Option<ObjRef>, AttrError>;
}

/// The evaluator and the context chain of the one [`AttributeSystem`].
struct Chains;

impl EvalSteps for Chains {
    fn value(
        &self,
        sys: &AttributeSystem,
        data: &InitData,
        source: Option<ObjRef>,
        override_source: Option<ObjRef>,
        cx: &mut EvalCx<'_>,
    ) -> Result<f32, AttrError> {
        sys.evaluate_init(data, source, override_source, cx)
    }

    fn context(
        &self,
        sys: &AttributeSystem,
        attr: ObjRef,
        source: Option<ObjRef>,
        cx: &mut EvalCx<'_>,
    ) -> Result<Option<ObjRef>, AttrError> {
        sys.resolve_context(attr, source, cx)
    }
}

/// A new `Core.AttributeModifier` with `Type` and `Value` set, outer the context source.
///
/// Its name is the class name without a number: the per-class numbering of objects made at run time is the VM's
/// (`Vm::instantiate`), which `ow-attr` cannot reach; nothing in the rules reads a modifier's name (open item).
fn new_modifier(
    cx: &mut EvalCx<'_>,
    outer: Option<ObjRef>,
    kind: ModifierType,
    value: f32,
) -> Result<ObjRef, AttrError> {
    let WorldParts { space, defs, .. } = cx.world.parts();
    // A class the space has laid out is used as it is. One it only declares (a stack property of a store-built class
    // names the modifier class without laying it out) or does not know is laid out through the store, which defines
    // it in the space (`DefStore::class_id`); without a store neither can be used.
    let laid_out = space
        .classes
        .by_path(ATTRIBUTE_MODIFIER_CLASS)
        .filter(|c| space.classes.layout(*c).is_defined());
    let class = match (laid_out, defs) {
        (Some(c), _) => c,
        (None, Some(defs)) => defs.class_id(space, ATTRIBUTE_MODIFIER_CLASS)?,
        (None, None) => {
            return Err(bad(format!(
                "no class {ATTRIBUTE_MODIFIER_CLASS} in a world without a definition store"
            )));
        }
    };
    // Validate scalar Type & Value declarations before allocating so malformed modifier classes fail write-free.
    let missing = || bad(format!("{ATTRIBUTE_MODIFIER_CLASS} has no Type or Value"));
    let type_prop = space.prop(class, "Type").ok_or_else(missing)?;
    let value_prop = space.prop(class, "Value").ok_or_else(missing)?;
    let type_decl = space.classes.decl(type_prop).ok_or_else(missing)?;
    let value_decl = space.classes.decl(value_prop).ok_or_else(missing)?;
    let raw = kind as u8;
    let type_value = match (&type_decl.kind, type_decl.array_dim) {
        (PropKind::Int | PropKind::IntAttribute, 1) => Value::Int(i32::from(raw)),
        (PropKind::Byte { .. } | PropKind::ByteAttribute { .. }, 1) => Value::Byte(raw),
        _ => {
            return Err(bad(format!(
                "{ATTRIBUTE_MODIFIER_CLASS}.Type is not declared as a scalar byte or int"
            )));
        }
    };
    if value_decl.array_dim != 1 || !matches!(value_decl.kind, PropKind::Float | PropKind::FloatAttribute) {
        return Err(bad(format!(
            "{ATTRIBUTE_MODIFIER_CLASS}.Value is not declared as a scalar float"
        )));
    }
    let m = space.alloc(
        class,
        "AttributeModifier",
        outer,
        ow_object::heap::Origin::Runtime,
    )?;
    space.write(m, PropAddr::scalar(type_prop), type_value)?;
    space.write(m, PropAddr::scalar(value_prop), Value::Float(value))?;
    Ok(m)
}

/// One modifier object an apply call made, and what may hold it.
struct Made {
    modifier: ObjRef,
    attr: ObjRef,
    /// The context it was offered to, once resolved.
    context: Option<ObjRef>,
    /// A stack may hold it (see [`add_chain`]).
    on_stack: bool,
    /// It is in the call's records.
    recorded: bool,
}

/// The apply loop of NATIVE_ATTRIBUTES.md section 7, per entry in order:
/// 1. the value: `EvaluateInitializationData(BaseModifierValue, ContextSource, Override)`, once, now (also for an
///    entry without an attribute, as the script evaluates it before resolving, so its random variance draws);
/// 2. an entry without `AttributeToModify` is skipped;
/// 3. a new modifier object with the entry's type and that value;
/// 4. the context: the override's if one was given and it resolves, else the source's;
/// 5. with a context and a successful `AddAttributeModifier`, a record (context, attribute, modifier).
///
/// One pass, in entry order: a later entry's value may read what an earlier one changed.
///
/// A failed entry leaves no record, as in the game. A modifier that no stack holds and no record names is freed at
/// the end (nothing else can hold it; the script leaves it to the garbage collector), all in one heap walk.
///
/// **An `Err`** (a step that is `NotYet`, a data error) is not a game outcome but this port refusing to go on, so the
/// call cleans up before it returns the error: every modifier it made that a stack may hold or a record names is
/// removed again through its attribute's chain (the records, and a modifier a chain stored without a record), then
/// every modifier it made is freed. An `Err` therefore leaves no stack modifier from the call. Plain edits stay, as
/// they stay in the game (a plain remove is a no-op). A modifier whose cleanup removal fails is not freed (a stack may
/// still hold it), and the original error is returned. The no-rollback rule of architecture 3.5 is about a chain's
/// outcome and is untouched: on `Ok`, a chain that failed after an earlier resolver stored the modifier leaves it
/// stored.
fn apply_with(
    sys: &AttributeSystem,
    steps: &dyn EvalSteps,
    effects: &[EffectData],
    source: Option<ObjRef>,
    override_source: Option<ObjRef>,
    cx: &mut EvalCx<'_>,
) -> Result<Applied, AttrError> {
    let mut applied = Applied::default();
    let mut made = Vec::new();
    let sources = (source, override_source);
    let run = apply_entries(sys, steps, effects, sources, cx, &mut applied, &mut made);
    let mut free = Vec::new();
    match run {
        Ok(()) => {
            let unheld = made.iter().filter(|m| !m.on_stack && !m.recorded);
            free.extend(unheld.map(|m| m.modifier));
            free_all(cx, &free)?;
            Ok(applied)
        }
        Err(e) => {
            for m in &made {
                let removed = match m.context {
                    Some(context) if m.on_stack || m.recorded => {
                        remove_modifier(sys, m.attr, Some(context), m.modifier, false, cx).is_ok()
                    }
                    _ => true,
                };
                if removed || !m.on_stack {
                    free.push(m.modifier);
                }
            }
            // A failure of the cleanup itself is not returned: the caller's question is the first error.
            let _ = free_all(cx, &free);
            Err(e)
        }
    }
}

/// The entries of [`apply_with`], keeping every modifier made in `made` as it goes.
fn apply_entries(
    sys: &AttributeSystem,
    steps: &dyn EvalSteps,
    effects: &[EffectData],
    (source, override_source): (Option<ObjRef>, Option<ObjRef>),
    cx: &mut EvalCx<'_>,
    applied: &mut Applied,
    made: &mut Vec<Made>,
) -> Result<(), AttrError> {
    for effect in effects {
        let value = steps.value(
            sys,
            &effect.base_modifier_value,
            source,
            override_source,
            cx,
        )?;
        let Some(attr) = effect.attribute_to_modify else {
            continue;
        };
        let modifier = new_modifier(cx, source, effect.modifier_type, value)?;
        let this = made.len();
        made.push(Made {
            modifier,
            attr,
            context: None,
            on_stack: false,
            recorded: false,
        });
        let mut context = None;
        if override_source.is_some() {
            context = steps.context(sys, attr, override_source, cx)?;
        }
        if context.is_none() {
            context = steps.context(sys, attr, source, cx)?;
        }
        let Some(context) = context else {
            continue;
        };
        made[this].context = Some(context);
        let mut on_stack = false;
        let added = add_chain(sys, attr, Some(context), modifier, false, cx, &mut on_stack);
        made[this].on_stack = on_stack;
        if added?.succeeded() {
            made[this].recorded = true;
            applied.0.push(AppliedEffect {
                context,
                attribute: attr,
                modifier,
            });
        }
    }
    Ok(())
}

/// Frees `objects` in one heap walk (`ObjectSpace::free_many`); nothing for an empty list.
fn free_all(cx: &mut EvalCx<'_>, objects: &[ObjRef]) -> Result<(), AttrError> {
    if !objects.is_empty() {
        cx.world.parts().space.free_many(objects)?;
    }
    Ok(())
}

/// [`AttributeSystem::apply_effects`].
pub(crate) fn apply_effects(
    sys: &AttributeSystem,
    effects: &[EffectData],
    source: Option<ObjRef>,
    override_source: Option<ObjRef>,
    cx: &mut EvalCx<'_>,
) -> Result<Applied, AttrError> {
    apply_with(sys, &Chains, effects, source, override_source, cx)
}

/// [`AttributeSystem::remove_effects`]: every record's modifier removed from its context through the attribute's
/// chain, in record order, whatever each removal answers; the records are consumed (the script empties the array).
/// A removal that fails does not stop the others: every record is tried, and the first error is returned at the end.
/// The modifier objects are not freed: a script copy of the records may still name them.
pub(crate) fn remove_effects(
    sys: &AttributeSystem,
    applied: Applied,
    cx: &mut EvalCx<'_>,
) -> Result<(), AttrError> {
    let mut first = None;
    for record in applied.0 {
        let removed = remove_modifier(
            sys,
            record.attribute,
            Some(record.context),
            record.modifier,
            false,
            cx,
        );
        if let Err(e) = removed {
            first.get_or_insert(e);
        }
    }
    first.map_or(Ok(()), Err)
}

#[cfg(test)]
pub(crate) mod fixture {
    //! A synthetic world for the effect and storage tests (rule 9: invented classes, names and values only). It has
    //! no definition store, so every definition is a plain runtime object. The value resolvers are W3-ATTREVAL's
    //! (`value_resolvers::register`), the writable one being `Engine.ObjectPropertyAttributeValueResolver`. Two
    //! classes are the tests' own: a read-only value resolver, and a context resolver answering its source (W3-ATTRCTX's
    //! classes are not on main yet).

    use ow_core::NotYet;
    use ow_core::rand::{CrtStream, Rand15};
    use ow_object::heap::{ObjectSpace, Origin};
    use ow_object::ids::{ClassId, ObjRef, PropAddr, PropId};
    use ow_object::layout::{PropKind, PropertyDecl};
    use ow_object::value::Value;

    use crate::api::{
        AttrError, AttrWorld, ContextResolver, EvalCx, GlobalSlots, NumForms, ValueResolver,
        WorldParts,
    };
    use crate::registry::AttributeSystem;
    use crate::storage::{self, Notified};
    use crate::value_resolvers;

    pub(crate) const STACK: u64 = PropertyDecl::STACK_ATTRIBUTE;
    pub(crate) const PLAIN: u64 = PropertyDecl::PLAIN_ATTRIBUTE;
    pub(crate) const NOTIFY: u64 = PropertyDecl::NOTIFY;

    /// The test world: a space, the global slots, no generator, and a log of every notification with what the
    /// owner's override did.
    pub(crate) struct World {
        pub space: ObjectSpace,
        pub slots: GlobalSlots,
        pub notified: Vec<(ObjRef, String, Notified)>,
    }

    impl AttrWorld for World {
        fn parts(&mut self) -> WorldParts<'_> {
            WorldParts::new(&mut self.space, None)
        }
        fn globals(&mut self) -> Result<ObjRef, AttrError> {
            Err(NotYet::layer_absent("the engine globals object", "ow-world", "test world").into())
        }
        fn game_info(&mut self) -> Result<Option<ObjRef>, AttrError> {
            Ok(None)
        }
        fn global_slots(&mut self) -> &mut GlobalSlots {
            &mut self.slots
        }
        fn attribute_changed(
            &mut self,
            owner: ObjRef,
            value_prop: PropId,
            _forms: NumForms,
        ) -> Result<(), AttrError> {
            let done = storage::owner_notification(&mut self.space, owner, value_prop)?;
            let name = self.space.classes.decl(value_prop).map(|d| d.name).unwrap();
            let name = self.space.names.text(name).into_owned();
            self.notified.push((owner, name, done));
            Ok(())
        }
        fn rng(&mut self, _s: CrtStream) -> Result<&mut dyn Rand15, AttrError> {
            Err(NotYet::layer_absent("a random source", "ow-world", "test world").into())
        }
    }

    /// A resolver that answers a number and takes no writes (the class default storage), as a constant does.
    pub(crate) struct ReadOnly;

    impl ValueResolver for ReadOnly {
        fn value(
            &self,
            _sys: &AttributeSystem,
            _resolver: ObjRef,
            _context: ObjRef,
            _previous: f32,
            _cx: &mut EvalCx<'_>,
        ) -> Result<f32, AttrError> {
            Ok(1.0)
        }
    }

    /// A context resolver answering its source, the first step of every test chain.
    pub(crate) struct Source;

    impl ContextResolver for Source {
        fn resolve(
            &self,
            _sys: &AttributeSystem,
            _resolver: ObjRef,
            _attr: ObjRef,
            source: Option<ObjRef>,
            _cx: &mut EvalCx<'_>,
        ) -> Result<Option<ObjRef>, AttrError> {
            Ok(source)
        }
    }

    pub(crate) fn system() -> AttributeSystem {
        value_resolvers::register(AttributeSystem::new_empty())
            .unwrap()
            .with_value_resolver("Test.ReadOnlyValueResolver", ReadOnly)
            .unwrap()
            .with_context_resolver("Test.SourceContextResolver", Source)
            .unwrap()
    }

    pub(crate) struct Classes {
        pub object: ClassId,
        pub modifier: ClassId,
        pub definition: ClassId,
        pub named: ClassId,
        pub source: ClassId,
        pub read_only: ClassId,
        pub unread: ClassId,
        pub weapon: ClassId,
        pub pool: ClassId,
        pub skill: ClassId,
    }

    fn decl(space: &mut ObjectSpace, name: &str, kind: PropKind, flags: u64) -> PropertyDecl {
        PropertyDecl::new(space.names.intern(name), kind).with_flags(flags)
    }

    /// The three declarations of attribute `name`: value, `<name>BaseValue`, `<name>ModifierStack`.
    fn triple(
        space: &mut ObjectSpace,
        name: &str,
        int: bool,
        notify: u64,
        m: ClassId,
    ) -> Vec<PropertyDecl> {
        let kind = if int {
            PropKind::IntAttribute
        } else {
            PropKind::FloatAttribute
        };
        let stack = PropKind::Array(Box::new(PropKind::Object { class: m }));
        vec![
            decl(space, name, kind.clone(), STACK | notify),
            decl(space, &format!("{name}BaseValue"), kind, PLAIN),
            decl(space, &format!("{name}ModifierStack"), stack, 0),
        ]
    }

    fn link(space: &mut ObjectSpace, c: ClassId, name: &str) {
        let v = space.names.intern(name);
        let b = space.names.intern(&format!("{name}BaseValue"));
        let s = space.names.intern(&format!("{name}ModifierStack"));
        space.classes.link_attribute(c, v, b, s).unwrap();
    }

    pub(crate) fn world() -> (World, Classes) {
        let mut space = ObjectSpace::new();
        let object = space.classes.define("Core.Object", None, vec![]).unwrap();
        let define = |space: &mut ObjectSpace, path: &str, props: Vec<PropertyDecl>| {
            space.classes.define(path, Some(object), props).unwrap()
        };
        let props = vec![
            decl(&mut space, "Type", PropKind::Byte { enum_: None }, 0),
            decl(&mut space, "Value", PropKind::Float, 0),
        ];
        let modifier = define(&mut space, "Core.AttributeModifier", props);
        let chain = PropKind::Array(Box::new(PropKind::Object { class: object }));
        let props = vec![
            decl(&mut space, "ContextResolverChain", chain.clone(), 0),
            decl(&mut space, "ValueResolverChain", chain, 0),
        ];
        let definition = define(&mut space, "Test.AttributeDefinition", props);
        let props = vec![decl(&mut space, "PropertyName", PropKind::Name, 0)];
        let named = define(
            &mut space,
            "Engine.ObjectPropertyAttributeValueResolver",
            props,
        );
        let source = define(&mut space, "Test.SourceContextResolver", vec![]);
        let read_only = define(&mut space, "Test.ReadOnlyValueResolver", vec![]);
        let unread = define(&mut space, "Test.UnreadValueResolver", vec![]);

        let mut props = triple(&mut space, "InstantHitDamage", false, 0, modifier);
        props.extend(triple(&mut space, "ClipSize", true, NOTIFY, modifier));
        props.push(decl(&mut space, "ReloadCnt", PropKind::Int, PLAIN));
        props.push(decl(&mut space, "Spread", PropKind::Float, 0));
        // A stack-flagged property whose companions were never linked: the record's "stack not found".
        props.push(decl(&mut space, "Broken", PropKind::FloatAttribute, STACK));
        props.push(decl(&mut space, "Flagged", PropKind::Bool, PLAIN));
        let weapon = define(&mut space, "Test.Weapon", props);
        link(&mut space, weapon, "InstantHitDamage");
        link(&mut space, weapon, "ClipSize");

        let mut props = vec![decl(
            &mut space,
            "CurrentValue",
            PropKind::FloatAttribute,
            PLAIN | NOTIFY,
        )];
        props.extend(triple(&mut space, "MinValue", false, 0, modifier));
        props.extend(triple(&mut space, "MaxValue", false, 0, modifier));
        let pool = define(&mut space, "Engine.ResourcePool", props);
        link(&mut space, pool, "MinValue");
        link(&mut space, pool, "MaxValue");

        let mut props = triple(&mut space, "Grade", true, NOTIFY, modifier);
        props.push(decl(
            &mut space,
            "bForceRefreshModifiersNextTick",
            PropKind::Bool,
            0,
        ));
        let skill = define(&mut space, "Test.Skill", props);
        link(&mut space, skill, "Grade");

        let w = World {
            space,
            slots: GlobalSlots::default(),
            notified: Vec::new(),
        };
        let c = Classes {
            object,
            modifier,
            definition,
            named,
            source,
            read_only,
            unread,
            weapon,
            pool,
            skill,
        };
        (w, c)
    }

    impl World {
        pub(crate) fn obj(&mut self, c: ClassId, name: &str) -> ObjRef {
            self.space.alloc(c, name, None, Origin::Runtime).unwrap()
        }

        fn addr(&self, o: ObjRef, prop: &str) -> PropAddr {
            let class = self.space.heap.get(o).unwrap().class;
            PropAddr::scalar(self.space.prop(class, prop).unwrap())
        }

        pub(crate) fn get(&self, o: ObjRef, prop: &str) -> Value {
            self.space.read(o, self.addr(o, prop)).unwrap().clone()
        }

        pub(crate) fn set(&mut self, o: ObjRef, prop: &str, v: Value) {
            let a = self.addr(o, prop);
            self.space.write(o, a, v).unwrap();
        }

        /// A stack attribute's base and value set to `base` (as a fresh object has them).
        pub(crate) fn base(&mut self, o: ObjRef, prop: &str, base: Value) {
            self.set(o, &format!("{prop}BaseValue"), base.clone());
            self.set(o, prop, base);
        }

        /// The modifier objects on `prop`'s stack, in order.
        pub(crate) fn stack(&self, o: ObjRef, prop: &str) -> Vec<ObjRef> {
            match self.get(o, &format!("{prop}ModifierStack")) {
                Value::Array(items) => items
                    .iter()
                    .map(|v| match v {
                        Value::Object(Some(m)) => *m,
                        other => panic!("stack element {other:?}"),
                    })
                    .collect(),
                other => panic!("stack {other:?}"),
            }
        }

        pub(crate) fn modifier(&mut self, c: &Classes, kind: u8, value: f32) -> ObjRef {
            let m = self.obj(c.modifier, "AttributeModifier");
            self.set(m, "Type", Value::Byte(kind));
            self.set(m, "Value", Value::Float(value));
            m
        }

        /// An ObjectProperty resolver object for property `prop`.
        pub(crate) fn resolver(&mut self, c: &Classes, prop: &str) -> ObjRef {
            let r = self.obj(c.named, "ObjectPropertyAttributeValueResolver");
            let n = self.space.names.intern(prop);
            self.set(r, "PropertyName", Value::Name(n));
            r
        }

        /// An attribute definition with value chain `chain`.
        pub(crate) fn attribute(&mut self, c: &Classes, chain: &[Option<ObjRef>]) -> ObjRef {
            let a = self.obj(c.definition, "Att_Test");
            let items = chain.iter().map(|r| Value::Object(*r)).collect();
            self.set(a, "ValueResolverChain", Value::array(items));
            a
        }

        /// An attribute definition whose one resolver names `prop`.
        pub(crate) fn property_attribute(&mut self, c: &Classes, prop: &str) -> ObjRef {
            let r = self.resolver(c, prop);
            self.attribute(c, &[Some(r)])
        }

        /// As [`World::property_attribute`], with a context chain that resolves to the source itself.
        pub(crate) fn resolving_attribute(&mut self, c: &Classes, prop: &str) -> ObjRef {
            let a = self.property_attribute(c, prop);
            let r = self.obj(c.source, "SourceContextResolver");
            self.set(
                a,
                "ContextResolverChain",
                Value::array(vec![Value::Object(Some(r))]),
            );
            a
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use ow_core::Missing;
    use ow_object::heap::ObjectSpace;
    use ow_object::ids::ObjRef;
    use ow_object::value::Value;

    use super::fixture::{Classes, World, system, world};
    use super::*;
    use crate::api::{AttrError, EvalCx, NumForms};
    use crate::stack::CombineForm;
    use crate::storage::Notified;

    const SCALE: u8 = 0;
    const PRE: u8 = 1;
    const POST: u8 = 2;

    fn not_yet(e: AttrError) -> Missing {
        match e {
            AttrError::NotYet(n) => n.missing,
            other => panic!("expected NotYet, got {other:?}"),
        }
    }

    /// A stand-in of the evaluator's two steps, so the loop tests pin the loop alone: a constant initialization value
    /// (constant times scale; anything else is not these tests'), and a fixed table (attribute, source) -> context.
    /// It counts the value evaluations. `apply_effects_runs_through_the_evaluator` runs the real steps.
    struct TestSteps {
        contexts: Vec<(ObjRef, Option<ObjRef>, ObjRef)>,
        evaluated: Cell<usize>,
    }

    impl TestSteps {
        fn new(contexts: Vec<(ObjRef, Option<ObjRef>, ObjRef)>) -> Self {
            TestSteps {
                contexts,
                evaluated: Cell::new(0),
            }
        }
    }

    impl EvalSteps for TestSteps {
        fn value(
            &self,
            _sys: &AttributeSystem,
            data: &InitData,
            _source: Option<ObjRef>,
            _override_source: Option<ObjRef>,
            _cx: &mut EvalCx<'_>,
        ) -> Result<f32, AttrError> {
            self.evaluated.set(self.evaluated.get() + 1);
            if data.base_value_attribute.is_some() || data.initialization_definition.is_some() {
                return Err(ow_core::NotYet::not_ported(
                    "a test value that is not a constant",
                    "test",
                )
                .into());
            }
            Ok(data.base_value_constant * data.base_value_scale_constant)
        }
        fn context(
            &self,
            _sys: &AttributeSystem,
            attr: ObjRef,
            source: Option<ObjRef>,
            _cx: &mut EvalCx<'_>,
        ) -> Result<Option<ObjRef>, AttrError> {
            Ok(self
                .contexts
                .iter()
                .find(|(a, s, _)| *a == attr && *s == source)
                .map(|(_, _, c)| *c))
        }
    }

    fn effect(attr: Option<ObjRef>, kind: ModifierType, value: f32) -> EffectData {
        EffectData::new(attr, kind, InitData::constant(value))
    }

    fn add(w: &mut World, attr: ObjRef, ctx: Option<ObjRef>, m: ObjRef) -> AddModifierOutcome {
        let sys = system();
        sys.add_modifier(attr, ctx, m, false, &mut EvalCx::new(w))
            .unwrap()
    }

    fn remove(
        w: &mut World,
        attr: ObjRef,
        ctx: Option<ObjRef>,
        m: ObjRef,
    ) -> RemoveModifierOutcome {
        let sys = system();
        sys.remove_modifier(attr, ctx, m, false, &mut EvalCx::new(w))
            .unwrap()
    }

    fn apply(
        w: &mut World,
        steps: &TestSteps,
        effects: &[EffectData],
        source: Option<ObjRef>,
        override_source: Option<ObjRef>,
    ) -> Applied {
        let sys = system();
        apply_with(
            &sys,
            steps,
            effects,
            source,
            override_source,
            &mut EvalCx::new(w),
        )
        .unwrap()
    }

    fn weapon(w: &mut World, c: &Classes) -> ObjRef {
        let gun = w.obj(c.weapon, "Gun");
        w.base(gun, "InstantHitDamage", Value::Float(10.0));
        w.base(gun, "ClipSize", Value::Int(12));
        gun
    }

    #[test]
    fn a_stack_add_recomputes_and_refuses_the_same_modifier_twice() {
        let (mut w, c) = world();
        let gun = weapon(&mut w, &c);
        let attr = w.property_attribute(&c, "InstantHitDamage");
        let m = w.modifier(&c, PRE, 2.0);
        assert_eq!(add(&mut w, attr, Some(gun), m), AddModifierOutcome::Added);
        assert_eq!(w.get(gun, "InstantHitDamage"), Value::Float(12.0));
        assert_eq!(
            add(&mut w, attr, Some(gun), m),
            AddModifierOutcome::Duplicate
        );
        assert_eq!(w.stack(gun, "InstantHitDamage"), vec![m]);
        // The base companion is never the computed value.
        assert_eq!(w.get(gun, "InstantHitDamageBaseValue"), Value::Float(10.0));
        // A modifier object's Value is read at each recompute: a later change shows at the next one.
        w.set(m, "Value", Value::Float(4.0));
        let other = w.modifier(&c, POST, 1.0);
        add(&mut w, attr, Some(gun), other);
        assert_eq!(w.get(gun, "InstantHitDamage"), Value::Float(15.0));
    }

    #[test]
    fn a_remove_takes_every_copy_and_an_absent_modifier_is_false() {
        let (mut w, c) = world();
        let gun = weapon(&mut w, &c);
        let attr = w.property_attribute(&c, "InstantHitDamage");
        let m = w.modifier(&c, PRE, 1.0);
        let keep = w.modifier(&c, POST, 0.5);
        // A stack loaded with one modifier twice (only the add refuses a duplicate).
        let items = vec![
            Value::Object(Some(m)),
            Value::Object(Some(keep)),
            Value::Object(Some(m)),
        ];
        w.set(gun, "InstantHitDamageModifierStack", Value::array(items));
        let removed = RemoveModifierOutcome::Removed { count: 2 };
        assert_eq!(remove(&mut w, attr, Some(gun), m), removed);
        assert_eq!(w.stack(gun, "InstantHitDamage"), vec![keep]);
        assert_eq!(w.get(gun, "InstantHitDamage"), Value::Float(10.5));
        let absent = remove(&mut w, attr, Some(gun), m);
        assert_eq!(absent, RemoveModifierOutcome::NotPresent);
        assert_eq!(w.get(gun, "InstantHitDamage"), Value::Float(10.5));
    }

    /// `weapon_gen_test.py` `test_modifier_stack_and_card_rounding` and
    /// `test_damage_stack_terms_rebuild_the_card_damage`: the weapon type's effects first, then the parts in slot
    /// order (body, grip). The type's PostAdd is `Weapon_Is_Acme * 3` there, an attribute read that is the
    /// evaluator's; here it is the constant 3 it evaluates to.
    #[test]
    fn weapon_part_effects_apply_in_slot_order() {
        let (mut w, c) = world();
        let gun = weapon(&mut w, &c);
        let damage = w.property_attribute(&c, "InstantHitDamage");
        let clip = w.property_attribute(&c, "ClipSize");
        let type_effects = [effect(Some(damage), ModifierType::PostAdd, 3.0)];
        let body = [
            effect(Some(damage), ModifierType::Scale, -0.2),
            effect(Some(clip), ModifierType::Scale, -0.2),
        ];
        let grip = [
            effect(Some(damage), ModifierType::Scale, 0.5),
            effect(Some(damage), ModifierType::PreAdd, 2.0),
        ];
        let steps = TestSteps::new(vec![(damage, Some(gun), gun), (clip, Some(gun), gun)]);
        let mut records = Vec::new();
        for slot in [&type_effects[..], &body[..], &grip[..]] {
            records.extend(apply(&mut w, &steps, slot, Some(gun), None).0);
        }
        // (10 + 2) * (1 + 0.5) / (1 + 0.2f) + 3 = 17.99999996 -> 18; clip 12 / (1 + 0.2f) = 9.99999998 -> 9.
        assert_eq!(w.get(gun, "InstantHitDamage"), Value::Float(18.0));
        assert_eq!(w.get(gun, "ClipSize"), Value::Int(9));
        let order: Vec<ObjRef> = records
            .iter()
            .filter(|r| r.attribute == damage)
            .map(|r| r.modifier)
            .collect();
        assert_eq!(w.stack(gun, "InstantHitDamage"), order);
        assert_eq!(records.len(), 5);

        // Stage 8 picks the grip without effects: 10 / (1 + 0.2f) + 3 = 11.333333015.
        let (mut w, c) = world();
        let gun = weapon(&mut w, &c);
        let damage = w.property_attribute(&c, "InstantHitDamage");
        let steps = TestSteps::new(vec![(damage, Some(gun), gun)]);
        let effects = [
            effect(Some(damage), ModifierType::PostAdd, 3.0),
            effect(Some(damage), ModifierType::Scale, -0.2),
        ];
        apply(&mut w, &steps, &effects, Some(gun), None);
        let Value::Float(late) = w.get(gun, "InstantHitDamage") else {
            panic!("a float attribute");
        };
        assert_eq!(f64::from(late), 11.333_333_015_441_895);
    }

    /// The recompute takes the caller's combine form: the VM's 5F form gives another clip size for the same stack.
    #[test]
    fn the_recompute_uses_the_callers_combine_form() {
        let (mut w, c) = world();
        let gun = weapon(&mut w, &c);
        let clip = w.property_attribute(&c, "ClipSize");
        let m = w.modifier(&c, SCALE, -0.2);
        let forms = NumForms {
            combine: CombineForm::Vm5F,
            ..NumForms::default()
        };
        let sys = system();
        let mut cx = EvalCx::new(&mut w).with_forms(forms);
        sys.add_modifier(clip, Some(gun), m, true, &mut cx).unwrap();
        // All single precision: 12 * (1 / 1.2f) rounds to 10.0f, truncated to 10 (WeaponGen gives 9).
        assert_eq!(w.get(gun, "ClipSize"), Value::Int(10));
    }

    /// `weapon_gen_test.py` `test_accuracy_pool_goes_through_the_modifier_stack`: a part's PreAdd and Scale on the
    /// pool's minimum count; an effect aimed at another attribute does not land there.
    #[test]
    fn external_effects_land_on_the_pool_minimum() {
        let (mut w, c) = world();
        let gun = weapon(&mut w, &c);
        let pool = w.obj(c.pool, "AccuracyPool");
        w.base(pool, "MinValue", Value::Float(2.0));
        w.base(pool, "MaxValue", Value::Float(10.0));
        let min = w.property_attribute(&c, "MinValue");
        let damage = w.property_attribute(&c, "InstantHitDamage");
        let effects = [
            effect(Some(min), ModifierType::PreAdd, 0.5),
            effect(Some(min), ModifierType::Scale, 0.5),
            effect(Some(damage), ModifierType::PreAdd, 5.0),
        ];
        let steps = TestSteps::new(vec![(min, Some(gun), pool), (damage, Some(gun), gun)]);
        apply(&mut w, &steps, &effects, Some(gun), None);
        // (2 + 0.5) x (1 + 0.5)
        assert_eq!(w.get(pool, "MinValue"), Value::Float(3.75));
        assert_eq!(w.get(pool, "MaxValue"), Value::Float(10.0));
        assert_eq!(w.get(gun, "InstantHitDamage"), Value::Float(15.0));
    }

    /// `skill_effects_test.py` `test_effect_values`: a Scale 0.25 on one attribute, a PostAdd on another whose value
    /// is an attribute (`Pkg.Runtime` there) times its scale 0.5, and an entry without an attribute, which leaves no
    /// record. The stand-in steps here take 1 for that attribute's value (the loop alone is under test);
    /// `apply_effects_runs_through_the_evaluator` reads a real attribute for it. Each value is evaluated once, at apply
    /// time, and kept on the modifier object.
    #[test]
    fn skill_effect_entries_apply_in_order_and_skip_one_without_an_attribute() {
        let (mut w, c) = world();
        let controller = w.obj(c.object, "Controller");
        let gun = weapon(&mut w, &c);
        let a = w.property_attribute(&c, "InstantHitDamage");
        let b = w.property_attribute(&c, "ClipSize");
        let mut b_value = InitData::constant(1.0);
        b_value.base_value_scale_constant = 0.5;
        let effects = [
            effect(Some(a), ModifierType::Scale, 0.25),
            EffectData::new(Some(b), ModifierType::PostAdd, b_value),
            effect(None, ModifierType::Scale, 0.0),
        ];
        let steps = TestSteps::new(vec![(a, Some(controller), gun), (b, Some(controller), gun)]);
        let before = w.space.heap.len();
        let applied = apply(&mut w, &steps, &effects, Some(controller), None);
        assert_eq!(
            steps.evaluated.get(),
            3,
            "the entry without an attribute is evaluated too"
        );
        assert_eq!(
            w.space.heap.len(),
            before + 2,
            "no modifier for the skipped entry"
        );
        let got: Vec<(ObjRef, ObjRef)> =
            applied.0.iter().map(|r| (r.context, r.attribute)).collect();
        assert_eq!(got, vec![(gun, a), (gun, b)]);
        let (ma, mb) = (applied.0[0].modifier, applied.0[1].modifier);
        let fields = |w: &World, m| (w.get(m, "Type"), w.get(m, "Value"));
        assert_eq!(fields(&w, ma), (Value::Byte(SCALE), Value::Float(0.25)));
        assert_eq!(fields(&w, mb), (Value::Byte(POST), Value::Float(0.5)));
        assert_eq!(w.space.heap.get(ma).unwrap().outer, Some(controller));
        assert_eq!(w.get(gun, "InstantHitDamage"), Value::Float(12.5));
        // 12 + 0.5 on an int attribute: truncated, 12.
        assert_eq!(w.get(gun, "ClipSize"), Value::Int(12));
    }

    #[test]
    fn the_override_context_is_tried_first_then_the_source() {
        let (mut w, c) = world();
        let controller = w.obj(c.object, "Controller");
        let item = w.obj(c.object, "Item");
        let on_item = weapon(&mut w, &c);
        let on_controller = weapon(&mut w, &c);
        let item_attr = w.property_attribute(&c, "InstantHitDamage");
        let owner_attr = w.property_attribute(&c, "InstantHitDamage");
        let steps = TestSteps::new(vec![
            (item_attr, Some(item), on_item),
            (item_attr, Some(controller), on_controller),
            (owner_attr, Some(controller), on_controller),
        ]);
        let effects = [
            effect(Some(item_attr), ModifierType::PostAdd, 1.0),
            effect(Some(owner_attr), ModifierType::PostAdd, 2.0),
        ];
        let applied = apply(&mut w, &steps, &effects, Some(controller), Some(item));
        let contexts: Vec<ObjRef> = applied.0.iter().map(|r| r.context).collect();
        assert_eq!(contexts, vec![on_item, on_controller]);
        assert_eq!(w.get(on_item, "InstantHitDamage"), Value::Float(11.0));
        assert_eq!(w.get(on_controller, "InstantHitDamage"), Value::Float(12.0));
    }

    #[test]
    fn a_failed_entry_leaves_no_record_and_frees_its_modifier() {
        let (mut w, c) = world();
        let gun = weapon(&mut w, &c);
        let unresolved = w.property_attribute(&c, "InstantHitDamage");
        let ro = w.obj(c.read_only, "Constant");
        let constant = w.attribute(&c, &[Some(ro)]);
        let steps = TestSteps::new(vec![(constant, Some(gun), gun)]);
        let effects = [
            effect(Some(unresolved), ModifierType::PostAdd, 1.0),
            effect(Some(constant), ModifierType::PostAdd, 1.0),
        ];
        let before = w.space.heap.len();
        let applied = apply(&mut w, &steps, &effects, Some(gun), None);
        assert!(applied.0.is_empty());
        assert_eq!(w.space.heap.len(), before);
        assert_eq!(w.get(gun, "InstantHitDamage"), Value::Float(10.0));
    }

    #[test]
    fn remove_effects_takes_the_modifiers_back_off() {
        let (mut w, c) = world();
        let gun = weapon(&mut w, &c);
        let damage = w.property_attribute(&c, "InstantHitDamage");
        let steps = TestSteps::new(vec![(damage, Some(gun), gun)]);
        let effects = [
            effect(Some(damage), ModifierType::Scale, 0.5),
            effect(Some(damage), ModifierType::PostAdd, 1.0),
        ];
        let applied = apply(&mut w, &steps, &effects, Some(gun), None);
        assert_eq!(w.get(gun, "InstantHitDamage"), Value::Float(16.0));
        let sys = system();
        sys.remove_effects(applied, &mut EvalCx::new(&mut w))
            .unwrap();
        assert_eq!(w.get(gun, "InstantHitDamage"), Value::Float(10.0));
        assert!(w.stack(gun, "InstantHitDamage").is_empty());
    }

    /// NATIVE_ATTRIBUTES.md section 3, the correction to NATIVE_SKILLS: an effect on a plain attribute edits it in
    /// place, and taking the effect back (a respec, a deactivated skill) answers true and leaves the edit.
    #[test]
    fn a_respec_of_a_plain_attribute_keeps_the_edit() {
        let (mut w, c) = world();
        let gun = weapon(&mut w, &c);
        w.set(gun, "ReloadCnt", Value::Int(3));
        let reload = w.property_attribute(&c, "ReloadCnt");
        let steps = TestSteps::new(vec![(reload, Some(gun), gun)]);
        let effects = [effect(Some(reload), ModifierType::PreAdd, 2.5)];
        let applied = apply(&mut w, &steps, &effects, Some(gun), None);
        // 3 + 2.5 = 5.5 on an int: truncated to 5.
        assert_eq!(w.get(gun, "ReloadCnt"), Value::Int(5));
        let m = applied.0[0].modifier;
        let no_op = remove(&mut w, reload, Some(gun), m);
        assert_eq!(no_op, RemoveModifierOutcome::PlainNoOp);
        assert!(no_op.succeeded());
        let sys = system();
        sys.remove_effects(applied, &mut EvalCx::new(&mut w))
            .unwrap();
        assert_eq!(w.get(gun, "ReloadCnt"), Value::Int(5));
        // A plain attribute keeps no stack, so the same modifier edits it again.
        let again = add(&mut w, reload, Some(gun), m);
        assert_eq!(again, AddModifierOutcome::AppliedInPlace);
        assert_eq!(w.get(gun, "ReloadCnt"), Value::Int(7));
    }

    #[test]
    fn a_plain_scale_multiplies_raw_and_an_unknown_type_changes_nothing() {
        let (mut w, c) = world();
        let pool = w.obj(c.pool, "Pool");
        w.base(pool, "MaxValue", Value::Float(1000.0));
        w.set(pool, "CurrentValue", Value::Float(40.0));
        let current = w.property_attribute(&c, "CurrentValue");
        let half = w.modifier(&c, SCALE, 0.5);
        let done = add(&mut w, current, Some(pool), half);
        assert_eq!(done, AddModifierOutcome::AppliedInPlace);
        assert_eq!(
            w.get(pool, "CurrentValue"),
            Value::Float(20.0),
            "no 1 + scale"
        );
        let odd = w.modifier(&c, 7, 5.0);
        let done = add(&mut w, current, Some(pool), odd);
        assert_eq!(done, AddModifierOutcome::AppliedInPlace);
        assert_eq!(w.get(pool, "CurrentValue"), Value::Float(20.0));
        // On a stack the unknown type stays on the array and is left out of the sums.
        let gun = weapon(&mut w, &c);
        let damage = w.property_attribute(&c, "InstantHitDamage");
        assert_eq!(
            add(&mut w, damage, Some(gun), odd),
            AddModifierOutcome::Added
        );
        assert_eq!(w.get(gun, "InstantHitDamage"), Value::Float(10.0));
        assert_eq!(w.stack(gun, "InstantHitDamage"), vec![odd]);
    }

    /// NATIVE_ATTRIBUTES.md section 4: `ResourcePool` clamps `CurrentValue` after a notified change; below the
    /// minimum it becomes the minimum, at or above the maximum the maximum, the min test first.
    #[test]
    fn the_resource_pool_clamps_its_current_value_on_notification() {
        let (mut w, c) = world();
        let pool = w.obj(c.pool, "Pool");
        w.base(pool, "MinValue", Value::Float(0.0));
        w.base(pool, "MaxValue", Value::Float(100.0));
        w.set(pool, "CurrentValue", Value::Float(90.0));
        let current = w.property_attribute(&c, "CurrentValue");
        let plus = w.modifier(&c, POST, 25.0);
        add(&mut w, current, Some(pool), plus);
        assert_eq!(w.get(pool, "CurrentValue"), Value::Float(100.0));
        let clamp = Notified::PoolCurrentValue {
            before: 115.0,
            after: 100.0,
        };
        assert_eq!(w.notified, vec![(pool, "CurrentValue".to_string(), clamp)]);

        let negate = w.modifier(&c, SCALE, -1.0);
        add(&mut w, current, Some(pool), negate);
        assert_eq!(
            w.get(pool, "CurrentValue"),
            Value::Float(0.0),
            "-100 is below the minimum"
        );

        // Suppressed: no notification, so no clamp.
        let sys = system();
        for _ in 0..2 {
            let mut cx = EvalCx::new(&mut w);
            sys.add_modifier(current, Some(pool), plus, true, &mut cx)
                .unwrap();
        }
        assert_eq!(w.get(pool, "CurrentValue"), Value::Float(50.0));
        assert_eq!(w.notified.len(), 2);

        // A minimum above the maximum wins. A change of the maximum is not the clamp's (no notify flag there).
        w.base(pool, "MinValue", Value::Float(80.0));
        w.base(pool, "MaxValue", Value::Float(60.0));
        let zero = w.modifier(&c, POST, 0.0);
        add(&mut w, current, Some(pool), zero);
        assert_eq!(w.get(pool, "CurrentValue"), Value::Float(80.0));
        let max = w.property_attribute(&c, "MaxValue");
        add(&mut w, max, Some(pool), plus);
        assert_eq!(w.get(pool, "CurrentValue"), Value::Float(80.0));
        assert_eq!(w.notified.len(), 3);
    }

    #[test]
    fn a_skill_grade_change_flags_the_refresh_and_non_overriding_owners_are_no_effect() {
        let (mut w, c) = world();
        let skill = w.obj(c.skill, "Skill");
        w.base(skill, "Grade", Value::Int(1));
        let grade = w.property_attribute(&c, "Grade");
        let bonus = w.modifier(&c, POST, 1.0);
        add(&mut w, grade, Some(skill), bonus);
        assert_eq!(w.get(skill, "Grade"), Value::Int(2));
        assert_eq!(
            w.get(skill, "bForceRefreshModifiersNextTick"),
            Value::Bool(true)
        );
        let removed = remove(&mut w, grade, Some(skill), bonus);
        assert_eq!(removed, RemoveModifierOutcome::Removed { count: 1 });
        // `Test.Weapon`'s ClipSize has the NOTIFY flag and is not one of the 8 overriding classes: notified, NoEffect.
        // InstantHitDamage has no NOTIFY flag: no notification at all.
        let gun = weapon(&mut w, &c);
        let clip = w.property_attribute(&c, "ClipSize");
        let damage = w.property_attribute(&c, "InstantHitDamage");
        let m = w.modifier(&c, PRE, 1.0);
        add(&mut w, clip, Some(gun), m);
        add(&mut w, damage, Some(gun), m);
        let seen: Vec<(String, Notified)> =
            w.notified.iter().map(|(_, n, d)| (n.clone(), *d)).collect();
        let flagged = ("Grade".to_string(), Notified::SkillRefreshFlagged);
        let no_effect = ("ClipSize".to_string(), Notified::NoEffect);
        assert_eq!(seen, vec![flagged.clone(), flagged, no_effect]);

        // A `WillowWeapon` subclass clamps `ReloadCnt` to `min(avail, ClipSize)` on `ClipSize` change.
        use ow_object::layout::{PropKind, PropertyDecl};
        let ref_fields = vec![
            PropertyDecl::new(w.space.names.intern("PoolManager"), PropKind::Object { class: c.object }),
            PropertyDecl::new(w.space.names.intern("PoolIndexInManager"), PropKind::Byte { enum_: None }),
            PropertyDecl::new(w.space.names.intern("PoolGUID"), PropKind::Byte { enum_: None }),
            PropertyDecl::new(w.space.names.intern("Data"), PropKind::Object { class: c.object }),
        ];
        let pool_ref = w
            .space
            .classes
            .define_struct("Engine.Actor.ResourcePoolReference", None, ref_fields)
            .unwrap();
        let ww_props = vec![
            PropertyDecl::new(w.space.names.intern("InvManager"), PropKind::Object { class: c.object }),
            PropertyDecl::new(w.space.names.intern("AmmoPool"), PropKind::Struct(pool_ref)),
            PropertyDecl::new(w.space.names.intern("bUseOverheatBehavior"), PropKind::Bool),
            PropertyDecl::new(w.space.names.intern("StoredAmmo"), PropKind::Int),
            PropertyDecl::new(w.space.names.intern("OverheatAmmo"), PropKind::Int),
        ];
        let ww_cls = w
            .space
            .classes
            .define("WillowGame.WillowWeapon", Some(c.weapon), ww_props)
            .unwrap();
        let ww = w.obj(ww_cls, "RealGun");
        w.base(ww, "ClipSize", Value::Int(12));
        w.set(ww, "ReloadCnt", Value::Int(10));
        w.set(ww, "StoredAmmo", Value::Int(30));
        let shrink = w.modifier(&c, PRE, -4.0);
        add(&mut w, clip, Some(ww), shrink);
        assert_eq!(w.get(ww, "ClipSize"), Value::Int(8));
        assert_eq!(w.get(ww, "ReloadCnt"), Value::Int(8));
        assert_eq!(
            w.notified.last(),
            Some(&(
                ww,
                "ClipSize".to_string(),
                Notified::WeaponClipSize {
                    before: 10,
                    after: 8,
                }
            ))
        );
    }

    #[test]
    fn the_chain_answers_by_its_last_resolver_without_rollback() {
        let (mut w, c) = world();
        let gun = weapon(&mut w, &c);
        let m = w.modifier(&c, PRE, 1.0);
        let named = w.resolver(&c, "InstantHitDamage");
        let ro = w.obj(c.read_only, "Constant");
        let unread = w.obj(c.unread, "Unread");
        let refused = AddModifierOutcome::Refused;

        let attr = w.property_attribute(&c, "InstantHitDamage");
        assert_eq!(add(&mut w, attr, None, m), refused(Refusal::NoContext));
        let empty = w.attribute(&c, &[]);
        let got = add(&mut w, empty, Some(gun), m);
        assert_eq!(got, refused(Refusal::NoValueResolvers));
        let null = w.attribute(&c, &[None, Some(named)]);
        assert_eq!(
            add(&mut w, null, Some(gun), m),
            refused(Refusal::NullResolver)
        );
        let constant = w.attribute(&c, &[Some(ro)]);
        assert_eq!(
            add(&mut w, constant, Some(gun), m),
            refused(Refusal::NotWritable)
        );
        let got = remove(&mut w, constant, Some(gun), m);
        assert_eq!(got, RemoveModifierOutcome::Refused(Refusal::NotWritable));
        // A property that is not an attribute: the property-level answer is false.
        let spread = w.property_attribute(&c, "Spread");
        assert_eq!(
            add(&mut w, spread, Some(gun), m),
            refused(Refusal::NotWritable)
        );
        // An unregistered non-cooked resolver class is NotPorted, not a false.
        let odd = w.attribute(&c, &[Some(unread)]);
        let sys = system();
        let e = sys
            .add_modifier(odd, Some(gun), m, false, &mut EvalCx::new(&mut w))
            .unwrap_err();
        assert_eq!(not_yet(e), Missing::NotPorted);
        assert_eq!(w.get(gun, "InstantHitDamage"), Value::Float(10.0));

        // Writable, then read-only: the chain fails, and the first resolver's add stays.
        let two = w.attribute(&c, &[Some(named), Some(ro)]);
        assert_eq!(
            add(&mut w, two, Some(gun), m),
            refused(Refusal::NotWritable)
        );
        assert_eq!(w.get(gun, "InstantHitDamage"), Value::Float(11.0));
        assert_eq!(w.stack(gun, "InstantHitDamage"), vec![m]);
    }

    #[test]
    fn a_missing_stack_and_a_bad_modifier_are_data_errors_that_write_nothing() {
        let (mut w, c) = world();
        let gun = weapon(&mut w, &c);
        let m = w.modifier(&c, PRE, 1.0);
        let sys = system();
        let broken = w.property_attribute(&c, "Broken");
        let e = sys
            .add_modifier(broken, Some(gun), m, false, &mut EvalCx::new(&mut w))
            .unwrap_err();
        let stack_missing = matches!(&e, AttrError::BadData { reason } if reason.contains("Modifier stack not found"));
        assert!(stack_missing, "{e:?}");
        let flagged = w.property_attribute(&c, "Flagged");
        let e = sys
            .add_modifier(flagged, Some(gun), m, false, &mut EvalCx::new(&mut w))
            .unwrap_err();
        assert!(matches!(e, AttrError::BadData { .. }), "{e:?}");
        // An object of another class handed in as the modifier: refused before anything is written.
        let stranger = w.obj(c.object, "Stranger");
        let damage = w.property_attribute(&c, "InstantHitDamage");
        let e = sys
            .add_modifier(damage, Some(gun), stranger, false, &mut EvalCx::new(&mut w))
            .unwrap_err();
        assert!(matches!(e, AttrError::BadData { .. }));
        assert!(w.stack(gun, "InstantHitDamage").is_empty());
        // Not an attribute definition at all.
        let e = sys
            .add_modifier(gun, Some(gun), m, false, &mut EvalCx::new(&mut w))
            .unwrap_err();
        assert!(matches!(e, AttrError::BadData { .. }));
    }

    #[test]
    fn set_base_writes_every_context_and_stops_at_the_first_failure() {
        let (mut w, c) = world();
        let one = weapon(&mut w, &c);
        let two = weapon(&mut w, &c);
        let damage = w.property_attribute(&c, "InstantHitDamage");
        let m = w.modifier(&c, POST, 1.0);
        add(&mut w, damage, Some(one), m);
        let sys = system();
        let set = |w: &mut World, attr, contexts: &[ObjRef], v| {
            set_base_in(&sys, attr, contexts, v, false, &mut EvalCx::new(w)).unwrap()
        };
        assert!(set(&mut w, damage, &[one, two], 20.0));
        assert_eq!(w.get(one, "InstantHitDamageBaseValue"), Value::Float(20.0));
        assert_eq!(
            w.get(one, "InstantHitDamage"),
            Value::Float(21.0),
            "recomputed from the stack"
        );
        assert_eq!(w.get(two, "InstantHitDamage"), Value::Float(20.0));
        // An int base truncates; the Grade change notifies.
        let skill = w.obj(c.skill, "Skill");
        let grade = w.property_attribute(&c, "Grade");
        assert!(set(&mut w, grade, &[skill], 3.9));
        let grade_now = (w.get(skill, "GradeBaseValue"), w.get(skill, "Grade"));
        assert_eq!(grade_now, (Value::Int(3), Value::Int(3)));
        assert_eq!(
            w.get(skill, "bForceRefreshModifiersNextTick"),
            Value::Bool(true)
        );
        // No context, no resolver: false. A read-only second resolver fails after the first resolver's set, which
        // stays.
        assert!(!set(&mut w, damage, &[], 1.0));
        let empty = w.attribute(&c, &[]);
        assert!(!set(&mut w, empty, &[one], 1.0));
        let named = w.resolver(&c, "InstantHitDamage");
        let ro = w.obj(c.read_only, "Constant");
        let mixed = w.attribute(&c, &[Some(named), Some(ro)]);
        assert!(!set(&mut w, mixed, &[two], 5.0));
        assert_eq!(w.get(two, "InstantHitDamage"), Value::Float(5.0));
        // A plain attribute: the number itself, then the pool's clamp.
        let pool = w.obj(c.pool, "Pool");
        w.base(pool, "MaxValue", Value::Float(100.0));
        let current = w.property_attribute(&c, "CurrentValue");
        assert!(set(&mut w, current, &[pool], 250.0));
        assert_eq!(w.get(pool, "CurrentValue"), Value::Float(100.0));
    }

    /// End to end through W3-ATTREVAL's evaluator and chain walks (no stand-in steps): `skill_effects_test.py`'s
    /// "an attribute times its scale" value (the clip size, 12, times 0.5), evaluated once at apply time, so a later
    /// change of the clip size does not move it; the override source first; an attribute whose context chain is empty
    /// leaves no record.
    #[test]
    fn apply_effects_runs_through_the_evaluator() {
        let (mut w, c) = world();
        let gun = weapon(&mut w, &c);
        let other = weapon(&mut w, &c);
        let damage = w.resolving_attribute(&c, "InstantHitDamage");
        let clip = w.resolving_attribute(&c, "ClipSize");
        let unresolved = w.property_attribute(&c, "InstantHitDamage");
        let mut from_clip = InitData::constant(0.0);
        from_clip.base_value_attribute = Some(clip);
        from_clip.base_value_scale_constant = 0.5;
        let effects = [
            effect(Some(damage), ModifierType::Scale, 0.25),
            EffectData::new(Some(damage), ModifierType::PostAdd, from_clip),
            effect(Some(unresolved), ModifierType::PostAdd, 100.0),
            effect(None, ModifierType::PreAdd, 1.0),
        ];
        let sys = system();
        let applied = sys
            .apply_effects(&effects, Some(gun), None, &mut EvalCx::new(&mut w))
            .unwrap();
        assert_eq!(applied.0.len(), 2);
        let from_clip_modifier = applied.0[1].modifier;
        assert_eq!(w.get(from_clip_modifier, "Value"), Value::Float(6.0));
        // 10 * (1 + 0.25) + 6
        assert_eq!(w.get(gun, "InstantHitDamage"), Value::Float(18.5));

        // The clip size changes after the apply: the modifier keeps the value it was given.
        let mut cx = EvalCx::new(&mut w);
        assert!(sys.set_base(clip, Some(gun), 20.0, false, &mut cx).unwrap());
        assert_eq!(w.get(gun, "ClipSize"), Value::Int(20));
        assert_eq!(w.get(from_clip_modifier, "Value"), Value::Float(6.0));
        assert_eq!(w.get(gun, "InstantHitDamage"), Value::Float(18.5));

        sys.remove_effects(applied, &mut EvalCx::new(&mut w))
            .unwrap();
        assert_eq!(w.get(gun, "InstantHitDamage"), Value::Float(10.0));

        // With an override source, its context wins (the test chain answers its source, so: the other gun).
        let one = [effect(Some(damage), ModifierType::PostAdd, 1.0)];
        let applied = sys
            .apply_effects(&one, Some(gun), Some(other), &mut EvalCx::new(&mut w))
            .unwrap();
        assert_eq!(applied.0[0].context, other);
        assert_eq!(w.get(other, "InstantHitDamage"), Value::Float(11.0));
        assert_eq!(w.get(gun, "InstantHitDamage"), Value::Float(10.0));
    }

    /// `SetAttributeBaseValue` end to end: the contexts from `ResolveContexts`, then the set; no context is false.
    #[test]
    fn set_base_runs_through_the_context_chain() {
        let (mut w, c) = world();
        let gun = weapon(&mut w, &c);
        let damage = w.resolving_attribute(&c, "InstantHitDamage");
        let m = w.modifier(&c, POST, 1.0);
        add(&mut w, damage, Some(gun), m);
        let sys = system();
        let mut cx = EvalCx::new(&mut w);
        assert!(
            sys.set_base(damage, Some(gun), 20.0, false, &mut cx)
                .unwrap()
        );
        // The test chain answers its source, so a None source resolves to no context.
        assert!(!sys.set_base(damage, None, 30.0, false, &mut cx).unwrap());
        let unresolved = w.property_attribute(&c, "InstantHitDamage");
        let mut cx = EvalCx::new(&mut w);
        assert!(
            !sys.set_base(unresolved, Some(gun), 40.0, false, &mut cx)
                .unwrap()
        );
        assert_eq!(w.get(gun, "InstantHitDamageBaseValue"), Value::Float(20.0));
        assert_eq!(w.get(gun, "InstantHitDamage"), Value::Float(21.0));
    }

    /// Review r1 item 1: entry 2 of 4 fails. The stack modifier entry 0 added is taken off again, entry 1's plain edit
    /// stays (as in the game), entry 3 never runs, and every modifier the call made is freed.
    #[test]
    fn an_error_partway_takes_the_calls_stack_modifiers_back_and_keeps_plain_edits() {
        let (mut w, c) = world();
        let gun = weapon(&mut w, &c);
        w.set(gun, "ReloadCnt", Value::Int(3));
        let damage = w.property_attribute(&c, "InstantHitDamage");
        let reload = w.property_attribute(&c, "ReloadCnt");
        let clip = w.property_attribute(&c, "ClipSize");
        let steps = TestSteps::new(vec![
            (damage, Some(gun), gun),
            (reload, Some(gun), gun),
            (clip, Some(gun), gun),
        ]);
        let mut refused = InitData::constant(1.0);
        refused.base_value_attribute = Some(clip);
        let effects = [
            effect(Some(damage), ModifierType::PostAdd, 1.0),
            effect(Some(reload), ModifierType::PreAdd, 2.0),
            EffectData::new(Some(clip), ModifierType::Scale, refused),
            effect(Some(damage), ModifierType::PostAdd, 5.0),
        ];
        let before = w.space.heap.len();
        let sys = system();
        let e = apply_with(
            &sys,
            &steps,
            &effects,
            Some(gun),
            None,
            &mut EvalCx::new(&mut w),
        )
        .unwrap_err();
        assert_eq!(not_yet(e), Missing::NotPorted);
        assert_eq!(steps.evaluated.get(), 3, "entry 3 never ran");
        assert!(w.stack(gun, "InstantHitDamage").is_empty());
        assert_eq!(w.get(gun, "InstantHitDamage"), Value::Float(10.0));
        assert_eq!(w.get(gun, "ReloadCnt"), Value::Int(5));
        assert_eq!(w.space.heap.len(), before);

        // An error inside a chain after its first resolver stored the modifier (no record): the cleanup takes it off
        // the stack through the same chain, whose second resolver fails again. So that one cleanup removal reports the
        // error, and its modifier is not freed (a stack might still hold it): one object stays allocated.
        let named = w.resolver(&c, "InstantHitDamage");
        let unread = w.obj(c.unread, "Unread");
        let two = w.attribute(&c, &[Some(named), Some(unread)]);
        let steps = TestSteps::new(vec![(two, Some(gun), gun), (damage, Some(gun), gun)]);
        let effects = [
            effect(Some(damage), ModifierType::PostAdd, 1.0),
            effect(Some(two), ModifierType::PostAdd, 2.0),
        ];
        let before = w.space.heap.len();
        let e = apply_with(
            &sys,
            &steps,
            &effects,
            Some(gun),
            None,
            &mut EvalCx::new(&mut w),
        )
        .unwrap_err();
        assert_eq!(not_yet(e), Missing::NotPorted);
        assert!(w.stack(gun, "InstantHitDamage").is_empty());
        assert_eq!(w.get(gun, "InstantHitDamage"), Value::Float(10.0));
        assert_eq!(w.space.heap.len(), before + 1);
    }

    /// Review r1 item 3: every successful add, remove or set-base notifies a notify-flag property, a plain no-op
    /// remove and an add of an unknown type included (UNVERIFIED, decision 2026-11-15-13).
    #[test]
    fn every_success_notifies_the_plain_no_op_included() {
        let (mut w, c) = world();
        let pool = w.obj(c.pool, "Pool");
        w.base(pool, "MaxValue", Value::Float(100.0));
        w.set(pool, "CurrentValue", Value::Float(40.0));
        let current = w.property_attribute(&c, "CurrentValue");
        let odd = w.modifier(&c, 7, 5.0);
        assert_eq!(
            add(&mut w, current, Some(pool), odd),
            AddModifierOutcome::AppliedInPlace
        );
        assert_eq!(w.notified.len(), 1);
        let no_op = remove(&mut w, current, Some(pool), odd);
        assert_eq!(no_op, RemoveModifierOutcome::PlainNoOp);
        assert_eq!(w.notified.len(), 2);
        let same = Notified::PoolCurrentValue {
            before: 40.0,
            after: 40.0,
        };
        assert_eq!(w.notified[1], (pool, "CurrentValue".to_string(), same));
        // Suppressed, it does not.
        let sys = system();
        let mut cx = EvalCx::new(&mut w);
        sys.remove_modifier(current, Some(pool), odd, true, &mut cx)
            .unwrap();
        assert_eq!(w.notified.len(), 2);
    }

    /// Review r1 item 4: a record whose removal fails does not stop the others; the first error comes back at the
    /// end.
    #[test]
    fn remove_effects_tries_every_record_and_returns_the_first_error() {
        let (mut w, c) = world();
        let gun = weapon(&mut w, &c);
        let damage = w.property_attribute(&c, "InstantHitDamage");
        let unread = w.obj(c.unread, "Unread");
        let odd = w.attribute(&c, &[Some(unread)]);
        let m = w.modifier(&c, POST, 1.0);
        let other = w.modifier(&c, POST, 1.0);
        add(&mut w, damage, Some(gun), m);
        let record = |attribute, modifier| AppliedEffect {
            context: gun,
            attribute,
            modifier,
        };
        let applied = Applied(vec![
            record(odd, other),
            record(damage, m),
            record(odd, other),
        ]);
        let sys = system();
        let e = sys
            .remove_effects(applied, &mut EvalCx::new(&mut w))
            .unwrap_err();
        assert_eq!(not_yet(e), Missing::NotPorted);
        assert!(w.stack(gun, "InstantHitDamage").is_empty());
        assert_eq!(w.get(gun, "InstantHitDamage"), Value::Float(10.0));
    }

    #[test]
    fn a_world_without_the_modifier_class_cannot_make_one() {
        let (mut w, _) = world();
        let mut bare = ObjectSpace::new();
        bare.classes.define("Core.Object", None, vec![]).unwrap();
        w.space = bare;
        let e = new_modifier(&mut EvalCx::new(&mut w), None, ModifierType::Scale, 1.0).unwrap_err();
        let named = matches!(&e, AttrError::BadData { reason } if reason.contains(ATTRIBUTE_MODIFIER_CLASS));
        assert!(named, "{e:?}");
    }

    #[test]
    fn a_modifier_class_the_space_only_declares_is_laid_out_through_the_store() {
        use crate::api::{AttrWorld, GlobalSlots, NumForms, WorldParts};
        use ow_core::rand::{CrtStream, Rand15};
        use ow_defs::DefStore;
        use ow_defs::identity::IdentityPolicy;
        use ow_object::ids::PropId;
        use ow_package::testkit::reflect::Declarations;

        // An invented Core package: Object, and AttributeModifier with Type (a byte) and Value (a float).
        let mut d = Declarations::new(&["Float", "Byte"]);
        let object = d.cls("Object", 0);
        d.default_object(object, "Object");
        let modifier = d.cls("AttributeModifier", object);
        d.prop("Byte", modifier, "Type", 0);
        d.prop("Float", modifier, "Value", 0);
        d.default_object(modifier, "AttributeModifier");
        let core = d.build();
        let dir =
            std::env::temp_dir().join(format!("ow-attr-modifier-class-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut defs = DefStore::from_synthetic(
            &dir,
            &[("Core.upk", core.as_slice())],
            IdentityPolicy::FirstInScanOrder,
            ow_core::ParityMode::Off,
        )
        .unwrap();
        let mut space = ObjectSpace::new();
        // Declared only, as a stack property's element class is before anything lays it out.
        let declared = space.classes.declare(ATTRIBUTE_MODIFIER_CLASS).unwrap();
        assert!(!space.classes.layout(declared).is_defined());

        struct StoreWorld<'a> {
            space: &'a mut ObjectSpace,
            defs: &'a mut DefStore,
            slots: GlobalSlots,
        }
        impl AttrWorld for StoreWorld<'_> {
            fn parts(&mut self) -> WorldParts<'_> {
                WorldParts::new(self.space, Some(self.defs))
            }
            fn globals(&mut self) -> Result<ObjRef, AttrError> {
                Err(ow_core::NotYet::layer_absent(
                    "the engine globals object",
                    "ow-world",
                    "test world",
                )
                .into())
            }
            fn game_info(&mut self) -> Result<Option<ObjRef>, AttrError> {
                Ok(None)
            }
            fn global_slots(&mut self) -> &mut GlobalSlots {
                &mut self.slots
            }
            fn attribute_changed(
                &mut self,
                _: ObjRef,
                _: PropId,
                _: NumForms,
            ) -> Result<(), AttrError> {
                Ok(())
            }
            fn rng(&mut self, _s: CrtStream) -> Result<&mut dyn Rand15, AttrError> {
                Err(
                    ow_core::NotYet::layer_absent("a random source", "ow-world", "test world")
                        .into(),
                )
            }
        }
        let mut w = StoreWorld {
            space: &mut space,
            defs: &mut defs,
            slots: GlobalSlots::default(),
        };
        let m = new_modifier(&mut EvalCx::new(&mut w), None, ModifierType::PreAdd, 2.5).unwrap();
        let class = space.heap.get(m).unwrap().class;
        assert!(space.classes.layout(class).is_defined());
        let value = space.prop(class, "Value").unwrap();
        assert_eq!(
            space.read(m, PropAddr::scalar(value)).unwrap(),
            &Value::Float(2.5)
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Exhaustive 35-class write table (`NATIVE_ATTR_EFFECTS_AND_ADD_NATIVE_GAPS.md` §2, decision `2026-12-05-98`):
    /// - All 29 cooked read-only classes (abstract base + 28 concrete, registered and unregistered) return
    ///   `NotWritable` / `false` for `add_modifier`, `remove_modifier`, and `set_base` with zero writes;
    /// - The 4 newly decoded writable classes (`AmmoResourceUpgrade`, `Badass`, `Currency`, `ShopTimerRate`) match
    ///   their exact per-operation write matrix (`NotWritable`, `PlainNoOp`, or `NotPorted` — zero `NotRead`).
    #[test]
    fn exhaustive_35_class_write_table_in_off() {
        let (mut w, c) = world();
        let gun = weapon(&mut w, &c);
        let m = w.modifier(&c, PRE, 1.0);
        let sys = system();

        // 1. All 29 cooked read-only classes: NotWritable on Add, Remove, and SetBase; probe_storage Ok(()).
        for (idx, class_path) in COOKED_READ_ONLY_WRITE_CLASSES.iter().enumerate() {
            let cid = match w.space.classes.by_path(class_path) {
                Some(existing) => existing,
                None => w
                    .space
                    .classes
                    .define(class_path, Some(c.object), vec![])
                    .unwrap(),
            };
            let res = w.obj(cid, &format!("ReadOnly_{idx}"));
            let attr = w.attribute(&c, &[Some(res)]);
            let writes_before = w.space.heap.committed_writes();

            assert_eq!(
                sys.add_modifier(attr, Some(gun), m, false, &mut EvalCx::new(&mut w))
                    .unwrap(),
                AddModifierOutcome::Refused(Refusal::NotWritable),
                "{class_path} add_modifier"
            );
            assert_eq!(
                sys.remove_modifier(attr, Some(gun), m, false, &mut EvalCx::new(&mut w))
                    .unwrap(),
                RemoveModifierOutcome::Refused(Refusal::NotWritable),
                "{class_path} remove_modifier"
            );
            assert!(
                !set_base_in(&sys, attr, &[gun], 5.0, false, &mut EvalCx::new(&mut w)).unwrap(),
                "{class_path} set_base"
            );
            check_modifier_chain(&sys, attr, gun, ProbeOp::Add, &mut EvalCx::new(&mut w)).unwrap();
            check_modifier_chain(&sys, attr, gun, ProbeOp::Remove(m), &mut EvalCx::new(&mut w)).unwrap();
            assert_eq!(w.space.heap.committed_writes(), writes_before, "{class_path} wrote nothing");
        }

        // Helper to define/instantiate one of the 4 newly decoded writable classes.
        let make_attr = |w: &mut World, class_path: &str, name: &str| {
            let cid = match w.space.classes.by_path(class_path) {
                Some(existing) => existing,
                None => w.space.classes.define(class_path, Some(c.object), vec![]).unwrap(),
            };
            let r = w.obj(cid, name);
            w.attribute(&c, &[Some(r)])
        };

        // 2. AmmoResourceUpgrade: Add -> NotPorted, Remove -> PlainNoOp (true), SetBase -> NotPorted.
        let ammo = make_attr(&mut w, AMMO_RESOURCE_UPGRADE_CLASS, "AmmoUpg");
        let w0 = w.space.heap.committed_writes();
        assert_eq!(
            not_yet(sys.add_modifier(ammo, Some(gun), m, false, &mut EvalCx::new(&mut w)).unwrap_err()),
            Missing::NotPorted
        );
        assert_eq!(
            sys.remove_modifier(ammo, Some(gun), m, false, &mut EvalCx::new(&mut w)).unwrap(),
            RemoveModifierOutcome::PlainNoOp
        );
        assert_eq!(
            not_yet(set_base_in(&sys, ammo, &[gun], 2.0, false, &mut EvalCx::new(&mut w)).unwrap_err()),
            Missing::NotPorted
        );
        assert_eq!(
            not_yet(check_modifier_chain(&sys, ammo, gun, ProbeOp::Add, &mut EvalCx::new(&mut w)).unwrap_err()),
            Missing::NotPorted
        );
        check_modifier_chain(&sys, ammo, gun, ProbeOp::Remove(m), &mut EvalCx::new(&mut w)).unwrap();
        assert_eq!(w.space.heap.committed_writes(), w0);

        // 3. Badass: Add -> NotWritable, Remove -> NotWritable, SetBase -> NotPorted.
        let badass = make_attr(&mut w, BADASS_CLASS, "Badass");
        let w0 = w.space.heap.committed_writes();
        assert_eq!(
            sys.add_modifier(badass, Some(gun), m, false, &mut EvalCx::new(&mut w)).unwrap(),
            AddModifierOutcome::Refused(Refusal::NotWritable)
        );
        assert_eq!(
            sys.remove_modifier(badass, Some(gun), m, false, &mut EvalCx::new(&mut w)).unwrap(),
            RemoveModifierOutcome::Refused(Refusal::NotWritable)
        );
        assert_eq!(
            not_yet(set_base_in(&sys, badass, &[gun], 3.0, false, &mut EvalCx::new(&mut w)).unwrap_err()),
            Missing::NotPorted
        );
        check_modifier_chain(&sys, badass, gun, ProbeOp::Add, &mut EvalCx::new(&mut w)).unwrap();
        check_modifier_chain(&sys, badass, gun, ProbeOp::Remove(m), &mut EvalCx::new(&mut w)).unwrap();
        assert_eq!(w.space.heap.committed_writes(), w0);

        // 4. Currency: Remove -> NotWritable; Add/SetBase delegate to registered Currency resolver (on non-PRI gun ->
        // NotWritable/false; when unregistered -> NotPorted).
        let currency = make_attr(&mut w, CURRENCY_CLASS, "Currency");
        let w0 = w.space.heap.committed_writes();
        assert_eq!(
            sys.add_modifier(currency, Some(gun), m, false, &mut EvalCx::new(&mut w)).unwrap(),
            AddModifierOutcome::Refused(Refusal::NotWritable)
        );
        assert_eq!(
            sys.remove_modifier(currency, Some(gun), m, false, &mut EvalCx::new(&mut w)).unwrap(),
            RemoveModifierOutcome::Refused(Refusal::NotWritable)
        );
        assert!(!set_base_in(&sys, currency, &[gun], 50.0, false, &mut EvalCx::new(&mut w)).unwrap());
        check_modifier_chain(&sys, currency, gun, ProbeOp::Add, &mut EvalCx::new(&mut w)).unwrap();
        check_modifier_chain(&sys, currency, gun, ProbeOp::Remove(m), &mut EvalCx::new(&mut w)).unwrap();
        let empty_sys = AttributeSystem::new_empty();
        assert_eq!(
            not_yet(empty_sys.add_modifier(currency, Some(gun), m, false, &mut EvalCx::new(&mut w)).unwrap_err()),
            Missing::NotPorted
        );
        assert_eq!(
            empty_sys.remove_modifier(currency, Some(gun), m, false, &mut EvalCx::new(&mut w)).unwrap(),
            RemoveModifierOutcome::Refused(Refusal::NotWritable)
        );
        assert_eq!(
            not_yet(set_base_in(&empty_sys, currency, &[gun], 50.0, false, &mut EvalCx::new(&mut w)).unwrap_err()),
            Missing::NotPorted
        );
        assert_eq!(
            not_yet(check_modifier_chain(&empty_sys, currency, gun, ProbeOp::Add, &mut EvalCx::new(&mut w)).unwrap_err()),
            Missing::NotPorted
        );
        check_modifier_chain(&empty_sys, currency, gun, ProbeOp::Remove(m), &mut EvalCx::new(&mut w)).unwrap();
        assert_eq!(w.space.heap.committed_writes(), w0);

        // 5. ShopTimerRate: Add -> NotPorted, Remove -> NotPorted, SetBase -> false.
        let shop = make_attr(&mut w, SHOP_TIMER_RATE_CLASS, "ShopTimer");
        let w0 = w.space.heap.committed_writes();
        assert_eq!(
            not_yet(sys.add_modifier(shop, Some(gun), m, false, &mut EvalCx::new(&mut w)).unwrap_err()),
            Missing::NotPorted
        );
        assert_eq!(
            not_yet(sys.remove_modifier(shop, Some(gun), m, false, &mut EvalCx::new(&mut w)).unwrap_err()),
            Missing::NotPorted
        );
        assert!(!set_base_in(&sys, shop, &[gun], 1.5, false, &mut EvalCx::new(&mut w)).unwrap());
        assert_eq!(
            not_yet(check_modifier_chain(&sys, shop, gun, ProbeOp::Add, &mut EvalCx::new(&mut w)).unwrap_err()),
            Missing::NotPorted
        );
        assert_eq!(
            not_yet(check_modifier_chain(&sys, shop, gun, ProbeOp::Remove(m), &mut EvalCx::new(&mut w)).unwrap_err()),
            Missing::NotPorted
        );
        assert_eq!(w.space.heap.committed_writes(), w0);
    }

    /// Scalar (`array_dim == 1`) and `PropKind` preflight: a static-array `ValueResolverChain` or malformed
    /// `Core.AttributeModifier` (`array_dim > 1` on `Type` / `Value`) fails with `BadData` write-free (zero leaked
    /// allocations).
    #[test]
    fn scalar_and_prop_kind_checks_reject_malformed_chain_and_modifier_write_free() {
        use ow_object::layout::PropertyDecl;

        let (mut w, c) = world();
        let gun = weapon(&mut w, &c);
        let m = w.modifier(&c, PRE, 1.0);
        let sys = system();

        // 1. Static-array `ValueResolverChain` (array_dim == 2) -> BadData write-free.
        let mut chain_decl = PropertyDecl::new(
            w.space.names.intern("ValueResolverChain"),
            PropKind::Array(Box::new(PropKind::Object { class: c.object })),
        );
        chain_decl.array_dim = 2;
        let bad_attr_cls = w
            .space
            .classes
            .define("Test.StaticChainAttr", Some(c.object), vec![chain_decl])
            .unwrap();
        let bad_attr = w.obj(bad_attr_cls, "BadAttr");
        let w0 = w.space.heap.committed_writes();
        let err = sys
            .add_modifier(bad_attr, Some(gun), m, false, &mut EvalCx::new(&mut w))
            .unwrap_err();
        assert!(matches!(err, AttrError::BadData { .. }), "{err:?}");
        assert_eq!(w.space.heap.committed_writes(), w0);

        // 2. Malformed `Core.AttributeModifier` with `array_dim == 2` on `Value` -> BadData with 0 heap allocations.
        let mut bad_space = ObjectSpace::new();
        let obj = bad_space.classes.define("Core.Object", None, vec![]).unwrap();
        let p_type = PropertyDecl::new(bad_space.names.intern("Type"), PropKind::Byte { enum_: None });
        let mut p_val = PropertyDecl::new(bad_space.names.intern("Value"), PropKind::Float);
        p_val.array_dim = 2;
        bad_space
            .classes
            .define(ATTRIBUTE_MODIFIER_CLASS, Some(obj), vec![p_type, p_val])
            .unwrap();
        w.space = bad_space;
        let heap_before = w.space.heap.len();
        let err = new_modifier(&mut EvalCx::new(&mut w), None, ModifierType::PreAdd, 1.0).unwrap_err();
        assert!(matches!(err, AttrError::BadData { .. }), "{err:?}");
        assert_eq!(w.space.heap.len(), heap_before, "no leaked modifier allocation");
    }

    /// Direct and inherited skipped `ValueResolverChain` properties (`DefStore::is_skipped_or_inherited`) refuse
    /// write-free with `NotYet { NotRead }` in `ParityMode::Off` across `effects` and `add_modifier_native`, while
    /// `ParityMode::Reference` remains untouched.
    #[test]
    fn skipped_direct_and_inherited_value_resolver_chain_refuses_not_read_in_off() {
        use crate::add_native::AddError;
        use crate::api::{AttrWorld, GlobalSlots, NumForms, WorldParts};
        use ow_core::rand::{CrtStream, Rand15};
        use ow_defs::DefStore;
        use ow_defs::identity::IdentityPolicy;
        use ow_object::heap::Origin;
        use ow_object::ids::PropId;
        use ow_package::testkit::reflect::Declarations;
        use ow_package::testkit::{Export, PackageBuilder};

        let mut d = Declarations::new(&["Array", "Object", "Byte", "Float"]);
        let object = d.cls("Object", 0);
        d.default_object(object, "Object");
        let modifier = d.cls("AttributeModifier", object);
        d.prop("Byte", modifier, "Type", 0);
        d.prop("Float", modifier, "Value", 0);
        d.default_object(modifier, "AttributeModifier");
        let attr_cls = d.cls("ToyAttrDef", object);
        d.array_of(attr_cls, "ValueResolverChain", "Object", object);
        d.default_object(attr_cls, "ToyAttrDef");
        let core = d.build();

        let mut p = PackageBuilder::new_empty();
        let pkg_core = p.add_import("Core", "Package", 0, "Core");
        let cls_attr = p.add_import("Core", "Class", pkg_core, "ToyAttrDef");
        let none = p.none();

        // Direct skipped ValueResolverChain: mismatched IntProperty tag of 8 bytes.
        let mut arch_body = 0i32.to_le_bytes().to_vec();
        arch_body.extend(p.tag("ValueResolverChain", "IntProperty", &[0u8; 8]));
        arch_body.extend_from_slice(&none);
        let arch_idx = p.add_export(cls_attr, "Attr_DirectSkip", arch_body);

        // Inherited skipped ValueResolverChain: empty body inheriting archetype `Attr_DirectSkip`.
        let mut child_body = 0i32.to_le_bytes().to_vec();
        child_body.extend_from_slice(&none);
        let mut child_exp = Export::new(cls_attr, "Attr_InheritedSkip", child_body);
        child_exp.archetype = arch_idx;
        p.add_export_with(child_exp);
        let gd = p.build();

        struct StoreWorld<'a> {
            space: &'a mut ObjectSpace,
            defs: &'a mut DefStore,
            slots: GlobalSlots,
        }
        impl AttrWorld for StoreWorld<'_> {
            fn parts(&mut self) -> WorldParts<'_> {
                WorldParts::new(self.space, Some(self.defs))
            }
            fn globals(&mut self) -> Result<ObjRef, AttrError> {
                Err(ow_core::NotYet::layer_absent("globals", "ow-world", "test").into())
            }
            fn game_info(&mut self) -> Result<Option<ObjRef>, AttrError> {
                Ok(None)
            }
            fn global_slots(&mut self) -> &mut GlobalSlots {
                &mut self.slots
            }
            fn attribute_changed(&mut self, _: ObjRef, _: PropId, _: NumForms) -> Result<(), AttrError> {
                Ok(())
            }
            fn rng(&mut self, _: CrtStream) -> Result<&mut dyn Rand15, AttrError> {
                Err(ow_core::NotYet::layer_absent("rng", "ow-world", "test").into())
            }
        }

        let sys = system();
        for mode in [ParityMode::Off, ParityMode::Reference] {
            let dir = std::env::temp_dir().join(format!(
                "ow-attr-skip-chain-{mode:?}-{}",
                std::process::id()
            ));
            let _ = std::fs::remove_dir_all(&dir);
            let mut defs = DefStore::from_synthetic(
                &dir,
                &[("Core.upk", core.as_slice()), ("GD_SkipAttr.upk", gd.as_slice())],
                IdentityPolicy::FirstInScanOrder,
                mode,
            )
            .unwrap();
            let mut space = ObjectSpace::new();
            let direct_h = defs
                .find(&mut space, &ow_core::ObjectPath::parse("GD_SkipAttr.Attr_DirectSkip").unwrap())
                .unwrap()
                .unwrap();
            let direct = defs.load(&mut space, direct_h).unwrap();
            let inherited_h = defs
                .find(&mut space, &ow_core::ObjectPath::parse("GD_SkipAttr.Attr_InheritedSkip").unwrap())
                .unwrap()
                .unwrap();
            let inherited = defs.load(&mut space, inherited_h).unwrap();
            let obj_cls = defs.class_id(&mut space, "Core.Object").unwrap();
            let ctx = space.alloc(obj_cls, "Ctx", None, Origin::Runtime).unwrap();
            let mod_cls = defs.class_id(&mut space, ATTRIBUTE_MODIFIER_CLASS).unwrap();
            let modifier = space.alloc(mod_cls, "Mod", None, Origin::Runtime).unwrap();

            let mut w = StoreWorld {
                space: &mut space,
                defs: &mut defs,
                slots: GlobalSlots::default(),
            };

            for (label, attr) in [("direct", direct), ("inherited", inherited)] {
                let w0 = w.space.heap.committed_writes();
                if mode == ParityMode::Off {
                    let err = sys
                        .add_modifier_native(attr, ctx, modifier, false, &mut EvalCx::new(&mut w))
                        .unwrap_err();
                    assert!(
                        matches!(
                            err,
                            AddError::Attr(AttrError::NotYet(ref n))
                                if n.missing == Missing::NotRead && !ow_core::notyet::is_partial_writes(&n.what)
                        ),
                        "{label} add_modifier_native: {err:?}"
                    );

                    let err = sys
                        .add_modifier(attr, Some(ctx), modifier, false, &mut EvalCx::new(&mut w))
                        .unwrap_err();
                    assert!(
                        matches!(
                            err,
                            AttrError::NotYet(ref n)
                                if n.missing == Missing::NotRead && !ow_core::notyet::is_partial_writes(&n.what)
                        ),
                        "{label} add_modifier: {err:?}"
                    );

                    let err = sys
                        .remove_modifier(attr, Some(ctx), modifier, false, &mut EvalCx::new(&mut w))
                        .unwrap_err();
                    assert!(
                        matches!(
                            err,
                            AttrError::NotYet(ref n)
                                if n.missing == Missing::NotRead && !ow_core::notyet::is_partial_writes(&n.what)
                        ),
                        "{label} remove_modifier: {err:?}"
                    );

                    let err = set_base_in(&sys, attr, &[ctx], 5.0, false, &mut EvalCx::new(&mut w)).unwrap_err();
                    assert!(
                        matches!(
                            err,
                            AttrError::NotYet(ref n)
                                if n.missing == Missing::NotRead && !ow_core::notyet::is_partial_writes(&n.what)
                        ),
                        "{label} set_base_in: {err:?}"
                    );

                    let err = check_modifier_chain(&sys, attr, ctx, ProbeOp::Add, &mut EvalCx::new(&mut w)).unwrap_err();
                    assert!(
                        matches!(
                            err,
                            AttrError::NotYet(ref n)
                                if n.missing == Missing::NotRead && !ow_core::notyet::is_partial_writes(&n.what)
                        ),
                        "{label} check_modifier_chain: {err:?}"
                    );
                } else {
                    // ParityMode::Reference remains untouched (reads empty chain without NotRead refusal).
                    assert_eq!(
                        sys.add_modifier(attr, Some(ctx), modifier, false, &mut EvalCx::new(&mut w))
                            .unwrap(),
                        AddModifierOutcome::Refused(Refusal::NoValueResolvers),
                        "{label} Reference add_modifier untouched"
                    );
                    assert!(
                        !sys.add_modifier_native(attr, ctx, modifier, false, &mut EvalCx::new(&mut w))
                            .unwrap(),
                        "{label} Reference add_modifier_native untouched"
                    );
                }
                assert_eq!(w.space.heap.committed_writes(), w0, "{mode:?} {label}: 0 writes");
            }

            if mode == ParityMode::Off {
                // Undefined class stub on attr refuses write-free with NotYet { NotRead } in Off.
                let stub_cls = w.space.classes.declare("Test.UndefinedAttrStub").unwrap();
                let stub_attr = w.space.alloc(obj_cls, "StubAttr", None, Origin::Runtime).unwrap();
                w.space.heap.get_mut(stub_attr).unwrap().class = stub_cls;
                let w0 = w.space.heap.committed_writes();
                let err = sys
                    .add_modifier_native(stub_attr, ctx, modifier, false, &mut EvalCx::new(&mut w))
                    .unwrap_err();
                assert!(
                    matches!(err, AddError::Attr(AttrError::NotYet(ref n)) if n.missing == Missing::NotRead),
                    "undefined stub add_modifier_native: {err:?}"
                );
                let err = sys
                    .add_modifier(stub_attr, Some(ctx), modifier, false, &mut EvalCx::new(&mut w))
                    .unwrap_err();
                assert!(
                    matches!(err, AttrError::NotYet(ref n) if n.missing == Missing::NotRead),
                    "undefined stub add_modifier: {err:?}"
                );
                assert_eq!(w.space.heap.committed_writes(), w0);
            }

            let _ = std::fs::remove_dir_all(&dir);
        }
    }
}
