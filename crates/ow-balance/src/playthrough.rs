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
//! rather than silently falling back to `1.0`. **Status: UNVERIFIED** in the running game; the 1.0 of the first
//! playthrough below level 50 is behind the live Fire mission XP of 395 (`REALGAME_GROUND_TRUTH.md`).

use ow_attr::AttributeSystem;
use ow_attr::api::{AttrError, EvalCx, WorldParts};
use ow_attr::eval::ensure_loaded;
use ow_core::NotYet;
use ow_core::parity::ParityMode;
use ow_defs::DefStore;
use ow_object::heap::ObjectSpace;
use ow_object::ids::{ObjRef, PropAddr, PropId};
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

fn is_skipped(defs: Option<&DefStore>, space: &ObjectSpace, obj: ObjRef, prop: PropId) -> bool {
    defs.is_some_and(|d| d.is_skipped(space, obj, prop))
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
    if decl.array_dim != 1 || !matches!(decl.kind, PropKind::Byte { .. } | PropKind::Int) {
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

/// The `PlayThroughBasedBalanceModifiers` entry (a `BalanceModifierDefinition`) of playthrough `pt`, read from the
/// world's `WillowGlobals` object at 0-based slot `pt.index()` (populated at `PlaythroughToBalance - 1`: Normal = 1 ->
/// 0, TVHM = 2 -> 1, UVHM = 3 -> 2; `NATIVE_KILL_XP_AND_MAYA_RESOLVERS.md` section 2.3, **UNVERIFIED** in game).
///
/// - Under `ParityMode::Reference`, stays `NotYet { NotRead }` (Reference invariance).
/// - Under `ParityMode::Off`, refuses with `NotYet { NotRead }` when `WillowGlobals` is absent, declares no
///   `PlayThroughBasedBalanceModifiers`, had that property skipped during decode, or holds an empty (unpopulated)
///   array. When the array is populated, returns `Ok(Some(bm))` (after [`ensure_loaded`]) or `Ok(None)` if slot
///   `pt.index()` is `None` or past the end of the array.
pub fn playthrough_modifier(
    cx: &mut EvalCx<'_>,
    pt: Playthrough,
) -> Result<Option<ObjRef>, BalanceError> {
    if parity(cx) == ParityMode::Reference {
        return Err(NotYet::not_read(
            format!(
                "which PlayThroughBasedBalanceModifiers entry serves playthrough index {} (Reference mode)",
                pt.index()
            ),
            RECORD,
        )
        .into());
    }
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
    ensure_loaded(cx, wg)?;

    let bm = {
        let WorldParts { space, defs, .. } = cx.world.parts();
        let class = space.heap.get(wg).map_err(AttrError::from)?.class;
        let Some(prop) = space.prop(class, "PlayThroughBasedBalanceModifiers") else {
            return Err(NotYet::not_read(
                "playthrough_modifier: WillowGlobals declares no PlayThroughBasedBalanceModifiers",
                RECORD_OFF,
            )
            .into());
        };
        if is_skipped(defs.as_deref(), space, wg, prop) {
            return Err(NotYet::not_read(
                "playthrough_modifier: WillowGlobals.PlayThroughBasedBalanceModifiers was skipped during decode",
                RECORD_OFF,
            )
            .into());
        }
        match space.classes.decl(prop) {
            Some(d)
                if d.array_dim == 1
                    && matches!(
                        &d.kind,
                        PropKind::Array(inner) if matches!(**inner, PropKind::Object { .. })
                    ) => {}
            other => {
                return Err(bad(format!(
                    "WillowGlobals.PlayThroughBasedBalanceModifiers has invalid layout {other:?}"
                )));
            }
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
                "playthrough_modifier: WillowGlobals.PlayThroughBasedBalanceModifiers is empty (unpopulated)",
                RECORD_OFF,
            )
            .into());
        }
        let slot = usize::from(pt.index());
        match elems.get(slot) {
            None | Some(Value::Object(None)) => None,
            Some(Value::Object(Some(obj))) => Some(*obj),
            Some(other) => {
                return Err(bad(format!(
                    "WillowGlobals.PlayThroughBasedBalanceModifiers[{slot}] holds {}, not an object",
                    other.kind_name()
                )));
            }
        }
    };

    if let Some(bm) = bm {
        ensure_loaded(cx, bm)?;
    }
    Ok(bm)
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
///     instead of silently falling back to `1.0`.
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
        let class = space.heap.get(bm).map_err(AttrError::from)?.class;
        let Some(prop) = space.prop(class, "BalanceModifiers") else {
            return Err(NotYet::not_read(
                "xp_multiplier: BalanceModifierDefinition declares no BalanceModifiers",
                RECORD_OFF,
            )
            .into());
        };
        if is_skipped(defs.as_deref(), space, bm, prop) {
            return Err(NotYet::not_read(
                "xp_multiplier: BalanceModifierDefinition.BalanceModifiers was skipped during decode",
                RECORD_OFF,
            )
            .into());
        }
        match space.classes.decl(prop) {
            Some(d)
                if d.array_dim == 1
                    && matches!(
                        &d.kind,
                        PropKind::Array(inner) if matches!(**inner, PropKind::Struct(_))
                    ) => {}
            other => {
                return Err(bad(format!(
                    "BalanceModifierDefinition.BalanceModifiers has invalid layout {other:?}"
                )));
            }
        }
        let val = space
            .read(bm, PropAddr::scalar(prop))
            .map_err(AttrError::from)?;
        let Some(entries) = val.elements() else {
            return Err(bad(format!(
                "BalanceModifierDefinition.BalanceModifiers holds {}, not an array",
                val.kind_name()
            )));
        };
        let mult_field = match kind {
            XpKind::Combat => "XPGainedFromCombatMultiplier",
            XpKind::Quests => "XPGainedFromQuestsMultiplier",
        };
        for entry in entries.iter().rev() {
            let min_level = struct_scalar_level(space, entry, "MinEffectiveLevel")?;
            if min_level <= player_level.get() {
                return struct_scalar_float(space, entry, mult_field);
            }
        }
        Ok(1.0)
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
        let class = space.heap.get(bm).map_err(AttrError::from)?.class;
        let Some(prop) = space.prop(
            class,
            "ModifierToXPGainedTowardsNewLevelsInEarlierPlaythroughs",
        ) else {
            return Err(NotYet::not_read(
                "xp_multiplier: BalanceModifierDefinition declares no ModifierToXPGainedTowardsNewLevelsInEarlierPlaythroughs",
                RECORD_OFF,
            )
            .into());
        };
        if is_skipped(defs.as_deref(), space, bm, prop) {
            return Err(NotYet::not_read(
                "xp_multiplier: BalanceModifierDefinition.ModifierToXPGainedTowardsNewLevelsInEarlierPlaythroughs was skipped during decode",
                RECORD_OFF,
            )
            .into());
        }
        let idx = usize::from(pt.index());
        match space.classes.decl(prop) {
            Some(d) if d.array_dim > 1 && matches!(d.kind, PropKind::Float) => {
                if idx >= usize::try_from(d.array_dim).unwrap_or(0) {
                    return Err(NotYet::not_read(
                        format!(
                            "xp_multiplier: ModifierToXPGainedTowardsNewLevelsInEarlierPlaythroughs[{idx}] is out of bounds"
                        ),
                        RECORD_OFF,
                    )
                    .into());
                }
                match space
                    .read(bm, PropAddr::element(prop, u32::from(pt.index())))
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
                            "xp_multiplier: ModifierToXPGainedTowardsNewLevelsInEarlierPlaythroughs[{idx}] is missing"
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
        object: ClassId,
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
                object,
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

        // Unloaded stand-in BalanceModifierDefinition with an empty synthetic DefStore -> NotRead.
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
            Err(BalanceError::NotYet(n)) if n.missing == Missing::NotRead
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
        let mut ms = ModifierSpace::new(true, true);
        let bare_cls = ms
            .space
            .classes
            .define("Test.BareBalanceModifier", Some(ms.object), vec![])
            .unwrap();
        let bare_arr = ms.space.names.intern("PlayThroughBasedBalanceModifiers");
        let bare_wg_cls = ms
            .space
            .classes
            .define(
                "Test.BareGlobals",
                Some(ms.object),
                vec![PropertyDecl::new(
                    bare_arr,
                    PropKind::Array(Box::new(PropKind::Object { class: bare_cls })),
                )],
            )
            .unwrap();
        let bare_bm = ms
            .space
            .alloc(bare_cls, "BareBM", None, Origin::Runtime)
            .unwrap();
        let bare_wg = ms
            .space
            .alloc(bare_wg_cls, "BareWG", None, Origin::Runtime)
            .unwrap();
        let p = ms
            .space
            .prop(bare_wg_cls, "PlayThroughBasedBalanceModifiers")
            .unwrap();
        ms.space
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
        let mut world = MiniWorld::new(ms.space, Some(bare_wg));
        let mut cx = EvalCx::new(&mut world);
        assert!(not_read_with(
            &xp_multiplier(&sys, &mut cx, XpKind::Combat, Playthrough::UVHM, ExpLevel::new(50)),
            RECORD_OFF
        ));
        assert!(not_read_with(
            &xp_multiplier(&sys, &mut cx, XpKind::Quests, Playthrough::NORMAL, ExpLevel::new(50)),
            RECORD_OFF
        ));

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
                "Test.ScalarEarlierBM",
                Some(object),
                vec![PropertyDecl::new(earlier_name, PropKind::Float)],
            )
            .unwrap();
        let arr_name = space.names.intern("PlayThroughBasedBalanceModifiers");
        let wg_cls = space
            .classes
            .define(
                "Test.ScalarEarlierWG",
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
                    "Test.BadModsBM",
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
                    "Test.BadModsWG",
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
                    "Test.BadLevelBM",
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
                    "Test.BadLevelWG",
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
                    "Test.BadMultBM",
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
                    "Test.BadMultWG",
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
        let mut cx = EvalCx::new(&mut world);

        for pt in [Playthrough::NORMAL, Playthrough::TVHM, Playthrough::UVHM] {
            assert!(matches!(
                playthrough_modifier(&mut cx, pt),
                Err(BalanceError::NotYet(n)) if n.missing == Missing::NotRead && n.record == RECORD
            ));
        }
        assert_eq!(
            xp_multiplier(&sys, &mut cx, XpKind::Combat, Playthrough::NORMAL, ExpLevel::new(8)).unwrap(),
            1.0
        );
        assert_eq!(
            xp_multiplier(&sys, &mut cx, XpKind::Quests, Playthrough::TVHM, ExpLevel::new(49)).unwrap(),
            1.0
        );
        assert!(not_read_with(
            &xp_multiplier(&sys, &mut cx, XpKind::Combat, Playthrough::UVHM, ExpLevel::new(60)),
            RECORD
        ));
        assert!(not_read_with(
            &xp_multiplier(&sys, &mut cx, XpKind::Quests, Playthrough::NORMAL, ExpLevel::new(50)),
            RECORD
        ));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
