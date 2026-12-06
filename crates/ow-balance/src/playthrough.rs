//! Owner: lane W3-BALANCE. The playthrough modifiers: `WillowGlobals.PlayThroughBasedBalanceModifiers` (one
//! `BalanceModifierDefinition` per playthrough, populated at index `PlaythroughToBalance - 1`) and the XP multiplier
//! helper that reads them for the mission reward and the kill credit (`NATIVE_PROGRESSION.md` section 2, "playthrough
//! multiplier"; `NATIVE_COMBAT_GROUNDWORK.md` section 5.2, step 3; `NATIVE_KILL_XP_AND_MAYA_RESOLVERS.md` section
//! 2.3).
//!
//! The helper, as read (`kind` 1 combat, 2 quests):
//!
//! 1. playthrough index 2 or more (UVHM): fetches `WillowGlobals.PlayThroughBasedBalanceModifiers[pt]` (populated at
//!    1-based `PlaythroughToBalance - 1`: Normal = 1 -> 0, TVHM = 2 -> 1, UVHM = 3 -> 2) and scans its
//!    `BalanceModifiers` array backward from the last element to index 0 for the first entry with
//!    `MinEffectiveLevel <= player_level`, returning plain `FloatProperty` `XPGainedFromCombatMultiplier` (combat) or
//!    `XPGainedFromQuestsMultiplier` (quests), or `1.0` if no entry matches;
//! 2. otherwise (`pt` 0 or 1), if the player's level is at least 50: fetches the playthrough-3 modifier
//!    (`PlayThroughBasedBalanceModifiers[2]`) and returns plain `FloatProperty`
//!    `ModifierToXPGainedTowardsNewLevelsInEarlierPlaythroughs[pt]` (`array_dim = 2` in `WillowGame.upk`);
//! 3. otherwise **1.0** (reads no globals).
//!
//! Under `ParityMode::Reference`, the C++ reference oracle does not model UVHM or level >= 50 modifiers, so
//! [`playthrough_modifier`] and the UVHM / level >= 50 branches of [`xp_multiplier`] stay `NotYet { NotRead }`. Under
//! `ParityMode::Off` (including worlds with no `DefStore`), missing or unpopulated `WillowGlobals`,
//! `PlayThroughBasedBalanceModifiers`, modifier slot, or required properties refuse with typed `NotYet { NotRead }`
//! rather than silently falling back to `1.0`, properties skipped during `ow-defs` decode refuse with typed
//! `NotYet { LayerAbsent("ow-defs") }`, and any `NotYet` after a lazy load carries the `"stopped after partial writes: "`
//! prefix once. **Status: UNVERIFIED** in the running game; the 1.0 of the first playthrough below level 50 is behind
//! the live Fire mission XP of 395 (`REALGAME_GROUND_TRUTH.md`).

use ow_attr::AttributeSystem;
use ow_attr::api::{AttrError, EvalCx, WorldParts};
use ow_attr::eval::{PARTIAL_WRITES, ensure_loaded};
use ow_core::NotYet;
use ow_core::parity::ParityMode;
use ow_defs::DefStore;
use ow_object::heap::ObjectSpace;
use ow_object::ids::{ClassId, ObjRef, PropAddr, PropId, StructId};
use ow_object::layout::PropKind;
use ow_object::value::Value;

use crate::types::{BalanceError, ExpLevel, Playthrough};

/// The record the Reference-mode refusals and step-3 fast path name.
pub const RECORD: &str = "NATIVE_PROGRESSION.md section 2";

/// The record the Off-mode playthrough modifier rules come from.
pub const RECORD_OFF: &str = "NATIVE_KILL_XP_AND_MAYA_RESOLVERS.md section 2.3";

/// The level from which step 2 of the helper applies (`NATIVE_PROGRESSION.md` section 2;
/// `NATIVE_KILL_XP_AND_MAYA_RESOLVERS.md` section 2.3: constant base cap `50`). Below it, the first two playthroughs
/// take 1.0 without reading globals.
pub const EARLIER_PLAYTHROUGH_LEVEL: i32 = 50;

/// Which XP the multiplier scales: the helper's `kind` argument.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum XpKind {
    /// Kind 1: combat (the kill credit), `XPGainedFromCombatMultiplier` in UVHM.
    Combat,
    /// Kind 2: quests (the mission reward), `XPGainedFromQuestsMultiplier` in UVHM.
    Quests,
}

impl XpKind {
    /// The helper's kind number.
    pub fn number(self) -> u8 {
        match self {
            XpKind::Combat => 1,
            XpKind::Quests => 2,
        }
    }
}

/// The world's parity mode: its store's, or `ParityMode::Off` when the world has no store (matches
/// `ow_attr::eval::parity`).
fn parity(cx: &mut EvalCx<'_>) -> ParityMode {
    cx.world
        .parts()
        .defs
        .map_or(ParityMode::Off, |d| d.mode())
}

fn bad(reason: impl Into<String>) -> BalanceError {
    BalanceError::Attr(AttrError::BadData {
        reason: reason.into().into(),
    })
}

fn finite(field: &str, value: f32) -> Result<f32, BalanceError> {
    if value.is_finite() {
        Ok(value)
    } else {
        Err(bad(format!("{field} is non-finite ({value})")))
    }
}

const WILLOW_GLOBALS_CLASS: &str = "WillowGame.WillowGlobals";
const BALANCE_MODIFIER_CLASS: &str = "WillowGame.BalanceModifierDefinition";

fn is_class_child_of(space: &ObjectSpace, class: ClassId, path: &str) -> bool {
    let mut cur = Some(class);
    for _ in 0..256 {
        let Some(c) = cur else {
            return false;
        };
        let Some(layout) = space.classes.get_layout(c) else {
            return false;
        };
        if layout.path().as_str().eq_ignore_ascii_case(path) {
            return true;
        }
        cur = layout.super_class();
    }
    false
}

fn is_skipped(defs: Option<&DefStore>, space: &ObjectSpace, obj: ObjRef, prop: PropId) -> bool {
    defs.is_some_and(|d| d.is_skipped_or_inherited(space, obj, prop))
}

fn require_resident(
    space: &ObjectSpace,
    defs: Option<&DefStore>,
    obj: ObjRef,
    what: &str,
) -> Result<(), BalanceError> {
    let entry = space.heap.get(obj).map_err(AttrError::from)?;
    let slotless = space
        .classes
        .get_layout(entry.class)
        .is_some_and(|l| entry.slots.len() < l.slot_count() as usize);
    let unloaded_or_failed =
        defs.is_some_and(|d| d.is_unloaded(space, obj) || d.is_failed(space, obj));
    if unloaded_or_failed || slotless {
        return Err(NotYet::not_read(
            format!("{what}: unloaded or slotless object"),
            RECORD_OFF,
        )
        .into());
    }
    Ok(())
}

fn counters(cx: &mut EvalCx<'_>) -> (u64, u64) {
    let WorldParts { space, defs, .. } = cx.world.parts();
    (
        space.heap.committed_writes(),
        defs.as_ref().map_or(0, |d| d.load_transitions()),
    )
}

/// Runs an Off-mode operation while tracking committed heap writes and `DefStore` load transitions (lazy loads count as
/// writes). If either counter moves, marks the evaluation context via [`EvalCx::note_writes`] and prefixes any
/// returned [`BalanceError::NotYet`] once with `"stopped after partial writes: "`, keeping its kind and record.
/// Under `ParityMode::Reference`, executes `op` directly without modifying Reference behavior.
pub(crate) fn tracked<T>(
    cx: &mut EvalCx<'_>,
    op: impl FnOnce(&mut EvalCx<'_>) -> Result<T, BalanceError>,
) -> Result<T, BalanceError> {
    if parity(cx) == ParityMode::Reference {
        return op(cx);
    }
    let start = counters(cx);
    let result = op(cx);
    let wrote = counters(cx) != start;
    if wrote {
        cx.note_writes();
    }
    match result {
        Err(BalanceError::NotYet(n)) if wrote && !n.what.starts_with(PARTIAL_WRITES) => {
            Err(NotYet::new(format!("{PARTIAL_WRITES}: {}", n.what), n.missing, n.record).into())
        }
        other => other,
    }
}

/// Validates that `BalanceModification` struct `st` declares `MinEffectiveLevel` as a plain scalar byte or int and
/// `mult_field` as a plain scalar float (checked upfront so empty or non-matching `BalanceModifiers` tables never
/// silently return `1.0` on a corrupt struct declaration).
fn validate_balance_mod_struct(
    space: &ObjectSpace,
    st: StructId,
    mult_field: &str,
) -> Result<(), BalanceError> {
    let layout = space
        .classes
        .struct_layout(st)
        .ok_or_else(|| bad(format!("struct {st:?} has no layout")))?;
    let level_id = space.names.find("MinEffectiveLevel").ok_or_else(|| {
        bad(format!(
            "struct {} declares no MinEffectiveLevel",
            layout.path().as_str()
        ))
    })?;
    let (_, level_decl) = layout.field(level_id).ok_or_else(|| {
        bad(format!(
            "struct {} declares no MinEffectiveLevel",
            layout.path().as_str()
        ))
    })?;
    if level_decl.array_dim != 1
        || !matches!(
            level_decl.kind,
            PropKind::Byte { enum_: None } | PropKind::Int
        )
    {
        return Err(bad(format!(
            "MinEffectiveLevel is declared as {:?}[{}], not a scalar byte or int",
            level_decl.kind, level_decl.array_dim
        )));
    }
    let mult_id = space.names.find(mult_field).ok_or_else(|| {
        bad(format!(
            "struct {} declares no {mult_field}",
            layout.path().as_str()
        ))
    })?;
    let (_, mult_decl) = layout.field(mult_id).ok_or_else(|| {
        bad(format!(
            "struct {} declares no {mult_field}",
            layout.path().as_str()
        ))
    })?;
    if mult_decl.array_dim != 1 || !matches!(mult_decl.kind, PropKind::Float) {
        return Err(bad(format!(
            "{mult_field} is declared as {:?}[{}], not a scalar float",
            mult_decl.kind, mult_decl.array_dim
        )));
    }
    Ok(())
}

/// Reads a scalar level threshold (`BalanceModification.MinEffectiveLevel`, declared as `Core.ByteProperty` in
/// `WillowGame.upk`; synthetic fixtures may also use `IntProperty`).
fn struct_scalar_level(space: &ObjectSpace, v: &Value, name: &str) -> Result<i32, BalanceError> {
    let s = v.as_struct().ok_or_else(|| {
        bad(format!(
            "BalanceModifiers entry is {}, not a struct",
            v.kind_name()
        ))
    })?;
    let layout = space
        .classes
        .struct_layout(s.ty)
        .ok_or_else(|| bad(format!("struct {:?} has no layout", s.ty)))?;
    let id = space.names.find(name).ok_or_else(|| {
        bad(format!(
            "struct {} declares no {name}",
            layout.path().as_str()
        ))
    })?;
    let (idx, decl) = layout.field(id).ok_or_else(|| {
        bad(format!(
            "struct {} declares no {name}",
            layout.path().as_str()
        ))
    })?;
    if decl.array_dim != 1
        || !matches!(decl.kind, PropKind::Byte { enum_: None } | PropKind::Int)
    {
        return Err(bad(format!(
            "{name} is declared as {:?}[{}], not a scalar byte or int",
            decl.kind, decl.array_dim
        )));
    }
    match usize::try_from(idx).ok().and_then(|i| s.fields.get(i)) {
        Some(Value::Byte(b)) => Ok(i32::from(*b)),
        Some(Value::Int(i)) => Ok(*i),
        Some(other) => Err(bad(format!(
            "{name} holds {}, not a byte or int",
            other.kind_name()
        ))),
        None => Err(bad(format!(
            "struct {} value lacks field {name}",
            layout.path().as_str()
        ))),
    }
}

/// Reads a plain scalar `FloatProperty` field from a `BalanceModification` struct entry and validates finiteness.
fn struct_scalar_float(space: &ObjectSpace, v: &Value, name: &str) -> Result<f32, BalanceError> {
    let s = v.as_struct().ok_or_else(|| {
        bad(format!(
            "BalanceModifiers entry is {}, not a struct",
            v.kind_name()
        ))
    })?;
    let layout = space
        .classes
        .struct_layout(s.ty)
        .ok_or_else(|| bad(format!("struct {:?} has no layout", s.ty)))?;
    let id = space.names.find(name).ok_or_else(|| {
        bad(format!(
            "struct {} declares no {name}",
            layout.path().as_str()
        ))
    })?;
    let (idx, decl) = layout.field(id).ok_or_else(|| {
        bad(format!(
            "struct {} declares no {name}",
            layout.path().as_str()
        ))
    })?;
    if decl.array_dim != 1 || !matches!(decl.kind, PropKind::Float) {
        return Err(bad(format!(
            "{name} is declared as {:?}[{}], not a scalar float",
            decl.kind, decl.array_dim
        )));
    }
    match usize::try_from(idx).ok().and_then(|i| s.fields.get(i)) {
        Some(Value::Float(f)) => finite(name, *f),
        Some(other) => Err(bad(format!(
            "{name} holds {}, not a float",
            other.kind_name()
        ))),
        None => Err(bad(format!(
            "struct {} value lacks field {name}",
            layout.path().as_str()
        ))),
    }
}

/// Validates `wg` class ancestry (`WillowGame.WillowGlobals`) and `PlayThroughBasedBalanceModifiers` declaration
/// metadata strictly BEFORE residency or lazy loading.
fn validate_willow_globals_mods_prop(
    space: &ObjectSpace,
    wg: ObjRef,
    what: &str,
) -> Result<PropId, BalanceError> {
    let class = space.heap.get(wg).map_err(AttrError::from)?.class;
    if !is_class_child_of(space, class, WILLOW_GLOBALS_CLASS) {
        let path = space
            .classes
            .get_layout(class)
            .map_or("<unknown>", |l| l.path().as_str());
        return Err(bad(format!(
            "{what}: globals object is {path}, not a {WILLOW_GLOBALS_CLASS}"
        )));
    }
    let Some(prop) = space.prop(class, "PlayThroughBasedBalanceModifiers") else {
        return Err(NotYet::not_read(
            format!("{what}: WillowGlobals declares no PlayThroughBasedBalanceModifiers"),
            RECORD_OFF,
        )
        .into());
    };
    match space.classes.decl(prop) {
        Some(d)
            if d.array_dim == 1
                && matches!(
                    &d.kind,
                    PropKind::Array(inner)
                        if matches!(**inner, PropKind::Object { class: elem_cls } if is_class_child_of(space, elem_cls, BALANCE_MODIFIER_CLASS))
                ) => {}
        other => {
            return Err(bad(format!(
                "WillowGlobals.PlayThroughBasedBalanceModifiers has invalid layout {other:?}"
            )));
        }
    }
    Ok(prop)
}

/// Reads slot `slot` from a resident `WillowGlobals.PlayThroughBasedBalanceModifiers`, checking decode skips and
/// validating `WillowGame.BalanceModifierDefinition` class ancestry BEFORE loading or residency checks on the element.
fn read_playthrough_modifier_slot(
    space: &ObjectSpace,
    defs: Option<&DefStore>,
    wg: ObjRef,
    prop: PropId,
    slot: usize,
    what: &str,
) -> Result<Option<ObjRef>, BalanceError> {
    if is_skipped(defs, space, wg, prop) {
        return Err(NotYet::layer_absent(
            format!("{what}: WillowGlobals.PlayThroughBasedBalanceModifiers was skipped during decode"),
            "ow-defs",
            RECORD_OFF,
        )
        .into());
    }
    let val = space
        .read(wg, PropAddr::scalar(prop))
        .map_err(AttrError::from)?;
    let Some(elems) = val.elements() else {
        return Err(bad(format!(
            "WillowGlobals.PlayThroughBasedBalanceModifiers holds {}, not an array",
            val.kind_name()
        )));
    };
    if elems.is_empty() {
        return Err(NotYet::not_read(
            format!("{what}: WillowGlobals.PlayThroughBasedBalanceModifiers is empty (unpopulated)"),
            RECORD_OFF,
        )
        .into());
    }
    let selected = match elems.get(slot) {
        None | Some(Value::Object(None)) => None,
        Some(Value::Object(Some(obj))) => Some(*obj),
        Some(other) => {
            return Err(bad(format!(
                "WillowGlobals.PlayThroughBasedBalanceModifiers[{slot}] holds {}, not an object",
                other.kind_name()
            )));
        }
    };
    if let Some(bm) = selected {
        let bm_class = space.heap.get(bm).map_err(AttrError::from)?.class;
        if !is_class_child_of(space, bm_class, BALANCE_MODIFIER_CLASS) {
            let path = space
                .classes
                .get_layout(bm_class)
                .map_or("<unknown>", |l| l.path().as_str());
            return Err(bad(format!(
                "WillowGlobals.PlayThroughBasedBalanceModifiers[{slot}] is {path}, not a {BALANCE_MODIFIER_CLASS}"
            )));
        }
    }
    Ok(selected)
}

fn read_uvhm_multiplier(
    space: &ObjectSpace,
    defs: Option<&DefStore>,
    bm: ObjRef,
    kind: XpKind,
    player_level: i32,
    what: &str,
) -> Result<f32, BalanceError> {
    let class = space.heap.get(bm).map_err(AttrError::from)?.class;
    let Some(prop) = space.prop(class, "BalanceModifiers") else {
        return Err(NotYet::not_read(
            format!("{what}: BalanceModifierDefinition declares no BalanceModifiers"),
            RECORD_OFF,
        )
        .into());
    };
    if is_skipped(defs, space, bm, prop) {
        return Err(NotYet::layer_absent(
            format!("{what}: BalanceModifierDefinition.BalanceModifiers was skipped during decode"),
            "ow-defs",
            RECORD_OFF,
        )
        .into());
    }
    let entry_st = match space.classes.decl(prop) {
        Some(d) if d.array_dim == 1 => match &d.kind {
            PropKind::Array(inner) => match **inner {
                PropKind::Struct(st) => st,
                _ => {
                    return Err(bad(format!(
                        "BalanceModifierDefinition.BalanceModifiers has invalid layout {:?}",
                        Some(d)
                    )));
                }
            },
            _ => {
                return Err(bad(format!(
                    "BalanceModifierDefinition.BalanceModifiers has invalid layout {:?}",
                    Some(d)
                )));
            }
        },
        other => {
            return Err(bad(format!(
                "BalanceModifierDefinition.BalanceModifiers has invalid layout {other:?}"
            )));
        }
    };
    let mult_field = match kind {
        XpKind::Combat => "XPGainedFromCombatMultiplier",
        XpKind::Quests => "XPGainedFromQuestsMultiplier",
    };
    validate_balance_mod_struct(space, entry_st, mult_field)?;
    let val = space
        .read(bm, PropAddr::scalar(prop))
        .map_err(AttrError::from)?;
    let Some(entries) = val.elements() else {
        return Err(bad(format!(
            "BalanceModifierDefinition.BalanceModifiers holds {}, not an array",
            val.kind_name()
        )));
    };
    for entry in entries.iter().rev() {
        let min_level = struct_scalar_level(space, entry, "MinEffectiveLevel")?;
        if min_level <= player_level {
            return struct_scalar_float(space, entry, mult_field);
        }
    }
    Ok(1.0)
}

fn read_earlier_pt_multiplier(
    space: &ObjectSpace,
    defs: Option<&DefStore>,
    bm: ObjRef,
    idx: usize,
    what: &str,
) -> Result<f32, BalanceError> {
    let class = space.heap.get(bm).map_err(AttrError::from)?.class;
    let Some(prop) = space.prop(
        class,
        "ModifierToXPGainedTowardsNewLevelsInEarlierPlaythroughs",
    ) else {
        return Err(NotYet::not_read(
            format!(
                "{what}: BalanceModifierDefinition declares no ModifierToXPGainedTowardsNewLevelsInEarlierPlaythroughs"
            ),
            RECORD_OFF,
        )
        .into());
    };
    if is_skipped(defs, space, bm, prop) {
        return Err(NotYet::layer_absent(
            format!(
                "{what}: BalanceModifierDefinition.ModifierToXPGainedTowardsNewLevelsInEarlierPlaythroughs was skipped during decode"
            ),
            "ow-defs",
            RECORD_OFF,
        )
        .into());
    }
    match space.classes.decl(prop) {
        Some(d) if d.array_dim > 1 && matches!(d.kind, PropKind::Float) => {
            if idx >= usize::try_from(d.array_dim).unwrap_or(0) {
                return Err(NotYet::not_read(
                    format!(
                        "{what}: ModifierToXPGainedTowardsNewLevelsInEarlierPlaythroughs[{idx}] is out of bounds"
                    ),
                    RECORD_OFF,
                )
                .into());
            }
            match space
                .read(bm, PropAddr::element(prop, idx as u32))
                .map_err(AttrError::from)?
            {
                Value::Float(f) => {
                    finite("ModifierToXPGainedTowardsNewLevelsInEarlierPlaythroughs", *f)
                }
                other => Err(bad(format!(
                    "ModifierToXPGainedTowardsNewLevelsInEarlierPlaythroughs[{idx}] holds {}, not a float",
                    other.kind_name()
                ))),
            }
        }
        Some(d)
            if d.array_dim == 1
                && matches!(
                    &d.kind,
                    PropKind::Array(inner) if matches!(**inner, PropKind::Float)
                ) =>
        {
            let v = space
                .read(bm, PropAddr::scalar(prop))
                .map_err(AttrError::from)?;
            let Some(elems) = v.elements() else {
                return Err(bad(format!(
                    "ModifierToXPGainedTowardsNewLevelsInEarlierPlaythroughs holds {}, not an array",
                    v.kind_name()
                )));
            };
            match elems.get(idx) {
                Some(Value::Float(f)) => {
                    finite("ModifierToXPGainedTowardsNewLevelsInEarlierPlaythroughs", *f)
                }
                Some(other) => Err(bad(format!(
                    "ModifierToXPGainedTowardsNewLevelsInEarlierPlaythroughs[{idx}] holds {}, not a float",
                    other.kind_name()
                ))),
                None => Err(NotYet::not_read(
                    format!(
                        "{what}: ModifierToXPGainedTowardsNewLevelsInEarlierPlaythroughs[{idx}] is missing"
                    ),
                    RECORD_OFF,
                )
                .into()),
            }
        }
        other => Err(bad(format!(
            "ModifierToXPGainedTowardsNewLevelsInEarlierPlaythroughs has invalid layout {other:?}"
        ))),
    }
}

/// Load-free, write-free Off lookup of the playthrough XP multiplier sharing [`playthrough_modifier`] and
/// [`xp_multiplier`]'s class-ancestry, layout, and `DefStore::is_skipped_or_inherited` checks.
///
/// Validates class ancestry (`WillowGame.WillowGlobals` and `WillowGame.BalanceModifierDefinition`) strictly BEFORE
/// residency so wrong-class handles refuse as bad data rather than `NotRead`. Accepts any non-negative 0-based
/// playthrough index `pt` (negative `pt` refuses as bad data). **UNVERIFIED** in the running game.
pub fn xp_multiplier_resident_off(
    space: &ObjectSpace,
    defs: Option<&DefStore>,
    willow_globals: Option<ObjRef>,
    kind: XpKind,
    pt: i32,
    player_level: i32,
    what: &str,
) -> Result<f32, BalanceError> {
    if pt < 0 {
        return Err(bad(format!("CurrentPlaythrough ({pt}) is negative")));
    }
    if pt <= 1 && player_level < EARLIER_PLAYTHROUGH_LEVEL {
        return Ok(1.0);
    }
    let Some(wg) = willow_globals else {
        return Err(NotYet::not_read(
            format!("{what}: WillowGlobals is absent for playthrough {pt} / level {player_level} XP modifier"),
            RECORD_OFF,
        )
        .into());
    };
    let prop = validate_willow_globals_mods_prop(space, wg, what)?;
    require_resident(space, defs, wg, what)?;
    if pt >= 2 {
        let slot = pt as usize;
        let Some(bm) = read_playthrough_modifier_slot(space, defs, wg, prop, slot, what)? else {
            return Err(NotYet::not_read(
                format!("{what}: PlayThroughBasedBalanceModifiers[{slot}] is absent or None (unpopulated)"),
                RECORD_OFF,
            )
            .into());
        };
        require_resident(space, defs, bm, what)?;
        read_uvhm_multiplier(space, defs, bm, kind, player_level, what)
    } else {
        let Some(bm) = read_playthrough_modifier_slot(space, defs, wg, prop, 2, what)? else {
            return Err(NotYet::not_read(
                format!("{what}: PlayThroughBasedBalanceModifiers[2] is absent or None for over-50 attenuation"),
                RECORD_OFF,
            )
            .into());
        };
        require_resident(space, defs, bm, what)?;
        read_earlier_pt_multiplier(space, defs, bm, pt as usize, what)
    }
}

/// The `PlayThroughBasedBalanceModifiers` entry (a `BalanceModifierDefinition`) of playthrough `pt`, read from the
/// world's `WillowGlobals` object at 0-based slot `pt.index()` (populated at `PlaythroughToBalance - 1`: Normal = 1 ->
/// 0, TVHM = 2 -> 1, UVHM = 3 -> 2; `NATIVE_KILL_XP_AND_MAYA_RESOLVERS.md` section 2.3, **UNVERIFIED** in game).
///
/// - Under `ParityMode::Reference`, stays `NotYet { NotRead }` (Reference invariance).
/// - Under `ParityMode::Off`, refuses with `NotYet { NotRead }` when `WillowGlobals` is absent, declares no
///   `PlayThroughBasedBalanceModifiers`, or holds an empty (unpopulated) array, and with `NotYet { LayerAbsent("ow-defs") }`
///   when `PlayThroughBasedBalanceModifiers` was skipped during decode. Any `NotYet` after a lazy load is prefixed once
///   with `"stopped after partial writes: "`. When the array is populated, returns `Ok(Some(bm))` (after
///   [`ensure_loaded`]) or `Ok(None)` if slot `pt.index()` is `None` or past the end of the array.
pub fn playthrough_modifier(
    cx: &mut EvalCx<'_>,
    pt: Playthrough,
) -> Result<Option<ObjRef>, BalanceError> {
    if parity(cx) == ParityMode::Reference {
        return Err(NotYet::not_read(
            format!(
                "which PlayThroughBasedBalanceModifiers entry serves playthrough index {} (by position or by its PlaythroughToBalance, whose numbering is not read)",
                pt.index()
            ),
            RECORD,
        )
        .into());
    }
    tracked(cx, |cx| {
        let Some(wg) = cx.world.globals_object()? else {
            return Err(NotYet::not_read(
                format!(
                    "playthrough_modifier: WillowGlobals is absent for playthrough index {}",
                    pt.index()
                ),
                RECORD_OFF,
            )
            .into());
        };
        // Validate WillowGlobals class ancestry and PlayThroughBasedBalanceModifiers declaration metadata
        // strictly BEFORE calling `ensure_loaded` so malformed/lookalike handles never trigger a lazy load.
        let prop = {
            let WorldParts { space, .. } = cx.world.parts();
            validate_willow_globals_mods_prop(space, wg, "playthrough_modifier")?
        };
        ensure_loaded(cx, wg)?;

        let bm = {
            let WorldParts { space, defs, .. } = cx.world.parts();
            read_playthrough_modifier_slot(
                space,
                defs.as_deref(),
                wg,
                prop,
                usize::from(pt.index()),
                "playthrough_modifier",
            )?
        };

        if let Some(bm) = bm {
            ensure_loaded(cx, bm)?;
        }
        Ok(bm)
    })
}

/// The XP multiplier `m` of the mission reward ([`XpKind::Quests`]) and the kill credit ([`XpKind::Combat`]) for a
/// player at `player_level` in playthrough `pt` (`NATIVE_KILL_XP_AND_MAYA_RESOLVERS.md` section 2.3; **UNVERIFIED** in
/// game except for the 1.0 fast path in the first playthrough below level 50 behind Fire mission XP 395):
///
/// - `pt` 0 or 1 and `player_level < 50`: returns `1.0` directly without reading globals (both modes).
/// - Under `ParityMode::Reference`, UVHM and `player_level >= 50` stay `NotYet { NotRead }`.
/// - Under `ParityMode::Off`:
///   - `pt >= 2` (UVHM): reads `PlayThroughBasedBalanceModifiers[pt]`, scans `BalanceModifiers` backward for the first
///     entry with `MinEffectiveLevel <= player_level`, and returns plain float `XPGainedFromCombatMultiplier` or
///     `XPGainedFromQuestsMultiplier` (`1.0` if the resident table has no matching entry).
///   - `pt` 0 or 1 with `player_level >= 50`: reads `PlayThroughBasedBalanceModifiers[2]` and returns plain float
///     `ModifierToXPGainedTowardsNewLevelsInEarlierPlaythroughs[pt]`.
///   - Missing/unpopulated `WillowGlobals`, modifier slot, or required properties refuse with typed `NotYet { NotRead }`
///     instead of silently falling back to `1.0`; decode-skipped properties refuse with typed
///     `NotYet { LayerAbsent("ow-defs") }`; any `NotYet` after a lazy load is prefixed once with
///     `"stopped after partial writes: "`.
///
/// The `sys` parameter is kept for signature stability; all multiplier fields are plain `FloatProperty` values rather
/// than `AttributeInitializationData`.
pub fn xp_multiplier(
    sys: &AttributeSystem,
    cx: &mut EvalCx<'_>,
    kind: XpKind,
    pt: Playthrough,
    player_level: ExpLevel,
) -> Result<f32, BalanceError> {
    let _ = sys;
    if pt.index() < 2 && player_level.get() < EARLIER_PLAYTHROUGH_LEVEL {
        return Ok(1.0);
    }
    if parity(cx) == ParityMode::Reference {
        if pt.index() >= 2 {
            return Err(NotYet::not_read(
                format!(
                    "the kind-{} XP multiplier in playthrough index {}: the BalanceModifiers entry by MinEffectiveLevel",
                    kind.number(),
                    pt.index()
                ),
                RECORD,
            )
            .into());
        }
        return Err(NotYet::not_read(
            format!(
                "the kind-{} XP multiplier at level {} in playthrough index {}: ModifierToXPGainedTowardsNewLevelsInEarlierPlaythroughs",
                kind.number(),
                player_level.get(),
                pt.index()
            ),
            RECORD,
        )
        .into());
    }

    tracked(cx, |cx| {
        if pt.index() >= 2 {
            let Some(bm) = playthrough_modifier(cx, pt)? else {
                return Err(NotYet::not_read(
                    format!(
                        "xp_multiplier: PlayThroughBasedBalanceModifiers[{}] is absent or None (unpopulated)",
                        pt.index()
                    ),
                    RECORD_OFF,
                )
                .into());
            };
            let WorldParts { space, defs, .. } = cx.world.parts();
            read_uvhm_multiplier(
                space,
                defs.as_deref(),
                bm,
                kind,
                player_level.get(),
                "xp_multiplier",
            )
        } else {
            // pt == 0 || pt == 1 with player_level >= 50: over-50 attenuation from PlayThroughBasedBalanceModifiers[2].
            let Some(bm) = playthrough_modifier(cx, Playthrough::UVHM)? else {
                return Err(NotYet::not_read(
                    "xp_multiplier: PlayThroughBasedBalanceModifiers[2] is absent or None for over-50 attenuation",
                    RECORD_OFF,
                )
                .into());
            };
            let WorldParts { space, defs, .. } = cx.world.parts();
            read_earlier_pt_multiplier(
                space,
                defs.as_deref(),
                bm,
                usize::from(pt.index()),
                "xp_multiplier",
            )
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::offline::fixture::Fx;
    use ow_attr::api::{AttrWorld, GlobalSlots, NumForms};
    use ow_core::notyet::Missing;
    use ow_core::rand::{CrtStream, Rand15};
    use ow_defs::identity::IdentityPolicy;
    use ow_object::heap::Origin;
    use ow_object::ids::{ClassId, StructId};
    use ow_object::layout::PropertyDecl;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    struct MiniWorld {
        space: ObjectSpace,
        defs: Option<DefStore>,
        globals: Option<ObjRef>,
        slots: GlobalSlots,
    }

    impl MiniWorld {
        fn new(space: ObjectSpace, globals: Option<ObjRef>) -> Self {
            MiniWorld {
                space,
                defs: None,
                globals,
                slots: GlobalSlots::default(),
            }
        }

        fn with_defs(mut self, defs: DefStore) -> Self {
            self.defs = Some(defs);
            self
        }
    }

    impl AttrWorld for MiniWorld {
        fn parts(&mut self) -> WorldParts<'_> {
            WorldParts::new(&mut self.space, self.defs.as_mut())
        }

        fn globals(&mut self) -> Result<ObjRef, AttrError> {
            self.globals.ok_or_else(|| {
                NotYet::layer_absent("engine globals", "ow-world", "test world").into()
            })
        }

        fn globals_object(&mut self) -> Result<Option<ObjRef>, AttrError> {
            Ok(self.globals)
        }

        fn game_info(&mut self) -> Result<Option<ObjRef>, AttrError> {
            Ok(None)
        }

        fn global_slots(&mut self) -> &mut GlobalSlots {
            &mut self.slots
        }

        fn attribute_changed(
            &mut self,
            _owner: ObjRef,
            _value_prop: PropId,
            _forms: NumForms,
        ) -> Result<(), AttrError> {
            Ok(())
        }

        fn rng(&mut self, _s: CrtStream) -> Result<&mut dyn Rand15, AttrError> {
            Err(NotYet::layer_absent("rng", "ow-world", "test world").into())
        }
    }

    fn temp_dir(tag: &str) -> PathBuf {
        static N: AtomicU64 = AtomicU64::new(0);
        let id = N.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "ow_balance_playthrough_{tag}_{}_{id}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    struct ModifierSpace {
        space: ObjectSpace,
        globals_cls: ClassId,
        bm_cls: ClassId,
        entry_st: StructId,
        level_is_byte: bool,
        earlier_is_fixed: bool,
    }

    impl ModifierSpace {
        /// Builds a synthetic `ObjectSpace` matching the cooked `WillowGame.upk` layout:
        /// - `BalanceModification.MinEffectiveLevel`: `ByteProperty` (or `IntProperty` when `level_is_byte == false`)
        /// - `ModifierToXPGainedTowardsNewLevelsInEarlierPlaythroughs`: `FloatProperty[2]` (or `Array<Float>` when
        ///   `earlier_is_fixed == false`)
        fn new(level_is_byte: bool, earlier_is_fixed: bool) -> Self {
            let mut space = ObjectSpace::new();
            let object = space
                .classes
                .define("Core.Object", None, vec![])
                .unwrap();
            let level_kind = if level_is_byte {
                PropKind::Byte { enum_: None }
            } else {
                PropKind::Int
            };
            let min_name = space.names.intern("MinEffectiveLevel");
            let combat_name = space.names.intern("XPGainedFromCombatMultiplier");
            let quests_name = space.names.intern("XPGainedFromQuestsMultiplier");
            let entry_st = space
                .classes
                .define_struct(
                    "WillowGame.BalanceModifierDefinition.BalanceModification",
                    None,
                    vec![
                        PropertyDecl::new(min_name, level_kind),
                        PropertyDecl::new(combat_name, PropKind::Float),
                        PropertyDecl::new(quests_name, PropKind::Float),
                    ],
                )
                .unwrap();
            let pt_name = space.names.intern("PlaythroughToBalance");
            let mods_name = space.names.intern("BalanceModifiers");
            let earlier_name = space
                .names
                .intern("ModifierToXPGainedTowardsNewLevelsInEarlierPlaythroughs");
            let earlier_decl = if earlier_is_fixed {
                PropertyDecl::new(earlier_name, PropKind::Float).with_array_dim(2)
            } else {
                PropertyDecl::new(earlier_name, PropKind::Array(Box::new(PropKind::Float)))
            };
            let bm_cls = space
                .classes
                .define(
                    "WillowGame.BalanceModifierDefinition",
                    Some(object),
                    vec![
                        PropertyDecl::new(pt_name, PropKind::Int),
                        PropertyDecl::new(
                            mods_name,
                            PropKind::Array(Box::new(PropKind::Struct(entry_st))),
                        ),
                        earlier_decl,
                    ],
                )
                .unwrap();
            let array_name = space.names.intern("PlayThroughBasedBalanceModifiers");
            let globals_cls = space
                .classes
                .define(
                    "WillowGame.WillowGlobals",
                    Some(object),
                    vec![PropertyDecl::new(
                        array_name,
                        PropKind::Array(Box::new(PropKind::Object { class: bm_cls })),
                    )],
                )
                .unwrap();
            ModifierSpace {
                space,
                globals_cls,
                bm_cls,
                entry_st,
                level_is_byte,
                earlier_is_fixed,
            }
        }

        fn make_entry(&mut self, min_level: u8, combat: f32, quests: f32) -> Value {
            let mut v = self.space.classes.struct_defaults(self.entry_st).unwrap();
            let set_field = |space: &ObjectSpace, v: &mut Value, name: &str, val: Value| {
                let id = space.names.find(name).unwrap();
                let (idx, _) = space
                    .classes
                    .struct_layout(self.entry_st)
                    .unwrap()
                    .field(id)
                    .unwrap();
                v.struct_mut().unwrap().fields[idx as usize] = val;
            };
            let lvl_val = if self.level_is_byte {
                Value::Byte(min_level)
            } else {
                Value::Int(i32::from(min_level))
            };
            set_field(&self.space, &mut v, "MinEffectiveLevel", lvl_val);
            set_field(
                &self.space,
                &mut v,
                "XPGainedFromCombatMultiplier",
                Value::Float(combat),
            );
            set_field(
                &self.space,
                &mut v,
                "XPGainedFromQuestsMultiplier",
                Value::Float(quests),
            );
            v
        }

        fn make_bm(
            &mut self,
            name: &str,
            playthrough_to_balance: i32,
            rows: Vec<(u8, f32, f32)>,
            earlier: &[f32],
        ) -> ObjRef {
            let bm = self
                .space
                .alloc(self.bm_cls, name, None, Origin::Runtime)
                .unwrap();
            let p_pt = self.space.prop(self.bm_cls, "PlaythroughToBalance").unwrap();
            self.space
                .write(bm, PropAddr::scalar(p_pt), Value::Int(playthrough_to_balance))
                .unwrap();
            let entries: Vec<Value> = rows
                .into_iter()
                .map(|(lvl, c, q)| self.make_entry(lvl, c, q))
                .collect();
            let p_mods = self.space.prop(self.bm_cls, "BalanceModifiers").unwrap();
            self.space
                .write(bm, PropAddr::scalar(p_mods), Value::array(entries))
                .unwrap();
            let p_earlier = self
                .space
                .prop(
                    self.bm_cls,
                    "ModifierToXPGainedTowardsNewLevelsInEarlierPlaythroughs",
                )
                .unwrap();
            if self.earlier_is_fixed {
                for (i, f) in earlier.iter().enumerate() {
                    self.space
                        .write(bm, PropAddr::element(p_earlier, i as u32), Value::Float(*f))
                        .unwrap();
                }
            } else {
                let vals = earlier.iter().copied().map(Value::Float).collect();
                self.space
                    .write(bm, PropAddr::scalar(p_earlier), Value::array(vals))
                    .unwrap();
            }
            bm
        }

        fn make_globals(&mut self, slots: Vec<Option<ObjRef>>) -> ObjRef {
            let wg = self
                .space
                .alloc(self.globals_cls, "WillowGlobals_0", None, Origin::Runtime)
                .unwrap();
            let p = self
                .space
                .prop(self.globals_cls, "PlayThroughBasedBalanceModifiers")
                .unwrap();
            let vals = slots.into_iter().map(Value::Object).collect();
            self.space
                .write(wg, PropAddr::scalar(p), Value::array(vals))
                .unwrap();
            wg
        }
    }

    fn not_read_with(r: &Result<f32, BalanceError>, record: &str) -> bool {
        matches!(r, Err(BalanceError::NotYet(n)) if n.missing == Missing::NotRead && n.record == record)
    }

    #[test]
    fn one_below_fifty_in_the_first_two_playthroughs_reads_no_globals() {
        // REALGAME_GROUND_TRUTH.md: Fire mission XP 395 in Normal at level 8.
        // Even with no WillowGlobals at all, pt < 2 && level < 50 returns 1.0 without reading globals.
        let space = ObjectSpace::new();
        let sys = AttributeSystem::standard().unwrap();
        let mut world = MiniWorld::new(space, None);
        let mut cx = EvalCx::new(&mut world);
        for kind in [XpKind::Combat, XpKind::Quests] {
            for pt in [Playthrough::NORMAL, Playthrough::TVHM] {
                for level in [1, 8, 49] {
                    let m = xp_multiplier(&sys, &mut cx, kind, pt, ExpLevel::new(level));
                    assert_eq!(m.unwrap(), 1.0, "{kind:?} {pt:?} L{level}");
                }
            }
        }
    }

    #[test]
    fn default_fx_without_playthrough_modifiers_refuses_uvhm_and_level_fifty() {
        let (sys, mut world) = Fx::new().into_world();
        let mut cx = EvalCx::new(&mut world);
        for kind in [XpKind::Combat, XpKind::Quests] {
            for (pt, level) in [
                (Playthrough::UVHM, 8),
                (Playthrough::UVHM, 72),
                (Playthrough::NORMAL, 50),
                (Playthrough::NORMAL, 80),
                (Playthrough::TVHM, 50),
                (Playthrough::TVHM, 80),
            ] {
                let m = xp_multiplier(&sys, &mut cx, kind, pt, ExpLevel::new(level));
                assert!(not_read_with(&m, RECORD_OFF), "{kind:?} {pt:?} {level}: {m:?}");
            }
        }
        for pt in [Playthrough::NORMAL, Playthrough::TVHM, Playthrough::UVHM] {
            assert!(matches!(
                playthrough_modifier(&mut cx, pt),
                Err(BalanceError::NotYet(n)) if n.missing == Missing::NotRead && n.record == RECORD_OFF
            ));
        }
    }

    #[test]
    fn playthrough_modifier_indexes_slots_by_playthrough_to_balance_minus_one() {
        let mut ms = ModifierSpace::new(true, true);
        let pt1 = ms.make_bm("BM_PT1", 1, vec![], &[1.0, 1.0]);
        let pt2 = ms.make_bm("BM_PT2", 2, vec![], &[1.0, 1.0]);
        let pt3 = ms.make_bm("BM_PT3", 3, vec![(50, 1.5, 2.0)], &[0.25, 0.5]);
        // Engine populates 4 slots (0..=3) at PlaythroughToBalance - 1.
        let wg = ms.make_globals(vec![Some(pt1), Some(pt2), Some(pt3), None]);
        let mut world = MiniWorld::new(ms.space, Some(wg));
        let mut cx = EvalCx::new(&mut world);

        assert_eq!(playthrough_modifier(&mut cx, Playthrough::NORMAL).unwrap(), Some(pt1));
        assert_eq!(playthrough_modifier(&mut cx, Playthrough::TVHM).unwrap(), Some(pt2));
        assert_eq!(playthrough_modifier(&mut cx, Playthrough::UVHM).unwrap(), Some(pt3));
    }

    #[test]
    fn playthrough_modifier_handles_sparse_short_and_duplicate_slots() {
        // Sparse populated array: only slot 2 populated (Normal & TVHM are None).
        let mut ms = ModifierSpace::new(true, true);
        let pt3 = ms.make_bm("BM_PT3", 3, vec![(50, 1.25, 1.5)], &[0.1, 0.2]);
        let wg = ms.make_globals(vec![None, None, Some(pt3), None]);
        let mut world = MiniWorld::new(ms.space, Some(wg));
        let mut cx = EvalCx::new(&mut world);
        assert_eq!(playthrough_modifier(&mut cx, Playthrough::NORMAL).unwrap(), None);
        assert_eq!(playthrough_modifier(&mut cx, Playthrough::TVHM).unwrap(), None);
        assert_eq!(playthrough_modifier(&mut cx, Playthrough::UVHM).unwrap(), Some(pt3));

        // Short populated array (length 1): slot 0 present, slots 1 & 2 out of bounds -> Ok(None).
        let mut ms = ModifierSpace::new(true, true);
        let pt1 = ms.make_bm("BM_PT1", 1, vec![], &[1.0, 1.0]);
        let wg = ms.make_globals(vec![Some(pt1)]);
        let mut world = MiniWorld::new(ms.space, Some(wg));
        let mut cx = EvalCx::new(&mut world);
        assert_eq!(playthrough_modifier(&mut cx, Playthrough::NORMAL).unwrap(), Some(pt1));
        assert_eq!(playthrough_modifier(&mut cx, Playthrough::TVHM).unwrap(), None);
        assert_eq!(playthrough_modifier(&mut cx, Playthrough::UVHM).unwrap(), None);

        // Duplicate entries across slots: lookup indexes directly by pt.index().
        let mut ms = ModifierSpace::new(true, true);
        let shared = ms.make_bm("BM_Shared", 3, vec![], &[0.5, 0.75]);
        let other = ms.make_bm("BM_Other", 3, vec![], &[0.25, 0.5]);
        let wg = ms.make_globals(vec![Some(shared), Some(shared), Some(other)]);
        let mut world = MiniWorld::new(ms.space, Some(wg));
        let mut cx = EvalCx::new(&mut world);
        assert_eq!(playthrough_modifier(&mut cx, Playthrough::NORMAL).unwrap(), Some(shared));
        assert_eq!(playthrough_modifier(&mut cx, Playthrough::TVHM).unwrap(), Some(shared));
        assert_eq!(playthrough_modifier(&mut cx, Playthrough::UVHM).unwrap(), Some(other));
    }

    #[test]
    fn playthrough_modifier_refuses_absent_empty_unloaded_and_malformed_globals() {
        // Absent WillowGlobals.
        let ms = ModifierSpace::new(true, true);
        let mut world = MiniWorld::new(ms.space, None);
        let mut cx = EvalCx::new(&mut world);
        assert!(matches!(
            playthrough_modifier(&mut cx, Playthrough::UVHM),
            Err(BalanceError::NotYet(n)) if n.missing == Missing::NotRead && n.record == RECORD_OFF
        ));

        // Empty (unpopulated) PlayThroughBasedBalanceModifiers array.
        let mut ms = ModifierSpace::new(true, true);
        let wg = ms.make_globals(vec![]);
        let mut world = MiniWorld::new(ms.space, Some(wg));
        let mut cx = EvalCx::new(&mut world);
        assert!(matches!(
            playthrough_modifier(&mut cx, Playthrough::NORMAL),
            Err(BalanceError::NotYet(n)) if n.missing == Missing::NotRead && n.record == RECORD_OFF
        ));

        // Unloaded Origin::Resource WillowGlobals without a DefStore -> LayerAbsent("ow-defs").
        let mut ms = ModifierSpace::new(true, true);
        let unloaded_wg = ms
            .space
            .alloc_stand_in(
                ms.globals_cls,
                "WillowGlobals_Unloaded",
                Origin::Resource { package: 0, index: 1 },
            )
            .unwrap();
        let mut world = MiniWorld::new(ms.space, Some(unloaded_wg));
        let mut cx = EvalCx::new(&mut world);
        assert!(matches!(
            playthrough_modifier(&mut cx, Playthrough::UVHM),
            Err(BalanceError::NotYet(n)) if n.missing == Missing::LayerAbsent("ow-defs")
        ));

        // Unloaded Origin::Resource BalanceModifierDefinition without a DefStore -> LayerAbsent("ow-defs").
        let mut ms = ModifierSpace::new(true, true);
        let unloaded_bm = ms
            .space
            .alloc_stand_in(
                ms.bm_cls,
                "BM_Unloaded",
                Origin::Resource { package: 0, index: 2 },
            )
            .unwrap();
        let wg = ms.make_globals(vec![None, None, Some(unloaded_bm)]);
        let mut world = MiniWorld::new(ms.space, Some(wg));
        let mut cx = EvalCx::new(&mut world);
        assert!(matches!(
            playthrough_modifier(&mut cx, Playthrough::UVHM),
            Err(BalanceError::NotYet(n)) if n.missing == Missing::LayerAbsent("ow-defs")
        ));

        // Unloaded stand-in BalanceModifierDefinition with an empty synthetic DefStore -> NotPorted (`slotless_refusal`).
        let dir = temp_dir("standin");
        let defs = DefStore::from_synthetic(&dir, &[], IdentityPolicy::default(), ParityMode::Off)
            .unwrap();
        let mut ms = ModifierSpace::new(true, true);
        let standin_bm = ms
            .space
            .alloc_stand_in(
                ms.bm_cls,
                "BM_StandIn",
                Origin::Resource { package: 0, index: 3 },
            )
            .unwrap();
        let wg = ms.make_globals(vec![None, None, Some(standin_bm)]);
        let mut world = MiniWorld::new(ms.space, Some(wg)).with_defs(defs);
        let mut cx = EvalCx::new(&mut world);
        assert!(matches!(
            playthrough_modifier(&mut cx, Playthrough::UVHM),
            Err(BalanceError::NotYet(n)) if n.missing == Missing::NotPorted
        ));
        let _ = std::fs::remove_dir_all(&dir);

        // Wrong property layout on WillowGlobals.PlayThroughBasedBalanceModifiers (fixed array_dim = 2).
        let mut space = ObjectSpace::new();
        let object = space
            .classes
            .define("Core.Object", None, vec![])
            .unwrap();
        let bad_name = space.names.intern("PlayThroughBasedBalanceModifiers");
        let bad_cls = space
            .classes
            .define(
                "WillowGame.WillowGlobals",
                Some(object),
                vec![PropertyDecl::new(bad_name, PropKind::Object { class: object }).with_array_dim(2)],
            )
            .unwrap();
        let wg = space
            .alloc(bad_cls, "WillowGlobals_Bad", None, Origin::Runtime)
            .unwrap();
        let mut world = MiniWorld::new(space, Some(wg));
        let mut cx = EvalCx::new(&mut world);
        assert!(matches!(
            playthrough_modifier(&mut cx, Playthrough::UVHM),
            Err(BalanceError::Attr(AttrError::BadData { .. }))
        ));
    }

    #[test]
    fn uvhm_xp_multiplier_scans_backward_by_min_effective_level_for_combat_and_quests() {
        // Test both cooked ByteProperty and synthetic IntProperty layouts for MinEffectiveLevel.
        for level_is_byte in [true, false] {
            let mut ms = ModifierSpace::new(level_is_byte, true);
            // Include duplicate MinEffectiveLevel = 61 to prove backward scan takes the LAST matching entry.
            let pt3 = ms.make_bm(
                "BM_UVHM",
                3,
                vec![
                    (50, 1.25, 1.50),
                    (61, 1.75, 2.00),
                    (61, 2.25, 2.50),
                    (72, 3.00, 3.50),
                ],
                &[0.10, 0.25],
            );
            let wg = ms.make_globals(vec![None, None, Some(pt3), None]);
            let sys = AttributeSystem::standard().unwrap();
            let mut world = MiniWorld::new(ms.space, Some(wg));
            let mut cx = EvalCx::new(&mut world);

            // Below lowest MinEffectiveLevel (50) -> 1.0 (no matching entry in resident table).
            assert_eq!(
                xp_multiplier(&sys, &mut cx, XpKind::Combat, Playthrough::UVHM, ExpLevel::new(8)).unwrap(),
                1.0
            );
            assert_eq!(
                xp_multiplier(&sys, &mut cx, XpKind::Quests, Playthrough::UVHM, ExpLevel::new(49)).unwrap(),
                1.0
            );

            // Step 50..60 -> (1.25, 1.50).
            assert_eq!(
                xp_multiplier(&sys, &mut cx, XpKind::Combat, Playthrough::UVHM, ExpLevel::new(50)).unwrap(),
                1.25
            );
            assert_eq!(
                xp_multiplier(&sys, &mut cx, XpKind::Quests, Playthrough::UVHM, ExpLevel::new(60)).unwrap(),
                1.50
            );

            // Step 61..71 -> last entry with MinEffectiveLevel <= 61 is (2.25, 2.50).
            assert_eq!(
                xp_multiplier(&sys, &mut cx, XpKind::Combat, Playthrough::UVHM, ExpLevel::new(61)).unwrap(),
                2.25
            );
            assert_eq!(
                xp_multiplier(&sys, &mut cx, XpKind::Quests, Playthrough::UVHM, ExpLevel::new(71)).unwrap(),
                2.50
            );

            // Step 72+ -> (3.00, 3.50).
            assert_eq!(
                xp_multiplier(&sys, &mut cx, XpKind::Combat, Playthrough::UVHM, ExpLevel::new(72)).unwrap(),
                3.00
            );
            assert_eq!(
                xp_multiplier(&sys, &mut cx, XpKind::Quests, Playthrough::UVHM, ExpLevel::new(80)).unwrap(),
                3.50
            );
        }
    }

    #[test]
    fn earlier_playthroughs_at_level_fifty_and_above_use_pt3_attenuation_array() {
        // Test both cooked fixed FloatProperty[2] and dynamic Array<Float> layouts.
        for earlier_is_fixed in [true, false] {
            let mut ms = ModifierSpace::new(true, earlier_is_fixed);
            let pt3 = ms.make_bm("BM_UVHM", 3, vec![(50, 2.0, 2.5)], &[0.125, 0.375]);
            let wg = ms.make_globals(vec![None, None, Some(pt3), None]);
            let sys = AttributeSystem::standard().unwrap();
            let mut world = MiniWorld::new(ms.space, Some(wg));
            let mut cx = EvalCx::new(&mut world);

            for kind in [XpKind::Combat, XpKind::Quests] {
                // Boundary: level 49 stays 1.0, level 50 switches to PT3's earlier-playthrough array.
                assert_eq!(
                    xp_multiplier(&sys, &mut cx, kind, Playthrough::NORMAL, ExpLevel::new(49)).unwrap(),
                    1.0
                );
                assert_eq!(
                    xp_multiplier(&sys, &mut cx, kind, Playthrough::TVHM, ExpLevel::new(49)).unwrap(),
                    1.0
                );
                assert_eq!(
                    xp_multiplier(&sys, &mut cx, kind, Playthrough::NORMAL, ExpLevel::new(50)).unwrap(),
                    0.125
                );
                assert_eq!(
                    xp_multiplier(&sys, &mut cx, kind, Playthrough::NORMAL, ExpLevel::new(80)).unwrap(),
                    0.125
                );
                assert_eq!(
                    xp_multiplier(&sys, &mut cx, kind, Playthrough::TVHM, ExpLevel::new(50)).unwrap(),
                    0.375
                );
                assert_eq!(
                    xp_multiplier(&sys, &mut cx, kind, Playthrough::TVHM, ExpLevel::new(80)).unwrap(),
                    0.375
                );
            }
        }
    }

    #[test]
    fn xp_multiplier_refuses_missing_slot_missing_fields_oob_and_non_finite_values() {
        let sys = AttributeSystem::standard().unwrap();

        // Slot 2 is None in populated array -> never silently falls back to 1.0.
        let mut ms = ModifierSpace::new(true, true);
        let pt1 = ms.make_bm("BM_PT1", 1, vec![(1, 2.0, 2.0)], &[0.5, 0.5]);
        let wg = ms.make_globals(vec![Some(pt1), None, None]);
        let mut world = MiniWorld::new(ms.space, Some(wg));
        let mut cx = EvalCx::new(&mut world);
        assert!(not_read_with(
            &xp_multiplier(&sys, &mut cx, XpKind::Combat, Playthrough::UVHM, ExpLevel::new(50)),
            RECORD_OFF
        ));
        assert!(not_read_with(
            &xp_multiplier(&sys, &mut cx, XpKind::Quests, Playthrough::NORMAL, ExpLevel::new(50)),
            RECORD_OFF
        ));

        // Dynamic earlier-playthrough array too short for TVHM (idx 1 missing) -> NotRead.
        let mut ms = ModifierSpace::new(true, false);
        let pt3 = ms.make_bm("BM_UVHM", 3, vec![], &[0.25]);
        let wg = ms.make_globals(vec![None, None, Some(pt3)]);
        let mut world = MiniWorld::new(ms.space, Some(wg));
        let mut cx = EvalCx::new(&mut world);
        assert_eq!(
            xp_multiplier(&sys, &mut cx, XpKind::Combat, Playthrough::NORMAL, ExpLevel::new(50)).unwrap(),
            0.25
        );
        assert!(not_read_with(
            &xp_multiplier(&sys, &mut cx, XpKind::Combat, Playthrough::TVHM, ExpLevel::new(50)),
            RECORD_OFF
        ));

        // Empty BalanceModifiers on a resident BalanceModifierDefinition -> 1.0 (matches #852).
        assert_eq!(
            xp_multiplier(&sys, &mut cx, XpKind::Combat, Playthrough::UVHM, ExpLevel::new(72)).unwrap(),
            1.0
        );

        // Non-finite floats in UVHM BalanceModifiers and in earlier-playthrough attenuation -> BadData.
        let mut ms = ModifierSpace::new(true, true);
        let pt3 = ms.make_bm(
            "BM_BadFloat",
            3,
            vec![(50, f32::NAN, f32::INFINITY)],
            &[f32::NEG_INFINITY, f32::NAN],
        );
        let wg = ms.make_globals(vec![None, None, Some(pt3)]);
        let mut world = MiniWorld::new(ms.space, Some(wg));
        let mut cx = EvalCx::new(&mut world);
        assert!(matches!(
            xp_multiplier(&sys, &mut cx, XpKind::Combat, Playthrough::UVHM, ExpLevel::new(60)),
            Err(BalanceError::Attr(AttrError::BadData { .. }))
        ));
        assert!(matches!(
            xp_multiplier(&sys, &mut cx, XpKind::Quests, Playthrough::UVHM, ExpLevel::new(60)),
            Err(BalanceError::Attr(AttrError::BadData { .. }))
        ));
        assert!(matches!(
            xp_multiplier(&sys, &mut cx, XpKind::Combat, Playthrough::NORMAL, ExpLevel::new(50)),
            Err(BalanceError::Attr(AttrError::BadData { .. }))
        ));
        assert!(matches!(
            xp_multiplier(&sys, &mut cx, XpKind::Quests, Playthrough::TVHM, ExpLevel::new(50)),
            Err(BalanceError::Attr(AttrError::BadData { .. }))
        ));

        // BalanceModifierDefinition lacking BalanceModifiers and ModifierToXPGainedTowardsNewLevelsInEarlierPlaythroughs -> NotRead.
        {
            let mut space = ObjectSpace::new();
            let object = space.classes.define("Core.Object", None, vec![]).unwrap();
            let bare_cls = space
                .classes
                .define("WillowGame.BalanceModifierDefinition", Some(object), vec![])
                .unwrap();
            let bare_arr = space.names.intern("PlayThroughBasedBalanceModifiers");
            let bare_wg_cls = space
                .classes
                .define(
                    "WillowGame.WillowGlobals",
                    Some(object),
                    vec![PropertyDecl::new(
                        bare_arr,
                        PropKind::Array(Box::new(PropKind::Object { class: bare_cls })),
                    )],
                )
                .unwrap();
            let bare_bm = space
                .alloc(bare_cls, "BareBM", None, Origin::Runtime)
                .unwrap();
            let bare_wg = space
                .alloc(bare_wg_cls, "BareWG", None, Origin::Runtime)
                .unwrap();
            let p = space
                .prop(bare_wg_cls, "PlayThroughBasedBalanceModifiers")
                .unwrap();
            space
                .write(
                    bare_wg,
                    PropAddr::scalar(p),
                    Value::array(vec![
                        Value::Object(None),
                        Value::Object(None),
                        Value::Object(Some(bare_bm)),
                    ]),
                )
                .unwrap();
            let mut world = MiniWorld::new(space, Some(bare_wg));
            let mut cx = EvalCx::new(&mut world);
            assert!(not_read_with(
                &xp_multiplier(&sys, &mut cx, XpKind::Combat, Playthrough::UVHM, ExpLevel::new(50)),
                RECORD_OFF
            ));
            assert!(not_read_with(
                &xp_multiplier(&sys, &mut cx, XpKind::Quests, Playthrough::NORMAL, ExpLevel::new(50)),
                RECORD_OFF
            ));
        }

        // Scalar (array_dim = 1) FloatProperty for ModifierToXPGainedTowardsNewLevelsInEarlierPlaythroughs -> BadData.
        let mut space = ObjectSpace::new();
        let object = space
            .classes
            .define("Core.Object", None, vec![])
            .unwrap();
        let earlier_name = space
            .names
            .intern("ModifierToXPGainedTowardsNewLevelsInEarlierPlaythroughs");
        let bad_bm_cls = space
            .classes
            .define(
                "WillowGame.BalanceModifierDefinition",
                Some(object),
                vec![PropertyDecl::new(earlier_name, PropKind::Float)],
            )
            .unwrap();
        let arr_name = space.names.intern("PlayThroughBasedBalanceModifiers");
        let wg_cls = space
            .classes
            .define(
                "WillowGame.WillowGlobals",
                Some(object),
                vec![PropertyDecl::new(
                    arr_name,
                    PropKind::Array(Box::new(PropKind::Object { class: bad_bm_cls })),
                )],
            )
            .unwrap();
        let bad_bm = space
            .alloc(bad_bm_cls, "ScalarBM", None, Origin::Runtime)
            .unwrap();
        let wg = space
            .alloc(wg_cls, "ScalarWG", None, Origin::Runtime)
            .unwrap();
        let p = space
            .prop(wg_cls, "PlayThroughBasedBalanceModifiers")
            .unwrap();
        space
            .write(
                wg,
                PropAddr::scalar(p),
                Value::array(vec![
                    Value::Object(None),
                    Value::Object(None),
                    Value::Object(Some(bad_bm)),
                ]),
            )
            .unwrap();
        let mut world = MiniWorld::new(space, Some(wg));
        let mut cx = EvalCx::new(&mut world);
        assert!(matches!(
            xp_multiplier(&sys, &mut cx, XpKind::Combat, Playthrough::NORMAL, ExpLevel::new(50)),
            Err(BalanceError::Attr(AttrError::BadData { .. }))
        ));
    }

    #[test]
    fn xp_multiplier_refuses_malformed_balance_modifiers_and_struct_fields() {
        let sys = AttributeSystem::standard().unwrap();

        // BalanceModifiers declared as Array<Float> instead of Array<Struct> -> BadData.
        {
            let mut space = ObjectSpace::new();
            let object = space.classes.define("Core.Object", None, vec![]).unwrap();
            let mods_name = space.names.intern("BalanceModifiers");
            let bm_cls = space
                .classes
                .define(
                    "WillowGame.BalanceModifierDefinition",
                    Some(object),
                    vec![PropertyDecl::new(
                        mods_name,
                        PropKind::Array(Box::new(PropKind::Float)),
                    )],
                )
                .unwrap();
            let arr_name = space.names.intern("PlayThroughBasedBalanceModifiers");
            let wg_cls = space
                .classes
                .define(
                    "WillowGame.WillowGlobals",
                    Some(object),
                    vec![PropertyDecl::new(
                        arr_name,
                        PropKind::Array(Box::new(PropKind::Object { class: bm_cls })),
                    )],
                )
                .unwrap();
            let bm = space.alloc(bm_cls, "BadBM", None, Origin::Runtime).unwrap();
            let wg = space.alloc(wg_cls, "BadWG", None, Origin::Runtime).unwrap();
            let p = space
                .prop(wg_cls, "PlayThroughBasedBalanceModifiers")
                .unwrap();
            space
                .write(
                    wg,
                    PropAddr::scalar(p),
                    Value::array(vec![
                        Value::Object(None),
                        Value::Object(None),
                        Value::Object(Some(bm)),
                    ]),
                )
                .unwrap();
            let mut world = MiniWorld::new(space, Some(wg));
            let mut cx = EvalCx::new(&mut world);
            assert!(matches!(
                xp_multiplier(&sys, &mut cx, XpKind::Combat, Playthrough::UVHM, ExpLevel::new(60)),
                Err(BalanceError::Attr(AttrError::BadData { .. }))
            ));
        }

        // BalanceModification with MinEffectiveLevel declared as Float (wrong kind) -> BadData.
        {
            let mut space = ObjectSpace::new();
            let object = space.classes.define("Core.Object", None, vec![]).unwrap();
            let min_name = space.names.intern("MinEffectiveLevel");
            let combat_name = space.names.intern("XPGainedFromCombatMultiplier");
            let st = space
                .classes
                .define_struct(
                    "Test.BadLevelEntry",
                    None,
                    vec![
                        PropertyDecl::new(min_name, PropKind::Float),
                        PropertyDecl::new(combat_name, PropKind::Float),
                    ],
                )
                .unwrap();
            let mods_name = space.names.intern("BalanceModifiers");
            let bm_cls = space
                .classes
                .define(
                    "WillowGame.BalanceModifierDefinition",
                    Some(object),
                    vec![PropertyDecl::new(
                        mods_name,
                        PropKind::Array(Box::new(PropKind::Struct(st))),
                    )],
                )
                .unwrap();
            let arr_name = space.names.intern("PlayThroughBasedBalanceModifiers");
            let wg_cls = space
                .classes
                .define(
                    "WillowGame.WillowGlobals",
                    Some(object),
                    vec![PropertyDecl::new(
                        arr_name,
                        PropKind::Array(Box::new(PropKind::Object { class: bm_cls })),
                    )],
                )
                .unwrap();
            let bm = space.alloc(bm_cls, "BadBM", None, Origin::Runtime).unwrap();
            let p_mods = space.prop(bm_cls, "BalanceModifiers").unwrap();
            let entry = space.classes.struct_defaults(st).unwrap();
            space
                .write(bm, PropAddr::scalar(p_mods), Value::array(vec![entry]))
                .unwrap();
            let wg = space.alloc(wg_cls, "BadWG", None, Origin::Runtime).unwrap();
            let p = space
                .prop(wg_cls, "PlayThroughBasedBalanceModifiers")
                .unwrap();
            space
                .write(
                    wg,
                    PropAddr::scalar(p),
                    Value::array(vec![
                        Value::Object(None),
                        Value::Object(None),
                        Value::Object(Some(bm)),
                    ]),
                )
                .unwrap();
            let mut world = MiniWorld::new(space, Some(wg));
            let mut cx = EvalCx::new(&mut world);
            assert!(matches!(
                xp_multiplier(&sys, &mut cx, XpKind::Combat, Playthrough::UVHM, ExpLevel::new(60)),
                Err(BalanceError::Attr(AttrError::BadData { .. }))
            ));
        }

        // Empty BalanceModifiers on a struct whose declaration lacks MinEffectiveLevel -> BadData (never silent 1.0).
        {
            let mut space = ObjectSpace::new();
            let object = space.classes.define("Core.Object", None, vec![]).unwrap();
            let combat_name = space.names.intern("XPGainedFromCombatMultiplier");
            let st = space
                .classes
                .define_struct(
                    "Test.MissingMinEntry",
                    None,
                    vec![PropertyDecl::new(combat_name, PropKind::Float)],
                )
                .unwrap();
            let mods_name = space.names.intern("BalanceModifiers");
            let bm_cls = space
                .classes
                .define(
                    "WillowGame.BalanceModifierDefinition",
                    Some(object),
                    vec![PropertyDecl::new(
                        mods_name,
                        PropKind::Array(Box::new(PropKind::Struct(st))),
                    )],
                )
                .unwrap();
            let arr_name = space.names.intern("PlayThroughBasedBalanceModifiers");
            let wg_cls = space
                .classes
                .define(
                    "WillowGame.WillowGlobals",
                    Some(object),
                    vec![PropertyDecl::new(
                        arr_name,
                        PropKind::Array(Box::new(PropKind::Object { class: bm_cls })),
                    )],
                )
                .unwrap();
            let bm = space.alloc(bm_cls, "BadBM", None, Origin::Runtime).unwrap();
            let wg = space.alloc(wg_cls, "BadWG", None, Origin::Runtime).unwrap();
            let p = space
                .prop(wg_cls, "PlayThroughBasedBalanceModifiers")
                .unwrap();
            space
                .write(
                    wg,
                    PropAddr::scalar(p),
                    Value::array(vec![
                        Value::Object(None),
                        Value::Object(None),
                        Value::Object(Some(bm)),
                    ]),
                )
                .unwrap();
            let mut world = MiniWorld::new(space, Some(wg));
            let mut cx = EvalCx::new(&mut world);
            assert!(matches!(
                xp_multiplier(&sys, &mut cx, XpKind::Combat, Playthrough::UVHM, ExpLevel::new(60)),
                Err(BalanceError::Attr(AttrError::BadData { .. }))
            ));
        }

        // Enum-typed ByteProperty on MinEffectiveLevel -> BadData (must be a plain scalar byte or int).
        {
            let mut space = ObjectSpace::new();
            let object = space.classes.define("Core.Object", None, vec![]).unwrap();
            let enum_id = space
                .classes
                .define_enum("Test.EFakeLevel", vec![space.names.intern("FL_Zero")])
                .unwrap();
            let min_name = space.names.intern("MinEffectiveLevel");
            let combat_name = space.names.intern("XPGainedFromCombatMultiplier");
            let st = space
                .classes
                .define_struct(
                    "Test.EnumLevelEntry",
                    None,
                    vec![
                        PropertyDecl::new(min_name, PropKind::Byte { enum_: Some(enum_id) }),
                        PropertyDecl::new(combat_name, PropKind::Float),
                    ],
                )
                .unwrap();
            let mods_name = space.names.intern("BalanceModifiers");
            let bm_cls = space
                .classes
                .define(
                    "WillowGame.BalanceModifierDefinition",
                    Some(object),
                    vec![PropertyDecl::new(
                        mods_name,
                        PropKind::Array(Box::new(PropKind::Struct(st))),
                    )],
                )
                .unwrap();
            let arr_name = space.names.intern("PlayThroughBasedBalanceModifiers");
            let wg_cls = space
                .classes
                .define(
                    "WillowGame.WillowGlobals",
                    Some(object),
                    vec![PropertyDecl::new(
                        arr_name,
                        PropKind::Array(Box::new(PropKind::Object { class: bm_cls })),
                    )],
                )
                .unwrap();
            let bm = space.alloc(bm_cls, "BadBM", None, Origin::Runtime).unwrap();
            let wg = space.alloc(wg_cls, "BadWG", None, Origin::Runtime).unwrap();
            let p = space
                .prop(wg_cls, "PlayThroughBasedBalanceModifiers")
                .unwrap();
            space
                .write(
                    wg,
                    PropAddr::scalar(p),
                    Value::array(vec![
                        Value::Object(None),
                        Value::Object(None),
                        Value::Object(Some(bm)),
                    ]),
                )
                .unwrap();
            let mut world = MiniWorld::new(space, Some(wg));
            let mut cx = EvalCx::new(&mut world);
            assert!(matches!(
                xp_multiplier(&sys, &mut cx, XpKind::Combat, Playthrough::UVHM, ExpLevel::new(60)),
                Err(BalanceError::Attr(AttrError::BadData { .. }))
            ));
        }

        // BalanceModification with XPGainedFromQuestsMultiplier declared as Float[2] (array_dim != 1) -> BadData.
        {
            let mut space = ObjectSpace::new();
            let object = space.classes.define("Core.Object", None, vec![]).unwrap();
            let min_name = space.names.intern("MinEffectiveLevel");
            let quests_name = space.names.intern("XPGainedFromQuestsMultiplier");
            let st = space
                .classes
                .define_struct(
                    "Test.BadMultEntry",
                    None,
                    vec![
                        PropertyDecl::new(min_name, PropKind::Byte { enum_: None }),
                        PropertyDecl::new(quests_name, PropKind::Float).with_array_dim(2),
                    ],
                )
                .unwrap();
            let mods_name = space.names.intern("BalanceModifiers");
            let bm_cls = space
                .classes
                .define(
                    "WillowGame.BalanceModifierDefinition",
                    Some(object),
                    vec![PropertyDecl::new(
                        mods_name,
                        PropKind::Array(Box::new(PropKind::Struct(st))),
                    )],
                )
                .unwrap();
            let arr_name = space.names.intern("PlayThroughBasedBalanceModifiers");
            let wg_cls = space
                .classes
                .define(
                    "WillowGame.WillowGlobals",
                    Some(object),
                    vec![PropertyDecl::new(
                        arr_name,
                        PropKind::Array(Box::new(PropKind::Object { class: bm_cls })),
                    )],
                )
                .unwrap();
            let bm = space.alloc(bm_cls, "BadBM", None, Origin::Runtime).unwrap();
            let p_mods = space.prop(bm_cls, "BalanceModifiers").unwrap();
            let entry = space.classes.struct_defaults(st).unwrap();
            space
                .write(bm, PropAddr::scalar(p_mods), Value::array(vec![entry]))
                .unwrap();
            let wg = space.alloc(wg_cls, "BadWG", None, Origin::Runtime).unwrap();
            let p = space
                .prop(wg_cls, "PlayThroughBasedBalanceModifiers")
                .unwrap();
            space
                .write(
                    wg,
                    PropAddr::scalar(p),
                    Value::array(vec![
                        Value::Object(None),
                        Value::Object(None),
                        Value::Object(Some(bm)),
                    ]),
                )
                .unwrap();
            let mut world = MiniWorld::new(space, Some(wg));
            let mut cx = EvalCx::new(&mut world);
            assert!(matches!(
                xp_multiplier(&sys, &mut cx, XpKind::Quests, Playthrough::UVHM, ExpLevel::new(60)),
                Err(BalanceError::Attr(AttrError::BadData { .. }))
            ));
        }
    }

    #[test]
    fn lazy_load_refusals_mark_partial_writes_once_and_skipped_props_use_layer_absent() {
        use ow_package::testkit::reflect::Declarations;
        use ow_package::testkit::{PackageBuilder, ints};

        let mut core_d = Declarations::new(&["Object", "Array"]);
        let object = core_d.cls("Object", 0);
        core_d.default_object(object, "Object");
        let core_bytes = core_d.build();

        let mut wg_d = Declarations::new(&["Object", "Array"]);
        let core_pkg = wg_d.p.add_import("Core", "Package", 0, "Core");
        let core_obj = wg_d.p.add_import("Core", "Class", core_pkg, "Object");
        let bm_cls = wg_d.cls("BalanceModifierDefinition", core_obj);
        wg_d.default_object(bm_cls, "BalanceModifierDefinition");
        let wg_cls = wg_d.cls("WillowGlobals", core_obj);
        wg_d.array_of(wg_cls, "PlayThroughBasedBalanceModifiers", "Object", bm_cls);
        wg_d.default_object(wg_cls, "WillowGlobals");
        let holder_cls = wg_d.cls("TestRefHolder", core_obj);
        wg_d.array_of(holder_cls, "Refs", "Object", core_obj);
        wg_d.default_object(holder_cls, "TestRefHolder");
        let wg_bytes = wg_d.build();

        let mut p = PackageBuilder::new_empty();
        let pkg_willow = p.add_import("Core", "Package", 0, "WillowGame");
        let cls_wg = p.add_import("Core", "Class", pkg_willow, "WillowGlobals");
        let cls_holder = p.add_import("Core", "Class", pkg_willow, "TestRefHolder");
        let none = p.none();

        // Export 1: WillowGlobals_Empty with an empty PlayThroughBasedBalanceModifiers array.
        let mut empty_body = ints(&[0]);
        empty_body.extend(p.array_tag("PlayThroughBasedBalanceModifiers", 0, &[]));
        empty_body.extend_from_slice(&none);
        p.add_export(cls_wg, "WillowGlobals_Empty", empty_body);

        // Export 2: WillowGlobals_Skipped with a malformed PlayThroughBasedBalanceModifiers tag so ow-defs skips it.
        let mut skip_body = ints(&[0]);
        skip_body.extend(p.tag("PlayThroughBasedBalanceModifiers", "IntProperty", &ints(&[1, 2])));
        skip_body.extend_from_slice(&none);
        p.add_export(cls_wg, "WillowGlobals_Skipped", skip_body);

        // Export 3: Holder referencing both unloaded exports so we get unloaded Origin::Resource handles.
        let mut holder_body = ints(&[0]);
        holder_body.extend(p.array_tag("Refs", 2, &ints(&[1, 2])));
        holder_body.extend_from_slice(&none);
        p.add_export(cls_holder, "Holder", holder_body);

        let data_bytes = p.build();
        let dir = temp_dir("lazy_skip");
        let mut defs = DefStore::from_synthetic(
            &dir,
            &[
                ("Core.upk", &core_bytes),
                ("WillowGame.upk", &wg_bytes),
                ("GD_Playthrough.upk", &data_bytes),
            ],
            IdentityPolicy::default(),
            ParityMode::Off,
        )
        .unwrap();
        let mut space = ObjectSpace::new();
        let holder_path = ow_core::ObjectPath::parse("GD_Playthrough.Holder").unwrap();
        let holder = defs
            .find(&mut space, &holder_path)
            .unwrap()
            .unwrap();
        let holder_cls = space.heap.get(holder).unwrap().class;
        let arr_prop = space.prop(holder_cls, "Refs").unwrap();
        let elems = space
            .read(holder, PropAddr::scalar(arr_prop))
            .unwrap()
            .elements()
            .unwrap()
            .to_vec();
        let wg_empty = match elems[0] {
            Value::Object(Some(o)) => o,
            _ => panic!("expected handle to WillowGlobals_Empty"),
        };
        let wg_skipped = match elems[1] {
            Value::Object(Some(o)) => o,
            _ => panic!("expected handle to WillowGlobals_Skipped"),
        };
        assert!(defs.is_unloaded(&space, wg_empty));
        assert!(defs.is_unloaded(&space, wg_skipped));

        let sys = AttributeSystem::standard().unwrap();
        let mut world = MiniWorld::new(space, Some(wg_empty)).with_defs(defs);

        // First call on unloaded wg_empty loads it (a write), then refuses empty array -> prefixed ONCE.
        let loads_before = world.defs.as_ref().unwrap().load_transitions();
        {
            let mut cx = EvalCx::new(&mut world);
            let err = xp_multiplier(&sys, &mut cx, XpKind::Combat, Playthrough::UVHM, ExpLevel::new(60))
                .unwrap_err();
            match err {
                BalanceError::NotYet(n) => {
                    assert_eq!(n.missing, Missing::NotRead);
                    assert_eq!(n.record, RECORD_OFF);
                    assert!(
                        n.what.starts_with("stopped after partial writes: "),
                        "expected partial-writes prefix after lazy load: {}",
                        n.what
                    );
                    assert_eq!(n.what.matches(PARTIAL_WRITES).count(), 1, "prefix once: {}", n.what);
                }
                other => panic!("expected NotYet, got {other:?}"),
            }
        }
        assert!(
            world.defs.as_ref().unwrap().load_transitions() > loads_before,
            "wg_empty was lazily loaded"
        );

        // Second call on now-resident wg_empty loads nothing -> exact same NotRead WITHOUT partial-writes prefix.
        let loads_after = world.defs.as_ref().unwrap().load_transitions();
        {
            let mut cx = EvalCx::new(&mut world);
            let err = xp_multiplier(&sys, &mut cx, XpKind::Combat, Playthrough::UVHM, ExpLevel::new(60))
                .unwrap_err();
            match err {
                BalanceError::NotYet(n) => {
                    assert_eq!(n.missing, Missing::NotRead);
                    assert_eq!(n.record, RECORD_OFF);
                    assert!(
                        !n.what.starts_with(PARTIAL_WRITES),
                        "must not prefix when no load/write happened: {}",
                        n.what
                    );
                }
                other => panic!("expected NotYet, got {other:?}"),
            }
        }
        assert_eq!(world.defs.as_ref().unwrap().load_transitions(), loads_after);

        // Now point world globals at unloaded wg_skipped -> lazy load + LayerAbsent("ow-defs"), prefixed once.
        world.globals = Some(wg_skipped);
        let loads_before_skip = world.defs.as_ref().unwrap().load_transitions();
        {
            let mut cx = EvalCx::new(&mut world);
            let err = playthrough_modifier(&mut cx, Playthrough::UVHM).unwrap_err();
            match err {
                BalanceError::NotYet(n) => {
                    assert_eq!(n.missing, Missing::LayerAbsent("ow-defs"));
                    assert_eq!(n.record, RECORD_OFF);
                    assert!(
                        n.what.starts_with("stopped after partial writes: "),
                        "expected partial-writes prefix after lazy load: {}",
                        n.what
                    );
                    assert_eq!(n.what.matches(PARTIAL_WRITES).count(), 1);
                }
                other => panic!("expected LayerAbsent, got {other:?}"),
            }
        }
        assert!(world.defs.as_ref().unwrap().load_transitions() > loads_before_skip);

        // Repeating on now-resident wg_skipped -> LayerAbsent("ow-defs") WITHOUT partial-writes prefix.
        let loads_after_skip = world.defs.as_ref().unwrap().load_transitions();
        {
            let mut cx = EvalCx::new(&mut world);
            let err = playthrough_modifier(&mut cx, Playthrough::UVHM).unwrap_err();
            match err {
                BalanceError::NotYet(n) => {
                    assert_eq!(n.missing, Missing::LayerAbsent("ow-defs"));
                    assert_eq!(n.record, RECORD_OFF);
                    assert!(
                        !n.what.starts_with(PARTIAL_WRITES),
                        "must not prefix when no load/write happened: {}",
                        n.what
                    );
                }
                other => panic!("expected LayerAbsent, got {other:?}"),
            }
        }
        assert_eq!(world.defs.as_ref().unwrap().load_transitions(), loads_after_skip);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn reference_mode_stays_invariant_even_with_populated_modifiers() {
        let dir = temp_dir("reference");
        let defs = DefStore::from_synthetic(
            &dir,
            &[],
            IdentityPolicy::default(),
            ParityMode::Reference,
        )
        .unwrap();
        let mut ms = ModifierSpace::new(true, true);
        let pt3 = ms.make_bm("BM_UVHM", 3, vec![(50, 2.0, 2.5)], &[0.25, 0.5]);
        let wg = ms.make_globals(vec![None, None, Some(pt3), None]);
        let sys = AttributeSystem::standard().unwrap();
        let mut world = MiniWorld::new(ms.space, Some(wg)).with_defs(defs);
        let writes_before = world.space.heap.committed_writes();
        let loads_before = world.defs.as_ref().unwrap().load_transitions();
        {
            let mut cx = EvalCx::new(&mut world);

            for pt in [Playthrough::NORMAL, Playthrough::TVHM, Playthrough::UVHM] {
                assert_eq!(
                    playthrough_modifier(&mut cx, pt),
                    Err(NotYet::not_read(
                        format!(
                            "which PlayThroughBasedBalanceModifiers entry serves playthrough index {} (by position or by its PlaythroughToBalance, whose numbering is not read)",
                            pt.index()
                        ),
                        RECORD,
                    )
                    .into())
                );
            }
            assert_eq!(
                xp_multiplier(&sys, &mut cx, XpKind::Combat, Playthrough::NORMAL, ExpLevel::new(8)).unwrap(),
                1.0
            );
            assert_eq!(
                xp_multiplier(&sys, &mut cx, XpKind::Quests, Playthrough::TVHM, ExpLevel::new(49)).unwrap(),
                1.0
            );
            assert_eq!(
                xp_multiplier(&sys, &mut cx, XpKind::Combat, Playthrough::UVHM, ExpLevel::new(60)),
                Err(NotYet::not_read(
                    "the kind-1 XP multiplier in playthrough index 2: the BalanceModifiers entry by MinEffectiveLevel",
                    RECORD,
                )
                .into())
            );
            assert_eq!(
                xp_multiplier(&sys, &mut cx, XpKind::Quests, Playthrough::NORMAL, ExpLevel::new(50)),
                Err(NotYet::not_read(
                    "the kind-2 XP multiplier at level 50 in playthrough index 0: ModifierToXPGainedTowardsNewLevelsInEarlierPlaythroughs",
                    RECORD,
                )
                .into())
            );
        }
        assert_eq!(world.space.heap.committed_writes(), writes_before);
        assert_eq!(world.defs.as_ref().unwrap().load_transitions(), loads_before);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn nested_and_inherited_skipped_fields_refuse_and_never_silent_default() {
        use ow_defs::identity::IdentityPolicy;
        use ow_package::testkit::reflect::{Declarations, PropSpec};
        use ow_package::testkit::{Export, PackageBuilder, ints};

        let mut core_d = Declarations::new(&["Object", "Array", "Struct", "Float", "Byte"]);
        let object = core_d.cls("Object", 0);
        core_d.default_object(object, "Object");
        let core_bytes = core_d.build();

        let mut wg_d = Declarations::new(&["Object", "Array", "Struct", "Float", "Byte"]);
        let core_pkg = wg_d.p.add_import("Core", "Package", 0, "Core");
        let core_obj = wg_d.p.add_import("Core", "Class", core_pkg, "Object");
        let bm_cls = wg_d.cls("BalanceModifierDefinition", core_obj);
        let row_st = wg_d.struct_in(bm_cls, "BalanceModification", 0, None);
        wg_d.prop("Byte", row_st, "MinEffectiveLevel", 0);
        wg_d.prop("Float", row_st, "XPGainedFromCombatMultiplier", 0);
        wg_d.prop("Float", row_st, "XPGainedFromQuestsMultiplier", 0);
        wg_d.array_of(bm_cls, "BalanceModifiers", "Struct", row_st);
        let mut earlier_spec = PropSpec::new(
            "Float",
            bm_cls,
            "ModifierToXPGainedTowardsNewLevelsInEarlierPlaythroughs",
        );
        earlier_spec.dim = 2;
        wg_d.prop_with(&earlier_spec);
        wg_d.default_object(bm_cls, "BalanceModifierDefinition");
        let wg_cls = wg_d.cls("WillowGlobals", core_obj);
        wg_d.array_of(wg_cls, "PlayThroughBasedBalanceModifiers", "Object", bm_cls);
        wg_d.default_object(wg_cls, "WillowGlobals");
        let wg_bytes = wg_d.build();

        let mut p = PackageBuilder::new_empty();
        let pkg_willow = p.add_import("Core", "Package", 0, "WillowGame");
        let cls_wg = p.add_import("Core", "Class", pkg_willow, "WillowGlobals");
        let cls_bm = p.add_import("Core", "Class", pkg_willow, "BalanceModifierDefinition");
        let none = p.none();

        // Export 1: BM_NestedSkip — BalanceModifiers[0] has a malformed MinEffectiveLevel tag (IntProperty instead of
        // ByteProperty), so ow-defs skips the nested field and leaves the default 0 while tainting BalanceModifiers.
        let mut row_bytes = Vec::new();
        row_bytes.extend(p.tag("MinEffectiveLevel", "IntProperty", &ints(&[60])));
        row_bytes.extend(p.float_tag("XPGainedFromCombatMultiplier", 2.0));
        row_bytes.extend(p.float_tag("XPGainedFromQuestsMultiplier", 2.5));
        row_bytes.extend_from_slice(&none);
        let mut nested_body = ints(&[0]);
        nested_body.extend(p.array_tag("BalanceModifiers", 1, &row_bytes));
        nested_body.extend_from_slice(&none);
        let nested_idx = p.add_export(cls_bm, "BM_NestedSkip", nested_body);

        // Export 2: BM_ArchSkip — archetype whose ModifierToXPGainedTowardsNewLevelsInEarlierPlaythroughs is skipped.
        let mut arch_body = ints(&[0]);
        arch_body.extend(p.tag(
            "ModifierToXPGainedTowardsNewLevelsInEarlierPlaythroughs",
            "IntProperty",
            &ints(&[99]),
        ));
        arch_body.extend_from_slice(&none);
        let arch_idx = p.add_export(cls_bm, "BM_ArchSkip", arch_body);

        // Export 3: BM_InheritedSkip — child over BM_ArchSkip with no own override for earlier-playthrough attenuation.
        let mut inh_body = ints(&[0]);
        inh_body.extend_from_slice(&none);
        let mut inh_exp = Export::new(cls_bm, "BM_InheritedSkip", inh_body);
        inh_exp.archetype = arch_idx;
        let inh_idx = p.add_export_with(inh_exp);

        // Export 3b: BM_CleanOverride — child over BM_NestedSkip supplying a valid whole-slot `BalanceModifiers`
        // override (clears inherited archetype taint in DefStore::is_skipped_or_inherited!).
        let mut clean_row = Vec::new();
        clean_row.extend(p.byte_tag("MinEffectiveLevel", 60));
        clean_row.extend(p.float_tag("XPGainedFromCombatMultiplier", 1.75));
        clean_row.extend(p.float_tag("XPGainedFromQuestsMultiplier", 2.25));
        clean_row.extend_from_slice(&none);
        let mut ovr_body = ints(&[0]);
        ovr_body.extend(p.array_tag("BalanceModifiers", 1, &clean_row));
        ovr_body.extend_from_slice(&none);
        let mut ovr_exp = Export::new(cls_bm, "BM_CleanOverride", ovr_body);
        ovr_exp.archetype = nested_idx;
        let ovr_idx = p.add_export_with(ovr_exp);

        // Export 4: WillowGlobals pointing slot 2 at BM_NestedSkip, BM_InheritedSkip, and BM_CleanOverride.
        let mut wg_nested_body = ints(&[0]);
        wg_nested_body.extend(p.array_tag(
            "PlayThroughBasedBalanceModifiers",
            3,
            &ints(&[0, 0, nested_idx]),
        ));
        wg_nested_body.extend_from_slice(&none);
        p.add_export(cls_wg, "WG_Nested", wg_nested_body);

        let mut wg_inh_body = ints(&[0]);
        wg_inh_body.extend(p.array_tag(
            "PlayThroughBasedBalanceModifiers",
            3,
            &ints(&[0, 0, inh_idx]),
        ));
        wg_inh_body.extend_from_slice(&none);
        p.add_export(cls_wg, "WG_Inherited", wg_inh_body);

        let mut wg_ovr_body = ints(&[0]);
        wg_ovr_body.extend(p.array_tag(
            "PlayThroughBasedBalanceModifiers",
            3,
            &ints(&[0, 0, ovr_idx]),
        ));
        wg_ovr_body.extend_from_slice(&none);
        p.add_export(cls_wg, "WG_CleanOverride", wg_ovr_body);

        let data_bytes = p.build();
        let dir = temp_dir("nested_inherited_skip");
        let mut defs = DefStore::from_synthetic(
            &dir,
            &[
                ("Core.upk", &core_bytes),
                ("WillowGame.upk", &wg_bytes),
                ("GD_SkipTaint.upk", &data_bytes),
            ],
            IdentityPolicy::default(),
            ParityMode::Off,
        )
        .unwrap();
        let mut space = ObjectSpace::new();
        let wg_nested = defs
            .find(&mut space, &ow_core::ObjectPath::parse("GD_SkipTaint.WG_Nested").unwrap())
            .unwrap()
            .unwrap();
        let wg_inh = defs
            .find(&mut space, &ow_core::ObjectPath::parse("GD_SkipTaint.WG_Inherited").unwrap())
            .unwrap()
            .unwrap();
        let wg_ovr = defs
            .find(&mut space, &ow_core::ObjectPath::parse("GD_SkipTaint.WG_CleanOverride").unwrap())
            .unwrap()
            .unwrap();

        let sys = AttributeSystem::standard().unwrap();
        let mut world = MiniWorld::new(space, Some(wg_nested)).with_defs(defs);

        // 1. Nested struct field skip in BalanceModifiers: lazy load + LayerAbsent("ow-defs") prefixed once, then
        //    unprefixed on repeat (never silently matches default MinEffectiveLevel = 0).
        {
            let mut cx = EvalCx::new(&mut world);
            let err = xp_multiplier(&sys, &mut cx, XpKind::Combat, Playthrough::UVHM, ExpLevel::new(60))
                .unwrap_err();
            match err {
                BalanceError::NotYet(n) => {
                    assert_eq!(n.missing, Missing::LayerAbsent("ow-defs"));
                    assert_eq!(n.record, RECORD_OFF);
                    assert!(n.what.starts_with("stopped after partial writes: "), "{}", n.what);
                    assert_eq!(n.what.matches(PARTIAL_WRITES).count(), 1);
                }
                other => panic!("expected LayerAbsent after nested skip, got {other:?}"),
            }
        }
        {
            let mut cx = EvalCx::new(&mut world);
            let err = xp_multiplier(&sys, &mut cx, XpKind::Combat, Playthrough::UVHM, ExpLevel::new(60))
                .unwrap_err();
            match err {
                BalanceError::NotYet(n) => {
                    assert_eq!(n.missing, Missing::LayerAbsent("ow-defs"));
                    assert_eq!(n.record, RECORD_OFF);
                    assert!(!n.what.starts_with(PARTIAL_WRITES), "{}", n.what);
                }
                other => panic!("expected clean LayerAbsent on repeat, got {other:?}"),
            }
        }

        // 2. Inherited archetype skip on ModifierToXPGainedTowardsNewLevelsInEarlierPlaythroughs:
        //    lazy load + LayerAbsent("ow-defs") prefixed once, then unprefixed on repeat.
        world.globals = Some(wg_inh);
        {
            let mut cx = EvalCx::new(&mut world);
            let err = xp_multiplier(&sys, &mut cx, XpKind::Quests, Playthrough::NORMAL, ExpLevel::new(50))
                .unwrap_err();
            match err {
                BalanceError::NotYet(n) => {
                    assert_eq!(n.missing, Missing::LayerAbsent("ow-defs"));
                    assert_eq!(n.record, RECORD_OFF);
                    assert!(n.what.starts_with("stopped after partial writes: "), "{}", n.what);
                    assert_eq!(n.what.matches(PARTIAL_WRITES).count(), 1);
                }
                other => panic!("expected LayerAbsent after inherited skip, got {other:?}"),
            }
        }
        {
            let mut cx = EvalCx::new(&mut world);
            let err = xp_multiplier(&sys, &mut cx, XpKind::Quests, Playthrough::NORMAL, ExpLevel::new(50))
                .unwrap_err();
            match err {
                BalanceError::NotYet(n) => {
                    assert_eq!(n.missing, Missing::LayerAbsent("ow-defs"));
                    assert_eq!(n.record, RECORD_OFF);
                    assert!(!n.what.starts_with(PARTIAL_WRITES), "{}", n.what);
                }
                other => panic!("expected clean LayerAbsent on repeat, got {other:?}"),
            }
        }

        // 3. Clean whole-slot override over BM_NestedSkip clears inherited taint in DefStore::is_skipped_or_inherited
        //    and MUST be accepted by both `xp_multiplier` and `xp_multiplier_resident_off` (Sol r2 finding 2).
        world.globals = Some(wg_ovr);
        {
            let mut cx = EvalCx::new(&mut world);
            let m = xp_multiplier(&sys, &mut cx, XpKind::Combat, Playthrough::UVHM, ExpLevel::new(60)).unwrap();
            assert!((m - 1.75).abs() < 1e-6, "clean override must clear archetype skip taint, got {m}");
        }
        {
            let WorldParts { space, defs, .. } = world.parts();
            let m = xp_multiplier_resident_off(
                space,
                defs.as_deref(),
                Some(wg_ovr),
                XpKind::Combat,
                2,
                60,
                "clean_override",
            )
            .unwrap();
            assert!((m - 1.75).abs() < 1e-6, "resident helper must accept clean override, got {m}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn playthrough_modifier_validates_ancestry_and_array_element_class_before_loading() {
        use ow_defs::identity::IdentityPolicy;
        use ow_package::testkit::reflect::Declarations;
        use ow_package::testkit::{PackageBuilder, ints};

        let mut core_d = Declarations::new(&["Object", "Array"]);
        let object = core_d.cls("Object", 0);
        core_d.default_object(object, "Object");
        let core_bytes = core_d.build();

        let mut wg_d = Declarations::new(&["Object", "Array"]);
        let core_pkg = wg_d.p.add_import("Core", "Package", 0, "Core");
        let core_obj = wg_d.p.add_import("Core", "Class", core_pkg, "Object");
        let bm_cls = wg_d.cls("BalanceModifierDefinition", core_obj);
        wg_d.default_object(bm_cls, "BalanceModifierDefinition");
        let lookalike_cls = wg_d.cls("NotWillowGlobals", core_obj);
        wg_d.array_of(lookalike_cls, "PlayThroughBasedBalanceModifiers", "Object", bm_cls);
        wg_d.default_object(lookalike_cls, "NotWillowGlobals");
        let wg_cls = wg_d.cls("WillowGlobals", core_obj);
        wg_d.array_of(wg_cls, "PlayThroughBasedBalanceModifiers", "Object", bm_cls);
        wg_d.default_object(wg_cls, "WillowGlobals");
        let holder_cls = wg_d.cls("TestRefHolder", core_obj);
        wg_d.array_of(holder_cls, "Refs", "Object", core_obj);
        wg_d.default_object(holder_cls, "TestRefHolder");
        let wg_bytes = wg_d.build();

        let mut p = PackageBuilder::new_empty();
        let pkg_willow = p.add_import("Core", "Package", 0, "WillowGame");
        let cls_wg = p.add_import("Core", "Class", pkg_willow, "WillowGlobals");
        let cls_look = p.add_import("Core", "Class", pkg_willow, "NotWillowGlobals");
        let cls_holder = p.add_import("Core", "Class", pkg_willow, "TestRefHolder");
        let none = p.none();

        // Export 1: Cold lookalike globals (NotWillowGlobals) — must fail BadData WITHOUT loading.
        let mut look_body = ints(&[0]);
        look_body.extend_from_slice(&none);
        let look_idx = p.add_export(cls_look, "ColdLookalike", look_body);

        // Export 2: Holder giving an unloaded Origin::Resource handle to ColdLookalike.
        let mut holder_body = ints(&[0]);
        holder_body.extend(p.array_tag("Refs", 1, &ints(&[look_idx])));
        holder_body.extend_from_slice(&none);
        p.add_export(cls_holder, "Holder", holder_body);

        // Export 3: Resident WillowGlobals we will populate with the cold non-BalanceModifierDefinition handle.
        let mut wg_body = ints(&[0]);
        wg_body.extend_from_slice(&none);
        p.add_export(cls_wg, "WG_BadElem", wg_body);

        let data_bytes = p.build();
        let dir = temp_dir("ancestry_before_load");
        let mut defs = DefStore::from_synthetic(
            &dir,
            &[
                ("Core.upk", &core_bytes),
                ("WillowGame.upk", &wg_bytes),
                ("GD_Lookalike.upk", &data_bytes),
            ],
            IdentityPolicy::default(),
            ParityMode::Off,
        )
        .unwrap();
        let mut space = ObjectSpace::new();
        let holder = defs
            .find(&mut space, &ow_core::ObjectPath::parse("GD_Lookalike.Holder").unwrap())
            .unwrap()
            .unwrap();
        let wg_bad_elem = defs
            .find(&mut space, &ow_core::ObjectPath::parse("GD_Lookalike.WG_BadElem").unwrap())
            .unwrap()
            .unwrap();
        let holder_class = space.heap.get(holder).unwrap().class;
        let refs_prop = space.prop(holder_class, "Refs").unwrap();
        let cold_lookalike = match space
            .read(holder, PropAddr::scalar(refs_prop))
            .unwrap()
            .elements()
            .unwrap()[0]
        {
            Value::Object(Some(o)) => o,
            _ => panic!("expected cold handle to ColdLookalike"),
        };
        let wg_class = space.heap.get(wg_bad_elem).unwrap().class;
        let arr_prop = space
            .prop(wg_class, "PlayThroughBasedBalanceModifiers")
            .unwrap();
        space.heap.get_mut(wg_bad_elem).unwrap().slots[0] = Value::array(vec![
            Value::Object(None),
            Value::Object(None),
            Value::Object(Some(cold_lookalike)),
        ]);
        assert_eq!(
            space
                .read(wg_bad_elem, PropAddr::scalar(arr_prop))
                .unwrap()
                .elements()
                .unwrap()
                .len(),
            3
        );
        assert!(defs.is_unloaded(&space, cold_lookalike));

        let mut world = MiniWorld::new(space, Some(cold_lookalike)).with_defs(defs);

        // 1. Cold lookalike globals object fails BadData BEFORE ensure_loaded (0 load transitions).
        let loads_before = world.defs.as_ref().unwrap().load_transitions();
        {
            let mut cx = EvalCx::new(&mut world);
            assert!(matches!(
                playthrough_modifier(&mut cx, Playthrough::UVHM),
                Err(BalanceError::Attr(AttrError::BadData { .. }))
            ));
        }
        assert_eq!(world.defs.as_ref().unwrap().load_transitions(), loads_before);
        assert!(world.defs.as_ref().unwrap().is_unloaded(&world.space, cold_lookalike));

        // 2. Resident WillowGlobals holding a cold non-BalanceModifierDefinition element in slot 2 fails BadData
        //    BEFORE calling ensure_loaded on that element (0 load transitions).
        world.globals = Some(wg_bad_elem);
        let loads_before = world.defs.as_ref().unwrap().load_transitions();
        {
            let mut cx = EvalCx::new(&mut world);
            assert!(matches!(
                playthrough_modifier(&mut cx, Playthrough::UVHM),
                Err(BalanceError::Attr(AttrError::BadData { .. }))
            ));
        }
        assert_eq!(world.defs.as_ref().unwrap().load_transitions(), loads_before);
        assert!(world.defs.as_ref().unwrap().is_unloaded(&world.space, cold_lookalike));

        // 3. Cold WillowGlobals whose PlayThroughBasedBalanceModifiers declares Array<Core.Object> (not
        //    Array<BalanceModifierDefinition>) fails BadData BEFORE ensure_loaded (no LayerAbsent).
        let mut space2 = ObjectSpace::new();
        let obj2 = space2.classes.define("Core.Object", None, vec![]).unwrap();
        let arr2 = space2.names.intern("PlayThroughBasedBalanceModifiers");
        let wg2_cls = space2
            .classes
            .define(
                "WillowGame.WillowGlobals",
                Some(obj2),
                vec![PropertyDecl::new(
                    arr2,
                    PropKind::Array(Box::new(PropKind::Object { class: obj2 })),
                )],
            )
            .unwrap();
        let cold_wg2 = space2
            .alloc_stand_in(wg2_cls, "ColdBadArrayWG", Origin::Resource { package: 0, index: 9 })
            .unwrap();
        let mut world2 = MiniWorld::new(space2, Some(cold_wg2));
        let mut cx2 = EvalCx::new(&mut world2);
        assert!(matches!(
            playthrough_modifier(&mut cx2, Playthrough::UVHM),
            Err(BalanceError::Attr(AttrError::BadData { .. }))
        ));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
