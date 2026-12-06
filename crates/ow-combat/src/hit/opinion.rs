//! Owner: lane IMPL-IS-FRIENDLY. AI-assisted (Claude Code). A pawn's opinion of another and its friendliness test, in
//! `ParityMode::Off`, coded from NATIVE_IS_FRIENDLY.md alone (decision 2026-11-19-60). This lane did not read the
//! natives. Every rule is the note's reading of the executable, **UNVERIFIED** in the running game.
//!
//! - **`Pawn.IsFriendly(Other)`** (section 1): true exactly when the pawn's own opinion of `Other` is Friendly. The
//!   opinion is the receiver's `GetOpinion`, resolved virtually through the VM (review r2 of #449, the ruling of
//!   #444's `OnPlayerClassChange`): the stock natives below give the note's rules, a script override runs as script,
//!   and a class that declares no `GetOpinion` is a named `NotYet`.
//! - **`WillowPawn.GetOpinion(Other)`** (section 2), first match wins:
//!   1. `Other` is this pawn's `CharmedChild`: Enemy;
//!   2. `Other` is this pawn's `CharmedParent`: Friendly;
//!   3. this pawn has no `CharmedParent`, `Other` is a `WillowPawn` with a `CharmedParent`, and that parent's own
//!      `IsFriendly` toward this pawn (dispatched through the VM as above) is true: Enemy;
//!   4. otherwise the generic rule.
//! - **`Pawn.GetOpinion(Other)`** (section 3, extended by
//!   `docs/verification/NATIVE_COMBAT_MUSIC_KILL_BOOKKEEPING_AND_OPINION.md` section 4), the generic rule (also used
//!   by `WillowInteractiveObject.GetOpinion` and `WillowProjectile.GetOpinion`):
//!   1. no `Allegiance` on this object (A): Neutral;
//!   2. the other side's allegiance B: for any `Engine.Pawn` subclass (including non-`WillowPawn` pawns such as
//!      vehicles and weapon pawns), `WillowGame.WillowInteractiveObject`, or `WillowGame.WillowProjectile`, its
//!      `Allegiance` field; for an `Engine.ActorComponent`, follows `Owner` to an `ITargetable` owner's `Allegiance`;
//!      `Other` itself when it is a `PawnAllegiance`; none for any other class (including `Engine.Controller`, plain
//!      `Actor`/`Object`, `Value::Class`, and `None`);
//!   3. no B: Neutral;
//!   4. B is A (the same object): A's `SelfOpinion`;
//!   5. the first entry of A's `MyOpinions` whose `Allegiance` is B: its `Opinion`;
//!   6. the first entry of B's `OtherOpinions` whose `Allegiance` is A: its `Opinion`;
//!   7. B's `ForcedOtherOpinion` when B has `bForceAllOtherOpinions`, otherwise A's `DefaultOpinion`.
//!
//!   An object asking about itself answers its own allegiance's `SelfOpinion` (Neutral without one) before the other
//!   side is classified (section 4). Allegiances are compared as objects; a definition is loaded only when its fields
//!   are read. Health and death are not read: a dead pawn answers like a live one.
//!
//! **`NotYet { NotRead }`, decided before anything is answered (nothing here changes state):**
//! - a `WillowPawn` asking about itself while a charm field points at itself: whether the charm steps then match is
//!   the case the note leaves UNVERIFIED (section 4). A self link that the result does not depend on is not refused:
//!   the steps run in the note's order, so a `CharmedChild` match answers first.
//!
//! A pawn class that lacks a field these rules read is a data error.
//!
//! **Not here.** `IsEnemy` and `IsNeutral` keep the combat pack's binding (NATIVE_COMBAT_GROUNDWORK.md section 6): the
//! note does not read `WillowAIPawn`'s replacements of them.
//!
//! **Reference.** Unchanged: the combat pack's own opinion rule (`super::opinion`, the C++ stand-in) answers
//! `GetOpinion` and `IsFriendly`, and `WillowPawn.GetOpinion` stays unbound (R3).

use std::rc::Rc;

use ow_core::{NotYet, ParityMode};
use ow_object::ids::ObjRef;
use ow_object::value::Value;
use ow_vm::api::{NativeCall, NativeFn, Vm};
use ow_vm::error::VmError;

use super::access::{class_name, error, is_a, required};
use super::{bind, this};

/// The record these rules follow.
pub const RECORD: &str = "NATIVE_IS_FRIENDLY.md";

/// The opinion enum (section 1).
pub const ENEMY: u8 = 0;
pub const NEUTRAL: u8 = 1;
pub const FRIENDLY: u8 = 2;

/// The function paths [`register`] binds in Off.
pub const PATHS: [&str; 3] = [
    "Engine.Pawn.IsFriendly",
    "Engine.Pawn.GetOpinion",
    "WillowGame.WillowPawn.GetOpinion",
];

/// The non-pawn `ITargetable` `GetOpinion` function paths also bound by [`register`] in Off (UNVERIFIED).
pub const TARGETABLE_OPINION_PATHS: [&str; 2] = [
    "WillowGame.WillowInteractiveObject.GetOpinion",
    "WillowGame.WillowProjectile.GetOpinion",
];

const WILLOW_PAWN: &str = "WillowGame.WillowPawn";
const WILLOW_INTERACTIVE_OBJECT: &str = "WillowGame.WillowInteractiveObject";
const WILLOW_PROJECTILE: &str = "WillowGame.WillowProjectile";
const ACTOR_COMPONENT: &str = "Engine.ActorComponent";

fn object_field(vm: &mut Vm, o: ObjRef, name: &str, what: &str) -> Result<Option<ObjRef>, VmError> {
    let o = super::access::loaded(vm, o)?;
    let class = vm.space.heap.get(o)?.class;
    let Some(p) = vm.space.prop(class, name) else {
        return Err(error(format!("{what}: {} has no property {name}", class_name(vm, o))));
    };
    let Some(decl) = vm.space.classes.decl(p) else {
        return Err(error(format!("{what}: {}.{name} has no declaration", class_name(vm, o))));
    };
    if decl.array_dim != 1
        || !matches!(decl.kind, ow_object::layout::PropKind::Object { .. } | ow_object::layout::PropKind::Interface { .. })
    {
        return Err(error(format!("{what}: {}.{name} is not a scalar object property", class_name(vm, o))));
    }
    if vm.parity == ParityMode::Off && vm.defs.is_skipped_or_inherited(&vm.space, o, p) {
        return Err(not_read(format!("{what}: {}.{name} was skipped when decoded", class_name(vm, o))));
    }
    match vm.space.read(o, ow_object::ids::PropAddr::scalar(p))? {
        Value::Object(x) | Value::Interface(x) => Ok(*x),
        Value::None => Ok(None),
        other => Err(error(format!("{what}: {name} is {}, not an object", other.kind_name()))),
    }
}

fn opinion_byte(vm: &mut Vm, o: ObjRef, name: &str, what: &str) -> Result<u8, VmError> {
    match field_of(vm, o, name, what)? {
        Value::Byte(b) => Ok(b),
        other => Err(error(format!("{what}: {name} is {}, not a byte", other.kind_name()))),
    }
}

/// The `Other` argument: an object, an interface's object, None, or a class object (a `Core.Class` neither implements
/// `ITargetable` nor is a `PawnAllegiance` instance, so `B = None` -> Neutral / not friendly; UNVERIFIED). Any other
/// kind is a data error.
fn other_arg(c: &NativeCall<'_>, what: &str) -> Result<Option<ObjRef>, VmError> {
    if c.arg_count() == 0 {
        return Ok(None);
    }
    match c.arg(0)? {
        Value::Object(o) | Value::Interface(o) => Ok(*o),
        Value::None | Value::Class(_) => Ok(None),
        other => Err(error(format!("{what}: Other is {}, not an object", other.kind_name()))),
    }
}

/// `name` on `me`, resolved virtually through the VM (its class and state), called with `Other`.
fn call_virtual(vm: &mut Vm, me: ObjRef, name: &str, other: Option<ObjRef>) -> Result<Value, VmError> {
    let (class, state) = {
        let h = vm.space.heap.get(me)?;
        (h.class, h.state)
    };
    let found = match vm.find_loaded_method(class, name, state) {
        Some(f) => f,
        None => vm.find_method(class, name, state)?,
    };
    let Some(f) = found else {
        return Err(not_read(format!("{name} on a {} (its class declares none)", class_name(vm, me))));
    };
    // An override that resolves but cannot run (an unbound native, under any stub policy, or a script that does not
    // prepare) is refused before the call, naming the method (review r3 of #449). Errors of a script that runs pass
    // through unchanged.
    if let Err(e) = vm.prepare_call(f) {
        let path = vm.function(f).map(|d| d.path.as_str().to_string()).unwrap_or_default();
        return Err(not_read(format!("{name} on a {} resolves to {path}, which cannot run here: {e}", class_name(vm, me))));
    }
    Ok(vm.call(f, Some(me), vec![Value::Object(other)])?.ret)
}

/// A definition's field, the definition loaded first (it may be an unloaded handle read from data).
fn field_of(vm: &mut Vm, o: ObjRef, name: &str, what: &str) -> Result<Value, VmError> {
    let o = super::access::loaded(vm, o)?;
    let class = vm.space.heap.get(o)?.class;
    if let Some(p) = vm.space.prop(class, name)
        && vm.parity == ParityMode::Off
        && vm.defs.is_skipped_or_inherited(&vm.space, o, p)
    {
        return Err(not_read(format!("{what}: {}.{name} was skipped when decoded", class_name(vm, o))));
    }
    required(vm, o, name, what)
}

fn not_read(what: impl Into<String>) -> VmError {
    NotYet::not_read(what.into(), RECORD).into()
}

/// Allegiance reported by `ITargetable` (`Engine.Pawn`, `WillowGame.WillowInteractiveObject`,
/// `WillowGame.WillowProjectile`), following `Engine.ActorComponent.Owner` per `ActorComponent.QueryInterface`
/// (UNVERIFIED in game).
fn targetable_allegiance(vm: &mut Vm, obj: ObjRef, what: &str) -> Result<Option<ObjRef>, VmError> {
    let mut cur = obj;
    let mut seen: Vec<ObjRef> = Vec::new();
    for _ in 0..64 {
        if is_a(vm, cur, "Engine.Pawn")?
            || is_a(vm, cur, WILLOW_INTERACTIVE_OBJECT)?
            || is_a(vm, cur, WILLOW_PROJECTILE)?
        {
            return object_field(vm, cur, "Allegiance", what);
        }
        if is_a(vm, cur, ACTOR_COMPONENT)? {
            if seen.contains(&cur) {
                return Ok(None);
            }
            seen.push(cur);
            let Some(owner) = object_field(vm, cur, "Owner", what)? else {
                return Ok(None);
            };
            cur = owner;
            continue;
        }
        return Ok(None);
    }
    Ok(None)
}

/// The other side's allegiance B (`NATIVE_IS_FRIENDLY.md` section 3-4, extended by
/// `NATIVE_COMBAT_MUSIC_KILL_BOOKKEEPING_AND_OPINION.md` section 4; UNVERIFIED).
fn other_allegiance(vm: &mut Vm, other: Option<ObjRef>, what: &str) -> Result<Option<ObjRef>, VmError> {
    let Some(other) = other else { return Ok(None) };
    if let Some(allegiance) = targetable_allegiance(vm, other, what)? {
        return Ok(Some(allegiance));
    }
    if is_a(vm, other, "Engine.PawnAllegiance")? {
        return Ok(Some(other));
    }
    Ok(None)
}

/// The first entry of `list` on `owner` whose `Allegiance` is `wanted`: its `Opinion`.
fn listed(vm: &mut Vm, owner: ObjRef, list: &str, wanted: ObjRef, what: &str) -> Result<Option<u8>, VmError> {
    let entries = field_of(vm, owner, list, what)?;
    let Some(entries) = entries.elements().map(<[Value]>::to_vec) else {
        return Err(error(format!("{what}: {list} is not an array")));
    };
    for entry in entries {
        let named = match super::access::field(vm, &entry, "Allegiance") {
            Some(Value::Object(o)) => o,
            Some(Value::None) | None => None,
            Some(other) => return Err(error(format!("{what}: a {list} Allegiance is {}", other.kind_name()))),
        };
        if named == Some(wanted) {
            return match super::access::field(vm, &entry, "Opinion") {
                Some(Value::Byte(b)) => Ok(Some(b)),
                other => Err(error(format!("{what}: a {list} Opinion is {other:?}"))),
            };
        }
    }
    Ok(None)
}

/// `Pawn.GetOpinion(Other)`, the generic rule (module documentation).
pub fn generic_opinion(vm: &mut Vm, me: ObjRef, other: Option<ObjRef>) -> Result<u8, VmError> {
    const WHAT: &str = "Pawn.GetOpinion";
    let Some(own) = object_field(vm, me, "Allegiance", WHAT)? else {
        // Section 3 step 1 answers before the other side is read.
        return Ok(NEUTRAL);
    };
    if other == Some(me) {
        // Itself (section 4), answered before the other side is classified.
        return opinion_byte(vm, own, "SelfOpinion", WHAT);
    }
    let Some(theirs) = other_allegiance(vm, other, WHAT)? else {
        return Ok(NEUTRAL);
    };
    if theirs == own {
        return opinion_byte(vm, own, "SelfOpinion", WHAT);
    }
    if let Some(o) = listed(vm, own, "MyOpinions", theirs, WHAT)? {
        return Ok(o);
    }
    if let Some(o) = listed(vm, theirs, "OtherOpinions", own, WHAT)? {
        return Ok(o);
    }
    let forced = match field_of(vm, theirs, "bForceAllOtherOpinions", WHAT)? {
        Value::Bool(b) => b,
        other => return Err(error(format!("{WHAT}: bForceAllOtherOpinions is {}", other.kind_name()))),
    };
    if forced {
        opinion_byte(vm, theirs, "ForcedOtherOpinion", WHAT)
    } else {
        opinion_byte(vm, own, "DefaultOpinion", WHAT)
    }
}

/// `WillowPawn.GetOpinion(Other)`, the charm layer (module documentation).
fn willow_opinion(vm: &mut Vm, me: ObjRef, other: Option<ObjRef>) -> Result<u8, VmError> {
    const WHAT: &str = "WillowPawn.GetOpinion";
    let self_link = |field: &str| {
        not_read(format!(
            "a WillowPawn asking about itself while its {field} is itself (whether the charm step then matches is \
             UNVERIFIED in the note, section 4)"
        ))
    };
    // Each field is read just before its step (review r3 of #449): a matching child answers even when the parent field
    // is missing or invalid.
    let child = object_field(vm, me, "CharmedChild", WHAT)?;
    if other == Some(me) && child == Some(me) {
        return Err(self_link("CharmedChild"));
    }
    if other.is_some() && child == other {
        return Ok(ENEMY);
    }
    let parent = object_field(vm, me, "CharmedParent", WHAT)?;
    if other == Some(me) && parent == Some(me) {
        return Err(self_link("CharmedParent"));
    }
    if let Some(other) = other {
        if parent == Some(other) {
            return Ok(FRIENDLY);
        }
        if parent.is_none()
            && is_a(vm, other, WILLOW_PAWN)?
            && let Some(their_parent) = object_field(vm, other, "CharmedParent", WHAT)?
            && is_friendly(vm, their_parent, Some(me))?
        {
            return Ok(ENEMY);
        }
    }
    generic_opinion(vm, me, other)
}

/// `IsFriendly` of `me` toward `other` (module documentation): `me`'s `GetOpinion`, dispatched through the VM.
fn opinion_is_friendly(vm: &mut Vm, me: ObjRef, other: Option<ObjRef>) -> Result<bool, VmError> {
    match call_virtual(vm, me, "GetOpinion", other)? {
        Value::Byte(b) => Ok(b == FRIENDLY),
        v => Err(error(format!("GetOpinion answered {}, not a byte", v.kind_name()))),
    }
}

/// `me`'s own `IsFriendly` toward `other`, dispatched through the VM (step 3 of the charm layer).
pub fn is_friendly(vm: &mut Vm, me: ObjRef, other: Option<ObjRef>) -> Result<bool, VmError> {
    match call_virtual(vm, me, "IsFriendly", other)? {
        Value::Bool(b) => Ok(b),
        v => Err(error(format!("IsFriendly answered {}, not a bool", v.kind_name()))),
    }
}

/// Binds the pawn and non-pawn `ITargetable` opinion natives in `ParityMode::Off`; Reference binds nothing here (module
/// documentation). By path, the first binding of a key winning, so call this before any pack that binds a stand-in of
/// the same key.
pub fn register(vm: &mut Vm) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Ok(());
    }
    let [friendly, generic, willow] = PATHS;
    let [interactive, projectile] = TARGETABLE_OPINION_PATHS;
    let natives: [(&str, NativeFn); 5] = [
        (
            friendly,
            Rc::new(|c: &mut NativeCall<'_>| {
                let me = this(c, "Pawn.IsFriendly")?;
                let other = other_arg(c, "Pawn.IsFriendly")?;
                Ok(Value::Bool(opinion_is_friendly(c.vm, me, other)?))
            }),
        ),
        (
            generic,
            Rc::new(|c: &mut NativeCall<'_>| {
                let me = this(c, "Pawn.GetOpinion")?;
                let other = other_arg(c, "Pawn.GetOpinion")?;
                Ok(Value::Byte(generic_opinion(c.vm, me, other)?))
            }),
        ),
        (
            willow,
            Rc::new(|c: &mut NativeCall<'_>| {
                let me = this(c, "WillowPawn.GetOpinion")?;
                let other = other_arg(c, "WillowPawn.GetOpinion")?;
                Ok(Value::Byte(willow_opinion(c.vm, me, other)?))
            }),
        ),
        (
            interactive,
            Rc::new(|c: &mut NativeCall<'_>| {
                let me = this(c, "WillowInteractiveObject.GetOpinion")?;
                let other = other_arg(c, "WillowInteractiveObject.GetOpinion")?;
                Ok(Value::Byte(generic_opinion(c.vm, me, other)?))
            }),
        ),
        (
            projectile,
            Rc::new(|c: &mut NativeCall<'_>| {
                let me = this(c, "WillowProjectile.GetOpinion")?;
                let other = other_arg(c, "WillowProjectile.GetOpinion")?;
                Ok(Value::Byte(generic_opinion(c.vm, me, other)?))
            }),
        ),
    ];
    for (path, f) in natives {
        bind(vm, path, f)?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "opinion_tests.rs"]
mod tests;
