//! Owner: lane W3-ATTRCTX. The resolvers whose rule this layer cannot run by itself, and the classes not read at all.
//! The unread ones (the status-effect proxy test, the skill resolver, [`Unread`]) answer `NotYet`, naming what is
//! missing. The script ones (the designer forms, [`Script`]) run their class script through the world
//! (`AttrWorld::script_context`, lane FIX-DESIGNER-RESOLVER), which answers `NotYet { LayerAbsent("ow-vm") }` in a world
//! that runs no script; the plain designer form has a Reference stand-in.

use ow_core::{NotYet, ParityMode};
use ow_object::ids::ObjRef;

use super::RECORD;
use crate::api::{AttrError, ContextResolver, EvalCx, ReadOnlyAttrWorld};
use crate::registry::AttributeSystem;

/// `StatusEffectChanceModifierResolver` (UNVERIFIED in the running game):
/// - `ParityMode::Reference`: unchanged (`None` -> `None`, any source -> `NotYet { NotRead }`).
/// - `ParityMode::Off` (`NATIVE_KILL_XP_AND_MAYA_RESOLVERS.md` section 3.3): `None` -> `None`;
///   `WillowGame.StatusEffectsComponent` -> itself; else queries `WillowGame.IStatusEffectTarget` (strictly read-only,
///   load-free) and dispatches `GetStatusEffectsComponent()` via `EngineQuery::StatusEffectsComponent`; else `None`.
#[derive(Debug, Clone, Copy, Default)]
pub struct StatusEffectChance;

fn status_effect_chance_resolve(source: Option<ObjRef>) -> Result<Option<ObjRef>, AttrError> {
    match source {
        None => Ok(None),
        Some(_) => Err(NotYet::not_read(
            "StatusEffectChanceModifierResolver: the status-effect proxy test and its interface call",
            RECORD,
        )
        .into()),
    }
}

impl ContextResolver for StatusEffectChance {
    fn resolve(
        &self,
        _sys: &AttributeSystem,
        _resolver: ObjRef,
        _attr: ObjRef,
        source: Option<ObjRef>,
        cx: &mut EvalCx<'_>,
    ) -> Result<Option<ObjRef>, AttrError> {
        if crate::eval::parity(cx) == ParityMode::Off {
            return super::maya::status_effect_chance_off(source, cx);
        }
        status_effect_chance_resolve(source)
    }

    fn resolve_read_only(
        &self,
        _sys: &AttributeSystem,
        _resolver: ObjRef,
        _attr: ObjRef,
        source: Option<ObjRef>,
        world: &dyn ReadOnlyAttrWorld,
    ) -> Result<Option<ObjRef>, AttrError> {
        if world.parity() == ParityMode::Off {
            return super::maya::status_effect_chance_off_read_only(source, world);
        }
        status_effect_chance_resolve(source)
    }
}

/// `DesignerAttributeContextResolver` and its `ByName` form (script, confidence medium): the source's (or its
/// owner's) `IDesignerAttributeProvider`'s `InstancedDesignerAttribute` for the definition's `ValueName`; the ByName
/// form first checks `HasDesignerAttribute`. Lane FIX-DESIGNER-RESOLVER (decision 2026-11-16-62):
///
/// - The rule is the class's own script, which the world runs ([`AttrWorld::script_context`]; the VM runs it, a world
///   that runs no script answers `NotYet { LayerAbsent("ow-vm") }`). What the script reaches (the provider interface,
///   `GetInstancedDesignerAttribute` and the natives under it) answers as the VM answers any call.
/// - `ParityMode::Reference`, the plain form only: the C++ stand-in, which treats the class as always resolving and
///   keeps the object the chain held before it (`src/progression.cpp:85-87`): the source is the answer. The step never
///   ends the chain there, even on a None source (review r1 of PR #360): a None source falls back to the engine
///   globals object, as `NoContextNeeded` does, so the value fold's Reference stand-in (a designer attribute is its
///   `BaseValue`, `progression.cpp:117`) still gives the C++ value. The C++ has no reading of the `ByName` form (it
///   refuses the class), so that form runs the script in both modes.
/// - Off, and the `ByName` form: a None source is None (the script's interface query on None answers None).
///
/// [`AttrWorld::script_context`]: crate::api::AttrWorld::script_context
#[derive(Debug, Clone, Copy, Default)]
pub struct Designer {
    /// The `DesignerAttributeContextResolverByName` form.
    pub by_name: bool,
}

impl ContextResolver for Designer {
    fn resolve(
        &self,
        _sys: &AttributeSystem,
        resolver: ObjRef,
        attr: ObjRef,
        source: Option<ObjRef>,
        cx: &mut EvalCx<'_>,
    ) -> Result<Option<ObjRef>, AttrError> {
        if !self.by_name && crate::eval::parity(cx) == ParityMode::Reference {
            return match source {
                Some(s) => Ok(Some(s)),
                None => cx.world.globals().map(Some),
            };
        }
        let Some(source) = source else {
            return Ok(None);
        };
        crate::eval::no_script_refusal(cx.world.parts().space, resolver)?;
        cx.world.script_context(resolver, attr, Some(source))
    }
}

/// A context resolver class whose `GetAttributeContext` is script in the installed code packages ([`super::SCRIPTED`],
/// lane FIX-DESIGNER-RESOLVER, decision 2026-11-16-62): the rule is that script, which the world runs
/// ([`AttrWorld::script_context`]), a None source included (the script decides what None gives). The C++ has no
/// reading of these classes (it refuses them), so both parity modes run the script. A world that runs no script
/// answers `NotYet { LayerAbsent("ow-vm") }`.
///
/// [`AttrWorld::script_context`]: crate::api::AttrWorld::script_context
#[derive(Debug, Clone, Copy, Default)]
pub struct Script;

impl ContextResolver for Script {
    fn resolve(
        &self,
        _sys: &AttributeSystem,
        resolver: ObjRef,
        attr: ObjRef,
        source: Option<ObjRef>,
        cx: &mut EvalCx<'_>,
    ) -> Result<Option<ObjRef>, AttrError> {
        crate::eval::no_script_refusal(cx.world.parts().space, resolver)?;
        cx.world.script_context(resolver, attr, source)
    }
}

/// `SkillAttributeContextResolver` (UNVERIFIED in the running game). Registered as
/// `WillowGame.SkillAttributeContextResolver` ([`super::READ_FROM_PACKAGES`]):
/// - `ParityMode::Reference`: unchanged (`None` -> `None`, any source -> `NotYet { NotRead }`).
/// - `ParityMode::Off` (`NATIVE_KILL_XP_AND_MAYA_RESOLVERS.md` section 3.1): `None` -> `None`; non-`Controller` (or
///   `WorldInfo == None`) returns `Source` unchanged; `Controller` looks up `SkillEffectManager` on
///   `WorldInfo.Game` (`WillowGameInfo`) and matches `AssociatedSkill.ObjectName` (or `AssociatedSkillPathName` leaf)
///   against `ActiveSkills` regardless of `SkillState`.
#[derive(Debug, Clone, Copy, Default)]
pub struct Skill;

fn skill_resolve(source: Option<ObjRef>) -> Result<Option<ObjRef>, AttrError> {
    match source {
        None => Ok(None),
        Some(_) => Err(NotYet::not_read(
            "SkillAttributeContextResolver.GetAttributeContext (script)",
            "NATIVE_ATTRIBUTES.md section 10",
        )
        .into()),
    }
}

impl ContextResolver for Skill {
    fn resolve(
        &self,
        _sys: &AttributeSystem,
        resolver: ObjRef,
        _attr: ObjRef,
        source: Option<ObjRef>,
        cx: &mut EvalCx<'_>,
    ) -> Result<Option<ObjRef>, AttrError> {
        if crate::eval::parity(cx) == ParityMode::Off {
            return super::maya::skill_off(resolver, source, cx);
        }
        skill_resolve(source)
    }

    fn resolve_read_only(
        &self,
        _sys: &AttributeSystem,
        resolver: ObjRef,
        _attr: ObjRef,
        source: Option<ObjRef>,
        world: &dyn ReadOnlyAttrWorld,
    ) -> Result<Option<ObjRef>, AttrError> {
        if world.parity() == ParityMode::Off {
            return super::maya::skill_off_read_only(world.space(), world.defs(), resolver, source);
        }
        skill_resolve(source)
    }
}

/// A context resolver class whose rule is not read ([`super::UNREAD`]): every call is `NotYet { NotRead }` naming
/// `record`, the place the class is known from, a None source included (whether it needs one is not read either).
#[non_exhaustive]
#[derive(Debug, Clone, Copy)]
pub struct Unread {
    pub record: &'static str,
}

impl Unread {
    pub fn new(record: &'static str) -> Self {
        Unread { record }
    }

    fn refuse(
        &self,
        space: &ow_object::heap::ObjectSpace,
        resolver: ObjRef,
    ) -> Result<Option<ObjRef>, AttrError> {
        let class = space
            .heap
            .get(resolver)
            .ok()
            .and_then(|o| space.classes.get_layout(o.class))
            .map(|l| l.path().as_str().to_string())
            .unwrap_or_default();
        Err(NotYet::not_read(format!("context resolver class {class}"), self.record).into())
    }
}

impl ContextResolver for Unread {
    fn resolve(
        &self,
        _sys: &AttributeSystem,
        resolver: ObjRef,
        _attr: ObjRef,
        _source: Option<ObjRef>,
        cx: &mut EvalCx<'_>,
    ) -> Result<Option<ObjRef>, AttrError> {
        let parts = cx.world.parts();
        self.refuse(parts.space, resolver)
    }

    fn resolve_read_only(
        &self,
        _sys: &AttributeSystem,
        resolver: ObjRef,
        _attr: ObjRef,
        _source: Option<ObjRef>,
        world: &dyn ReadOnlyAttrWorld,
    ) -> Result<Option<ObjRef>, AttrError> {
        self.refuse(world.space(), resolver)
    }
}
