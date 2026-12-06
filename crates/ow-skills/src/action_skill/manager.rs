//! Owner: lane FIX-SKILLMGR-B. AI-assisted (Claude Code). The game's skill manager: `WillowGameInfo.GetSkillManager`
//! and the one case of `SkillEffectManager.DeactivateAllSkillsForInstigator` the record settles, implemented from
//! NATIVE_SKILL_MANAGER.md alone (decision 2026-11-19-14).
//!
//! **GetSkillManager.** The game info's `GlobalSkillManager` when it is set (whatever it holds: the native does not
//! check whether it was destroyed). Otherwise, when the game info is the authority (`Role` 3), a `SkillEffectManager`
//! is spawned through the world's actor spawn ([`ow_world::actors::spawn`]) by the game info, with the game info as
//! owner, no template, at location (0, 0, 0) and rotation (0, 0, 0); the result is stored only when it is a
//! `SkillEffectManager`, else None is stored, and the stored value is returned. Not the authority and no manager yet:
//! None. The record reads the game info as the spawn's owner without proving the argument position (UNVERIFIED). A
//! world that cannot spawn answers `NotYet` from the spawn itself (no actor list, no `WorldInfo`, the collision
//! layer), never None.
//!
//! **DeactivateAllSkillsForInstigator(Controller).** Live-index loop (`i = 0; i < ActiveSkills.len(); i += 1`,
//! re-reading `ActiveSkills` on each iteration to match native): for each non-null entry whose `SkillInstigator` equals
//! `Controller` (including `None == None`), invokes `Skill.Deactivate()` with zero arguments
//! (`docs/verification/NATIVE_GAMEPLAY_BALANCE_SKILLS_AND_VM_GAPS.md` §5, UNVERIFIED in the running game).
//!
//! **Only in `ParityMode::Off`.** The C++ reference has no stand-in for either native, so under Reference both stay
//! unbound and the stub policy answers them, as before (architecture R3).
//!
//! Status: the record's reading of the executable; UNVERIFIED in the running game.

use std::rc::Rc;

use ow_combat::hit::access::set_required;
use ow_combat::hit::bind;
use ow_core::{NotYet, ParityMode};
use ow_object::ids::{ObjRef, PropAddr};
use ow_object::layout::PropKind;
use ow_object::value::Value;
use ow_vm::api::{NativeCall, NativePack, Vm};
use ow_vm::error::VmError;
use ow_world::actors::{SpawnRequest, spawn};
use ow_world::pools::{Counters, after_partial_writes};

use super::{arg_obj, byte_of, need, obj_value, script_error, this};

/// The record these natives follow.
pub const RECORD: &str = "NATIVE_SKILL_MANAGER.md";
pub const GAPS_RECORD: &str = "docs/verification/NATIVE_GAMEPLAY_BALANCE_SKILLS_AND_VM_GAPS.md (section 5)";
const MAX_DEACTIVATE_ITERATIONS: usize = 65_536;

/// `ROLE_Authority`.
const ROLE_AUTHORITY: u8 = 3;

/// The function paths this module binds.
pub const NATIVE_PATHS: [&str; 2] = [
    "WillowGame.WillowGameInfo.GetSkillManager",
    "WillowGame.SkillEffectManager.DeactivateAllSkillsForInstigator",
];

/// The declared kind of property `name` of `o`'s class.
fn kind_of(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<PropKind, VmError> {
    let class = vm.space.heap.get(o)?.class;
    vm.space
        .prop(class, name)
        .and_then(|p| vm.space.classes.decl(p))
        .map(|d| d.kind.clone())
        .ok_or_else(|| script_error(what, format!("the object has no property {name}")))
}

/// The zero value of the struct type of `o`'s property `name` (the game info's `Location` and `Rotation`: a vector
/// and a rotator at 0).
fn zero_like(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<Value, VmError> {
    match kind_of(vm, o, name, what)? {
        PropKind::Struct(s) => vm
            .space
            .classes
            .struct_layout(s)
            .map(|l| l.zero().clone())
            .ok_or_else(|| script_error(what, format!("{name}: its struct has no layout"))),
        _ => Err(script_error(what, format!("{name}: expected a struct property"))),
    }
}

/// `WillowGameInfo.GetSkillManager()` on the game info `game` (module documentation). The manager's class is the one
/// `GlobalSkillManager` is declared with (`SkillEffectManager` in the installed package).
pub fn get_skill_manager(vm: &mut Vm, game: ObjRef) -> Result<Option<ObjRef>, VmError> {
    let what = NATIVE_PATHS[0];
    let game_class = vm.space.heap.get(game)?.class;
    if let Some(p) = vm.space.prop(game_class, "GlobalSkillManager")
        && vm.defs.is_skipped_or_inherited(&vm.space, game, p)
    {
        return Err(NotYet::not_read(format!("{what}: skipped property GlobalSkillManager"), RECORD).into());
    }
    if let Some(m) = obj_value(what, &need(vm, game, "GlobalSkillManager")?)? {
        return Ok(Some(m));
    }
    if let Some(p) = vm.space.prop(game_class, "Role")
        && vm.defs.is_skipped_or_inherited(&vm.space, game, p)
    {
        return Err(NotYet::not_read(format!("{what}: skipped property Role"), RECORD).into());
    }
    if byte_of(&need(vm, game, "Role")?, "Role")? != ROLE_AUTHORITY {
        return Ok(None);
    }
    let PropKind::Object { class } = kind_of(vm, game, "GlobalSkillManager", what)? else {
        return Err(script_error(what, "GlobalSkillManager: expected an object property"));
    };
    let mut req = SpawnRequest::new(Some(class));
    req.owner = Some(game);
    req.location = Some(zero_like(vm, game, "Location", what)?);
    req.rotation = Some(zero_like(vm, game, "Rotation", what)?);
    let made = spawn(vm, game, &req)?;
    let kept = match made {
        Some(m) if vm.space.classes.is_child_of(vm.space.heap.get(m)?.class, class) => Some(m),
        _ => None,
    };
    set_required(vm, game, "GlobalSkillManager", Value::Object(kept), what)?;
    Ok(kept)
}

/// `SkillEffectManager.DeactivateAllSkillsForInstigator(Controller)` on `manager` (module documentation).
pub fn deactivate_all_skills_for_instigator(
    vm: &mut Vm,
    manager: ObjRef,
    controller: Option<ObjRef>,
) -> Result<(), VmError> {
    let what = NATIVE_PATHS[1];
    let manager_class = vm.space.heap.get(manager)?.class;
    if vm.space.classes.get_layout(manager_class).is_some_and(|l| !l.is_defined()) {
        return Err(NotYet::not_read(format!("{what}: manager class is not defined"), GAPS_RECORD).into());
    }
    let p_active = vm
        .space
        .prop(manager_class, "ActiveSkills")
        .ok_or_else(|| script_error(what, "the object has no property ActiveSkills"))?;
    if vm.defs.is_skipped_or_inherited(&vm.space, manager, p_active) {
        return Err(NotYet::not_read(format!("{what}: skipped property ActiveSkills"), GAPS_RECORD).into());
    }
    let decl = vm
        .space
        .classes
        .decl(p_active)
        .ok_or_else(|| script_error(what, "ActiveSkills is undeclared"))?;
    if decl.array_dim != 1
        || !matches!(&decl.kind, PropKind::Array(inner) if matches!(**inner, PropKind::Object { .. }))
    {
        return Err(script_error(what, "ActiveSkills: expected an object array property"));
    }
    let before = Counters::read(vm);
    let code_loads = vm.class_code_loads();
    let mark = |vm: &Vm, e: VmError| {
        if before.moved(vm) || vm.class_code_loads() != code_loads {
            after_partial_writes(e)
        } else {
            e
        }
    };
    let mut i = 0usize;
    loop {
        if i >= MAX_DEACTIVATE_ITERATIONS {
            return Err(mark(vm, script_error(what, "ActiveSkills iteration limit exceeded")));
        }
        let entry = {
            let list = vm
                .space
                .read(manager, PropAddr::scalar(p_active))
                .map_err(|e| mark(vm, e.into()))?;
            let entries = list.elements().ok_or_else(|| {
                mark(
                    vm,
                    script_error(
                        what,
                        format!("ActiveSkills: expected an array, found {}", list.kind_name()),
                    ),
                )
            })?;
            if i >= entries.len() {
                break;
            }
            entries[i].clone()
        };
        i += 1;
        let Some(skill) = obj_value("ActiveSkills", &entry).map_err(|e| mark(vm, e))? else {
            continue;
        };
        let (skill_class, skill_state, short) = {
            let x = vm.space.heap.get(skill).map_err(|e| mark(vm, e.into()))?;
            let short = vm
                .space
                .classes
                .get_layout(x.class)
                .is_some_and(|l| x.slots.len() < l.slot_count() as usize);
            (x.class, x.state, short)
        };
        if vm.defs.is_unloaded(&vm.space, skill) || vm.defs.is_failed(&vm.space, skill) || short {
            return Err(mark(
                vm,
                NotYet::layer_absent(
                    "DeactivateAllSkillsForInstigator: an ActiveSkills entry the store has not loaded",
                    "ow-defs",
                    GAPS_RECORD,
                )
                .into(),
            ));
        }
        if vm.space.classes.get_layout(skill_class).is_some_and(|l| !l.is_defined()) {
            return Err(mark(
                vm,
                NotYet::not_read(format!("{what}: skill class is not defined"), GAPS_RECORD).into(),
            ));
        }
        let p_inst = vm
            .space
            .prop(skill_class, "SkillInstigator")
            .ok_or_else(|| mark(vm, script_error(what, "Skill declares no SkillInstigator")))?;
        if vm.defs.is_skipped_or_inherited(&vm.space, skill, p_inst) {
            return Err(mark(
                vm,
                NotYet::not_read(format!("{what}: skipped property SkillInstigator"), GAPS_RECORD).into(),
            ));
        }
        let inst_decl = vm
            .space
            .classes
            .decl(p_inst)
            .ok_or_else(|| mark(vm, script_error(what, "SkillInstigator is undeclared")))?;
        if inst_decl.array_dim != 1
            || !matches!(inst_decl.kind, PropKind::Object { .. } | PropKind::Interface { .. })
        {
            return Err(mark(
                vm,
                script_error(what, "SkillInstigator: expected a scalar object property"),
            ));
        }
        let inst_val = vm
            .space
            .read(skill, PropAddr::scalar(p_inst))
            .map_err(|e| mark(vm, e.into()))?
            .clone();
        let instigator = obj_value("SkillInstigator", &inst_val).map_err(|e| mark(vm, e))?;
        if instigator != controller {
            continue;
        }
        let Some(f) = vm
            .find_method(skill_class, "Deactivate", skill_state)
            .map_err(|e| mark(vm, e))?
        else {
            return Err(mark(vm, script_error(what, "Skill declares no Deactivate")));
        };
        vm.check_call(f, Vec::new()).map_err(|e| mark(vm, e))?;
        vm.call(f, Some(skill), Vec::new()).map_err(|e| mark(vm, e))?;
    }
    Ok(())
}

/// The two natives as a [`NativePack`], bound by function path ([`bind`]) and only in `ParityMode::Off`.
#[derive(Debug, Clone, Copy, Default)]
pub struct Pack;

impl NativePack for Pack {
    fn register(&self, vm: &mut Vm) -> Result<(), VmError> {
        if vm.parity == ParityMode::Reference {
            return Ok(());
        }
        let [get, deactivate] = NATIVE_PATHS;
        bind(
            vm,
            get,
            Rc::new(move |c: &mut NativeCall<'_>| {
                let game = this(c, get)?;
                Ok(Value::Object(get_skill_manager(c.vm, game)?))
            }),
        )?;
        bind(
            vm,
            deactivate,
            Rc::new(move |c: &mut NativeCall<'_>| {
                let manager = this(c, deactivate)?;
                let controller = arg_obj(c, 0)?;
                deactivate_all_skills_for_instigator(c.vm, manager, controller)?;
                Ok(Value::None)
            }),
        )
    }
}

#[cfg(test)]
mod tests;
