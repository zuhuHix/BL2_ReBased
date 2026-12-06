//! `WillowGame.BlackMarketUpgradeAttributeValueResolver`: the context player controller's black-market upgrade level
//! (lane IMPL-BLACKMARKET-RESOLVER, decision 2026-11-19-72). The class declares one field,
//! `AssociatedBlackMarketUpgrade` (a `BlackMarketUpgradeDefinition`), and no script function: its value is native,
//! read in NATIVE_BLACKMARKET_UPGRADES.md (analyst lane ANALYST-BLACKMARKET-RESOLVER, decision 2026-11-19-63). This
//! module is the implementer half of the clean room (docs/LANE_BRIEF.md): it was coded from that note alone. The
//! installed game reaches it through the ammo pools' black-market attributes (`Att_BM_*`). **Every rule here is
//! UNVERIFIED in the running game.**
//!
//! **Parity modes** (architecture R3):
//!
//! - `ParityMode::Reference`: the C++ has no rule for this class, so every get, get-base and write answers
//!   `NotYet { NotPorted }` (`value resolver class ...`, `NATIVE_LOOT_MAYA9_EQUIP_LOCALIZE_AND_BMU_GAPS.md` section 6:
//!   native behavior is already read and implemented in Off). Reference behavior is otherwise unchanged.
//! - `ParityMode::Off`, the note's sections 2 to 4 and 6. Get and get-base are one rule; the chain's previous value is
//!   not used. Given the resolved context (a None context never reaches a value resolver: `GetValue` answers before
//!   the value chain runs), in this order:
//!   1. **The controller check:** the context is accepted when it is a `WillowGame.WillowPlayerController` or a
//!      subclass (the class is the note's inference, UNVERIFIED). When the space declares no such class, every
//!      context is accepted, as the note reads the by-name lookup failing.
//!   2. **The index**, whether or not step 1 accepted the context. No `AssociatedBlackMarketUpgrade`: -1, nothing
//!      read or written. A warm cache (the upgrade's `CachedUpgradeIndex` is not -1): that index, with no globals
//!      lookup. A cold cache (-1): [`AttrWorld::globals_definition`]; with none found, the index stays -1 and nothing
//!      is written; otherwise every non-None entry of its `BlackMarketUpgrades` is assigned its position (a duplicate
//!      ends with its last position), and the asked upgrade's field is read again (an unlisted upgrade stays -1).
//!   3. **The result:** with an accepted context and an index other than -1, the controller's `BlackMarketUpgrades`
//!      entry at the index as a float, after the array is grown with zeros to index + 1 entries when it is shorter
//!      (existing entries kept). Otherwise 0.0, the controller untouched.
//!
//!   **The write order** (the hub's ruling in review r1 of #451): every check is made before either write (both
//!   effects are decided, the cache fields and the array are read and their kinds checked, the listed upgrades are
//!   loaded), then the cache assignments are committed, then the array is zero-filled, then the entry is read. On a
//!   cold lookup the index the growth is decided for comes from the pending assignments (the last occurrence of a
//!   duplicate, -1 for an unlisted upgrade), not from a reread of the field. A refusal from those checks leaves the
//!   cache fields and the array as they were. No Off rollback exists or is needed: nothing after the first write can
//!   refuse except a heap error. Errors propagate unchanged: [`AttrWorld::globals`]'s
//!   `NotYet { LayerAbsent }` (a world without engine globals) and the store's are not "no globals found". Bad data:
//!   a cache field that is not an int, a globals definition without a `BlackMarketUpgrades` array of objects, a
//!   controller without a `BlackMarketUpgrades` array of ints. The note's two `NotYet { NotPorted }` cases (a needed
//!   write the world cannot make, [`CACHE_WRITE`] and [`ARRAY_WRITE`]) arise when the object to write is a stand-in
//!   holding no properties, which the object space cannot write; both are refused before any write.
//!
//! **Writes** (add, remove, set-base): in Off, the class default: `storage` is `Ok(None)`, so each answers false and
//! nothing changes.

use ow_core::{NotYet, ParityMode};
use ow_object::decode::MAX_ARRAY_LENGTH;
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{ObjRef, PropAddr, PropId};
use ow_object::layout::PropKind;
use ow_object::value::Value;

use crate::api::{AttrError, EvalCx, Storage, ValueResolver, WorldParts};
use crate::context_resolvers::is_a;
use crate::eval::{ensure_loaded, object, parity, required};
use crate::registry::AttributeSystem;

/// The resolver's class path in the packages.
pub(crate) const CLASS: &str = "WillowGame.BlackMarketUpgradeAttributeValueResolver";
/// The class a context must be, a subclass included (note section 2, inferred there).
pub(crate) const CONTROLLER: &str = "WillowGame.WillowPlayerController";
/// The cache field's value for "not computed" (note section 3).
const COLD: i32 = -1;
/// The note's names for the two writes a world cannot make (section 6, "Off answers, per case").
pub(crate) const CACHE_WRITE: &str =
    "BlackMarketUpgradeAttributeValueResolver: the cold CachedUpgradeIndex assignment";
pub(crate) const ARRAY_WRITE: &str =
    "BlackMarketUpgradeAttributeValueResolver: zero-filling the controller's BlackMarketUpgrades";
/// Where the rule is written down.
const NOTE: &str = "NATIVE_BLACKMARKET_UPGRADES.md section 6";

/// Whether `o` is a stand-in that holds no properties although its class has some: the object space cannot write
/// it (a write is a missing slot), so a needed write to it is the note's `NotYet { NotPorted }`.
fn stand_in(space: &ObjectSpace, o: ObjRef) -> Result<bool, AttrError> {
    let obj = space.heap.get(o)?;
    let fields = space.classes.get_layout(obj.class).map_or(0, |l| l.slot_count());
    Ok(obj.slots.is_empty() && fields > 0)
}

pub(crate) struct BlackMarketUpgrade;

/// The element kind an array property is declared with (review r1 of #458, item 1).
#[derive(Clone, Copy)]
enum Element {
    Int,
    Object,
}

/// Checks that property `p` of `obj` is declared as an array of `element`, so an empty array of another kind is
/// refused before any write too, not only a filled one.
fn declared_array(space: &ObjectSpace, p: PropId, element: Element, what: &str) -> Result<(), AttrError> {
    let ok = match space.classes.decl(p).map(|d| &d.kind) {
        Some(PropKind::Array(inner)) => match (element, inner.as_ref()) {
            (Element::Int, PropKind::Int) => true,
            (Element::Object, PropKind::Object { .. }) => true,
            _ => false,
        },
        _ => false,
    };
    if ok {
        return Ok(());
    }
    let want = match element {
        Element::Int => "ints",
        Element::Object => "objects",
    };
    Err(bad(format!("{what} is not declared as an array of {want}")))
}

/// A listed upgrade made ready to be written (review r1 of #458, item 3): an unloaded handle is loaded and a real
/// load failure keeps its error; a load that succeeds but leaves a stand-in holding no properties, or a stand-in that
/// is not a handle, is the note's named cache-write `NotPorted`.
fn load_for_write(cx: &mut EvalCx<'_>, upgrade: ObjRef) -> Result<(), AttrError> {
    let WorldParts { space, defs } = cx.world.parts();
    // With a store, honor any active load-free scope before calling ensure_loaded; otherwise ask the store first so
    // its own load error comes back unchanged (review r3 of #458, item 3; Sol r3 High #2 on #859).
    if let Some(defs) = defs {
        crate::eval::load_free_refusal(space, defs, upgrade, "a black-market upgrade")?;
        defs.ensure_loaded(space, upgrade)?;
        if stand_in(space, upgrade)? {
            return Err(NotYet::not_ported(CACHE_WRITE, NOTE).into());
        }
        return Ok(());
    }
    // Without a store an unloaded handle cannot be loaded: the layer is absent.
    let o = space.heap.get(upgrade)?;
    if matches!(o.origin, Origin::Resource { .. }) && o.slots.is_empty() {
        return Err(NotYet::layer_absent(
            format!("loading the unloaded definition {upgrade:?}"),
            "ow-defs",
            NOTE,
        )
        .into());
    }
    if stand_in(space, upgrade)? {
        return Err(NotYet::not_ported(CACHE_WRITE, NOTE).into());
    }
    Ok(())
}

/// What the Reference mode stand-in answers for this class (native behavior is already read and implemented in Off;
/// `NATIVE_LOOT_MAYA9_EQUIP_LOCALIZE_AND_BMU_GAPS.md` section 6).
fn reference_refusal(space: &ObjectSpace, resolver: ObjRef) -> AttrError {
    NotYet::not_ported(
        format!("value resolver class {}", crate::eval::class_path(space, resolver)),
        "NATIVE_LOOT_MAYA9_EQUIP_LOCALIZE_AND_BMU_GAPS.md section 6",
    )
    .into()
}

fn bad(reason: String) -> AttrError {
    AttrError::BadData {
        reason: format!("BlackMarketUpgradeAttributeValueResolver: {reason}").into(),
    }
}

/// The property `name` of `obj`'s class, or bad data naming both.
fn prop_of(space: &ObjectSpace, obj: ObjRef, name: &str, what: &str) -> Result<PropId, AttrError> {
    let class = space.heap.get(obj)?.class;
    space
        .prop(class, name)
        .ok_or_else(|| bad(format!("{what} has no {name}")))
}

/// Refuses with a write-free `NotYet { NotRead }` if property `prop` was skipped when decoding `obj` or any object
/// along its cooked or runtime archetype chain (up to 64 hops).
fn check_not_skipped(
    space: &ObjectSpace,
    defs: Option<&ow_defs::DefStore>,
    obj: ObjRef,
    prop: PropId,
    name: &str,
) -> Result<(), AttrError> {
    let Some(defs) = defs else {
        return Ok(());
    };
    let mut cur = Some(obj);
    let mut hops = 0usize;
    while let Some(o) = cur {
        if defs.is_skipped_or_inherited(space, o, prop) {
            return Err(NotYet::not_read(
                format!(
                    "BlackMarketUpgradeAttributeValueResolver: property {name} on {} was skipped during store decode",
                    crate::eval::class_path(space, obj)
                ),
                NOTE,
            )
            .into());
        }
        hops += 1;
        if hops >= 64 {
            break;
        }
        cur = space.heap.get(o).ok().and_then(|x| x.archetype);
    }
    Ok(())
}

/// The upgrade definition's `CachedUpgradeIndex` and its property (loaded first).
fn cache_field(cx: &mut EvalCx<'_>, upgrade: ObjRef) -> Result<(PropId, i32), AttrError> {
    ensure_loaded(cx, upgrade)?;
    let WorldParts { space, defs } = cx.world.parts();
    let p = prop_of(space, upgrade, "CachedUpgradeIndex", "an upgrade definition")?;
    check_not_skipped(space, defs.as_deref(), upgrade, p, "CachedUpgradeIndex")?;
    match space.read(upgrade, PropAddr::scalar(p))? {
        Value::Int(i) => Ok((p, *i)),
        other => Err(bad(format!(
            "CachedUpgradeIndex is a {}, not an int",
            other.kind_name()
        ))),
    }
}

/// The cold-cache walk's assignments (note section 3), decided and checked, not written: `(upgrade, field,
/// position)` for every non-None entry, in list order. `None`: no globals definition is found.
fn plan_cache(cx: &mut EvalCx<'_>) -> Result<Option<Vec<(ObjRef, PropId, i32)>>, AttrError> {
    let Some(definition) = cx.world.globals_definition()? else {
        return Ok(None);
    };
    ensure_loaded(cx, definition)?;
    let WorldParts { space, defs } = cx.world.parts();
    let p = prop_of(space, definition, "BlackMarketUpgrades", "the globals definition")?;
    declared_array(space, p, Element::Object, "the globals definition's BlackMarketUpgrades")?;
    check_not_skipped(space, defs.as_deref(), definition, p, "BlackMarketUpgrades")?;
    let list = match required(cx, definition, "BlackMarketUpgrades")? {
        Value::Array(items) => items,
        other => {
            return Err(bad(format!(
                "the globals definition's BlackMarketUpgrades is a {}, not an array",
                other.kind_name()
            )));
        }
    };
    let mut plan = Vec::new();
    for (position, entry) in list.iter().enumerate() {
        let upgrade = match entry {
            Value::Object(o) => *o,
            other => {
                return Err(bad(format!(
                    "a BlackMarketUpgrades entry of the globals definition is a {}, not an object",
                    other.kind_name()
                )));
            }
        };
        let Some(upgrade) = upgrade else { continue };
        load_for_write(cx, upgrade)?;
        let (p, _) = cache_field(cx, upgrade)?;
        let position = i32::try_from(position)
            .map_err(|_| bad("the globals definition's BlackMarketUpgrades is longer than an int".to_string()))?;
        plan.push((upgrade, p, position));
    }
    Ok(Some(plan))
}

/// The controller's `BlackMarketUpgrades` (an int array) and its property.
fn levels(
    space: &ObjectSpace,
    defs: Option<&ow_defs::DefStore>,
    controller: ObjRef,
) -> Result<(PropId, Vec<i32>), AttrError> {
    let p = prop_of(space, controller, "BlackMarketUpgrades", "the player controller")?;
    declared_array(space, p, Element::Int, "the controller's BlackMarketUpgrades")?;
    check_not_skipped(space, defs, controller, p, "BlackMarketUpgrades")?;
    let items = match space.read(controller, PropAddr::scalar(p))? {
        Value::Array(items) => items.clone(),
        other => {
            return Err(bad(format!(
                "the controller's BlackMarketUpgrades is a {}, not an array",
                other.kind_name()
            )));
        }
    };
    let mut out = Vec::with_capacity(items.len());
    for item in items.iter() {
        match item {
            Value::Int(i) => out.push(*i),
            other => {
                return Err(bad(format!(
                    "a BlackMarketUpgrades entry of the controller is a {}, not an int",
                    other.kind_name()
                )));
            }
        }
    }
    Ok((p, out))
}

/// Step 1: whether `context` counts as a controller (module documentation).
fn accepted(space: &ObjectSpace, context: ObjRef) -> Result<bool, AttrError> {
    if space.classes.by_path(CONTROLLER).is_none() {
        return Ok(true);
    }
    is_a(space, context, CONTROLLER)
}

/// The Off rule (module documentation).
fn native(cx: &mut EvalCx<'_>, resolver: ObjRef, context: ObjRef) -> Result<f32, AttrError> {
    // Step 1, read only.
    let controller = accepted(cx.world.parts().space, context)?;
    // Step 2: the index, and the cache assignments it needs.
    ensure_loaded(cx, resolver)?;
    {
        let WorldParts { space, defs } = cx.world.parts();
        if let Some(p) = space.prop(space.heap.get(resolver)?.class, "AssociatedBlackMarketUpgrade") {
            check_not_skipped(space, defs.as_deref(), resolver, p, "AssociatedBlackMarketUpgrade")?;
        }
    }
    let Some(upgrade) = object(
        "AssociatedBlackMarketUpgrade",
        &required(cx, resolver, "AssociatedBlackMarketUpgrade")?,
    )?
    else {
        return Ok(0.0);
    };
    let (field, cached) = cache_field(cx, upgrade)?;
    let (plan, index) = if cached != COLD {
        (Vec::new(), cached)
    } else {
        match plan_cache(cx)? {
            None => (Vec::new(), COLD),
            Some(plan) => {
                // The effective index comes from the pending assignments, not a reread of the field (the hub's
                // ruling in the final round of #451): the last occurrence of the asked upgrade, or -1 when it is not
                // listed.
                let index = plan
                    .iter()
                    .rev()
                    .find(|(u, _, _)| *u == upgrade)
                    .map_or(COLD, |(_, _, i)| *i);
                (plan, index)
            }
        }
    };
    // Step 3's write, decided and checked before any write.
    let growth = if controller && index != COLD {
        let at = usize::try_from(index)
            .map_err(|_| bad(format!("CachedUpgradeIndex {index} is below -1")))?;
        let WorldParts { space, defs } = cx.world.parts();
        if stand_in(space, context)? {
            // The controller holds no properties: its array cannot be grown (nor read). Refused before any write.
            return Err(NotYet::not_ported(ARRAY_WRITE, NOTE).into());
        }
        let (p, items) = levels(space, defs.as_deref(), context)?;
        if items.len() > at {
            Some((p, None, items[at]))
        } else {
            // The grown array, bounded and reserved before any write (review r1 of #458, item 2): a length past the
            // object model's array bound is bad data, and a reservation that fails refuses here, the cache untouched.
            let len = at + 1;
            if len > MAX_ARRAY_LENGTH as usize {
                return Err(bad(format!(
                    "growing the controller's BlackMarketUpgrades to {len} entries passes the array bound \
                     {MAX_ARRAY_LENGTH}"
                )));
            }
            let mut values: Vec<Value> = Vec::new();
            values
                .try_reserve_exact(len)
                .map_err(|e| bad(format!("reserving {len} entries for the controller's BlackMarketUpgrades: {e}")))?;
            values.extend(items.iter().map(|i| Value::Int(*i)));
            values.resize(len, Value::Int(0));
            Some((p, Some(values), 0))
        }
    } else {
        None
    };
    // Honor active load-free / read-only scopes before mutating CachedUpgradeIndex or growing BlackMarketUpgrades
    // (Sol r3 High #2 on #859).
    if let Some(unit) = crate::eval::load_free_unit() {
        if !plan.is_empty() {
            return Err(NotYet::not_read(
                format!("{unit}: {CACHE_WRITE} (a cache write is a write)"),
                NOTE,
            )
            .into());
        }
        if growth.as_ref().is_some_and(|(_, grown, _)| grown.is_some()) {
            return Err(NotYet::not_read(
                format!("{unit}: {ARRAY_WRITE} (growing BlackMarketUpgrades is a write)"),
                NOTE,
            )
            .into());
        }
    }
    // The writes: the cache, then the zero-fill. A later refusal of the same evaluation is terminal (the fold).
    let space = cx.world.parts().space;
    for (u, p, position) in &plan {
        space.write(*u, PropAddr::scalar(*p), Value::Int(*position))?;
    }
    debug_assert!(plan.is_empty() || {
        matches!(space.read(upgrade, PropAddr::scalar(field)), Ok(Value::Int(i)) if *i == index)
    });
    let wrote_cache = !plan.is_empty();
    let Some((p, grown, level)) = growth else {
        if wrote_cache {
            cx.note_writes();
        }
        return Ok(0.0);
    };
    if let Some(values) = grown {
        space.write(context, PropAddr::scalar(p), Value::array(values))?;
        cx.note_writes();
    } else if wrote_cache {
        cx.note_writes();
    }
    // The entry, an int as a float (a grown entry is a new zero).
    Ok(level as f32)
}

fn read(cx: &mut EvalCx<'_>, resolver: ObjRef, context: ObjRef) -> Result<f32, AttrError> {
    match parity(cx) {
        ParityMode::Reference => Err(reference_refusal(cx.world.parts().space, resolver)),
        _ => native(cx, resolver, context),
    }
}

impl ValueResolver for BlackMarketUpgrade {
    /// Reference refuses at the preflight as an unregistered class did (review r1 of #458, item 5), as metadata
    /// (review r2 of #573).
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
