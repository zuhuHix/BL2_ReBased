//! Owner: lane IMPL-MAYA-RESOLVERS-AND-EVALUATORS. Clean-room `ParityMode::Off` implementations of the four Maya
//! native context resolvers recorded in `docs/verification/NATIVE_KILL_XP_AND_MAYA_RESOLVERS.md` sections 3.1-3.4
//! (analyst lane ANALYST-KILL-XP-AND-MAYA-RESOLVERS; clean room: coded from the tracked note alone, without inspecting
//! the executable or raw analysis output). AI-assisted (Antigravity).
//!
//! **Every rule here is UNVERIFIED in the running game.** `ParityMode::Reference` is unchanged for all four classes.
//!
//! All field reads are strictly read-only, load-free, and validate `array_dim == 1` on every property declaration.

use ow_core::{NotYet, ParityMode};
use ow_defs::DefStore;
use ow_object::heap::ObjectSpace;
use ow_object::ids::{ObjRef, PropAddr, PropId};
use ow_object::layout::PropKind;
use ow_object::value::Value;

use super::{SECTION_5_UNREAD, is_a, native_stand_in, not_declared};
use crate::api::{AttrError, ContextResolver, EngineQuery, EvalCx, ReadOnlyAttrWorld};
use crate::registry::AttributeSystem;

/// The record these Off rules follow.
pub const RECORD_MAYA: &str = "NATIVE_KILL_XP_AND_MAYA_RESOLVERS.md section 3";

/// The interface queried by `StatusEffectChanceModifierResolver` (section 3.3).
pub const STATUS_EFFECT_TARGET_INTERFACE: &str = "WillowGame.IStatusEffectTarget";

/// The component class returned unchanged by `StatusEffectChanceModifierResolver` (section 3.3).
pub const STATUS_EFFECTS_COMPONENT: &str = "WillowGame.StatusEffectsComponent";

const ACTOR: &str = "Engine.Actor";
const PAWN: &str = "Engine.Pawn";
const CONTROLLER: &str = "Engine.Controller";
const WILLOW_PC: &str = "WillowGame.WillowPlayerController";
const WILLOW_GAME_INFO: &str = "WillowGame.WillowGameInfo";
const WILLOW_MIND: &str = "WillowGame.WillowMind";

/// `ROLE_Authority`.
const ROLE_AUTHORITY: u8 = 3;

/// Maximum `Actor.Owner` hops in `WillowMindAttributeContextResolver` before refusing a cycle/depth overflow.
const MAX_OWNER_DEPTH: usize = 64;

fn bad(reason: impl Into<String>) -> AttrError {
    AttrError::BadData {
        reason: reason.into().into(),
    }
}

/// Strictly read-only residency check: refuses an unloaded/failed store handle or a short-slot object without loading.
fn require_resident(
    space: &ObjectSpace,
    defs: Option<&DefStore>,
    o: ObjRef,
    who: &str,
    role: &str,
) -> Result<(), AttrError> {
    let obj = space.heap.get(o)?;
    let needed = space
        .classes
        .get_layout(obj.class)
        .map(|l| l.slot_count() as usize)
        .unwrap_or(0);
    let short_slots = obj.slots.len() < needed;
    let store_unloaded = defs.is_some_and(|d| d.is_unloaded(space, o) || d.is_failed(space, o));
    if short_slots || store_unloaded {
        let name = defs
            .and_then(|d| d.handle_path(o))
            .unwrap_or_else(|| crate::eval::object_path(space, o));
        return Err(NotYet::not_read(
            format!("{who}: {role} {name} is not resident (a load is a write)"),
            RECORD_MAYA,
        )
        .into());
    }
    Ok(())
}

/// Resolves property `name` on `o`'s class, requiring `array_dim == 1` and refusing any property whose decode was
/// skipped (directly or inherited through its archetype/class default). Undeclared or skipped -> `NotYet { NotRead }`;
/// `array_dim != 1` -> `AttrError::BadData`.
fn scalar_decl(
    space: &ObjectSpace,
    defs: Option<&DefStore>,
    o: ObjRef,
    name: &str,
    who: &'static str,
) -> Result<(PropId, PropKind), AttrError> {
    let class = space.heap.get(o)?.class;
    let Some(prop) = space.prop(class, name) else {
        return Err(not_declared(space, o, name, who));
    };
    let Some(decl) = space.classes.decl(prop) else {
        return Err(bad(format!("{who}: property {name} has no declaration")));
    };
    if decl.array_dim != 1 {
        return Err(bad(format!(
            "{who}: property {name} has array_dim {}, expected scalar (1)",
            decl.array_dim
        )));
    }
    if defs.is_some_and(|d| d.is_skipped_or_inherited(space, o, prop)) {
        return Err(NotYet::not_read(
            format!(
                "{who}: {}.{} was skipped during decode",
                crate::eval::class_path(space, o),
                name
            ),
            RECORD_MAYA,
        )
        .into());
    }
    Ok((prop, decl.kind.clone()))
}

/// Reads scalar object/interface property `name` on `o` with `array_dim == 1` and skipped-decode validation.
fn scalar_object(
    space: &ObjectSpace,
    defs: Option<&DefStore>,
    o: ObjRef,
    name: &str,
    who: &'static str,
) -> Result<Option<ObjRef>, AttrError> {
    let (prop, kind) = scalar_decl(space, defs, o, name, who)?;
    if !matches!(kind, PropKind::Object { .. } | PropKind::Interface { .. }) {
        return Err(bad(format!(
            "{who}: property {name} is declared as {kind:?}, expected an object reference"
        )));
    }
    match space.read(o, PropAddr::scalar(prop))? {
        Value::Object(r) | Value::Interface(r) => Ok(*r),
        other => Err(bad(format!(
            "{who}: property {name} holds {}, expected an object reference",
            other.kind_name()
        ))),
    }
}

/// Reads scalar byte property `name` on `o` with `array_dim == 1` and skipped-decode validation.
fn scalar_byte(
    space: &ObjectSpace,
    defs: Option<&DefStore>,
    o: ObjRef,
    name: &str,
    who: &'static str,
) -> Result<u8, AttrError> {
    let (prop, kind) = scalar_decl(space, defs, o, name, who)?;
    if !matches!(kind, PropKind::Byte { .. } | PropKind::ByteAttribute { .. }) {
        return Err(bad(format!(
            "{who}: property {name} is declared as {kind:?}, expected a byte"
        )));
    }
    match space.read(o, PropAddr::scalar(prop))? {
        Value::Byte(b) => Ok(*b),
        other => Err(bad(format!(
            "{who}: property {name} holds {}, expected a byte",
            other.kind_name()
        ))),
    }
}

/// Index of the leaf name slot in `Core.Object.NameBasedObjectPath.PathComponentNames[6]`
/// (reconciled `NATIVE_KILL_XP_AND_MAYA_RESOLVERS.md` section 3.1, PR #848 @ `081f626`).
const NAME_BASED_PATH_LEAF_SLOT: usize = 5;

/// Extracts the `ObjectName` leaf of `o` without loading its slots.
fn object_leaf_name(space: &ObjectSpace, o: ObjRef) -> Result<String, AttrError> {
    let name = space.heap.get(o)?.name;
    Ok(space.names.text(name).into_owned())
}

/// Reads the leaf name from `AssociatedSkillPathName.PathComponentNames[5]` (`Core.Object.NameBasedObjectPath`,
/// reconciled PR #848 @ `081f626` section 3.1). Requires `AssociatedSkillPathName` to be a scalar (`array_dim == 1`)
/// `Struct` (not skipped during decode, including nested struct taint) whose `PathComponentNames` field is a `Name`
/// array containing slot 5. Returns `Ok(None)` when slot 5 is empty or `"None"`.
fn associated_skill_path_leaf(
    space: &ObjectSpace,
    defs: Option<&DefStore>,
    resolver: ObjRef,
    who: &'static str,
) -> Result<Option<String>, AttrError> {
    let (prop, kind) = scalar_decl(space, defs, resolver, "AssociatedSkillPathName", who)?;
    if !matches!(kind, PropKind::Struct(_)) {
        return Err(bad(format!(
            "{who}: property AssociatedSkillPathName is declared as {kind:?}, expected a NameBasedObjectPath struct"
        )));
    }
    let val = space.read(resolver, PropAddr::scalar(prop))?;
    let Some(s) = val.as_struct() else {
        return Err(bad(format!(
            "{who}: property AssociatedSkillPathName holds {}, expected a struct",
            val.kind_name()
        )));
    };
    let Some(layout) = space.classes.struct_layout(s.ty) else {
        return Err(bad(format!("{who}: AssociatedSkillPathName struct has no layout")));
    };
    let Some(field_name) = space.names.find("PathComponentNames") else {
        return Err(bad(format!("{who}: AssociatedSkillPathName declares no PathComponentNames")));
    };
    let Some((first_entry, decl)) = layout.field(field_name) else {
        return Err(bad(format!("{who}: AssociatedSkillPathName declares no PathComponentNames")));
    };
    let slot_val = match &decl.kind {
        PropKind::Name => {
            if usize::try_from(decl.array_dim).unwrap_or(0) <= NAME_BASED_PATH_LEAF_SLOT {
                return Err(bad(format!(
                    "{who}: PathComponentNames has array_dim {}, expected > {NAME_BASED_PATH_LEAF_SLOT}",
                    decl.array_dim
                )));
            }
            let idx = usize::try_from(first_entry)
                .ok()
                .and_then(|base| base.checked_add(NAME_BASED_PATH_LEAF_SLOT))
                .ok_or_else(|| bad(format!("{who}: PathComponentNames slot index overflow")))?;
            s.fields.get(idx).ok_or_else(|| {
                bad(format!(
                    "{who}: AssociatedSkillPathName struct missing PathComponentNames[{NAME_BASED_PATH_LEAF_SLOT}]"
                ))
            })?
        }
        PropKind::Array(inner) if decl.array_dim == 1 && matches!(**inner, PropKind::Name) => {
            let idx = usize::try_from(first_entry)
                .map_err(|_| bad(format!("{who}: PathComponentNames entry index overflow")))?;
            let Some(Value::Array(items)) = s.fields.get(idx) else {
                return Err(bad(format!("{who}: PathComponentNames holds non-array value")));
            };
            let Some(item) = items.get(NAME_BASED_PATH_LEAF_SLOT) else {
                return Ok(None);
            };
            item
        }
        other => {
            return Err(bad(format!(
                "{who}: PathComponentNames is declared as {other:?}[{}], expected Name[6]",
                decl.array_dim
            )));
        }
    };
    match slot_val {
        Value::Name(n) => {
            let text = space.names.text(*n);
            if text.is_empty() || text.eq_ignore_ascii_case("None") {
                Ok(None)
            } else {
                Ok(Some(text.into_owned()))
            }
        }
        other => Err(bad(format!(
            "{who}: PathComponentNames[{NAME_BASED_PATH_LEAF_SLOT}] holds {}, expected a Name",
            other.kind_name()
        ))),
    }
}

/// Strictly read-only, load-free `WorldInfo.Game -> WillowGameInfo -> GlobalSkillManager` lookup shared by
/// `SkillAttributeContextResolver` (section 3.1) and `CurrentProficiencySkillAttributeContextResolver` (section 3.4).
fn skill_manager_from_world_info(
    space: &ObjectSpace,
    defs: Option<&DefStore>,
    world_info: ObjRef,
    who: &'static str,
) -> Result<Option<ObjRef>, AttrError> {
    require_resident(space, defs, world_info, who, "WorldInfo")?;
    let Some(game) = scalar_object(space, defs, world_info, "Game", who)? else {
        return Ok(None);
    };
    if !is_a(space, game, WILLOW_GAME_INFO)? {
        return Ok(None);
    }
    require_resident(space, defs, game, who, "WillowGameInfo")?;
    if let Some(manager) = scalar_object(space, defs, game, "GlobalSkillManager", who)? {
        require_resident(space, defs, manager, who, "SkillEffectManager")?;
        return Ok(Some(manager));
    }
    // `WillowGameInfo.GetSkillManager()` spawns a manager on authority (`ROLE_Authority == 3`) and returns `None`
    // otherwise (NATIVE_SKILL_MANAGER.md). Spawning is a write, refused from read-only `ow-attr`.
    let role = scalar_byte(space, defs, game, "Role", who)?;
    if role == ROLE_AUTHORITY {
        return Err(NotYet::not_ported(
            format!("{who}: lazy spawning SkillEffectManager on authority when GlobalSkillManager is None"),
            RECORD_MAYA,
        )
        .into());
    }
    Ok(None)
}

/// `SkillEffectManager.GetActiveSkillForInstigatorByName(Controller, Name)` (section 3.1 step 5): scans `ActiveSkills`
/// from index 0 to `Length - 1` and returns the first non-None `Skill` whose `Definition != None`,
/// `SkillInstigator == controller`, and `Definition.ObjectName == name` (case-insensitive name), regardless of
/// `SkillState`.
fn active_skill_for_instigator_by_name(
    space: &ObjectSpace,
    defs: Option<&DefStore>,
    manager: ObjRef,
    controller: ObjRef,
    target_name: &str,
    who: &'static str,
) -> Result<Option<ObjRef>, AttrError> {
    let (prop, kind) = scalar_decl(space, defs, manager, "ActiveSkills", who)?;
    if !matches!(&kind, PropKind::Array(inner) if matches!(**inner, PropKind::Object { .. })) {
        return Err(bad(format!(
            "{who}: ActiveSkills is declared as {kind:?}, expected an array of object references"
        )));
    }
    let val = space.read(manager, PropAddr::scalar(prop))?;
    let Some(entries) = val.elements() else {
        return Err(bad(format!(
            "{who}: ActiveSkills holds {}, expected an array",
            val.kind_name()
        )));
    };
    for entry in entries {
        let skill = match entry {
            Value::Object(None) => continue,
            Value::Object(Some(o)) => *o,
            other => {
                return Err(bad(format!(
                    "{who}: ActiveSkills entry holds {}, expected an object reference",
                    other.kind_name()
                )));
            }
        };
        require_resident(space, defs, skill, who, "Skill")?;
        let Some(def) = scalar_object(space, defs, skill, "Definition", who)? else {
            continue;
        };
        let instigator = scalar_object(space, defs, skill, "SkillInstigator", who)?;
        if instigator != Some(controller) {
            continue;
        }
        let def_name = object_leaf_name(space, def)?;
        if def_name.eq_ignore_ascii_case(target_name) {
            return Ok(Some(skill));
        }
    }
    Ok(None)
}

/// Strictly read-only, load-free check for whether `o`'s class implements `iface_path` via already-resolved
/// `CodeIndex` interface tables. Never loads packages, classes, or unresolved interface entries.
fn declares_interface_read_only(
    space: &ObjectSpace,
    defs: Option<&DefStore>,
    o: ObjRef,
    iface_path: &str,
    who: &'static str,
) -> Result<bool, AttrError> {
    let Some(defs) = defs else {
        return Err(NotYet::layer_absent(
            format!("{who}: interface table for {iface_path} (this world has no definition store)"),
            "ow-defs",
            RECORD_MAYA,
        )
        .into());
    };
    let Some(iface_id) = space.classes.by_path(iface_path) else {
        return Err(NotYet::not_read(
            format!("{who}: interface class {iface_path} is not loaded (a load is a write)"),
            RECORD_MAYA,
        )
        .into());
    };
    if !space
        .classes
        .get_layout(iface_id)
        .is_some_and(|l| l.is_defined())
    {
        return Err(NotYet::not_read(
            format!("{who}: interface class {iface_path} layout is not defined (a load is a write)"),
            RECORD_MAYA,
        )
        .into());
    }
    let class = space.heap.get(o)?.class;
    if space.classes.is_child_of(class, iface_id) {
        return Ok(true);
    }
    let code = defs.code();
    let Some(iface_key) = code.key_of(iface_id) else {
        return Err(NotYet::not_read(
            format!("{who}: interface class {iface_path} has no loaded code entry"),
            RECORD_MAYA,
        )
        .into());
    };
    let class_name = crate::eval::class_path(space, o);
    let Some(class_key) = code.key_of(class) else {
        return Err(NotYet::not_read(
            format!("{who}: class {class_name} has no loaded code entry"),
            RECORD_MAYA,
        )
        .into());
    };
    if !code.class(iface_key).body_decoded()
        || !code
            .super_chain(class_key)
            .all(|k| code.class(k).body_decoded())
    {
        return Err(NotYet::not_read(
            format!("{who}: class chain of {class_name} or {iface_path} has undecoded class body"),
            RECORD_MAYA,
        )
        .into());
    }
    match code.implements_resolved_chain(class_key, iface_key) {
        Ok(true) => Ok(true),
        Err(_) => Err(NotYet::not_read(
            format!(
                "{who}: interface table of {class_name} has an unresolved entry for {iface_path} (a load is a write)"
            ),
            RECORD_MAYA,
        )
        .into()),
        Ok(false) => {
            if code.interface_target_missing(class_key).is_some() {
                return Err(NotYet::not_read(
                    format!("{who}: interface table of {class_name} has a missing target entry"),
                    RECORD_MAYA,
                )
                .into());
            }
            if let Some(stand_in) = native_stand_in(space, class) {
                return Err(NotYet::not_read(
                    format!("{who}: ancestry of {class_name} runs through native stand-in {stand_in}"),
                    RECORD_MAYA,
                )
                .into());
            }
            Ok(false)
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Section 3.1: SkillAttributeContextResolver (Off)
// ---------------------------------------------------------------------------------------------------------------

/// `WillowGame.SkillAttributeContextResolver.GetAttributeContext` in `ParityMode::Off` (section 3.1, UNVERIFIED):
/// 1. `None` -> `None`.
/// 2. Non-`Engine.Controller` (or `WorldInfo == None`) -> returns `Source` unchanged.
/// 3. `WorldInfo.Game` cast to `WillowGameInfo` -> `SkillEffectManager` (else `None`).
/// 4. Matches `AssociatedSkill.ObjectName` (or `AssociatedSkillPathName.PathComponentNames[5]` when `AssociatedSkill`
///    is `None`) in `SkillEffectManager.ActiveSkills` for `Controller`, regardless of `SkillState`.
pub(crate) fn skill_off_read_only(
    space: &ObjectSpace,
    defs: Option<&DefStore>,
    resolver: ObjRef,
    source: Option<ObjRef>,
) -> Result<Option<ObjRef>, AttrError> {
    const WHO: &str = "SkillAttributeContextResolver";
    let Some(s) = source else { return Ok(None) };
    if !is_a(space, s, CONTROLLER)? {
        return Ok(Some(s));
    }
    require_resident(space, defs, s, WHO, "Controller")?;
    let Some(world_info) = scalar_object(space, defs, s, "WorldInfo", WHO)? else {
        return Ok(Some(s));
    };
    let Some(manager) = skill_manager_from_world_info(space, defs, world_info, WHO)? else {
        return Ok(None);
    };
    require_resident(space, defs, resolver, WHO, "SkillAttributeContextResolver")?;
    let target_name = if let Some(assoc) = scalar_object(space, defs, resolver, "AssociatedSkill", WHO)? {
        object_leaf_name(space, assoc)?
    } else {
        let Some(leaf) = associated_skill_path_leaf(space, defs, resolver, WHO)? else {
            return Ok(None);
        };
        leaf
    };
    active_skill_for_instigator_by_name(space, defs, manager, s, &target_name, WHO)
}

pub(crate) fn skill_off(
    resolver: ObjRef,
    source: Option<ObjRef>,
    cx: &mut EvalCx<'_>,
) -> Result<Option<ObjRef>, AttrError> {
    let parts = cx.world.parts();
    skill_off_read_only(parts.space, parts.defs.as_deref(), resolver, source)
}

// ---------------------------------------------------------------------------------------------------------------
// Section 3.2: WillowMindAttributeContextResolver (Off)
// ---------------------------------------------------------------------------------------------------------------

/// `WillowGame.WillowMindAttributeContextResolver.GetAttributeContext` in `ParityMode::Off` (section 3.2, UNVERIFIED):
/// 1. `WillowGame.WillowMind` -> returns itself.
/// 2. Any `Engine.Pawn` -> casts `Pawn.Controller` to `WillowGame.WillowMind` (else `None`).
/// 3. Any other `Engine.Actor` -> recurses on `Actor.Owner` (cycle- and depth-guarded).
/// 4. Else (including `None`) -> `None`.
pub(crate) fn willow_mind_off_read_only(
    space: &ObjectSpace,
    defs: Option<&DefStore>,
    source: Option<ObjRef>,
) -> Result<Option<ObjRef>, AttrError> {
    const WHO: &str = "WillowMindAttributeContextResolver";
    let Some(mut cur) = source else {
        return Ok(None);
    };
    let mut visited = Vec::new();
    loop {
        if visited.contains(&cur) {
            return Err(bad(format!("{WHO}: Actor.Owner cycle detected")));
        }
        if visited.len() >= MAX_OWNER_DEPTH {
            return Err(bad(format!(
                "{WHO}: Actor.Owner chain deeper than {MAX_OWNER_DEPTH}"
            )));
        }
        visited.push(cur);
        if is_a(space, cur, WILLOW_MIND)? {
            return Ok(Some(cur));
        }
        if is_a(space, cur, PAWN)? {
            require_resident(space, defs, cur, WHO, "Pawn")?;
            let Some(ctrl) = scalar_object(space, defs, cur, "Controller", WHO)? else {
                return Ok(None);
            };
            return if is_a(space, ctrl, WILLOW_MIND)? {
                Ok(Some(ctrl))
            } else {
                Ok(None)
            };
        }
        if is_a(space, cur, ACTOR)? {
            require_resident(space, defs, cur, WHO, "Actor")?;
            let Some(owner) = scalar_object(space, defs, cur, "Owner", WHO)? else {
                return Ok(None);
            };
            cur = owner;
            continue;
        }
        return Ok(None);
    }
}

pub(crate) fn willow_mind_off(
    source: Option<ObjRef>,
    cx: &mut EvalCx<'_>,
) -> Result<Option<ObjRef>, AttrError> {
    let parts = cx.world.parts();
    willow_mind_off_read_only(parts.space, parts.defs.as_deref(), source)
}

// ---------------------------------------------------------------------------------------------------------------
// Section 3.3: StatusEffectChanceModifierResolver (Off)
// ---------------------------------------------------------------------------------------------------------------

/// `WillowGame.StatusEffectChanceModifierResolver.GetAttributeContext` in `ParityMode::Off` (section 3.3, UNVERIFIED):
/// 1. `None` -> `None`.
/// 2. `WillowGame.StatusEffectsComponent` -> returns itself.
/// 3. Queries `Source` for `WillowGame.IStatusEffectTarget` (strictly read-only/load-free); if implemented, dispatches
///    `IStatusEffectTarget.GetStatusEffectsComponent()` via [`EngineQuery::StatusEffectsComponent`].
/// 4. Else -> `None`.
pub(crate) fn status_effect_chance_off(
    source: Option<ObjRef>,
    cx: &mut EvalCx<'_>,
) -> Result<Option<ObjRef>, AttrError> {
    const WHO: &str = "StatusEffectChanceModifierResolver";
    let Some(s) = source else { return Ok(None) };
    let implements = {
        let parts = cx.world.parts();
        let (space, defs) = (&*parts.space, parts.defs.as_deref());
        if is_a(space, s, STATUS_EFFECTS_COMPONENT)? {
            return Ok(Some(s));
        }
        let imp = declares_interface_read_only(space, defs, s, STATUS_EFFECT_TARGET_INTERFACE, WHO)?;
        if imp {
            require_resident(space, defs, s, WHO, "IStatusEffectTarget")?;
        }
        imp
    };
    if implements {
        cx.world.engine_query(EngineQuery::StatusEffectsComponent, s)
    } else {
        Ok(None)
    }
}

pub(crate) fn status_effect_chance_off_read_only(
    source: Option<ObjRef>,
    world: &dyn ReadOnlyAttrWorld,
) -> Result<Option<ObjRef>, AttrError> {
    const WHO: &str = "StatusEffectChanceModifierResolver";
    let Some(s) = source else { return Ok(None) };
    let (space, defs) = (world.space(), world.defs());
    if is_a(space, s, STATUS_EFFECTS_COMPONENT)? {
        return Ok(Some(s));
    }
    let implements = declares_interface_read_only(space, defs, s, STATUS_EFFECT_TARGET_INTERFACE, WHO)?;
    if !implements {
        return Ok(None);
    }
    require_resident(space, defs, s, WHO, "IStatusEffectTarget")?;
    world.engine_query(EngineQuery::StatusEffectsComponent, s)
}

// ---------------------------------------------------------------------------------------------------------------
// Section 3.4: CurrentProficiencySkillAttributeContextResolver (Off; Reference stays Unread)
// ---------------------------------------------------------------------------------------------------------------

/// `WillowGame.CurrentProficiencySkillAttributeContextResolver`:
/// - `ParityMode::Reference`: unchanged (`NotYet { NotRead }` naming `SECTION_5_UNREAD`, including on `None`).
/// - `ParityMode::Off` (section 3.4, UNVERIFIED):
///   1. `None` -> `None`.
///   2. Non-`WillowPlayerController`, `WorldInfo == None`, or `PlayerSkillTree == None` -> returns `Source` unchanged.
///   3. `WorldInfo.Game` cast to `WillowGameInfo` -> `SkillEffectManager` (else `None`).
///   4. Queries `PlayerSkillTree` via [`EngineQuery::CurrentProficiencySkillDefinition`] for the first
///      `SKILL_TYPE_Proficiency` (4) skill with `grade > 0`; if found, returns
///      `SkillEffectManager.GetActiveSkillForInstigator(WPC, definition)` (matching `ObjectName` regardless of
///      `SkillState`), else `None`.
#[derive(Debug, Clone, Copy, Default)]
pub struct CurrentProficiencySkill;

impl ContextResolver for CurrentProficiencySkill {
    fn resolve(
        &self,
        _sys: &AttributeSystem,
        resolver: ObjRef,
        _attr: ObjRef,
        source: Option<ObjRef>,
        cx: &mut EvalCx<'_>,
    ) -> Result<Option<ObjRef>, AttrError> {
        const WHO: &str = "CurrentProficiencySkillAttributeContextResolver";
        if crate::eval::parity(cx) == ParityMode::Reference {
            let parts = cx.world.parts();
            let class = parts
                .space
                .heap
                .get(resolver)
                .ok()
                .and_then(|o| parts.space.classes.get_layout(o.class))
                .map(|l| l.path().as_str().to_string())
                .unwrap_or_default();
            return Err(NotYet::not_read(format!("context resolver class {class}"), SECTION_5_UNREAD).into());
        }
        let Some(s) = source else { return Ok(None) };
        let (tree, manager) = {
            let parts = cx.world.parts();
            let (space, defs) = (&*parts.space, parts.defs.as_deref());
            if !is_a(space, s, WILLOW_PC)? {
                return Ok(Some(s));
            }
            require_resident(space, defs, s, WHO, "WillowPlayerController")?;
            let Some(world_info) = scalar_object(space, defs, s, "WorldInfo", WHO)? else {
                return Ok(Some(s));
            };
            let Some(tree) = scalar_object(space, defs, s, "PlayerSkillTree", WHO)? else {
                return Ok(Some(s));
            };
            let Some(manager) = skill_manager_from_world_info(space, defs, world_info, WHO)? else {
                return Ok(None);
            };
            require_resident(space, defs, tree, WHO, "PlayerSkillTree")?;
            (tree, manager)
        };
        let Some(prof_def) = cx
            .world
            .engine_query(EngineQuery::CurrentProficiencySkillDefinition, tree)?
        else {
            return Ok(None);
        };
        let parts = cx.world.parts();
        let (space, defs) = (&*parts.space, parts.defs.as_deref());
        let def_name = object_leaf_name(space, prof_def)?;
        active_skill_for_instigator_by_name(space, defs, manager, s, &def_name, WHO)
    }

    fn resolve_read_only(
        &self,
        _sys: &AttributeSystem,
        resolver: ObjRef,
        _attr: ObjRef,
        source: Option<ObjRef>,
        world: &dyn ReadOnlyAttrWorld,
    ) -> Result<Option<ObjRef>, AttrError> {
        const WHO: &str = "CurrentProficiencySkillAttributeContextResolver";
        let (space, defs) = (world.space(), world.defs());
        if world.parity() == ParityMode::Reference {
            let class = space
                .heap
                .get(resolver)
                .ok()
                .and_then(|o| space.classes.get_layout(o.class))
                .map(|l| l.path().as_str().to_string())
                .unwrap_or_default();
            return Err(NotYet::not_read(format!("context resolver class {class}"), SECTION_5_UNREAD).into());
        }
        let Some(s) = source else { return Ok(None) };
        if !is_a(space, s, WILLOW_PC)? {
            return Ok(Some(s));
        }
        require_resident(space, defs, s, WHO, "WillowPlayerController")?;
        let Some(world_info) = scalar_object(space, defs, s, "WorldInfo", WHO)? else {
            return Ok(Some(s));
        };
        let Some(tree) = scalar_object(space, defs, s, "PlayerSkillTree", WHO)? else {
            return Ok(Some(s));
        };
        let Some(manager) = skill_manager_from_world_info(space, defs, world_info, WHO)? else {
            return Ok(None);
        };
        require_resident(space, defs, tree, WHO, "PlayerSkillTree")?;
        let Some(prof_def) = world.engine_query(EngineQuery::CurrentProficiencySkillDefinition, tree)? else {
            return Ok(None);
        };
        let def_name = object_leaf_name(space, prof_def)?;
        active_skill_for_instigator_by_name(space, defs, manager, s, &def_name, WHO)
    }
}
