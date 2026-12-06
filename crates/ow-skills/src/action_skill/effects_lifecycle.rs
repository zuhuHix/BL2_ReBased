//! Owner: lane IMPL-SKILL-EFFECTS-REFRESH-AND-CONSTRAINTS. Clean-room `ParityMode::Off` implementation of
//! `docs/verification/NATIVE_SKILL_EFFECTS_AND_CONSTRAINTS.md` (PR #846, decision `2026-12-04-24`):
//! - `Skill.Refresh` / `Skill.ForceRefresh` non-empty `SkillEffects` context-refresh tail (`#844`), `Skill.AddSkillEffect`,
//!   `Skill.AdjustModifiers` (modes 0/1/2 with `bIsSimpleAttribute` gating), `Skill.GetEffectInstigator`, and
//!   `Skill.GetAttributeContexts` (`SkillAttributeContextResolver` shortcut + `GatherEffectTargets`);
//! - `Skill.CalculateStateBasedOnConstraints(bool)` exact precedence (`Deactivated` short-circuits; `Paused` continues so a
//!   later `Deactivated` wins; `EvaluatorDefinitions` missing instigator/evaluator fails) and
//!   `CompoundExpressionEvaluator.Evaluate` (`0 = Or`, `1 = And` with short-circuit and `None => true`);
//! - `Skill` lifecycle (`Initialize`, `Activate`, `Deactivate`, `Pause`, `Resume`) and `SkillEffectManager` lifecycle
//!   (`ActivateSkill`, `DeactivateSkill`, `DeferActivateSkill`, `RefreshSkillsForInstigator`,
//!   `RefreshSkillsAffectingInstigator` with per-manager re-entry guard);
//! - Explicit opt-in headless Off presentation stand-ins (settled hub ruling `2026-12-04-24` extending `2026-12-04-05`'s
//!   [`HeadlessPresentation`]) for `AddVisionModeForPawns` / `RemoveVisionModeFromPawns` (when
//!   `SkillVisionModeCoordinatedEffect != None`) and `ClientConsoleCommand` (when `SkillActivationActions` /
//!   `SkillDeactivationActions` are non-empty).
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). **Every rule here is UNVERIFIED in the running game.**
//! `ParityMode::Reference` binds nothing from this module and remains unchanged.
//!
//! Every entry point runs a write-free, load-free preflight before mutating heap state or attribute stacks: receiver and
//! referenced object residency is checked without loading (`NotYet::not_read` on unloaded handles), scalar properties
//! require `array_dim == 1` and exact declared `PropKind`, floats must be finite, and writes are dry-run with
//! `Heap::check_write_in` / `NativeCall::check_out`.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::rc::Rc;

use ow_attr::api::{AttrError, EvalCx, ProbeOp};
use ow_attr::eval::{init_data, load_free};
use ow_attr::stack::{CombineForm, ModifierType};
use ow_combat::hit::bind_fn;
use ow_core::{NotYet, ParityMode};
use ow_object::ids::{ClassId, FuncId, NameId, ObjRef, PropAddr, PropId, StructId};
use ow_object::layout::{PropKind, PropertyDecl};
use ow_object::value::Value;
use ow_vm::api::{CallResult, NativeCall, ScriptBody, Vm};
use ow_vm::error::VmError;

pub use ow_combat::bleed_natives::{HeadlessPresentation, enable_headless_presentation};

use super::{script_error, this};
use crate::skills::{
    Bonus, DurationType, EffectTarget, SkillEffect, SkillState, SkillType, enum_value_name, is_a,
    modifier_type_from_name, modifier_value, passes_min_grade_test, update_grade,
};

/// Verification record for these rules.
pub const RECORD: &str = "docs/verification/NATIVE_SKILL_EFFECTS_AND_CONSTRAINTS.md";

/// Native paths bound by this module in `ParityMode::Off` (keep-existing).
pub const COMPOUND_EVALUATE: &str = "GearboxFramework.CompoundExpressionEvaluator.Evaluate";
pub const SKILL_ADD_EFFECT: &str = "WillowGame.Skill.AddSkillEffect";
pub const SKILL_ADJUST_MODIFIERS: &str = "WillowGame.Skill.AdjustModifiers";
pub const SKILL_FORCE_REFRESH: &str = "WillowGame.Skill.ForceRefresh";
pub const SKILL_REFRESH: &str = "WillowGame.Skill.Refresh";
pub const SKILL_GET_EFFECT_INSTIGATOR: &str = "WillowGame.Skill.GetEffectInstigator";
pub const SKILL_GET_ATTRIBUTE_CONTEXTS: &str = "WillowGame.Skill.GetAttributeContexts";
pub const SKILL_ADD_VISION_MODE: &str = "WillowGame.Skill.AddVisionModeForPawns";
pub const SKILL_REMOVE_VISION_MODE: &str = "WillowGame.Skill.RemoveVisionModeFromPawns";
pub const CLIENT_CONSOLE_COMMAND: &str = "Engine.PlayerController.ClientConsoleCommand";
pub const WPC_CLIENT_CONSOLE_COMMAND: &str = "WillowGame.WillowPlayerController.ClientConsoleCommand";
pub const MANAGER_REFRESH_FOR_INSTIGATOR: &str = "WillowGame.SkillEffectManager.RefreshSkillsForInstigator";
pub const MANAGER_REFRESH_AFFECTING_INSTIGATOR: &str = "WillowGame.SkillEffectManager.RefreshSkillsAffectingInstigator";
pub const MANAGER_DEFER_ACTIVATE_SKILL: &str = "WillowGame.SkillEffectManager.DeferActivateSkill";
pub const SKILL_ACTIVATE: &str = "WillowGame.Skill.Activate";
pub const SKILL_DEACTIVATE: &str = "WillowGame.Skill.Deactivate";
pub const SKILL_PAUSE: &str = "WillowGame.Skill.Pause";
pub const SKILL_RESUME: &str = "WillowGame.Skill.Resume";

const BK_CLASS: &str = "GearboxFramework.BehaviorKernel";
const BK_REGISTER: &str = "RegisterBehaviorConsumer";
const BK_INIT_PROVIDER: &str = "IntializeBehaviorProviderForConsumer";
const BK_BEGIN_NONDET: &str = "BeginNondeterministicProviderRegistration";
const BK_UNREGISTER: &str = "ForceUnregisterBehaviorConsumer";
const ON_SKILL_STATE_CHANGED_DELEGATE: &str = "__OnSkillStateChanged__Delegate";

/// Class path of the skill-attribute shortcut context resolver (`NATIVE_SKILL_EFFECTS_AND_CONSTRAINTS.md` §2.2).
pub const SKILL_CONTEXT_RESOLVER_CLASS: &str = "WillowGame.SkillAttributeContextResolver";

/// Per-call harness input log lines under hub ruling `2026-12-04-24` (Off + [`HeadlessPresentation`]; UNVERIFIED).
pub const ADD_VISION_MODE_HEADLESS_LINE: &str = "harness input: Skill.AddVisionModeForPawns skipped \
     SkillVisionModeCoordinatedEffect rendering (headless presentation stand-in, hub ruling 2026-12-04-24; UNVERIFIED)";
pub const REMOVE_VISION_MODE_HEADLESS_LINE: &str = "harness input: Skill.RemoveVisionModeFromPawns skipped \
     SkillVisionModeCoordinatedEffect rendering (headless presentation stand-in, hub ruling 2026-12-04-24; UNVERIFIED)";
pub const CLIENT_CONSOLE_COMMAND_HEADLESS_LINE: &str = "harness input: PlayerController.ClientConsoleCommand skipped \
     console command execution (headless presentation stand-in, hub ruling 2026-12-04-24; UNVERIFIED)";

/// `Skill.EAdjustModifierMode` (`NATIVE_SKILLS.md` §4.4, `NATIVE_SKILL_EFFECTS_AND_CONSTRAINTS.md` §2.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AdjustModifierMode {
    /// Mode 0 (`InitialAddModifier`, `Skill.Activate`): adds every attribute, including `bIsSimpleAttribute == true`.
    InitialAddModifier = 0,
    /// Mode 1 (`AddModifier`, `Skill.Resume` / `Skill.Refresh`): adds only attributes with `bIsSimpleAttribute == false`.
    AddModifier = 1,
    /// Mode 2 (`RemoveModifier`, `Skill.Deactivate` / `Skill.Pause` / `Skill.Refresh`): removes only attributes with
    /// `bIsSimpleAttribute == false`.
    RemoveModifier = 2,
}

impl AdjustModifierMode {
    pub fn from_byte(b: u8) -> Option<Self> {
        match b {
            0 => Some(Self::InitialAddModifier),
            1 => Some(Self::AddModifier),
            2 => Some(Self::RemoveModifier),
            _ => None,
        }
    }
}

/// Skill event IDs dispatched by lifecycle methods (`NATIVE_SKILL_EFFECTS_AND_CONSTRAINTS.md` §4).
pub const SKILL_EVENT_ACTIVATED: u8 = 0;
pub const SKILL_EVENT_DEACTIVATED: u8 = 1;
pub const SKILL_EVENT_PAUSED: u8 = 2;
pub const SKILL_EVENT_RESUMED: u8 = 3;

/// Canonical struct path of `SkillEffectManager.DeferredSkillActivationList`'s element
/// (`ow_combat::skill_event::DEFERRED_ACTIVATION_STRUCT`).
pub const DEFERRED_ACTIVATION_STRUCT: &str = ow_combat::skill_event::DEFERRED_ACTIVATION_STRUCT;

/// Off-only VM service holding `SkillEffectManager` native re-entry guards (fitted bit, UNVERIFIED) and single-shot
/// preflighted `Skill.Activate` constraint answers so `wrap_skill_activate` never evaluates constraints twice.
#[derive(Debug, Default)]
pub struct SkillManagerState {
    refreshing: BTreeSet<ObjRef>,
    cached_activate_constraints: Vec<(ObjRef, bool, SkillState)>,
}

impl SkillManagerState {
    pub fn is_refreshing(&self, manager: ObjRef) -> bool {
        self.refreshing.contains(&manager)
    }
}

fn push_cached_activate_constraint(vm: &mut Vm, skill: ObjRef, activation: bool, state: SkillState) -> Result<usize, VmError> {
    let svc = skill_manager_state(vm)?;
    let mut guard = svc
        .try_borrow_mut()
        .map_err(|_| VmError::ServiceBorrowed("SkillManagerState"))?;
    let idx = guard.cached_activate_constraints.len();
    guard.cached_activate_constraints.push((skill, activation, state));
    Ok(idx)
}

fn drop_cached_activate_constraint(vm: &Vm, saved_len: usize) {
    if let Some(svc) = vm.service::<SkillManagerState>()
        && let Ok(mut guard) = svc.try_borrow_mut()
    {
        guard.cached_activate_constraints.truncate(saved_len);
    }
}

fn take_cached_activate_constraint(vm: &Vm, skill: ObjRef, activation: bool) -> Result<Option<SkillState>, VmError> {
    let Some(svc) = vm.service::<SkillManagerState>() else {
        return Ok(None);
    };
    let mut guard = svc
        .try_borrow_mut()
        .map_err(|_| VmError::ServiceBorrowed("SkillManagerState"))?;
    if let Some(&(s, act, state)) = guard.cached_activate_constraints.last()
        && s == skill
        && act == activation
    {
        guard.cached_activate_constraints.pop();
        return Ok(Some(state));
    }
    Ok(None)
}

/// Gets or installs the Off-only [`SkillManagerState`] service.
pub fn skill_manager_state(vm: &mut Vm) -> Result<Rc<RefCell<SkillManagerState>>, VmError> {
    if vm.parity != ParityMode::Off {
        return Err(VmError::Registration {
            key: "SkillManagerState".to_string(),
            reason: "SkillManagerState is an Off service; Reference binds nothing",
        });
    }
    match vm.service::<SkillManagerState>() {
        Some(s) => Ok(s),
        None => vm.add_service(SkillManagerState::default()),
    }
}

struct RefreshGuard {
    state: Rc<RefCell<SkillManagerState>>,
    manager: ObjRef,
}

impl Drop for RefreshGuard {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.state.try_borrow_mut() {
            guard.refreshing.remove(&self.manager);
        }
    }
}

/// Registers all `NATIVE_SKILL_EFFECTS_AND_CONSTRAINTS.md` natives in `ParityMode::Off` (keep-existing).
/// `ParityMode::Reference` binds nothing.
pub fn register(vm: &mut Vm) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Ok(());
    }
    // `GearboxFramework.CompoundExpressionEvaluator.Evaluate` has one single owner (`ow-combat::death`).
    bind_fn(vm, SKILL_ADD_EFFECT, add_skill_effect_native)?;
    bind_fn(vm, SKILL_ADJUST_MODIFIERS, adjust_modifiers_native)?;
    bind_fn(vm, SKILL_FORCE_REFRESH, force_refresh_native)?;
    bind_fn(vm, SKILL_REFRESH, refresh_native)?;
    bind_fn(vm, SKILL_GET_EFFECT_INSTIGATOR, get_effect_instigator_native)?;
    bind_fn(vm, SKILL_GET_ATTRIBUTE_CONTEXTS, get_attribute_contexts_native)?;
    bind_fn(vm, SKILL_ADD_VISION_MODE, add_vision_mode_native)?;
    bind_fn(vm, SKILL_REMOVE_VISION_MODE, remove_vision_mode_native)?;
    bind_fn(vm, CLIENT_CONSOLE_COMMAND, client_console_command_native)?;
    bind_fn(vm, WPC_CLIENT_CONSOLE_COMMAND, client_console_command_native)?;
    bind_fn(vm, MANAGER_REFRESH_FOR_INSTIGATOR, manager_refresh_for_instigator_native)?;
    bind_fn(vm, MANAGER_REFRESH_AFFECTING_INSTIGATOR, manager_refresh_affecting_instigator_native)?;
    bind_fn(vm, MANAGER_DEFER_ACTIVATE_SKILL, defer_activate_skill_native)?;
    // Keep the UnrealScript `Skill.Activate` / `Skill.Deactivate` lifecycle authoritative (preserving
    // `OnSkillStateChanged` delegate invocation and `BehaviorKernel` consumer registration/teardown), while wiring
    // write-free Off preflight (headless presentation stand-in gating + strict BehaviorProviderDefinition gating)
    // around those script entry points.
    wrap_optional_script(vm, SKILL_ACTIVATE, Rc::new(wrap_skill_activate))?;
    wrap_optional_script(vm, SKILL_DEACTIVATE, Rc::new(wrap_skill_deactivate))?;
    wrap_optional_script(vm, SKILL_PAUSE, Rc::new(wrap_skill_pause))?;
    wrap_optional_script(vm, SKILL_RESUME, Rc::new(wrap_skill_resume))?;
    Ok(())
}

/// Resolves an optional script function (`WillowGame.Skill.*`) while distinguishing confirmed missing `WillowGame.upk`
/// (`StoreError::PackageNotFound`, still allowing a manually declared in-memory function) from real package load or
/// corruption errors (`dialog_templates.rs` `PackageNotFound` guard).
fn find_optional_script_function(vm: &mut Vm, path: &str) -> Result<Option<ow_object::ids::FuncId>, VmError> {
    if vm.defs.packages().root().as_os_str().is_empty() {
        return vm.find_function_if_any(path);
    }
    let Some((pkg_str, _)) = path.split_once('.') else {
        return Ok(vm.declared_function(path));
    };
    let pkg = ow_core::PackageName::parse(pkg_str)
        .map_err(|e| script_error(path, format!("invalid package name: {e}")))?;
    let pkg_present = {
        let (_, store) = vm.defs.code_mut();
        match store.load(&pkg) {
            Ok(_) => true,
            Err(ow_package::store::StoreError::PackageNotFound(_)) => false,
            Err(e) => return Err(script_error(path, format!("{e}"))),
        }
    };
    if pkg_present {
        vm.find_function_if_any(path)
    } else {
        Ok(vm.declared_function(path))
    }
}

/// Wraps an optional script function once (idempotent on repeated [`register`] calls), propagating corrupt-package
/// errors rather than swallowing them.
fn wrap_optional_script(vm: &mut Vm, path: &str, f: ow_vm::api::ScriptWrapFn) -> Result<(), VmError> {
    let Some(id) = find_optional_script_function(vm, path)? else {
        return Ok(());
    };
    if !vm.function(id).is_some_and(|d| !d.is_native()) {
        return Ok(());
    }
    match vm.wrap_script(path, f) {
        Ok(()) => Ok(()),
        Err(VmError::Registration {
            reason: "the script function is already wrapped",
            ..
        }) => Ok(()),
        Err(e) => Err(e),
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Load-free residency, scalar declaration, finite float, and write-dry-run helpers
// ---------------------------------------------------------------------------------------------------------------

fn obj_display_name(vm: &Vm, o: ObjRef) -> String {
    vm.defs
        .handle_path(o)
        .unwrap_or_else(|| ow_attr::eval::object_path(&vm.space, o))
}

fn ensure_resident(vm: &Vm, o: ObjRef, what: &str) -> Result<(), VmError> {
    let entry = vm.space.heap.get(o)?;
    let short = vm
        .space
        .classes
        .get_layout(entry.class)
        .is_some_and(|l| entry.slots.len() < l.slot_count() as usize);
    if vm.defs.is_unloaded(&vm.space, o) || vm.defs.is_failed(&vm.space, o) || short {
        return Err(NotYet::not_read(
            format!("{what}: {} is an unloaded handle (a load is a write)", obj_display_name(vm, o)),
            RECORD,
        )
        .into());
    }
    Ok(())
}

fn marks(vm: &Vm) -> (u64, u64, u64, u64, u32, u32) {
    (
        vm.space.heap.committed_writes(),
        vm.rng.draws(),
        vm.defs.load_transitions(),
        vm.class_code_loads(),
        vm.global_slots.get(0).to_bits(),
        vm.global_slots.get(1).to_bits(),
    )
}

fn after_counted_writes(vm: &Vm, before: (u64, u64, u64, u64, u32, u32), err: VmError) -> VmError {
    match err {
        VmError::NotYet(n) if marks(vm) != before => VmError::NotYet(n.after_partial_writes()),
        other => other,
    }
}

pub(crate) fn with_partial_writes<T>(vm: &mut Vm, f: impl FnOnce(&mut Vm) -> Result<T, VmError>) -> Result<T, VmError> {
    let before = marks(vm);
    f(vm).map_err(|e| after_counted_writes(vm, before, e))
}

/// Strictly load-free, state-aware method lookup: refuses `NotRead` if any class in `o`'s chain has unloaded
/// package code, and returns the exact `Option<FuncId>` from `Vm::find_loaded_method` without repeating lookup.
fn loaded_method_of(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<Option<ow_object::ids::FuncId>, VmError> {
    let entry = vm.space.heap.get(o)?;
    match vm.find_loaded_method(entry.class, name, entry.state) {
        Some(opt) => Ok(opt),
        None => Err(NotYet::not_read(
            format!("{what}: {}.{name} code is not loaded (a load is a write)", ow_attr::eval::class_path(&vm.space, o)),
            RECORD,
        )
        .into()),
    }
}

fn call_bool_loaded(vm: &mut Vm, o: ObjRef, name: &str, args: Vec<Value>, what: &str) -> Result<bool, VmError> {
    let Some(f) = loaded_method_of(vm, o, name, what)? else {
        return Err(NotYet::not_read(
            format!("{what}: {} declares no {name}", ow_attr::eval::class_path(&vm.space, o)),
            RECORD,
        )
        .into());
    };
    match vm.call(f, Some(o), args)?.ret {
        Value::Bool(b) => Ok(b),
        other => Err(script_error(what, format!("{name} returned {}, not a bool", other.kind_name()))),
    }
}

fn prop_scalar<'a>(vm: &'a Vm, o: ObjRef, name: &str, what: &str) -> Result<(PropId, &'a PropertyDecl), VmError> {
    let class = vm.space.heap.get(o)?.class;
    let p = vm
        .space
        .prop(class, name)
        .ok_or_else(|| script_error(what, format!("{} has no property {name}", ow_attr::eval::class_path(&vm.space, o))))?;
    let decl = vm
        .space
        .classes
        .decl(p)
        .ok_or_else(|| script_error(what, format!("{name} has no declaration")))?;
    if decl.array_dim != 1 {
        return Err(script_error(
            what,
            format!("{name} must be scalar (array_dim == 1), found {}", decl.array_dim),
        ));
    }
    if vm.defs.is_skipped_or_inherited(&vm.space, o, p) {
        return Err(NotYet::not_read(
            format!("{what}: {}.{name} was skipped during decode", ow_attr::eval::class_path(&vm.space, o)),
            RECORD,
        )
        .into());
    }
    Ok((p, decl))
}

fn opt_prop_scalar<'a>(
    vm: &'a Vm,
    o: ObjRef,
    name: &str,
    what: &str,
) -> Result<Option<(PropId, &'a PropertyDecl)>, VmError> {
    let class = vm.space.heap.get(o)?.class;
    let Some(p) = vm.space.prop(class, name) else {
        return Ok(None);
    };
    let decl = vm
        .space
        .classes
        .decl(p)
        .ok_or_else(|| script_error(what, format!("{name} has no declaration")))?;
    if decl.array_dim != 1 {
        return Err(script_error(
            what,
            format!("{name} must be scalar (array_dim == 1), found {}", decl.array_dim),
        ));
    }
    if vm.defs.is_skipped_or_inherited(&vm.space, o, p) {
        return Err(NotYet::not_read(
            format!("{what}: {}.{name} was skipped during decode", ow_attr::eval::class_path(&vm.space, o)),
            RECORD,
        )
        .into());
    }
    Ok(Some((p, decl)))
}

fn read_bool(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<(PropId, bool), VmError> {
    let (p, decl) = prop_scalar(vm, o, name, what)?;
    if !matches!(decl.kind, PropKind::Bool) {
        return Err(script_error(what, format!("{name} is not declared as a bool")));
    }
    match vm.space.read(o, PropAddr::scalar(p))? {
        Value::Bool(b) => Ok((p, *b)),
        other => Err(script_error(what, format!("{name} holds {}, not a bool", other.kind_name()))),
    }
}

fn read_opt_bool(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<Option<(PropId, bool)>, VmError> {
    let Some((p, decl)) = opt_prop_scalar(vm, o, name, what)? else {
        return Ok(None);
    };
    if !matches!(decl.kind, PropKind::Bool) {
        return Err(script_error(what, format!("{name} is not declared as a bool")));
    }
    match vm.space.read(o, PropAddr::scalar(p))? {
        Value::Bool(b) => Ok(Some((p, *b))),
        other => Err(script_error(what, format!("{name} holds {}, not a bool", other.kind_name()))),
    }
}

fn class_is_a(space: &ow_object::heap::ObjectSpace, class: ClassId, ancestor_path: &str) -> bool {
    let Some(target) = space.classes.by_path(ancestor_path) else {
        return false;
    };
    space.classes.is_child_of(class, target)
}

fn read_byte(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<(PropId, u8), VmError> {
    let (p, decl) = prop_scalar(vm, o, name, what)?;
    if !matches!(decl.kind, PropKind::Byte { .. }) {
        return Err(script_error(what, format!("{name} is not declared as a byte")));
    }
    match vm.space.read(o, PropAddr::scalar(p))? {
        Value::Byte(b) => Ok((p, *b)),
        other => Err(script_error(what, format!("{name} holds {}, not a byte", other.kind_name()))),
    }
}

fn read_int_attr(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<(PropId, i32), VmError> {
    let (p, decl) = prop_scalar(vm, o, name, what)?;
    if !matches!(decl.kind, PropKind::IntAttribute) {
        return Err(script_error(what, format!("{name} is not declared as an int attribute")));
    }
    match vm.space.read(o, PropAddr::scalar(p))? {
        Value::Int(i) => Ok((p, *i)),
        other => Err(script_error(what, format!("{name} holds {}, not an int", other.kind_name()))),
    }
}

fn read_plain_float_finite(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<(PropId, f32), VmError> {
    let (p, decl) = prop_scalar(vm, o, name, what)?;
    if !matches!(decl.kind, PropKind::Float) {
        return Err(script_error(what, format!("{name} is not declared as a float")));
    }
    match vm.space.read(o, PropAddr::scalar(p))? {
        Value::Float(x) if x.is_finite() => Ok((p, *x)),
        Value::Float(x) => Err(script_error(what, format!("{name} is not finite ({x})"))),
        other => Err(script_error(what, format!("{name} holds {}, not a float", other.kind_name()))),
    }
}

fn read_float_attr_finite(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<(PropId, f32), VmError> {
    let (p, decl) = prop_scalar(vm, o, name, what)?;
    if !matches!(decl.kind, PropKind::FloatAttribute) {
        return Err(script_error(what, format!("{name} is not declared as a float attribute")));
    }
    match vm.space.read(o, PropAddr::scalar(p))? {
        Value::Float(x) if x.is_finite() => Ok((p, *x)),
        Value::Float(x) => Err(script_error(what, format!("{name} is not finite ({x})"))),
        other => Err(script_error(what, format!("{name} holds {}, not a float", other.kind_name()))),
    }
}

fn read_opt_float_attr_finite(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<Option<(PropId, f32)>, VmError> {
    let Some((p, decl)) = opt_prop_scalar(vm, o, name, what)? else {
        return Ok(None);
    };
    if !matches!(decl.kind, PropKind::FloatAttribute) {
        return Err(script_error(what, format!("{name} is not declared as a float attribute")));
    }
    match vm.space.read(o, PropAddr::scalar(p))? {
        Value::Float(x) if x.is_finite() => Ok(Some((p, *x))),
        Value::Float(x) => Err(script_error(what, format!("{name} is not finite ({x})"))),
        other => Err(script_error(what, format!("{name} holds {}, not a float", other.kind_name()))),
    }
}

fn read_obj(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<(PropId, Option<ObjRef>), VmError> {
    let (p, decl) = prop_scalar(vm, o, name, what)?;
    if !matches!(decl.kind, PropKind::Object { .. } | PropKind::Interface { .. }) {
        return Err(script_error(what, format!("{name} is not declared as an object reference")));
    }
    match vm.space.read(o, PropAddr::scalar(p))? {
        Value::Object(r) | Value::Interface(r) => Ok((p, *r)),
        Value::None => Ok((p, None)),
        other => Err(script_error(what, format!("{name} holds {}, not an object reference", other.kind_name()))),
    }
}

fn read_opt_obj(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<Option<(PropId, Option<ObjRef>)>, VmError> {
    let Some((p, decl)) = opt_prop_scalar(vm, o, name, what)? else {
        return Ok(None);
    };
    if !matches!(decl.kind, PropKind::Object { .. } | PropKind::Interface { .. }) {
        return Err(script_error(what, format!("{name} is not declared as an object reference")));
    }
    match vm.space.read(o, PropAddr::scalar(p))? {
        Value::Object(r) | Value::Interface(r) => Ok(Some((p, *r))),
        Value::None => Ok(Some((p, None))),
        other => Err(script_error(what, format!("{name} holds {}, not an object reference", other.kind_name()))),
    }
}

fn read_opt_name_non_empty(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<Option<String>, VmError> {
    let Some((p, decl)) = opt_prop_scalar(vm, o, name, what)? else {
        return Ok(None);
    };
    if !matches!(decl.kind, PropKind::Name) {
        return Err(script_error(what, format!("{name} is not declared as a name")));
    }
    match vm.space.read(o, PropAddr::scalar(p))? {
        Value::Name(n) => Ok(non_none_name(&vm.space.names, *n)),
        Value::None => Ok(None),
        other => Err(script_error(what, format!("{name} holds {}, not a name", other.kind_name()))),
    }
}

fn non_none_name(names: &ow_object::names::NameTable, id: NameId) -> Option<String> {
    let s = names.text(id);
    if s.is_empty() || s.eq_ignore_ascii_case("None") {
        None
    } else {
        Some(s.into_owned())
    }
}

fn read_obj_array(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<(PropId, Vec<Option<ObjRef>>), VmError> {
    let (p, decl) = prop_scalar(vm, o, name, what)?;
    if !matches!(
        &decl.kind,
        PropKind::Array(inner) if matches!(**inner, PropKind::Object { .. } | PropKind::Interface { .. })
    ) {
        return Err(script_error(what, format!("{name} is not declared as an array of object references")));
    }
    let val = vm.space.read(o, PropAddr::scalar(p))?;
    let elems = val
        .elements()
        .ok_or_else(|| script_error(what, format!("{name} holds {}, not an array", val.kind_name())))?;
    let mut out = Vec::with_capacity(elems.len());
    for e in elems {
        match e {
            Value::Object(r) | Value::Interface(r) => out.push(*r),
            Value::None => out.push(None),
            other => {
                return Err(script_error(
                    what,
                    format!("{name} element holds {}, not an object reference", other.kind_name()),
                ));
            }
        }
    }
    Ok((p, out))
}

/// Reads `SkillActivationActions` or `SkillDeactivationActions` commands: accepts both the cooked `WillowGame.upk`
/// `array<SkillActionData>` shape (extracting each struct's `ClientConsoleCommand` string) and simplified
/// `array<string>` test fixtures.
fn read_opt_skill_action_commands(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<Vec<String>, VmError> {
    let Some((p, decl)) = opt_prop_scalar(vm, o, name, what)? else {
        return Ok(Vec::new());
    };
    let PropKind::Array(inner) = &decl.kind else {
        return Err(script_error(what, format!("{name} is not declared as an array")));
    };
    let val = vm.space.read(o, PropAddr::scalar(p))?;
    let elems = val
        .elements()
        .ok_or_else(|| script_error(what, format!("{name} holds {}, not an array", val.kind_name())))?;
    match inner.as_ref() {
        PropKind::Str => {
            let mut out = Vec::with_capacity(elems.len());
            for e in elems {
                match e {
                    Value::Str(s) => out.push(s.to_string()),
                    other => {
                        return Err(script_error(
                            what,
                            format!("{name} element holds {}, not a string", other.kind_name()),
                        ));
                    }
                }
            }
            Ok(out)
        }
        PropKind::Struct(_) => {
            let mut out = Vec::with_capacity(elems.len());
            for e in elems {
                let (_, cmd_decl, cmd_val) = struct_field_decl(vm, e, "ClientConsoleCommand", what)?;
                if !matches!(cmd_decl.kind, PropKind::Str) {
                    return Err(script_error(
                        what,
                        format!("{name}.ClientConsoleCommand is not declared as a string"),
                    ));
                }
                match cmd_val {
                    Value::Str(s) => out.push(s.to_string()),
                    other => {
                        return Err(script_error(
                            what,
                            format!("{name}.ClientConsoleCommand holds {}, not a string", other.kind_name()),
                        ));
                    }
                }
            }
            Ok(out)
        }
        _ => Err(script_error(
            what,
            format!("{name} must be an array of SkillActionData structs or strings"),
        )),
    }
}

/// Strictly load-free, unaudited check for a bound `BehaviorKernel` native method.
fn behavior_kernel_fn_bound_load_free(vm: &Vm, method_name: &str) -> Option<FuncId> {
    let bk_class = vm.space.classes.by_path(BK_CLASS)?;
    let Some(Some(f)) = vm.find_loaded_method(bk_class, method_name, None) else {
        return None;
    };
    vm.is_bound_unaudited(f).then_some(f)
}

/// Strictly load-free lookup of a bound `Skill.__OnSkillStateChanged__Delegate` target `(receiver, FuncId)`.
fn resolve_state_change_delegate_load_free(
    vm: &Vm,
    skill: ObjRef,
    what: &str,
) -> Result<Option<(ObjRef, FuncId)>, VmError> {
    let Some((p, decl)) = opt_prop_scalar(vm, skill, ON_SKILL_STATE_CHANGED_DELEGATE, what)? else {
        return Ok(None);
    };
    if !matches!(decl.kind, PropKind::Delegate) {
        return Err(script_error(
            what,
            format!("{ON_SKILL_STATE_CHANGED_DELEGATE} is not declared as a delegate"),
        ));
    }
    match vm.space.read(skill, PropAddr::scalar(p))? {
        Value::Delegate(Some(d)) => {
            let Some(target) = d.object else {
                return Ok(None);
            };
            let fname = vm.space.names.text(d.function).into_owned();
            if fname.is_empty() || fname.eq_ignore_ascii_case("None") {
                return Ok(None);
            }
            ensure_resident(vm, target, what)?;
            let Some(f) = loaded_method_of(vm, target, &fname, what)? else {
                return Err(NotYet::not_read(
                    format!("{what}: OnSkillStateChanged delegate target declares no {fname}"),
                    RECORD,
                )
                .into());
            };
            Ok(Some((target, f)))
        }
        Value::Delegate(None) | Value::None => Ok(None),
        other => Err(script_error(
            what,
            format!("{ON_SKILL_STATE_CHANGED_DELEGATE} holds {}, not a delegate", other.kind_name()),
        )),
    }
}

/// Strictly load-free, read-only lookup of a `WillowGame.SkillEffectManager` associated with `skill` or the world
/// (`skill`'s `outer`, `WorldInfo.Game.GlobalSkillManager`, or `AttrWorld::game_info().GlobalSkillManager`).
/// Propagates `VmError::ServiceBorrowed("Actors")` and real `game_info()` errors instead of swallowing them;
/// only genuine `Missing::LayerAbsent` falls through.
pub(crate) fn find_skill_manager_load_free(vm: &mut Vm, skill: ObjRef, what: &str) -> Result<Option<ObjRef>, VmError> {
    if let Some(outer) = vm.space.heap.get(skill)?.outer
        && class_is_a(&vm.space, vm.space.heap.get(outer)?.class, "WillowGame.SkillEffectManager")
    {
        ensure_resident(vm, outer, what)?;
        return Ok(Some(outer));
    }
    match ow_world::actors::actors_of(vm) {
        Ok(actors) => {
            let wi_opt = {
                let borrowed = actors.try_borrow().map_err(|_| VmError::ServiceBorrowed("Actors"))?;
                borrowed.world_info()
            };
            if let Some(wi) = wi_opt {
                ensure_resident(vm, wi, what)?;
                if let Some((_, Some(game))) = read_opt_obj(vm, wi, "Game", what)? {
                    ensure_resident(vm, game, what)?;
                    if let Some((_, Some(mgr))) = read_opt_obj(vm, game, "GlobalSkillManager", what)? {
                        ensure_resident(vm, mgr, what)?;
                        return Ok(Some(mgr));
                    }
                }
            }
        }
        Err(VmError::NotYet(ref ny)) if matches!(ny.missing, ow_core::notyet::Missing::LayerAbsent(_)) => {}
        Err(e) => return Err(e),
    }
    let game_opt = match EvalCx::new(vm).world.game_info() {
        Ok(opt) => opt,
        Err(AttrError::NotYet(ref ny)) if matches!(ny.missing, ow_core::notyet::Missing::LayerAbsent(_)) => None,
        Err(e) => return Err(VmError::from(e)),
    };
    if let Some(game) = game_opt {
        ensure_resident(vm, game, what)?;
        if let Some((_, Some(mgr))) = read_opt_obj(vm, game, "GlobalSkillManager", what)? {
            ensure_resident(vm, mgr, what)?;
            return Ok(Some(mgr));
        }
    }
    Ok(None)
}

/// Write-free, load-free preflight of `NotifySkillEvent` for a skill lifecycle transition: ensures `Skill.NotifySkillEvent`
/// code is not cold, and when a `SkillEffectManager` is reachable reuses `ow_combat::skill_event::preflight_notify_skill_event`
/// BEFORE any transition state or modifier write occurs (catching non-empty `DeferredSkillActivationList` or matched
/// skill-handler refusals write-free).
fn check_struct_defined_rec(
    vm: &Vm,
    sid: StructId,
    seen: &mut Vec<StructId>,
    what: &str,
) -> Result<(), VmError> {
    if seen.contains(&sid) {
        return Err(script_error(what, format!("cyclic struct layout {sid:?}")));
    }
    let layout = vm
        .space
        .classes
        .struct_layout(sid)
        .ok_or_else(|| script_error(what, format!("struct {sid:?} has no layout")))?;
    seen.push(sid);
    let nested: Vec<StructId> = layout
        .fields()
        .filter_map(|(_, d)| match d.kind {
            PropKind::Struct(inner) => Some(inner),
            _ => None,
        })
        .collect();
    for inner in nested {
        check_struct_defined_rec(vm, inner, seen, what)?;
    }
    seen.pop();
    Ok(())
}

fn safe_zero_value(vm: &Vm, kind: &PropKind, what: &str) -> Result<Value, VmError> {
    if let PropKind::Struct(sid) = kind {
        check_struct_defined_rec(vm, *sid, &mut Vec::new(), what)?;
    }
    Ok(vm.space.classes.zero_value(kind))
}

fn build_notify_skill_event_args(vm: &Vm, f: FuncId, event_id: u8, what: &str) -> Result<Vec<Value>, VmError> {
    let params = vm.function(f).map(|d| d.params.clone()).unwrap_or_default();
    let mut args = Vec::with_capacity(params.len());
    if !params.is_empty() {
        args.push(Value::Byte(event_id));
    }
    for p in params.iter().skip(1) {
        args.push(safe_zero_value(vm, &p.kind, what)?);
    }
    Ok(args)
}

fn preflight_skill_event_transition(
    vm: &mut Vm,
    skill: ObjRef,
    event_id: u8,
    what: &str,
) -> Result<(), VmError> {
    if let Some(f) = loaded_method_of(vm, skill, "NotifySkillEvent", what)? {
        let args = build_notify_skill_event_args(vm, f, event_id, what)?;
        vm.check_call(f, args)?;
        // Match #838 (`bleed_natives.rs`): only run SkillEffectManager broadcast preflight when `f` actually
        // dispatches to the production `SkillEffectManager.NotifySkillEvent` binding, NOT on direct
        // `Skill.NotifySkillEvent` calls (where the transitioning skill itself is in `manager.ActiveSkills`).
        if ow_combat::skill_event::is_production_notify_skill_event(vm, f)?
            && let Some(manager) = find_skill_manager_load_free(vm, skill, what)?
        {
            let (_, inst_opt) = read_obj(vm, skill, "SkillInstigator", what)?;
            if let Some(inst) = inst_opt {
                ensure_resident(vm, inst, what)?;
            }
            let _ = ow_combat::skill_event::preflight_notify_skill_event(
                vm,
                manager,
                event_id,
                inst_opt,
                false,
            )?;
        }
    }
    Ok(())
}

/// Validates `BehaviorProviderDefinition` class ancestry and class-layout definition strictly BEFORE residency checks
/// so a cold wrong-class object refuses as an ancestry error rather than an unloaded-handle refusal (Sol r1 finding 9).
fn validate_provider_before_residency(vm: &Vm, bpd_obj: ObjRef, what: &str) -> Result<(), VmError> {
    let cid = vm.space.heap.get(bpd_obj)?.class;
    let layout = vm
        .space
        .classes
        .get_layout(cid)
        .ok_or_else(|| script_error(what, format!("BehaviorProviderDefinition class {cid:?} has no layout")))?;
    let class_path = layout.path().as_str();
    let is_provider = ow_behavior::provider::PROVIDER_CLASSES
        .iter()
        .any(|p| p.eq_ignore_ascii_case(class_path))
        || class_is_a(&vm.space, cid, "GearboxFramework.BehaviorProviderDefinition");
    if !is_provider {
        return Err(script_error(
            what,
            format!("not a behavior provider: {} ({class_path})", obj_display_name(vm, bpd_obj)),
        ));
    }
    if !layout.is_defined() {
        return Err(NotYet::not_read(
            format!("{what}: BehaviorProviderDefinition class {class_path} is a class stub without defined layout"),
            RECORD,
        )
        .into());
    }
    Ok(())
}

/// Write-free, load-free, script-free preflight of every `Definition.SkillEffectDefinitions` row (matching the full
/// `AddSkillEffect` dry-run: `Core.AttributeModifier` / `AppliedSkillEffect` layouts, init terms, resolved contexts,
/// `SkillEffectUpdateIterval` + `NextContextUpdateTime`, mode-0 modifier add probes when `new_state == Active`, and
/// `SkillEffects` write dry-run). Shared by `preflight_skill_activate_script` (Sol r1 #3, Sol r2 #3) and
/// `skill_activate_inner`.
fn preflight_skill_effect_definitions(
    vm: &mut Vm,
    skill: ObjRef,
    def: ObjRef,
    new_state: SkillState,
    require_declared: bool,
    what: &str,
) -> Result<(Option<ObjRef>, Vec<Value>), VmError> {
    if !require_declared && opt_prop_scalar(vm, def, "SkillEffectDefinitions", what)?.is_none() {
        return Ok((None, Vec::new()));
    }
    let (_, _, effect_defs) = read_struct_array(vm, def, "SkillEffectDefinitions", what)?;
    if !require_declared && effect_defs.is_empty() {
        return Ok((None, effect_defs));
    }
    let _ = read_int_attr(vm, skill, "Grade", what)?;
    let effect_instigator = get_effect_instigator(vm, skill)?;
    if let Some(inst) = effect_instigator {
        ensure_resident(vm, inst, what)?;
    }
    if effect_defs.is_empty() {
        return Ok((effect_instigator, effect_defs));
    }
    let (effects_prop, applied_sid, mut probe_rows) = read_struct_array(vm, skill, "SkillEffects", what)?;
    let (template, template_indices) = preflight_add_skill_effect_layouts(vm, applied_sid, what)?;
    for ed in &effect_defs {
        let p = parse_effect_data(vm, ed, what)?;
        preflight_effect_value_load_free(vm, &p.effect, effect_instigator, what)?;
        let ctxs = gather_and_resolve_contexts(vm, skill, effect_instigator, &p, what)?;
        if ctxs.is_some() {
            let _ = preflight_next_context_update_time(vm, skill, def, what)?;
        }
        if new_state == SkillState::Active
            && let (Some(attr), Some(resolved)) = (p.effect.attribute, &ctxs)
        {
            for &ctx in resolved {
                preflight_modifier_attr_op(vm, attr, ctx, ProbeOp::Add, what)?;
            }
        }
        let mut probe_entry = template.clone();
        if let Some(sv) = probe_entry.struct_mut() {
            sv.fields[template_indices.effect_data_idx] = ed.clone();
            sv.fields[template_indices.modifier_idx] = Value::Object(None);
            sv.fields[template_indices.contexts_idx] = Value::array(
                ctxs.as_deref()
                    .unwrap_or(&[])
                    .iter()
                    .map(|&o| Value::Object(Some(o)))
                    .collect(),
            );
        }
        probe_rows.push(probe_entry);
    }
    check_write(vm, skill, effects_prop, &Value::array(probe_rows), what)?;
    Ok((effect_instigator, effect_defs))
}

/// Write-free, load-free Off preflight for `WillowGame.Skill.Activate` script entry point (wired via `wrap_script`).
/// Returns `Ok(Some(state))` when `CalculateStateBasedOnConstraints(true)` was evaluated so `wrap_skill_activate`
/// can stash the single answer for the script body without evaluating constraints twice (Sol r1 finding 2).
fn preflight_skill_activate_script(vm: &mut Vm, skill: ObjRef, what: &str) -> Result<Option<SkillState>, VmError> {
    ensure_resident(vm, skill, what)?;
    let (_, def_opt) = read_obj(vm, skill, "Definition", what)?;
    let Some(def) = def_opt else {
        return Ok(None);
    };
    ensure_resident(vm, def, what)?;

    // Keep the script's constraint early return (`false`) authoritative BEFORE rejecting presentation,
    // BehaviorKernel/provider, SkillEffectDefinitions, or NotifySkillEvent work.
    let target_state = calculate_state_based_on_constraints(vm, skill, true)?;
    if target_state == SkillState::Deactivated {
        return Ok(Some(target_state));
    }

    let (_, inst_opt) = read_obj(vm, skill, "SkillInstigator", what)?;
    let is_wpc = match inst_opt {
        Some(inst) => class_is_a(&vm.space, vm.space.heap.get(inst)?.class, "WillowGame.WillowPlayerController"),
        None => false,
    };

    // Strict BehaviorProviderDefinition ancestry-before-residency check & provider preflight BEFORE
    // RegisterBehaviorConsumer can run, preventing a leaked consumer handle (hub ruling 2026-12-04-24; Sol r1 #9).
    let bpd = read_opt_obj(vm, def, "BehaviorProviderDefinition", what)?.and_then(|(_, o)| o);
    let bk_register = behavior_kernel_fn_bound_load_free(vm, BK_REGISTER);
    let bk_init = behavior_kernel_fn_bound_load_free(vm, BK_INIT_PROVIDER);
    let bk_begin = behavior_kernel_fn_bound_load_free(vm, BK_BEGIN_NONDET);
    if let Some(bpd_obj) = bpd {
        validate_provider_before_residency(vm, bpd_obj, what)?;
        ensure_resident(vm, bpd_obj, what)?;
        if bk_init.is_none() {
            return Err(NotYet::layer_absent(
                "Skill.Activate: BehaviorKernel.IntializeBehaviorProviderForConsumer for BehaviorProviderDefinition",
                "BehaviorKernel",
                RECORD,
            )
            .into());
        }
    }
    if let Some(reg_fn) = bk_register {
        vm.check_call(reg_fn, vec![Value::Object(Some(skill))])?;
        let consumer_handle_prop = opt_prop_scalar(vm, skill, "ConsumerHandle", what)?.map(|(hp, _)| hp);
        let handle_kind = vm
            .function(reg_fn)
            .and_then(|d| d.result.as_ref().map(|r| r.kind.clone()))
            .or_else(|| {
                consumer_handle_prop
                    .and_then(|hp| vm.space.classes.decl(hp).map(|d| d.kind.clone()))
            });
        let zero_handle = match handle_kind {
            Some(ref k) => safe_zero_value(vm, k, what)?,
            None => Value::None,
        };
        if let Some(hp) = consumer_handle_prop {
            check_write(vm, skill, hp, &zero_handle, what)?;
        }
        if let Some(init_fn) = bk_init
            && bpd.is_some()
        {
            vm.check_call(init_fn, vec![zero_handle.clone(), Value::Object(bpd)])?;
        }
        if let Some(begin_fn) = bk_begin {
            vm.check_call(begin_fn, vec![zero_handle])?;
        }
    }
    if ow_behavior::kernel::natives::kernel_present(vm) && (bk_register.is_some() || bpd.is_some()) {
        ow_behavior::kernel::natives::preflight_register_and_init_provider(vm, skill, bpd)?;
    }

    // Preflight SkillEffectDefinitions BEFORE RegisterBehaviorConsumer or BuildSkillEffects runs (Sol r1 finding 3).
    let _ = preflight_skill_effect_definitions(vm, skill, def, target_state, false, what)?;

    // Headless presentation preflight BEFORE script mutates SkillState, ActivatedTime, or modifiers.
    let activation_actions = read_opt_skill_action_commands(vm, def, "SkillActivationActions", what)?;
    if is_wpc && !activation_actions.is_empty() && !headless_presentation(vm) {
        return Err(NotYet::not_ported(
            "Skill.Activate: PlayerController.ClientConsoleCommand for SkillActivationActions (enable HeadlessPresentation in Off)",
            RECORD,
        )
        .into());
    }
    let vision_effect = read_opt_obj(vm, def, "SkillVisionModeCoordinatedEffect", what)?.and_then(|(_, o)| o);
    if vision_effect.is_some() && !headless_presentation(vm) {
        return Err(NotYet::not_ported(
            "Skill.Activate: Skill.AddVisionModeForPawns for SkillVisionModeCoordinatedEffect (enable HeadlessPresentation in Off)",
            RECORD,
        )
        .into());
    }

    preflight_skill_event_transition(vm, skill, SKILL_EVENT_ACTIVATED, what)?;
    Ok(Some(target_state))
}

/// Write-free, load-free Off preflight for `WillowGame.Skill.Deactivate` (shared by `wrap_script`, `Refresh`, and
/// `skill_deactivate_inner`).
fn preflight_skill_deactivate_checks(vm: &mut Vm, skill: ObjRef, what: &str) -> Result<(), VmError> {
    ensure_resident(vm, skill, what)?;
    if read_skill_state(vm, skill, what)? == SkillState::Deactivated {
        return Ok(());
    }
    let (state_prop, _) = read_byte(vm, skill, "SkillState", what)?;
    let (_, def_opt) = read_obj(vm, skill, "Definition", what)?;
    let (_, inst_opt) = read_obj(vm, skill, "SkillInstigator", what)?;
    let (effects_prop, _, _) = read_struct_array(vm, skill, "SkillEffects", what)?;

    let is_wpc = match inst_opt {
        Some(inst) => class_is_a(&vm.space, vm.space.heap.get(inst)?.class, "WillowGame.WillowPlayerController"),
        None => false,
    };

    let (deactivation_actions, archetype, vision_effect) = match def_opt {
        Some(def) => {
            ensure_resident(vm, def, what)?;
            (
                read_opt_skill_action_commands(vm, def, "SkillDeactivationActions", what)?,
                read_opt_obj(vm, def, "ActionSkillArchetype", what)?.and_then(|(_, o)| o),
                read_opt_obj(vm, def, "SkillVisionModeCoordinatedEffect", what)?.and_then(|(_, o)| o),
            )
        }
        None => (Vec::new(), None, None),
    };

    if is_wpc && !deactivation_actions.is_empty() && !headless_presentation(vm) {
        return Err(NotYet::not_ported(
            "Skill.Deactivate: PlayerController.ClientConsoleCommand for SkillDeactivationActions (enable HeadlessPresentation in Off)",
            RECORD,
        )
        .into());
    }
    if vision_effect.is_some() && !headless_presentation(vm) {
        return Err(NotYet::not_ported(
            "Skill.Deactivate: Skill.RemoveVisionModeFromPawns for SkillVisionModeCoordinatedEffect (enable HeadlessPresentation in Off)",
            RECORD,
        )
        .into());
    }

    let inst_pawn = resolve_instigator_pawn(vm, inst_opt, what)?;
    if archetype.is_some() && let Some(pawn) = inst_pawn {
        let Some(_) = loaded_method_of(vm, pawn, "ActionSkillEnded", what)? else {
            return Err(NotYet::not_read(
                "Skill.Deactivate: WillowPawn.ActionSkillEnded is not declared on instigator pawn",
                RECORD,
            )
            .into());
        };
    }

    preflight_skill_event_transition(vm, skill, SKILL_EVENT_DEACTIVATED, what)?;
    let _ = plan_adjust_modifiers(vm, skill, AdjustModifierMode::RemoveModifier, what)?;
    check_write(vm, skill, effects_prop, &Value::array(Vec::new()), what)?;
    check_write(vm, skill, state_prop, &Value::Byte(SkillState::Deactivated.byte()), what)?;
    Ok(())
}

/// Write-free, load-free Off preflight for `WillowGame.Skill.Pause` (shared by `wrap_script`, `Refresh`, and
/// `skill_pause_inner`).
fn preflight_skill_pause_checks(vm: &mut Vm, skill: ObjRef, what: &str) -> Result<(), VmError> {
    ensure_resident(vm, skill, what)?;
    if read_skill_state(vm, skill, what)? != SkillState::Active {
        return Ok(());
    }
    let (state_prop, _) = read_byte(vm, skill, "SkillState", what)?;
    let (force_prop, _) = read_bool(vm, skill, "bForceRefreshModifiersNextTick", what)?;
    preflight_skill_event_transition(vm, skill, SKILL_EVENT_PAUSED, what)?;
    let _ = plan_adjust_modifiers(vm, skill, AdjustModifierMode::RemoveModifier, what)?;
    check_write(vm, skill, state_prop, &Value::Byte(SkillState::Paused.byte()), what)?;
    check_write(vm, skill, force_prop, &Value::Bool(true), what)?;
    Ok(())
}

/// Write-free, load-free Off preflight for `WillowGame.Skill.Resume` (shared by `wrap_script`, `Refresh`, and
/// `skill_resume_inner`).
fn preflight_skill_resume_checks(vm: &mut Vm, skill: ObjRef, what: &str) -> Result<(), VmError> {
    ensure_resident(vm, skill, what)?;
    if read_skill_state(vm, skill, what)? != SkillState::Paused {
        return Ok(());
    }
    let (state_prop, _) = read_byte(vm, skill, "SkillState", what)?;
    let (force_prop, _) = read_bool(vm, skill, "bForceRefreshModifiersNextTick", what)?;
    preflight_skill_event_transition(vm, skill, SKILL_EVENT_RESUMED, what)?;
    let _ = plan_adjust_modifiers(vm, skill, AdjustModifierMode::AddModifier, what)?;
    check_write(vm, skill, state_prop, &Value::Byte(SkillState::Active.byte()), what)?;
    check_write(vm, skill, force_prop, &Value::Bool(true), what)?;
    Ok(())
}

fn wrap_skill_activate(
    vm: &mut Vm,
    this: Option<ObjRef>,
    body: &mut ScriptBody<'_>,
) -> Result<CallResult, VmError> {
    let skill = this.ok_or_else(|| script_error(SKILL_ACTIVATE, "missing Skill receiver"))?;
    with_partial_writes(vm, |vm| {
        let cached = preflight_skill_activate_script(vm, skill, SKILL_ACTIVATE)?;
        let saved_len = match cached {
            Some(state) => Some(push_cached_activate_constraint(vm, skill, true, state)?),
            None => None,
        };
        let res = body(vm);
        if let Some(len) = saved_len {
            drop_cached_activate_constraint(vm, len);
        }
        res
    })
}

fn wrap_skill_deactivate(
    vm: &mut Vm,
    this: Option<ObjRef>,
    body: &mut ScriptBody<'_>,
) -> Result<CallResult, VmError> {
    let skill = this.ok_or_else(|| script_error(SKILL_DEACTIVATE, "missing Skill receiver"))?;
    preflight_skill_deactivate_checks(vm, skill, SKILL_DEACTIVATE)?;
    with_partial_writes(vm, |vm| body(vm))
}

fn wrap_skill_pause(
    vm: &mut Vm,
    this: Option<ObjRef>,
    body: &mut ScriptBody<'_>,
) -> Result<CallResult, VmError> {
    let skill = this.ok_or_else(|| script_error(SKILL_PAUSE, "missing Skill receiver"))?;
    preflight_skill_pause_checks(vm, skill, SKILL_PAUSE)?;
    with_partial_writes(vm, |vm| body(vm))
}

fn wrap_skill_resume(
    vm: &mut Vm,
    this: Option<ObjRef>,
    body: &mut ScriptBody<'_>,
) -> Result<CallResult, VmError> {
    let skill = this.ok_or_else(|| script_error(SKILL_RESUME, "missing Skill receiver"))?;
    preflight_skill_resume_checks(vm, skill, SKILL_RESUME)?;
    with_partial_writes(vm, |vm| body(vm))
}

fn read_struct_array(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<(PropId, StructId, Vec<Value>), VmError> {
    let (p, decl) = prop_scalar(vm, o, name, what)?;
    let PropKind::Array(inner) = &decl.kind else {
        return Err(script_error(what, format!("{name} is not declared as an array of structs")));
    };
    let PropKind::Struct(sid) = **inner else {
        return Err(script_error(what, format!("{name} is not declared as an array of structs")));
    };
    let val = vm.space.read(o, PropAddr::scalar(p))?;
    let elems = val
        .elements()
        .ok_or_else(|| script_error(what, format!("{name} holds {}, not an array", val.kind_name())))?;
    Ok((p, sid, elems.to_vec()))
}

fn check_write(vm: &Vm, o: ObjRef, p: PropId, v: &Value, what: &str) -> Result<(), VmError> {
    vm.space
        .heap
        .check_write_in(&vm.space.classes, o, PropAddr::scalar(p), &[], v)
        .map_err(|e| script_error(what, format!("write check failed: {e}")))
}

fn write_attr_or_scalar(vm: &mut Vm, o: ObjRef, p: PropId, rhs: Value, what: &str) -> Result<(), VmError> {
    if let Some(companions) = vm.space.classes.decl(p).and_then(|d| d.attr) {
        ow_attr::registry::let_base(&mut vm.space, o, companions, rhs, CombineForm::Vm5F)
            .map_err(|e| script_error(what, format!("attribute base write failed: {e}")))?;
    } else {
        vm.space.write(o, PropAddr::scalar(p), rhs)?;
    }
    Ok(())
}

fn check_write_attr_or_scalar(vm: &Vm, o: ObjRef, p: PropId, rhs: &Value, what: &str) -> Result<(), VmError> {
    if let Some(companions) = vm.space.classes.decl(p).and_then(|d| d.attr) {
        check_write(vm, o, companions.base, rhs, what)
    } else {
        check_write(vm, o, p, rhs, what)
    }
}

fn world_time_finite(vm: &Vm, what: &str) -> Result<f32, VmError> {
    let actors = ow_world::actors::actors_of(vm)?;
    let wi = actors
        .try_borrow()
        .map_err(|_| VmError::ServiceBorrowed("ow_world::actors::Actors"))?
        .world_info();
    let Some(w) = wi else {
        return Err(NotYet::layer_absent(
            format!("{what}: WorldInfo.TimeSeconds"),
            "a level with a WorldInfo",
            RECORD,
        )
        .into());
    };
    ensure_resident(vm, w, what)?;
    Ok(read_plain_float_finite(vm, w, "TimeSeconds", what)?.1)
}

fn headless_presentation(vm: &Vm) -> bool {
    vm.parity == ParityMode::Off && vm.service::<HeadlessPresentation>().is_some()
}

fn arg_opt_obj(c: &NativeCall<'_>, idx: usize, what: &str) -> Result<Option<ObjRef>, VmError> {
    if !c.has(idx) {
        return Ok(None);
    }
    match c.arg(idx)? {
        Value::Object(o) | Value::Interface(o) => Ok(*o),
        Value::None => Ok(None),
        other => Err(script_error(
            what,
            format!("argument {idx}: expected an object reference, found {}", other.kind_name()),
        )),
    }
}

fn arg_opt_bool(c: &NativeCall<'_>, idx: usize, what: &str) -> Result<bool, VmError> {
    if !c.has(idx) {
        return Ok(false);
    }
    match c.arg(idx)? {
        Value::Bool(b) => Ok(*b),
        Value::None => Ok(false),
        other => Err(script_error(
            what,
            format!("argument {idx}: expected a bool, found {}", other.kind_name()),
        )),
    }
}

fn struct_field_decl<'a>(
    vm: &'a Vm,
    v: &'a Value,
    name: &str,
    what: &str,
) -> Result<(usize, &'a PropertyDecl, &'a Value), VmError> {
    let s = v
        .as_struct()
        .ok_or_else(|| script_error(what, format!("expected a struct holding {name}, found {}", v.kind_name())))?;
    let layout = vm
        .space
        .classes
        .struct_layout(s.ty)
        .ok_or_else(|| script_error(what, "struct has no layout"))?;
    let (idx, decl) = vm
        .space
        .names
        .find(name)
        .and_then(|nid| layout.field(nid))
        .ok_or_else(|| script_error(what, format!("struct {} has no field {name}", layout.path().as_str())))?;
    if decl.array_dim != 1 {
        return Err(script_error(
            what,
            format!("struct field {name} must be scalar (array_dim == 1), found {}", decl.array_dim),
        ));
    }
    let idx = idx as usize;
    let fv = s
        .fields
        .get(idx)
        .ok_or_else(|| script_error(what, format!("struct field {name} index out of bounds")))?;
    Ok((idx, decl, fv))
}

fn struct_opt_field_decl<'a>(
    vm: &'a Vm,
    v: &'a Value,
    name: &str,
    what: &str,
) -> Result<Option<(usize, &'a PropertyDecl, &'a Value)>, VmError> {
    let s = v
        .as_struct()
        .ok_or_else(|| script_error(what, format!("expected a struct, found {}", v.kind_name())))?;
    let layout = vm
        .space
        .classes
        .struct_layout(s.ty)
        .ok_or_else(|| script_error(what, "struct has no layout"))?;
    let Some((idx, decl)) = vm.space.names.find(name).and_then(|nid| layout.field(nid)) else {
        return Ok(None);
    };
    if decl.array_dim != 1 {
        return Err(script_error(
            what,
            format!("struct field {name} must be scalar (array_dim == 1), found {}", decl.array_dim),
        ));
    }
    let idx = idx as usize;
    let fv = s
        .fields
        .get(idx)
        .ok_or_else(|| script_error(what, format!("struct field {name} index out of bounds")))?;
    Ok(Some((idx, decl, fv)))
}

fn parse_skill_state_field(vm: &Vm, decl: &PropertyDecl, v: &Value, name: &str, what: &str) -> Result<SkillState, VmError> {
    if !matches!(decl.kind, PropKind::Byte { .. } | PropKind::ByteAttribute { .. }) {
        return Err(script_error(what, format!("{name} is not declared as a byte")));
    }
    let b = match v {
        Value::Byte(b) => *b,
        other => return Err(script_error(what, format!("{name} holds {}, not a byte", other.kind_name()))),
    };
    if matches!(decl.kind, PropKind::Byte { enum_: Some(_) } | PropKind::ByteAttribute { enum_: Some(_) }) {
        let ename = enum_value_name(&vm.space, name, &decl.kind, v)?;
        SkillState::from_name(&ename).ok_or_else(|| script_error(what, format!("{name}: unknown ESkillState {ename}")))
    } else {
        super::skill_state_of_byte(b).ok_or_else(|| script_error(what, format!("{name}: byte {b} outside ESkillState")))
    }
}

fn parse_duration_type(vm: &Vm, o: ObjRef, what: &str) -> Result<DurationType, VmError> {
    let (p, b) = read_byte(vm, o, "DurationType", what)?;
    let decl = vm
        .space
        .classes
        .decl(p)
        .ok_or_else(|| script_error(what, "DurationType has no declaration"))?;
    if matches!(decl.kind, PropKind::Byte { enum_: Some(_) } | PropKind::ByteAttribute { enum_: Some(_) }) {
        let ename = enum_value_name(&vm.space, "DurationType", &decl.kind, &Value::Byte(b))?;
        DurationType::from_name(&ename)
            .ok_or_else(|| script_error(what, format!("DurationType: unknown value {ename}")))
    } else {
        match b {
            0 => Ok(DurationType::Infinite),
            1 => Ok(DurationType::Timed),
            _ => Err(script_error(what, format!("DurationType byte {b} outside EEffectDurationType"))),
        }
    }
}

fn parse_skill_type(vm: &Vm, o: ObjRef, what: &str) -> Result<SkillType, VmError> {
    let (p, b) = read_byte(vm, o, "SkillType", what)?;
    let decl = vm
        .space
        .classes
        .decl(p)
        .ok_or_else(|| script_error(what, "SkillType has no declaration"))?;
    if matches!(decl.kind, PropKind::Byte { enum_: Some(_) } | PropKind::ByteAttribute { enum_: Some(_) }) {
        let ename = enum_value_name(&vm.space, "SkillType", &decl.kind, &Value::Byte(b))?;
        SkillType::from_name(&ename).ok_or_else(|| script_error(what, format!("SkillType: unknown value {ename}")))
    } else {
        match b {
            0 => Ok(SkillType::Passive),
            1 => Ok(SkillType::Action),
            2 => Ok(SkillType::ActionAugment),
            3 => Ok(SkillType::Kill),
            4 => Ok(SkillType::Proficiency),
            _ => Err(script_error(what, format!("SkillType byte {b} outside ESkillType"))),
        }
    }
}

fn parse_modifier_type_field(vm: &Vm, decl: &PropertyDecl, v: &Value, what: &str) -> Result<ModifierType, VmError> {
    if !matches!(decl.kind, PropKind::Byte { .. } | PropKind::ByteAttribute { .. }) {
        return Err(script_error(what, "ModifierType is not declared as a byte"));
    }
    let b = match v {
        Value::Byte(b) => *b,
        other => return Err(script_error(what, format!("ModifierType holds {}, not a byte", other.kind_name()))),
    };
    if matches!(decl.kind, PropKind::Byte { enum_: Some(_) } | PropKind::ByteAttribute { enum_: Some(_) }) {
        let ename = enum_value_name(&vm.space, "ModifierType", &decl.kind, v)?;
        modifier_type_from_name(&ename)
            .ok_or_else(|| script_error(what, format!("ModifierType: unknown value {ename}")))
    } else {
        match b {
            0 => Ok(ModifierType::Scale),
            1 => Ok(ModifierType::PreAdd),
            2 => Ok(ModifierType::PostAdd),
            _ => Err(script_error(what, format!("ModifierType byte {b} outside EModifierType"))),
        }
    }
}

fn parse_effect_target_field(vm: &Vm, decl: &PropertyDecl, v: &Value, what: &str) -> Result<EffectTarget, VmError> {
    if !matches!(decl.kind, PropKind::Byte { .. } | PropKind::ByteAttribute { .. }) {
        return Err(script_error(what, "EffectTarget is not declared as a byte"));
    }
    let b = match v {
        Value::Byte(b) => *b,
        other => return Err(script_error(what, format!("EffectTarget holds {}, not a byte", other.kind_name()))),
    };
    if matches!(decl.kind, PropKind::Byte { enum_: Some(_) } | PropKind::ByteAttribute { enum_: Some(_) }) {
        let ename = enum_value_name(&vm.space, "EffectTarget", &decl.kind, v)?;
        EffectTarget::from_name(&ename)
            .ok_or_else(|| script_error(what, format!("EffectTarget: unknown value {ename}")))
    } else {
        match b {
            0 => Ok(EffectTarget::None),
            1 => Ok(EffectTarget::Self_),
            2 => Ok(EffectTarget::Allies),
            3 => Ok(EffectTarget::Enemies),
            4 => Ok(EffectTarget::All),
            5 => Ok(EffectTarget::Pets),
            _ => Err(script_error(what, format!("EffectTarget byte {b} outside EEffectTarget"))),
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// §3: CompoundExpressionEvaluator.Evaluate & Skill.CalculateStateBasedOnConstraints
// ---------------------------------------------------------------------------------------------------------------

fn with_require_resident_evaluators<T>(
    vm: &mut Vm,
    f: impl FnOnce(&mut Vm) -> Result<T, VmError>,
) -> Result<T, VmError> {
    use ow_inventory::equip::particle_effect::RequireResidentEvaluators;
    let guard = match vm.service::<RequireResidentEvaluators>() {
        Some(g) => g,
        None => vm.add_service(RequireResidentEvaluators::default())?,
    };
    let prev = {
        let g = guard
            .try_borrow()
            .map_err(|_| VmError::ServiceBorrowed("RequireResidentEvaluators"))?;
        let prev = g.0.get();
        g.0.set(prev + 1);
        prev
    };
    struct Restore(std::rc::Rc<std::cell::RefCell<RequireResidentEvaluators>>, usize);
    impl Drop for Restore {
        fn drop(&mut self) {
            if let Ok(g) = self.0.try_borrow() {
                g.0.set(self.1);
            }
        }
    }
    let _restore = Restore(guard, prev);
    f(vm)
}

fn call_evaluator_resident(
    vm: &mut Vm,
    evaluator: ObjRef,
    context: Option<ObjRef>,
    what: &'static str,
) -> Result<bool, VmError> {
    ensure_resident(vm, evaluator, what)?;
    with_require_resident_evaluators(vm, |vm| {
        ow_attr::eval::no_rng_read_only_load_free(what, || {
            call_bool_loaded(vm, evaluator, "Evaluate", vec![Value::Object(context)], what)
        })
    })
}

/// `CompoundExpressionEvaluator.Evaluate(Object Context)` in `ParityMode::Off` (§3.1, UNVERIFIED):
/// delegates to the canonical shared Off implementation [`ow_combat::death::evaluate_compound_expression_off`].
pub fn evaluate_compound_expression(
    vm: &mut Vm,
    evaluator: ObjRef,
    context: Option<ObjRef>,
) -> Result<bool, VmError> {
    ow_combat::death::evaluate_compound_expression_off(vm, evaluator, context)
}

/// Reads a boolean field from a single `SkillConstraintData` struct row.
fn read_constraint_bool(vm: &Vm, row: &Value, fname: &str, what: &str) -> Result<bool, VmError> {
    let (_, d, fv) = struct_field_decl(vm, row, fname, what)?;
    if !matches!(d.kind, PropKind::Bool) {
        return Err(script_error(what, format!("{fname} is not declared as a bool")));
    }
    match fv {
        Value::Bool(b) => Ok(*b),
        other => Err(script_error(what, format!("{fname} holds {}, not a bool", other.kind_name()))),
    }
}

/// `Skill.CalculateStateBasedOnConstraints(bool bActivation)` in `ParityMode::Off` (§3, UNVERIFIED):
/// starts at `Active`; returns `Active` immediately when `Definition` is None or `SkillConstraints` is empty (before
/// reading `SkillState` or `SkillInstigator`); evaluates applicable rows one at a time, checking phase flags first,
/// handling missing `SkillInstigator` before dereferencing `EvaluatorDefinitions` entries, recording `OnFailure`, and
/// short-circuiting immediately on `Deactivated` without parsing later unreachable rows.
pub fn calculate_state_based_on_constraints(
    vm: &mut Vm,
    skill: ObjRef,
    activation: bool,
) -> Result<SkillState, VmError> {
    with_partial_writes(vm, |vm| calculate_state_based_on_constraints_inner(vm, skill, activation))
}

fn calculate_state_based_on_constraints_inner(
    vm: &mut Vm,
    skill: ObjRef,
    activation: bool,
) -> Result<SkillState, VmError> {
    const WHAT: &str = "WillowGame.Skill.CalculateStateBasedOnConstraints";
    ensure_resident(vm, skill, WHAT)?;
    let (_, def_opt) = read_obj(vm, skill, "Definition", WHAT)?;
    let Some(def) = def_opt else {
        return Ok(SkillState::Active);
    };
    ensure_resident(vm, def, WHAT)?;
    let (_, _, rows) = read_struct_array(vm, def, "SkillConstraints", WHAT)?;
    if rows.is_empty() {
        return Ok(SkillState::Active);
    }

    let current = read_skill_state(vm, skill, WHAT)?;
    let (_, instigator) = read_obj(vm, skill, "SkillInstigator", WHAT)?;

    let mut candidate = SkillState::Active;
    for row in &rows {
        let while_active = read_constraint_bool(vm, row, "bApplyConstraintWhileActive", WHAT)?;
        let on_activation = read_constraint_bool(vm, row, "bApplyConstraintOnActivatation", WHAT)?;
        let while_paused = read_constraint_bool(vm, row, "bApplyConstraintWhilePaused", WHAT)?;
        let applies = (while_active && current == SkillState::Active)
            || (on_activation && activation)
            || (while_paused && current == SkillState::Paused);
        if !applies {
            continue;
        }

        let (_, ev_decl, ev_val) = struct_field_decl(vm, row, "Evaluator", WHAT)?;
        if !matches!(ev_decl.kind, PropKind::Object { .. } | PropKind::Interface { .. }) {
            return Err(script_error(WHAT, "SkillConstraintData.Evaluator is not an object reference"));
        }
        let evaluator = match ev_val {
            Value::Object(o) | Value::Interface(o) => *o,
            Value::None => None,
            other => {
                return Err(script_error(
                    WHAT,
                    format!("SkillConstraintData.Evaluator holds {}, not an object", other.kind_name()),
                ));
            }
        };

        let mut passed = true;
        if let Some(ev) = evaluator
            && !call_evaluator_resident(vm, ev, instigator, WHAT)?
        {
            passed = false;
        }

        if passed {
            let (_, defs_decl, defs_val) = struct_field_decl(vm, row, "EvaluatorDefinitions", WHAT)?;
            if !matches!(
                &defs_decl.kind,
                PropKind::Array(inner) if matches!(**inner, PropKind::Object { .. } | PropKind::Interface { .. })
            ) {
                return Err(script_error(
                    WHAT,
                    "SkillConstraintData.EvaluatorDefinitions is not an array of object references",
                ));
            }
            let defs_elems = defs_val
                .elements()
                .ok_or_else(|| script_error(WHAT, "EvaluatorDefinitions is not an array"))?
                .to_vec();
            for d in &defs_elems {
                let def_opt = match d {
                    Value::Object(o) | Value::Interface(o) => *o,
                    Value::None => None,
                    other => {
                        return Err(script_error(
                            WHAT,
                            format!("EvaluatorDefinitions entry holds {}, not an object", other.kind_name()),
                        ));
                    }
                };
                let Some(def_entry) = def_opt else {
                    continue;
                };
                let Some(inst) = instigator else {
                    passed = false;
                    break;
                };
                ensure_resident(vm, def_entry, WHAT)?;
                let (_, inner_ev) = read_obj(vm, def_entry, "Evaluator", WHAT)?;
                let Some(ev) = inner_ev else {
                    passed = false;
                    break;
                };
                if !call_evaluator_resident(vm, ev, Some(inst), WHAT)? {
                    passed = false;
                    break;
                }
            }
        }

        if !passed {
            let (_, fail_decl, fail_val) = struct_field_decl(vm, row, "OnFailure", WHAT)?;
            let on_failure = parse_skill_state_field(vm, fail_decl, fail_val, "OnFailure", WHAT)?;
            candidate = on_failure;
            if on_failure == SkillState::Deactivated {
                break;
            }
        }
    }
    Ok(candidate)
}

/// Off native dispatcher invoked by `action_skill::Pack` for `Skill.CalculateStateBasedOnConstraints`.
pub(crate) fn calculate_state_off(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowGame.Skill.CalculateStateBasedOnConstraints";
    let me = this(c, WHAT)?;
    let activation = arg_opt_bool(c, 0, WHAT)?;
    if let Some(cached) = take_cached_activate_constraint(c.vm, me, activation)? {
        return Ok(Value::Byte(cached.byte()));
    }
    Ok(Value::Byte(calculate_state_based_on_constraints(c.vm, me, activation)?.byte()))
}

// ---------------------------------------------------------------------------------------------------------------
// §2: SkillEffectData / AppliedSkillEffect parsing, context resolution, AddSkillEffect, AdjustModifiers, Refresh
// ---------------------------------------------------------------------------------------------------------------

struct ParsedEffectData {
    effect: SkillEffect,
    target_criteria: u8,
    target_instance_data_name: Option<String>,
}

fn parse_effect_data(vm: &Vm, v: &Value, what: &str) -> Result<ParsedEffectData, VmError> {
    let (_, attr_decl, attr_val) = struct_field_decl(vm, v, "AttributeToModify", what)?;
    if !matches!(attr_decl.kind, PropKind::Object { .. } | PropKind::Interface { .. }) {
        return Err(script_error(what, "SkillEffectData.AttributeToModify is not an object reference"));
    }
    let attribute = match attr_val {
        Value::Object(o) | Value::Interface(o) => *o,
        Value::None => None,
        other => {
            return Err(script_error(
                what,
                format!("AttributeToModify holds {}, not an object", other.kind_name()),
            ));
        }
    };

    let (_, mt_decl, mt_val) = struct_field_decl(vm, v, "ModifierType", what)?;
    let modifier_type = parse_modifier_type_field(vm, mt_decl, mt_val, what)?;

    let (_, et_decl, et_val) = struct_field_decl(vm, v, "EffectTarget", what)?;
    let target = parse_effect_target_field(vm, et_decl, et_val, what)?;

    let (_, inc_decl, inc_val) = struct_field_decl(vm, v, "bIncludeSelfAsTarget", what)?;
    if !matches!(inc_decl.kind, PropKind::Bool) {
        return Err(script_error(what, "bIncludeSelfAsTarget is not declared as a bool"));
    }
    let include_self = match inc_val {
        Value::Bool(b) => *b,
        other => return Err(script_error(what, format!("bIncludeSelfAsTarget holds {}, not a bool", other.kind_name()))),
    };

    let target_criteria = match struct_opt_field_decl(vm, v, "TargetCriteria", what)? {
        Some((_, d, fv)) => {
            if !matches!(d.kind, PropKind::Byte { .. } | PropKind::ByteAttribute { .. }) {
                return Err(script_error(what, "TargetCriteria is not declared as a byte"));
            }
            match fv {
                Value::Byte(b) => *b,
                other => return Err(script_error(what, format!("TargetCriteria holds {}, not a byte", other.kind_name()))),
            }
        }
        None => 0,
    };

    let target_instance_data_name = match struct_opt_field_decl(vm, v, "TargetInstanceDataName", what)? {
        Some((_, d, fv)) => {
            if !matches!(d.kind, PropKind::Name) {
                return Err(script_error(what, "TargetInstanceDataName is not declared as a name"));
            }
            match fv {
                Value::Name(n) => non_none_name(&vm.space.names, *n),
                Value::None => None,
                other => {
                    return Err(script_error(
                        what,
                        format!("TargetInstanceDataName holds {}, not a name", other.kind_name()),
                    ));
                }
            }
        }
        None => None,
    };

    let read_sint = |fname: &str| -> Result<i32, VmError> {
        let (_, d, fv) = struct_field_decl(vm, v, fname, what)?;
        if !matches!(d.kind, PropKind::Int | PropKind::IntAttribute | PropKind::Byte { .. }) {
            return Err(script_error(what, format!("{fname} is not declared as an int")));
        }
        match fv {
            Value::Int(i) => Ok(*i),
            Value::Byte(b) => Ok(i32::from(*b)),
            other => Err(script_error(what, format!("{fname} holds {}, not an int", other.kind_name()))),
        }
    };
    let start_grade = read_sint("GradeToStartApplyingEffect")?;
    let interval = read_sint("PerGradeUpgradeInterval")?;

    let (_, _, base_val) = struct_field_decl(vm, v, "BaseModifierValue", what)?;
    let base = init_data(&vm.space, base_val).map_err(|e| script_error(what, format!("BaseModifierValue: {e}")))?;
    if !base.base_value_constant.is_finite() || !base.base_value_scale_constant.is_finite() {
        return Err(script_error(what, "BaseModifierValue holds a non-finite float"));
    }

    let (_, _, per_val) = struct_field_decl(vm, v, "PerGradeUpgrade", what)?;
    let per_grade = init_data(&vm.space, per_val).map_err(|e| script_error(what, format!("PerGradeUpgrade: {e}")))?;
    if !per_grade.base_value_constant.is_finite() || !per_grade.base_value_scale_constant.is_finite() {
        return Err(script_error(what, "PerGradeUpgrade holds a non-finite float"));
    }

    let (_, bonus_decl, bonus_val) = struct_field_decl(vm, v, "BonusUpgradeList", what)?;
    if !matches!(&bonus_decl.kind, PropKind::Array(inner) if matches!(**inner, PropKind::Struct(_))) {
        return Err(script_error(what, "BonusUpgradeList is not declared as an array of structs"));
    }
    let bonus_elems = bonus_val
        .elements()
        .ok_or_else(|| script_error(what, "BonusUpgradeList is not an array"))?;
    let mut bonus = Vec::with_capacity(bonus_elems.len());
    for b in bonus_elems {
        let (_, _, gv) = struct_field_decl(vm, b, "GradeToApplyAt", what)?;
        let g = match gv {
            Value::Int(i) => *i,
            Value::Byte(x) => i32::from(*x),
            other => return Err(script_error(what, format!("GradeToApplyAt holds {}, not an int", other.kind_name()))),
        };
        let (_, _, mv) = struct_field_decl(vm, b, "Modifier", what)?;
        let m = match mv {
            Value::Float(x) if x.is_finite() => *x,
            Value::Float(x) => return Err(script_error(what, format!("BonusUpgradeList.Modifier is not finite ({x})"))),
            other => return Err(script_error(what, format!("BonusUpgradeList.Modifier holds {}, not a float", other.kind_name()))),
        };
        bonus.push(Bonus { grade: g, value: m });
    }

    Ok(ParsedEffectData {
        effect: SkillEffect {
            attribute,
            modifier_type,
            target,
            include_self,
            start_grade,
            interval,
            base,
            per_grade,
            bonus,
        },
        target_criteria,
        target_instance_data_name,
    })
}

struct ParsedAppliedEffect {
    effect_data_idx: usize,
    modifier_idx: usize,
    contexts_idx: usize,
    effect_data: ParsedEffectData,
    modifier: Option<ObjRef>,
    contexts: Vec<Option<ObjRef>>,
}

fn parse_applied_effect(vm: &Vm, v: &Value, what: &str) -> Result<ParsedAppliedEffect, VmError> {
    let (effect_data_idx, ed_decl, ed_val) = struct_field_decl(vm, v, "EffectData", what)?;
    if !matches!(ed_decl.kind, PropKind::Struct(_)) {
        return Err(script_error(what, "AppliedSkillEffect.EffectData is not a struct"));
    }
    let effect_data = parse_effect_data(vm, ed_val, what)?;

    let (modifier_idx, mod_decl, mod_val) = struct_field_decl(vm, v, "Modifier", what)?;
    if !matches!(mod_decl.kind, PropKind::Object { .. } | PropKind::Interface { .. }) {
        return Err(script_error(what, "AppliedSkillEffect.Modifier is not an object reference"));
    }
    let modifier = match mod_val {
        Value::Object(o) | Value::Interface(o) => *o,
        Value::None => None,
        other => return Err(script_error(what, format!("AppliedSkillEffect.Modifier holds {}, not an object", other.kind_name()))),
    };

    let (contexts_idx, ctx_decl, ctx_val) = struct_field_decl(vm, v, "Contexts", what)?;
    if !matches!(
        &ctx_decl.kind,
        PropKind::Array(inner) if matches!(**inner, PropKind::Object { .. } | PropKind::Interface { .. })
    ) {
        return Err(script_error(what, "AppliedSkillEffect.Contexts is not an array of object references"));
    }
    let ctx_elems = ctx_val
        .elements()
        .ok_or_else(|| script_error(what, "AppliedSkillEffect.Contexts is not an array"))?;
    let mut contexts = Vec::with_capacity(ctx_elems.len());
    for c in ctx_elems {
        match c {
            Value::Object(o) | Value::Interface(o) => contexts.push(*o),
            Value::None => contexts.push(None),
            other => {
                return Err(script_error(
                    what,
                    format!("AppliedSkillEffect.Contexts entry holds {}, not an object", other.kind_name()),
                ));
            }
        }
    }

    Ok(ParsedAppliedEffect {
        effect_data_idx,
        modifier_idx,
        contexts_idx,
        effect_data,
        modifier,
        contexts,
    })
}

fn replace_applied_contexts(applied: &mut Value, contexts_idx: usize, new_contexts: Vec<ObjRef>) -> Result<(), VmError> {
    let Some(sv) = applied.struct_mut() else {
        return Err(script_error("UpdateSkillEffectContexts", "AppliedSkillEffect is not a struct"));
    };
    let slot = sv
        .fields
        .get_mut(contexts_idx)
        .ok_or_else(|| script_error("UpdateSkillEffectContexts", "Contexts field index out of bounds"))?;
    *slot = Value::array(new_contexts.into_iter().map(|o| Value::Object(Some(o))).collect());
    Ok(())
}

/// `Skill.GetEffectInstigator()` in `ParityMode::Off` (§2.1 step 5.2, UNVERIFIED):
/// returns `SkillInstigator` when `Definition.EffectSourceInstanceDataName` is None; refuses `NotRead` when
/// `EffectSourceInstanceDataName` is non-None (instance-data lookup not yet ported).
pub fn get_effect_instigator(vm: &Vm, skill: ObjRef) -> Result<Option<ObjRef>, VmError> {
    const WHAT: &str = SKILL_GET_EFFECT_INSTIGATOR;
    ensure_resident(vm, skill, WHAT)?;
    let (_, def_opt) = read_obj(vm, skill, "Definition", WHAT)?;
    let (_, instigator) = read_obj(vm, skill, "SkillInstigator", WHAT)?;
    let Some(def) = def_opt else {
        return Ok(instigator);
    };
    ensure_resident(vm, def, WHAT)?;
    if let Some(id_name) = read_opt_name_non_empty(vm, def, "EffectSourceInstanceDataName", WHAT)? {
        return Err(NotYet::not_read(
            format!("{WHAT}: EffectSourceInstanceDataName ({id_name}) instance-data lookup"),
            RECORD,
        )
        .into());
    }
    if let Some(inst) = instigator {
        ensure_resident(vm, inst, WHAT)?;
    }
    Ok(instigator)
}

fn get_effect_instigator_native(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let me = this(c, SKILL_GET_EFFECT_INSTIGATOR)?;
    Ok(Value::Object(get_effect_instigator(c.vm, me)?))
}

/// Pure, write-free, load-free context gathering & resolution for one `SkillEffectData` (§2.2, §6.1).
/// Returns `Ok(None)` when `effect_instigator` or `AttributeToModify` is None (meaning `UpdateSkillEffectContexts` does
/// nothing), or `Ok(Some(contexts))` with the resolved context objects.
fn gather_and_resolve_contexts(
    vm: &mut Vm,
    skill: ObjRef,
    effect_instigator: Option<ObjRef>,
    parsed: &ParsedEffectData,
    what: &str,
) -> Result<Option<Vec<ObjRef>>, VmError> {
    let (Some(inst), Some(attr)) = (effect_instigator, parsed.effect.attribute) else {
        return Ok(None);
    };
    ensure_resident(vm, inst, what)?;
    ensure_resident(vm, attr, what)?;

    let (_, chain) = read_obj_array(vm, attr, "ContextResolverChain", what)?;

    // Skill-attribute shortcut (§2.2 step 2.1): check `WillowGame.SkillAttributeContextResolver` ancestry before
    // requiring residency on resolvers; if it matches, use `[skill]` directly and bypass general target gathering.
    if let Some(Some(first_resolver)) = chain.first().copied()
        && is_a(&vm.space, first_resolver, SKILL_CONTEXT_RESOLVER_CLASS)?
    {
        if chain.len() == 1 {
            return Ok(Some(vec![skill]));
        }
        for r in chain[1..].iter().flatten() {
            ensure_resident(vm, *r, what)?;
        }
        // Remaining resolvers after index 0 (if any) resolve starting from `skill`, strictly load-free.
        let attrs = vm.attrs.clone();
        for r in chain[1..].iter().flatten() {
            attrs.context_resolver(&vm.space, *r)?;
        }
        let mut cursor = Some(skill);
        for entry in &chain[1..] {
            let Some(r) = *entry else {
                cursor = None;
                break;
            };
            let resolver = attrs.context_resolver(&vm.space, r)?;
            cursor = ow_attr::eval::read_only_load_free("UpdateSkillEffectContexts", || {
                resolver.resolve(&attrs, r, attr, cursor, &mut EvalCx::new(vm))
            })?;
            if cursor.is_none() {
                break;
            }
        }
        return Ok(Some(cursor.into_iter().collect()));
    }
    for r in chain.iter().flatten() {
        ensure_resident(vm, *r, what)?;
    }

    // General target gathering (`GatherEffectTargets`, §2.2 step 2.2 & §6.1).
    if parsed.target_criteria != 0 {
        return Err(NotYet::not_read(
            format!("{what}: TargetCriteria ({}) ranked target selection", parsed.target_criteria),
            RECORD,
        )
        .into());
    }
    if matches!(
        parsed.effect.target,
        EffectTarget::Allies | EffectTarget::Enemies | EffectTarget::All | EffectTarget::Pets
    ) {
        return Err(NotYet::not_read(
            format!(
                "{what}: EffectTarget TARGET_{} opinion/pet scan",
                parsed.effect.target.label()
            ),
            RECORD,
        )
        .into());
    }
    if let Some(ref target_id_name) = parsed.target_instance_data_name {
        return Err(NotYet::not_read(
            format!("{what}: TargetInstanceDataName ({target_id_name}) resolution"),
            RECORD,
        )
        .into());
    }

    let mut sources = Vec::new();
    if parsed.effect.include_self || parsed.effect.target == EffectTarget::Self_ {
        sources.push(inst);
    }
    if let Some((_, Some(extra))) = read_opt_obj(vm, skill, "AdditionalSkillTarget", what)? {
        ensure_resident(vm, extra, what)?;
        sources.push(extra);
    }

    // Even when `sources` is empty, validate resolver registration load-free so bad/unregistered chains refuse upfront.
    let attrs = vm.attrs.clone();
    for r in chain.iter().flatten() {
        attrs.context_resolver(&vm.space, *r)?;
    }

    let mut contexts = Vec::with_capacity(sources.len());
    for src in sources {
        // Run directly under `read_only_load_free` (strictly load-free AND script-free; balanced/inventory interface
        // checks honor `load_free` via `implements_interface_read_only` and scripted resolvers refuse `NotPorted`
        // without calling `find_method` or running script; Sol r1 #5, Sol r2 #1).
        let resolved = ow_attr::eval::read_only_load_free("UpdateSkillEffectContexts", || {
            attrs.resolve_context(attr, Some(src), &mut EvalCx::new(vm))
        })?;
        if let Some(ctx) = resolved {
            contexts.push(ctx);
        }
    }
    Ok(Some(contexts))
}

/// Pure structural, load-free, script-free, zero-RNG-draw preflight of `SkillEffect` initialization terms (`base` and
/// `per_grade`): checks finite constants, resident attributes and initialization definitions, resolver target
/// properties on contexts resolved load-free and script-free against `source` (Sol r1 #4, Sol r2 #1–#2), and
/// reachable formula / conditional / variance / range sub-terms without evaluating or drawing RNG.
fn preflight_effect_value_load_free(
    vm: &mut Vm,
    effect: &SkillEffect,
    source: Option<ObjRef>,
    what: &str,
) -> Result<(), VmError> {
    if !effect.base.base_value_constant.is_finite()
        || !effect.base.base_value_scale_constant.is_finite()
        || !effect.per_grade.base_value_constant.is_finite()
        || !effect.per_grade.base_value_scale_constant.is_finite()
    {
        return Err(script_error(what, "CalculateModifierValue has a non-finite init constant"));
    }
    let attrs = vm.attrs.clone();
    ow_attr::eval::read_only_load_free("CalculateModifierValue", || -> Result<(), AttrError> {
        let mut cx = EvalCx::new(vm);
        attrs.preflight_init_resident_on(&effect.base, source, &mut cx)?;
        attrs.preflight_init_resident_on(&effect.per_grade, source, &mut cx)?;
        Ok(())
    })?;
    Ok(())
}

fn evaluate_effect_value_load_free(
    vm: &mut Vm,
    effect: &SkillEffect,
    grade: i32,
    source: Option<ObjRef>,
    what: &str,
) -> Result<f32, VmError> {
    let attrs = vm.attrs.clone();
    let (base, per) = ow_attr::eval::read_only_load_free("CalculateModifierValue", || -> Result<(f32, f32), AttrError> {
        let mut cx = EvalCx::new(vm);
        let b = attrs.evaluate_init(&effect.base, source, None, &mut cx)?;
        let p = attrs.evaluate_init(&effect.per_grade, source, None, &mut cx)?;
        Ok((b, p))
    })?;
    if !base.is_finite() || !per.is_finite() {
        return Err(script_error(what, "CalculateModifierValue evaluated a non-finite init term"));
    }
    let val = modifier_value(effect, grade, base, per);
    if !val.is_finite() {
        return Err(script_error(what, format!("CalculateModifierValue produced non-finite value ({val})")));
    }
    Ok(val)
}

fn preflight_modifier_attr_op(
    vm: &mut Vm,
    attr: ObjRef,
    ctx: ObjRef,
    op: ProbeOp,
    what: &str,
) -> Result<(), VmError> {
    ensure_resident(vm, attr, what)?;
    ensure_resident(vm, ctx, what)?;
    let (_, chain) = read_obj_array(vm, attr, "ValueResolverChain", what)?;
    let mut active_resolvers = Vec::with_capacity(chain.len());
    for entry in chain {
        match entry {
            Some(r) => active_resolvers.push(r),
            None => break,
        }
    }
    if active_resolvers.is_empty() {
        return Ok(());
    }
    let attrs = vm.attrs.clone();
    for &r in &active_resolvers {
        ensure_resident(vm, r, what)?;
        attrs.value_resolver(&vm.space, r)?;
    }
    load_free("Skill.AdjustModifiers", || {
        attrs.check_modifier_chain(attr, ctx, op, &mut EvalCx::new(vm))
    })?;
    Ok(())
}

fn attr_is_simple(vm: &Vm, attr: ObjRef, what: &str) -> Result<bool, VmError> {
    Ok(read_opt_bool(vm, attr, "bIsSimpleAttribute", what)?.is_some_and(|(_, b)| b))
}

fn validate_modifier_object(vm: &Vm, skill: ObjRef, modifier: ObjRef, what: &str) -> Result<PropId, VmError> {
    let entry = vm.space.heap.get(modifier)?;
    if !class_is_a(&vm.space, entry.class, ow_attr::storage::ATTRIBUTE_MODIFIER_CLASS) {
        return Err(script_error(
            what,
            format!(
                "SkillEffects.Modifier {} is not a {}",
                ow_attr::eval::class_path(&vm.space, modifier),
                ow_attr::storage::ATTRIBUTE_MODIFIER_CLASS
            ),
        ));
    }
    ensure_resident(vm, modifier, what)?;
    if entry.outer != Some(skill) {
        return Err(script_error(
            what,
            format!(
                "SkillEffects.Modifier {} is not owned by skill {}",
                obj_display_name(vm, modifier),
                obj_display_name(vm, skill)
            ),
        ));
    }
    let _ = read_byte(vm, modifier, "Type", what)?;
    let (val_prop, _) = read_plain_float_finite(vm, modifier, "Value", what)?;
    Ok(val_prop)
}

/// `Skill.UpdateSkillEffectContexts` for entry `effect_index` in `Skill.SkillEffects` (§2.2, UNVERIFIED).
pub fn update_skill_effect_contexts(
    vm: &mut Vm,
    skill: ObjRef,
    effect_instigator: Option<ObjRef>,
    effect_index: usize,
) -> Result<(), VmError> {
    const WHAT: &str = "WillowGame.Skill.UpdateSkillEffectContexts";
    ensure_resident(vm, skill, WHAT)?;
    let (_, def_opt) = read_obj(vm, skill, "Definition", WHAT)?;
    let (effects_prop, _, mut rows) = read_struct_array(vm, skill, "SkillEffects", WHAT)?;
    let row = rows
        .get(effect_index)
        .ok_or_else(|| script_error(WHAT, format!("SkillEffects index {effect_index} out of bounds")))?;
    let parsed = parse_applied_effect(vm, row, WHAT)?;

    let Some(new_contexts) = gather_and_resolve_contexts(vm, skill, effect_instigator, &parsed.effect_data, WHAT)? else {
        return Ok(());
    };

    let next_update = match def_opt {
        Some(def) => {
            ensure_resident(vm, def, WHAT)?;
            let (_, interval) = read_plain_float_finite(vm, def, "SkillEffectUpdateIterval", WHAT)?;
            let now = world_time_finite(vm, WHAT)?;
            let next_time = now + interval;
            if !next_time.is_finite() {
                return Err(script_error(WHAT, "NextContextUpdateTime overflowed to non-finite float"));
            }
            let (next_prop, _) = read_plain_float_finite(vm, skill, "NextContextUpdateTime", WHAT)?;
            check_write(vm, skill, next_prop, &Value::Float(next_time), WHAT)?;
            Some((next_prop, next_time))
        }
        None => None,
    };

    replace_applied_contexts(&mut rows[effect_index], parsed.contexts_idx, new_contexts)?;
    let new_array = Value::array(rows);
    check_write(vm, skill, effects_prop, &new_array, WHAT)?;

    vm.space.write(skill, PropAddr::scalar(effects_prop), new_array)?;
    if let Some((next_prop, next_time)) = next_update {
        vm.space.write(skill, PropAddr::scalar(next_prop), Value::Float(next_time))?;
    }
    Ok(())
}

fn get_attribute_contexts_native(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = SKILL_GET_ATTRIBUTE_CONTEXTS;
    let skill = this(c, WHAT)?;
    ensure_resident(c.vm, skill, WHAT)?;
    let inst = arg_opt_obj(c, 0, WHAT)?;
    if !c.has(1) {
        return Err(script_error(WHAT, "missing out SkillEffect argument"));
    }
    let mut applied_val = c.arg(1)?.clone();
    let parsed = parse_applied_effect(c.vm, &applied_val, WHAT)?;
    let Some(new_contexts) = gather_and_resolve_contexts(c.vm, skill, inst, &parsed.effect_data, WHAT)? else {
        return Ok(Value::None);
    };

    let (_, def_opt) = read_obj(c.vm, skill, "Definition", WHAT)?;
    let next_update = match def_opt {
        Some(def) => {
            ensure_resident(c.vm, def, WHAT)?;
            let (_, interval) = read_plain_float_finite(c.vm, def, "SkillEffectUpdateIterval", WHAT)?;
            let now = world_time_finite(c.vm, WHAT)?;
            let next_time = now + interval;
            if !next_time.is_finite() {
                return Err(script_error(WHAT, "NextContextUpdateTime overflowed to non-finite float"));
            }
            let (next_prop, _) = read_plain_float_finite(c.vm, skill, "NextContextUpdateTime", WHAT)?;
            check_write(c.vm, skill, next_prop, &Value::Float(next_time), WHAT)?;
            Some((next_prop, next_time))
        }
        None => None,
    };

    replace_applied_contexts(&mut applied_val, parsed.contexts_idx, new_contexts)?;
    c.check_out(1, &applied_val)
        .map_err(|e| script_error(WHAT, format!("out SkillEffect check failed: {e}")))?;

    c.set_out(1, applied_val)?;
    if let Some((next_prop, next_time)) = next_update {
        c.vm.space.write(skill, PropAddr::scalar(next_prop), Value::Float(next_time))?;
    }
    Ok(Value::None)
}

/// `Skill.AddSkillEffect(Controller EffectInstigator, out SkillEffectData InEffect)` in `ParityMode::Off` (§2.2,
/// UNVERIFIED): allocates a `Core.AttributeModifier` owned by `skill` initialized with `ModifierType` and
/// `CalculateModifierValue`, resolves `Contexts` via `UpdateSkillEffectContexts`, appends the `AppliedSkillEffect` to
/// `Skill.SkillEffects`, and updates `NextContextUpdateTime`. Does not attach the modifier to any attribute.
pub fn add_skill_effect(
    vm: &mut Vm,
    skill: ObjRef,
    effect_instigator: Option<ObjRef>,
    effect_data: Value,
) -> Result<(), VmError> {
    with_partial_writes(vm, |vm| add_skill_effect_inner(vm, skill, effect_instigator, effect_data))
}

/// Validates `Core.AttributeModifier` class layout (`Type` and `Value`) and `AppliedSkillEffect` struct layout
/// before any evaluation, allocation, or behavior consumer registration (shared by `AddSkillEffect` and activation
/// preflight; Sol r2 finding 3).
fn preflight_add_skill_effect_layouts(
    vm: &Vm,
    applied_sid: StructId,
    what: &str,
) -> Result<(Value, ParsedAppliedEffect), VmError> {
    let mod_class = vm
        .space
        .classes
        .by_path(ow_attr::storage::ATTRIBUTE_MODIFIER_CLASS)
        .ok_or_else(|| script_error(what, "Core.AttributeModifier class is not declared"))?;
    if !vm.space.classes.get_layout(mod_class).is_some_and(|l| l.is_defined()) {
        return Err(script_error(what, "Core.AttributeModifier class has no defined layout"));
    }
    let type_prop = vm
        .space
        .prop(mod_class, "Type")
        .ok_or_else(|| script_error(what, "Core.AttributeModifier is missing Type property"))?;
    let value_prop = vm
        .space
        .prop(mod_class, "Value")
        .ok_or_else(|| script_error(what, "Core.AttributeModifier is missing Value property"))?;
    match vm.space.classes.decl(type_prop) {
        Some(d) if d.array_dim == 1 && matches!(d.kind, PropKind::Byte { .. } | PropKind::Int) => {}
        other => {
            return Err(script_error(
                what,
                format!("Core.AttributeModifier.Type has incompatible layout {other:?}"),
            ));
        }
    }
    match vm.space.classes.decl(value_prop) {
        Some(d) if d.array_dim == 1 && matches!(d.kind, PropKind::Float | PropKind::FloatAttribute) => {}
        other => {
            return Err(script_error(
                what,
                format!("Core.AttributeModifier.Value has incompatible layout {other:?}"),
            ));
        }
    }
    let template = vm
        .space
        .classes
        .struct_layout(applied_sid)
        .ok_or_else(|| script_error(what, "AppliedSkillEffect struct has no layout"))?
        .zero()
        .clone();
    let template_indices = parse_applied_effect(vm, &template, what)?;
    Ok((template, template_indices))
}

/// Write-free preflight of `SkillEffectUpdateIterval`, `WorldInfo.TimeSeconds`, and `NextContextUpdateTime`
/// performed whenever `AddSkillEffect` resolves contexts against a non-None `Definition` (shared with activation
/// preflight so decode-skipped or invalid update intervals refuse before behavior consumer registration; Sol r2 #3).
fn preflight_next_context_update_time(
    vm: &Vm,
    skill: ObjRef,
    def: ObjRef,
    what: &str,
) -> Result<(PropId, f32), VmError> {
    ensure_resident(vm, def, what)?;
    let (_, interval) = read_plain_float_finite(vm, def, "SkillEffectUpdateIterval", what)?;
    let now = world_time_finite(vm, what)?;
    let next_time = now + interval;
    if !next_time.is_finite() {
        return Err(script_error(what, "NextContextUpdateTime overflowed to non-finite float"));
    }
    let (next_prop, _) = read_plain_float_finite(vm, skill, "NextContextUpdateTime", what)?;
    check_write(vm, skill, next_prop, &Value::Float(next_time), what)?;
    Ok((next_prop, next_time))
}

fn add_skill_effect_inner(
    vm: &mut Vm,
    skill: ObjRef,
    effect_instigator: Option<ObjRef>,
    effect_data: Value,
) -> Result<(), VmError> {
    const WHAT: &str = SKILL_ADD_EFFECT;
    ensure_resident(vm, skill, WHAT)?;
    if let Some(inst) = effect_instigator {
        ensure_resident(vm, inst, WHAT)?;
    }
    let (_, def_opt) = read_obj(vm, skill, "Definition", WHAT)?;
    let (_, grade) = read_int_attr(vm, skill, "Grade", WHAT)?;
    let (effects_prop, applied_sid, mut rows) = read_struct_array(vm, skill, "SkillEffects", WHAT)?;
    let parsed = parse_effect_data(vm, &effect_data, WHAT)?;

    // Ensure `Core.AttributeModifier` and `AppliedSkillEffect` layouts are valid before allocating.
    let (template, template_indices) = preflight_add_skill_effect_layouts(vm, applied_sid, WHAT)?;

    // Strictly write-free, load-free, script-free, zero-RNG-draw preflight of modifier value terms, context
    // gathering, NextContextUpdateTime, and SkillEffects writability BEFORE drawing RNG or allocating.
    preflight_effect_value_load_free(vm, &parsed.effect, effect_instigator, WHAT)?;
    let maybe_contexts = gather_and_resolve_contexts(vm, skill, effect_instigator, &parsed, WHAT)?;

    let next_update = if maybe_contexts.is_some() {
        match def_opt {
            Some(def) => Some(preflight_next_context_update_time(vm, skill, def, WHAT)?),
            None => None,
        }
    } else {
        None
    };

    // Dry-run the `SkillEffects` write with a placeholder `None` modifier before drawing RNG or allocating.
    let mut probe_entry = template.clone();
    if let Some(sv) = probe_entry.struct_mut() {
        sv.fields[template_indices.effect_data_idx] = effect_data.clone();
        sv.fields[template_indices.modifier_idx] = Value::Object(None);
        sv.fields[template_indices.contexts_idx] = Value::array(
            maybe_contexts
                .as_deref()
                .unwrap_or(&[])
                .iter()
                .map(|&o| Value::Object(Some(o)))
                .collect(),
        );
    }
    let mut probe_rows = rows.clone();
    probe_rows.push(probe_entry);
    check_write(vm, skill, effects_prop, &Value::array(probe_rows), WHAT)?;

    // Commit: evaluate modifier value (may draw RNG), allocate `Core.AttributeModifier` owned by `skill`, and append
    // the `AppliedSkillEffect`.
    let value = evaluate_effect_value_load_free(vm, &parsed.effect, grade, effect_instigator, WHAT)?;
    let attrs = vm.attrs.clone();
    let modifier = attrs.new_modifier(Some(skill), parsed.effect.modifier_type, value, &mut EvalCx::new(vm))?;
    let mut entry = template;
    if let Some(sv) = entry.struct_mut() {
        sv.fields[template_indices.effect_data_idx] = effect_data;
        sv.fields[template_indices.modifier_idx] = Value::Object(Some(modifier));
        sv.fields[template_indices.contexts_idx] = Value::array(
            maybe_contexts
                .unwrap_or_default()
                .into_iter()
                .map(|o| Value::Object(Some(o)))
                .collect(),
        );
    }
    rows.push(entry);
    vm.space.write(skill, PropAddr::scalar(effects_prop), Value::array(rows))?;
    if let Some((next_prop, next_time)) = next_update {
        vm.space.write(skill, PropAddr::scalar(next_prop), Value::Float(next_time))?;
    }
    Ok(())
}

fn add_skill_effect_native(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let skill = this(c, SKILL_ADD_EFFECT)?;
    let inst = arg_opt_obj(c, 0, SKILL_ADD_EFFECT)?;
    if !c.has(1) {
        return Err(script_error(SKILL_ADD_EFFECT, "missing InEffect argument"));
    }
    let effect_data = c.arg(1)?.clone();
    add_skill_effect(c.vm, skill, inst, effect_data)?;
    Ok(Value::None)
}

/// Planned modifier operation collected during `AdjustModifiers` preflight.
struct ModOp {
    attr: ObjRef,
    context: ObjRef,
    modifier: ObjRef,
}

fn plan_adjust_modifiers(
    vm: &mut Vm,
    skill: ObjRef,
    mode: AdjustModifierMode,
    what: &str,
) -> Result<Vec<ModOp>, VmError> {
    ensure_resident(vm, skill, what)?;
    let (_, def_opt) = read_obj(vm, skill, "Definition", what)?;
    let (_, inst_opt) = read_obj(vm, skill, "SkillInstigator", what)?;
    if def_opt.is_none() || inst_opt.is_none() {
        return Ok(Vec::new());
    }
    let (_, _, rows) = read_struct_array(vm, skill, "SkillEffects", what)?;
    let mut ops = Vec::new();
    for row in &rows {
        let parsed = parse_applied_effect(vm, row, what)?;
        let Some(attr) = parsed.effect_data.effect.attribute else {
            continue;
        };
        ensure_resident(vm, attr, what)?;
        if mode != AdjustModifierMode::InitialAddModifier && attr_is_simple(vm, attr, what)? {
            continue;
        }
        let Some(mod_obj) = parsed.modifier else {
            continue;
        };
        let _ = validate_modifier_object(vm, skill, mod_obj, what)?;
        let probe_op = match mode {
            AdjustModifierMode::InitialAddModifier | AdjustModifierMode::AddModifier => ProbeOp::Add,
            AdjustModifierMode::RemoveModifier => ProbeOp::Remove(mod_obj),
        };
        for ctx in parsed.contexts.into_iter().flatten() {
            preflight_modifier_attr_op(vm, attr, ctx, probe_op, what)?;
            ops.push(ModOp {
                attr,
                context: ctx,
                modifier: mod_obj,
            });
        }
    }
    Ok(ops)
}

/// Checks whether `skill`'s live `SkillEffects` still owns `op` (matching modifier, attribute, and context). Used
/// across re-entrant notifications during `AddModifier` / `InitialAddModifier` so a callback that deactivates the
/// skill or clears/replaces `SkillEffects` never leaves subsequent modifiers attached (Sol r1 finding 6).
fn skill_still_owns_mod_op(vm: &Vm, skill: ObjRef, op: &ModOp, what: &str) -> Result<bool, VmError> {
    let (_, _, rows) = read_struct_array(vm, skill, "SkillEffects", what)?;
    for row in &rows {
        let parsed = parse_applied_effect(vm, row, what)?;
        if parsed.modifier == Some(op.modifier)
            && parsed.effect_data.effect.attribute == Some(op.attr)
            && parsed.contexts.iter().any(|c| *c == Some(op.context))
        {
            return Ok(true);
        }
    }
    Ok(false)
}

fn commit_adjust_modifiers(
    vm: &mut Vm,
    skill: ObjRef,
    ops: &[ModOp],
    mode: AdjustModifierMode,
    suppress_notify: bool,
    what: &str,
) -> Result<(), VmError> {
    let attrs = vm.attrs.clone();
    let recheck_add = !suppress_notify
        && matches!(
            mode,
            AdjustModifierMode::InitialAddModifier | AdjustModifierMode::AddModifier
        );
    let expected_state = if recheck_add {
        Some(read_skill_state(vm, skill, what)?)
    } else {
        None
    };
    for (idx, op) in ops.iter().enumerate() {
        if let Some(want_state) = expected_state
            && idx > 0
        {
            let live_state = read_skill_state(vm, skill, what)?;
            if live_state != want_state {
                break;
            }
            if !skill_still_owns_mod_op(vm, skill, op, what)? {
                continue;
            }
        }
        match mode {
            AdjustModifierMode::InitialAddModifier | AdjustModifierMode::AddModifier => {
                attrs.add_modifier(op.attr, Some(op.context), op.modifier, suppress_notify, &mut EvalCx::new(vm))?;
            }
            AdjustModifierMode::RemoveModifier => {
                attrs.remove_modifier(op.attr, Some(op.context), op.modifier, suppress_notify, &mut EvalCx::new(vm))?;
            }
        }
    }
    Ok(())
}

/// `Skill.AdjustModifiers(EAdjustModifierMode AdjustMode, optional bool bSuppressNotify)` in `ParityMode::Off` (§2.2,
/// UNVERIFIED): strict write-free preflight across all entries before any modifier is added or removed.
pub fn adjust_modifiers(
    vm: &mut Vm,
    skill: ObjRef,
    mode: AdjustModifierMode,
    suppress_notify: bool,
) -> Result<(), VmError> {
    with_partial_writes(vm, |vm| {
        let ops = plan_adjust_modifiers(vm, skill, mode, SKILL_ADJUST_MODIFIERS)?;
        commit_adjust_modifiers(vm, skill, &ops, mode, suppress_notify, SKILL_ADJUST_MODIFIERS)
    })
}

fn adjust_modifiers_native(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = SKILL_ADJUST_MODIFIERS;
    let skill = this(c, WHAT)?;
    if !c.has(0) {
        return Err(script_error(WHAT, "missing AdjustMode argument"));
    }
    let mode_byte = match c.arg(0)? {
        Value::Byte(b) => *b,
        Value::Int(i) => u8::try_from(*i).map_err(|_| script_error(WHAT, format!("AdjustMode {i} outside EAdjustModifierMode")))?,
        other => return Err(script_error(WHAT, format!("AdjustMode holds {}, not a byte", other.kind_name()))),
    };
    let mode = AdjustModifierMode::from_byte(mode_byte)
        .ok_or_else(|| script_error(WHAT, format!("AdjustMode byte {mode_byte} outside EAdjustModifierMode")))?;
    let suppress = arg_opt_bool(c, 1, WHAT)?;
    adjust_modifiers(c.vm, skill, mode, suppress)?;
    Ok(Value::None)
}

/// `Skill.ForceRefresh()` in `ParityMode::Off` (§2.1, UNVERIFIED): sets reflected `bForceRefreshModifiersNextTick`
/// to true (visible to constraint, expiry, and transition callbacks, and retained on early exit/deactivation) and
/// invokes `Skill.Refresh`.
pub fn skill_force_refresh(vm: &mut Vm, skill: ObjRef) -> Result<(), VmError> {
    const WHAT: &str = SKILL_FORCE_REFRESH;
    let before = marks(vm);
    ensure_resident(vm, skill, WHAT)?;
    let (force_prop, _) = read_bool(vm, skill, "bForceRefreshModifiersNextTick", WHAT)?;
    check_write(vm, skill, force_prop, &Value::Bool(true), WHAT)?;
    skill_refresh_inner(vm, skill, true).map_err(|e| after_counted_writes(vm, before, e))
}

fn force_refresh_native(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let skill = this(c, SKILL_FORCE_REFRESH)?;
    skill_force_refresh(c.vm, skill)?;
    Ok(Value::None)
}

/// `Skill.Refresh()` in `ParityMode::Off` (§2.1 & §6.1, UNVERIFIED).
pub fn skill_refresh(vm: &mut Vm, skill: ObjRef) -> Result<(), VmError> {
    let before = marks(vm);
    skill_refresh_inner(vm, skill, false).map_err(|e| after_counted_writes(vm, before, e))
}

fn refresh_native(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let skill = this(c, SKILL_REFRESH)?;
    skill_refresh(c.vm, skill)?;
    Ok(Value::None)
}

fn dispatch_state_transition(vm: &mut Vm, skill: ObjRef, target: SkillState) -> Result<(), VmError> {
    let name = match target {
        SkillState::Deactivated => "Deactivate",
        SkillState::Active => "Resume",
        SkillState::Paused => "Pause",
    };
    if let Some(f) = loaded_method_of(vm, skill, name, SKILL_REFRESH)? {
        vm.call(f, Some(skill), Vec::new())?;
        return Ok(());
    }
    match target {
        SkillState::Deactivated => skill_deactivate(vm, skill),
        SkillState::Active => skill_resume(vm, skill),
        SkillState::Paused => skill_pause(vm, skill),
    }
}

fn read_skill_state(vm: &Vm, skill: ObjRef, what: &str) -> Result<SkillState, VmError> {
    let (p, b) = read_byte(vm, skill, "SkillState", what)?;
    let decl = vm
        .space
        .classes
        .decl(p)
        .ok_or_else(|| script_error(what, "SkillState has no declaration"))?;
    parse_skill_state_field(vm, decl, &Value::Byte(b), "SkillState", what)
}

struct StagedActionSkillExpiry {
    as_obj: ObjRef,
    cached_prop: Option<PropId>,
    write_cached_before_callback: bool,
    wants_prop: Option<PropId>,
    on_wants: Option<ow_object::ids::FuncId>,
    is_blocked: ow_object::ids::FuncId,
}

struct StagedExpiry {
    start_shift: Option<(PropId, f32)>,
    action_skill: Option<StagedActionSkillExpiry>,
}

/// Write-free, load-free, RNG-free structural preflight of Step 5 (`SkillEffects` refresh tail) so any unsupported
/// target, malformed row, foreign modifier, cold resolver, cold init definition, or unwriteable slot refuses BEFORE
/// Step 3 writes `StartTime`/`CachedActionSkill`/`bWantsToDeactivate` or Step 4 dispatches `Pause`/`Resume`.
/// Evaluates no initialization terms and draws zero RNG (evaluation happens once against post-removal state at commit).
fn preflight_refresh_step5(
    vm: &mut Vm,
    skill: ObjRef,
    def: ObjRef,
    now: f32,
    effective_state: SkillState,
    force_prop: PropId,
    next_prop: PropId,
    what: &str,
) -> Result<f32, VmError> {
    let (_, interval) = read_plain_float_finite(vm, def, "SkillEffectUpdateIterval", what)?;
    let next_time = now + interval;
    if !next_time.is_finite() {
        return Err(script_error(what, "NextContextUpdateTime overflowed to non-finite float"));
    }
    check_write(vm, skill, force_prop, &Value::Bool(false), what)?;
    check_write(vm, skill, next_prop, &Value::Float(next_time), what)?;

    let effect_instigator = get_effect_instigator(vm, skill)?;
    let _ = read_int_attr(vm, skill, "Grade", what)?;
    let (effects_prop, _, mut probe_rows) = read_struct_array(vm, skill, "SkillEffects", what)?;

    if effective_state == SkillState::Active {
        let _ = plan_adjust_modifiers(vm, skill, AdjustModifierMode::RemoveModifier, what)?;
    }

    for row in &mut probe_rows {
        let parsed = parse_applied_effect(vm, row, what)?;
        let new_contexts = gather_and_resolve_contexts(vm, skill, effect_instigator, &parsed.effect_data, what)?;
        preflight_effect_value_load_free(vm, &parsed.effect_data.effect, effect_instigator, what)?;

        if let Some(mod_obj) = parsed.modifier {
            let val_prop = validate_modifier_object(vm, skill, mod_obj, what)?;
            check_write(vm, mod_obj, val_prop, &Value::Float(0.0), what)?;
        }

        if effective_state == SkillState::Active
            && let (Some(attr), Some(_)) = (parsed.effect_data.effect.attribute, parsed.modifier)
        {
            ensure_resident(vm, attr, what)?;
            if !attr_is_simple(vm, attr, what)? {
                let readd_contexts: Vec<ObjRef> = match &new_contexts {
                    Some(ctxs) => ctxs.clone(),
                    None => parsed.contexts.iter().copied().flatten().collect(),
                };
                for ctx in readd_contexts {
                    preflight_modifier_attr_op(vm, attr, ctx, ProbeOp::Add, what)?;
                }
            }
        }

        if let Some(ctxs) = new_contexts {
            replace_applied_contexts(row, parsed.contexts_idx, ctxs)?;
        }
    }

    check_write(vm, skill, effects_prop, &Value::array(probe_rows), what)?;
    Ok(next_time)
}

/// Write-free, load-free preflight of a `Skill.Refresh` state transition (`Pause`, `Resume`, or `Deactivate`).
fn preflight_refresh_transition(
    vm: &mut Vm,
    skill: ObjRef,
    current_state: SkillState,
    target: SkillState,
    what: &str,
) -> Result<(), VmError> {
    if target == current_state {
        return Ok(());
    }
    match target {
        SkillState::Deactivated => {
            if let Some(f) = loaded_method_of(vm, skill, "Deactivate", what)? {
                vm.check_call(f, Vec::new())?;
            }
            preflight_skill_deactivate_checks(vm, skill, what)?;
        }
        SkillState::Paused => {
            if let Some(f) = loaded_method_of(vm, skill, "Pause", what)? {
                vm.check_call(f, Vec::new())?;
            }
            preflight_skill_pause_checks(vm, skill, what)?;
        }
        SkillState::Active => {
            if let Some(f) = loaded_method_of(vm, skill, "Resume", what)? {
                vm.check_call(f, Vec::new())?;
            }
            preflight_skill_resume_checks(vm, skill, what)?;
        }
    }
    Ok(())
}

/// Returns whether `def.SkillConstraints` has at least one row applicable to `(current_state, activation)` (so a
/// constraint callback could execute and observe `bForceRefreshModifiersNextTick`).
fn has_applicable_constraint(
    vm: &Vm,
    def: ObjRef,
    current_state: SkillState,
    activation: bool,
    what: &str,
) -> Result<bool, VmError> {
    let (_, _, rows) = read_struct_array(vm, def, "SkillConstraints", what)?;
    for row in &rows {
        let while_active = read_constraint_bool(vm, row, "bApplyConstraintWhileActive", what)?;
        let on_activation = read_constraint_bool(vm, row, "bApplyConstraintOnActivatation", what)?;
        let while_paused = read_constraint_bool(vm, row, "bApplyConstraintWhilePaused", what)?;
        if (while_active && current_state == SkillState::Active)
            || (on_activation && activation)
            || (while_paused && current_state == SkillState::Paused)
        {
            return Ok(true);
        }
    }
    Ok(false)
}

fn skill_refresh_inner(vm: &mut Vm, skill: ObjRef, set_force_flag: bool) -> Result<(), VmError> {
    const WHAT: &str = SKILL_REFRESH;
    ensure_resident(vm, skill, WHAT)?;

    // Only `ForceRefresh` (`set_force_flag == true`) reads/writes `bForceRefreshModifiersNextTick` before Step 1's
    // early exits; plain `Refresh` defers reading it until after `Definition == None` and `Deactivated` early exits
    // (Sol r1 #7, Sol r2 #4).
    let force_early_prop = if set_force_flag {
        let (fp, _) = read_bool(vm, skill, "bForceRefreshModifiersNextTick", WHAT)?;
        check_write(vm, skill, fp, &Value::Bool(true), WHAT)?;
        Some(fp)
    } else {
        None
    };
    let mut force_written = false;

    // Step 1: Early exits when SkillState == Deactivated or Definition == None.
    // On `ForceRefresh`, the reflected flag is still set to `true` before returning (§2.1; Sol r1 finding 7).
    let current_state = read_skill_state(vm, skill, WHAT)?;
    let (_, def_opt) = read_obj(vm, skill, "Definition", WHAT)?;
    let Some(def) = def_opt else {
        if let Some(fp) = force_early_prop {
            vm.space.write(skill, PropAddr::scalar(fp), Value::Bool(true))?;
        }
        return Ok(());
    };
    if current_state == SkillState::Deactivated {
        if let Some(fp) = force_early_prop {
            vm.space.write(skill, PropAddr::scalar(fp), Value::Bool(true))?;
        }
        return Ok(());
    }
    ensure_resident(vm, def, WHAT)?;

    // Step 2: World time + constraint-derived target state.
    // When `ForceRefresh` is about to run a constraint callback, set reflected `bForceRefreshModifiersNextTick = true`
    // first so constraint evaluators observe it as `true` (§2.1; Sol r1 finding 7).
    let now = world_time_finite(vm, WHAT)?;
    if let Some(fp) = force_early_prop
        && has_applicable_constraint(vm, def, current_state, false, WHAT)?
    {
        vm.space.write(skill, PropAddr::scalar(fp), Value::Bool(true))?;
        force_written = true;
    }
    let mut target_state = calculate_state_based_on_constraints(vm, skill, false)?;

    // --- STRICT WRITE-FREE, LOAD-FREE PREFLIGHT FOR STEP 3 ---
    // Stage Step 3: Timed expiration (when DurationType != Infinite).
    let mut staged_expiry = StagedExpiry {
        start_shift: None,
        action_skill: None,
    };
    let duration_type = parse_duration_type(vm, def, WHAT)?;
    if duration_type != DurationType::Infinite {
        let (start_prop, mut start_time) = read_plain_float_finite(vm, skill, "StartTime", WHAT)?;
        let (_, duration) = read_float_attr_finite(vm, skill, "Duration", WHAT)?;
        let do_not_shift = read_opt_bool(vm, def, "bDoNotShiftPastCurrentTime", WHAT)?.is_some_and(|(_, b)| b);
        if now < start_time && do_not_shift {
            check_write(vm, skill, start_prop, &Value::Float(now), WHAT)?;
            staged_expiry.start_shift = Some((start_prop, now));
            start_time = now;
        }
        let effective_duration = duration.max(0.0);
        if start_time + effective_duration <= now {
            let archetype = read_opt_obj(vm, def, "ActionSkillArchetype", WHAT)?.and_then(|(_, o)| o);
            if archetype.is_some() {
                let cached_slot = read_opt_obj(vm, skill, "CachedActionSkill", WHAT)?;
                let cached_prop = cached_slot.map(|(cp, _)| cp);
                let mut cached = cached_slot.and_then(|(_, o)| o);
                let mut write_cached_before_callback = false;
                if cached.is_none()
                    && let (_, Some(inst)) = read_obj(vm, skill, "SkillInstigator", WHAT)?
                {
                    ensure_resident(vm, inst, WHAT)?;
                    if let Some((_, Some(pawn))) = read_opt_obj(vm, inst, "Pawn", WHAT)? {
                        ensure_resident(vm, pawn, WHAT)?;
                        if let Some((_, Some(as_obj))) = read_opt_obj(vm, pawn, "MyActionSkill", WHAT)? {
                            cached = Some(as_obj);
                            if let Some(cp) = cached_prop {
                                check_write(vm, skill, cp, &Value::Object(Some(as_obj)), WHAT)?;
                                write_cached_before_callback = true;
                            }
                        }
                    }
                }
                if let Some(as_obj) = cached {
                    ensure_resident(vm, as_obj, WHAT)?;
                    let wants_slot = read_opt_bool(vm, skill, "bWantsToDeactivate", WHAT)?;
                    let already_wants = wants_slot.is_some_and(|(_, b)| b);
                    let on_wants = if !already_wants {
                        let Some(f) = loaded_method_of(vm, as_obj, "OnActionSkillWantsToDeactivate", WHAT)? else {
                            return Err(NotYet::not_read(
                                "Skill.Refresh: ActionSkill.OnActionSkillWantsToDeactivate is not declared",
                                RECORD,
                            )
                            .into());
                        };
                        vm.check_call(f, Vec::new())?;
                        if let Some((wp, _)) = wants_slot {
                            check_write(vm, skill, wp, &Value::Bool(true), WHAT)?;
                        }
                        Some(f)
                    } else {
                        None
                    };
                    let Some(is_blocked) = loaded_method_of(vm, as_obj, "IsDeactivateBlocked", WHAT)? else {
                        return Err(NotYet::not_read(
                            "Skill.Refresh: ActionSkill.IsDeactivateBlocked is not declared",
                            RECORD,
                        )
                        .into());
                    };
                    vm.check_call(is_blocked, Vec::new())?;
                    if let Some(cp) = cached_prop {
                        check_write(vm, skill, cp, &Value::Object(None), WHAT)?;
                    }
                    staged_expiry.action_skill = Some(StagedActionSkillExpiry {
                        as_obj,
                        cached_prop,
                        write_cached_before_callback,
                        wants_prop: wants_slot.map(|(wp, _)| wp),
                        on_wants,
                        is_blocked,
                    });
                }
            } else {
                target_state = SkillState::Deactivated;
            }
        }
    }

    let (force_prop, force_stored) = read_bool(vm, skill, "bForceRefreshModifiersNextTick", WHAT)?;
    let auto_update = read_opt_bool(vm, def, "bAutoUpdateContexts", WHAT)?.is_some_and(|(_, b)| b);
    let (next_prop, next_update_time) = read_plain_float_finite(vm, skill, "NextContextUpdateTime", WHAT)?;

    // Stage ONLY the selected expiry/transition branch:
    // - When there is no ActionSkill expiry callback, `target_state` is already final before any write: preflight
    //   ONLY `target_state` (and Step 5 only if `target_state != Deactivated`) BEFORE writing `bForceRefreshModifiersNextTick`
    //   or `StartTime`, then set reflected `bForceRefreshModifiersNextTick = true` (when `ForceRefresh`) before
    //   dispatching any state transition or returning on expiry (§2.1; Sol r1 finding 7).
    // - When an ActionSkill expiry callback is staged, set reflected `bForceRefreshModifiersNextTick = true` (when
    //   `ForceRefresh`) BEFORE invoking `OnActionSkillWantsToDeactivate` / `IsDeactivateBlocked` so expiry callbacks
    //   observe it as `true`, then preflight ONLY the selected branch so a blocked expiry never rejects on teardown.
    let planned_next_time = if let Some(as_plan) = staged_expiry.action_skill {
        if set_force_flag && !force_written {
            vm.space.write(skill, PropAddr::scalar(force_prop), Value::Bool(true))?;
            force_written = true;
        }
        if let Some((start_prop, shifted_now)) = staged_expiry.start_shift {
            vm.space.write(skill, PropAddr::scalar(start_prop), Value::Float(shifted_now))?;
        }
        if as_plan.write_cached_before_callback
            && let Some(cp) = as_plan.cached_prop
        {
            vm.space.write(skill, PropAddr::scalar(cp), Value::Object(Some(as_plan.as_obj)))?;
        }
        if let Some(on_wants) = as_plan.on_wants {
            if let Some(wp) = as_plan.wants_prop {
                vm.space.write(skill, PropAddr::scalar(wp), Value::Bool(true))?;
            }
            vm.call(on_wants, Some(as_plan.as_obj), Vec::new())?;
        }
        let is_blocked_fn = if as_plan.on_wants.is_some() {
            loaded_method_of(vm, as_plan.as_obj, "IsDeactivateBlocked", WHAT)?.ok_or_else(|| -> VmError {
                NotYet::not_read(
                    "Skill.Refresh: ActionSkill.IsDeactivateBlocked is not declared",
                    RECORD,
                )
                .into()
            })?
        } else {
            as_plan.is_blocked
        };
        let blocked = match vm.call(is_blocked_fn, Some(as_plan.as_obj), Vec::new())?.ret {
            Value::Bool(b) => b,
            other => {
                return Err(script_error(
                    WHAT,
                    format!("IsDeactivateBlocked returned {}, not a bool", other.kind_name()),
                ));
            }
        };
        if !blocked {
            target_state = SkillState::Deactivated;
        }

        let live_state = read_skill_state(vm, skill, WHAT)?;
        preflight_refresh_transition(vm, skill, live_state, target_state, WHAT)?;
        let next_t = if target_state != SkillState::Deactivated {
            let (_, live_force) = read_bool(vm, skill, "bForceRefreshModifiersNextTick", WHAT)?;
            let (_, live_next) = read_plain_float_finite(vm, skill, "NextContextUpdateTime", WHAT)?;
            let need_step5 = target_state != live_state
                || live_force
                || (auto_update && live_next <= now);
            if need_step5 {
                Some(preflight_refresh_step5(
                    vm,
                    skill,
                    def,
                    now,
                    target_state,
                    force_prop,
                    next_prop,
                    WHAT,
                )?)
            } else {
                None
            }
        } else {
            None
        };
        if !blocked
            && let Some(cp) = as_plan.cached_prop
        {
            vm.space.write(skill, PropAddr::scalar(cp), Value::Object(None))?;
        }
        next_t
    } else {
        preflight_refresh_transition(vm, skill, current_state, target_state, WHAT)?;
        let will_need_step5 = target_state != SkillState::Deactivated
            && (target_state != current_state
                || set_force_flag
                || force_stored
                || (auto_update && next_update_time <= now));
        let next_t = if will_need_step5 {
            Some(preflight_refresh_step5(
                vm,
                skill,
                def,
                now,
                target_state,
                force_prop,
                next_prop,
                WHAT,
            )?)
        } else {
            None
        };
        if set_force_flag && !force_written {
            vm.space.write(skill, PropAddr::scalar(force_prop), Value::Bool(true))?;
            force_written = true;
        }
        if let Some((start_prop, shifted_now)) = staged_expiry.start_shift {
            vm.space.write(skill, PropAddr::scalar(start_prop), Value::Float(shifted_now))?;
        }
        next_t
    };
    let _ = force_written;

    // Commit Step 4: State transition dispatch when target_state != current_state.
    let before_dispatch = read_skill_state(vm, skill, WHAT)?;
    if target_state != before_dispatch {
        dispatch_state_transition(vm, skill, target_state)?;
    }

    // Commit Step 5: Context and modifier refresh tail (§2.1 step 5 & §6.1).
    let state_now = read_skill_state(vm, skill, WHAT)?;
    if state_now == SkillState::Deactivated {
        return Ok(());
    }
    let (_, force_now) = read_bool(vm, skill, "bForceRefreshModifiersNextTick", WHAT)?;
    let (_, next_now) = read_plain_float_finite(vm, skill, "NextContextUpdateTime", WHAT)?;
    if !(force_now || (auto_update && next_now <= now)) {
        return Ok(());
    }

    let next_time = match planned_next_time {
        Some(t) => t,
        None => {
            let (_, interval) = read_plain_float_finite(vm, def, "SkillEffectUpdateIterval", WHAT)?;
            let t = now + interval;
            if !t.is_finite() {
                return Err(script_error(WHAT, "NextContextUpdateTime overflowed to non-finite float"));
            }
            t
        }
    };

    // 5.1: Remove active non-simple modifiers with notifications suppressed BEFORE evaluating init terms so
    // initialization terms that read attributes modified by this skill see the post-removal state.
    if state_now == SkillState::Active {
        let remove_ops = plan_adjust_modifiers(vm, skill, AdjustModifierMode::RemoveModifier, WHAT)?;
        commit_adjust_modifiers(vm, skill, &remove_ops, AdjustModifierMode::RemoveModifier, true, WHAT)?;
    }

    // 5.2: Evaluate ONCE against the post-removal state and stage ALL row updates, modifier writes, and re-add ops
    // BEFORE committing any row or modifier mutation (single RNG draw per variance term; all rows validate before commit).
    let effect_instigator = get_effect_instigator(vm, skill)?;
    let (_, grade) = read_int_attr(vm, skill, "Grade", WHAT)?;
    let (effects_prop, _, mut staged_rows) = read_struct_array(vm, skill, "SkillEffects", WHAT)?;
    let mut any_contexts_changed = false;
    let mut mod_writes: Vec<(ObjRef, PropId, f32)> = Vec::new();
    let mut add_ops = Vec::new();
    for i in 0..staged_rows.len() {
        let parsed = parse_applied_effect(vm, &staged_rows[i], WHAT)?;
        let new_contexts = gather_and_resolve_contexts(vm, skill, effect_instigator, &parsed.effect_data, WHAT)?;
        let new_val = evaluate_effect_value_load_free(vm, &parsed.effect_data.effect, grade, effect_instigator, WHAT)?;

        if let Some(ctxs) = &new_contexts {
            replace_applied_contexts(&mut staged_rows[i], parsed.contexts_idx, ctxs.clone())?;
            any_contexts_changed = true;
        }
        if let Some(mod_obj) = parsed.modifier {
            let val_prop = validate_modifier_object(vm, skill, mod_obj, WHAT)?;
            check_write(vm, mod_obj, val_prop, &Value::Float(new_val), WHAT)?;
            mod_writes.push((mod_obj, val_prop, new_val));
        }

        if state_now == SkillState::Active
            && let (Some(attr), Some(mod_obj)) = (parsed.effect_data.effect.attribute, parsed.modifier)
        {
            ensure_resident(vm, attr, WHAT)?;
            if !attr_is_simple(vm, attr, WHAT)? {
                let readd_contexts: Vec<ObjRef> = match &new_contexts {
                    Some(ctxs) => ctxs.clone(),
                    None => parsed.contexts.iter().copied().flatten().collect(),
                };
                for ctx in readd_contexts {
                    preflight_modifier_attr_op(vm, attr, ctx, ProbeOp::Add, WHAT)?;
                    add_ops.push(ModOp {
                        attr,
                        context: ctx,
                        modifier: mod_obj,
                    });
                }
            }
        }
    }
    if any_contexts_changed {
        check_write(vm, skill, effects_prop, &Value::array(staged_rows.clone()), WHAT)?;
    }

    // 5.3: Commit staged SkillEffects contexts and Modifier.Value writes now that all rows validated.
    if any_contexts_changed {
        vm.space.write(skill, PropAddr::scalar(effects_prop), Value::array(staged_rows))?;
    }
    for (mod_obj, val_prop, new_val) in mod_writes {
        vm.space.write(mod_obj, PropAddr::scalar(val_prop), Value::Float(new_val))?;
    }

    // 5.4: Re-add active non-simple modifiers with notifications enabled (re-checking live skill state and row
    // ownership across re-entrant notifications; Sol r1 finding 6).
    if state_now == SkillState::Active {
        commit_adjust_modifiers(vm, skill, &add_ops, AdjustModifierMode::AddModifier, false, WHAT)?;
    }

    // 5.5: Clear force flag and advance NextContextUpdateTime unless a re-entrant notification deactivated the skill.
    if read_skill_state(vm, skill, WHAT)? != SkillState::Deactivated {
        vm.space.write(skill, PropAddr::scalar(force_prop), Value::Bool(false))?;
        vm.space.write(skill, PropAddr::scalar(next_prop), Value::Float(next_time))?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------------------------
// §6.3 / Hub ruling 2026-12-04-24: Headless Off presentation stand-ins (vision mode & ClientConsoleCommand)
// ---------------------------------------------------------------------------------------------------------------

/// `Skill.AddVisionModeForPawns()` in `ParityMode::Off` (hub ruling `2026-12-04-24`, UNVERIFIED):
/// no-op when `Definition` or `SkillVisionModeCoordinatedEffect` is None; when non-None, logs
/// [`ADD_VISION_MODE_HEADLESS_LINE`] if [`HeadlessPresentation`] is enabled, else refuses `NotPorted`.
pub fn add_vision_mode_for_pawns(vm: &mut Vm, skill: ObjRef) -> Result<(), VmError> {
    const WHAT: &str = SKILL_ADD_VISION_MODE;
    ensure_resident(vm, skill, WHAT)?;
    let (_, def_opt) = read_obj(vm, skill, "Definition", WHAT)?;
    let Some(def) = def_opt else {
        return Ok(());
    };
    ensure_resident(vm, def, WHAT)?;
    let effect = read_opt_obj(vm, def, "SkillVisionModeCoordinatedEffect", WHAT)?.and_then(|(_, o)| o);
    if effect.is_none() {
        return Ok(());
    }
    if headless_presentation(vm) {
        vm.log.push(ADD_VISION_MODE_HEADLESS_LINE.to_string());
        Ok(())
    } else {
        Err(NotYet::not_ported(
            "Skill.AddVisionModeForPawns: SkillVisionModeCoordinatedEffect rendering (enable HeadlessPresentation in Off)",
            RECORD,
        )
        .into())
    }
}

fn add_vision_mode_native(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let skill = this(c, SKILL_ADD_VISION_MODE)?;
    add_vision_mode_for_pawns(c.vm, skill)?;
    Ok(Value::None)
}

/// `Skill.RemoveVisionModeFromPawns()` in `ParityMode::Off` (hub ruling `2026-12-04-24`, UNVERIFIED):
/// no-op when `Definition` or `SkillVisionModeCoordinatedEffect` is None; when non-None, logs
/// [`REMOVE_VISION_MODE_HEADLESS_LINE`] if [`HeadlessPresentation`] is enabled, else refuses `NotPorted`.
pub fn remove_vision_mode_from_pawns(vm: &mut Vm, skill: ObjRef) -> Result<(), VmError> {
    const WHAT: &str = SKILL_REMOVE_VISION_MODE;
    ensure_resident(vm, skill, WHAT)?;
    let (_, def_opt) = read_obj(vm, skill, "Definition", WHAT)?;
    let Some(def) = def_opt else {
        return Ok(());
    };
    ensure_resident(vm, def, WHAT)?;
    let effect = read_opt_obj(vm, def, "SkillVisionModeCoordinatedEffect", WHAT)?.and_then(|(_, o)| o);
    if effect.is_none() {
        return Ok(());
    }
    if headless_presentation(vm) {
        vm.log.push(REMOVE_VISION_MODE_HEADLESS_LINE.to_string());
        Ok(())
    } else {
        Err(NotYet::not_ported(
            "Skill.RemoveVisionModeFromPawns: SkillVisionModeCoordinatedEffect rendering (enable HeadlessPresentation in Off)",
            RECORD,
        )
        .into())
    }
}

fn remove_vision_mode_native(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let skill = this(c, SKILL_REMOVE_VISION_MODE)?;
    remove_vision_mode_from_pawns(c.vm, skill)?;
    Ok(Value::None)
}

/// `PlayerController.ClientConsoleCommand(string Command)` in `ParityMode::Off` (hub ruling `2026-12-04-24`,
/// UNVERIFIED): logs [`CLIENT_CONSOLE_COMMAND_HEADLESS_LINE`] when [`HeadlessPresentation`] is enabled, else refuses
/// `NotPorted`.
pub fn client_console_command(vm: &mut Vm, controller: ObjRef, _command: &str) -> Result<(), VmError> {
    const WHAT: &str = CLIENT_CONSOLE_COMMAND;
    ensure_resident(vm, controller, WHAT)?;
    if headless_presentation(vm) {
        vm.log.push(CLIENT_CONSOLE_COMMAND_HEADLESS_LINE.to_string());
        Ok(())
    } else {
        Err(NotYet::not_ported(
            "PlayerController.ClientConsoleCommand: console command execution (enable HeadlessPresentation in Off)",
            RECORD,
        )
        .into())
    }
}

fn client_console_command_native(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = CLIENT_CONSOLE_COMMAND;
    let pc = this(c, WHAT)?;
    let cmd = if c.has(0) {
        match c.arg(0)? {
            Value::Str(s) => s.to_string(),
            Value::None => String::new(),
            other => return Err(script_error(WHAT, format!("Command holds {}, not a string", other.kind_name()))),
        }
    } else {
        String::new()
    };
    client_console_command(c.vm, pc, &cmd)?;
    Ok(Value::None)
}

// ---------------------------------------------------------------------------------------------------------------
// §4: Skill lifecycle (`Initialize`, `Activate`, `Deactivate`, `Pause`, `Resume`) & SkillEffectManager
// ---------------------------------------------------------------------------------------------------------------

fn fire_skill_event_if_declared(vm: &mut Vm, skill: ObjRef, event_id: u8) -> Result<(), VmError> {
    const WHAT: &str = "Skill.NotifySkillEvent";
    let Some(f) = loaded_method_of(vm, skill, "NotifySkillEvent", WHAT)? else {
        return Ok(());
    };
    let args = build_notify_skill_event_args(vm, f, event_id, WHAT)?;
    vm.call(f, Some(skill), args)?;
    Ok(())
}

fn resolve_instigator_pawn(vm: &Vm, instigator: Option<ObjRef>, what: &str) -> Result<Option<ObjRef>, VmError> {
    let Some(inst) = instigator else {
        return Ok(None);
    };
    ensure_resident(vm, inst, what)?;
    let Some((_, Some(pawn))) = read_opt_obj(vm, inst, "Pawn", what)? else {
        return Ok(None);
    };
    ensure_resident(vm, pawn, what)?;
    if is_a(&vm.space, pawn, "Engine.Vehicle")?
        && let Some((_, Some(driver))) = read_opt_obj(vm, pawn, "Driver", what)?
    {
        ensure_resident(vm, driver, what)?;
        return Ok(Some(driver));
    }
    Ok(Some(pawn))
}

/// `Skill.Initialize(SkillDefinition, Controller, Object, int)` in `ParityMode::Off` (§4, UNVERIFIED):
/// stores `Definition`, `SkillInstigator`, `AdditionalSkillTarget`; sets `Grade` base to `max(grade, 1)` and sets
/// `bForceRefreshModifiersNextTick`; sets `Duration` base from `InitialDuration` and `Range` base from `BaseRange`;
/// initializes `SkillState` to `Deactivated` (0).
pub fn skill_initialize(
    vm: &mut Vm,
    skill: ObjRef,
    definition: ObjRef,
    instigator: ObjRef,
    additional_target: Option<ObjRef>,
    grade: i32,
) -> Result<bool, VmError> {
    const WHAT: &str = "WillowGame.Skill.Initialize";
    ensure_resident(vm, skill, WHAT)?;
    ensure_resident(vm, definition, WHAT)?;
    ensure_resident(vm, instigator, WHAT)?;
    if let Some(extra) = additional_target {
        ensure_resident(vm, extra, WHAT)?;
    }

    let (def_prop, _) = read_obj(vm, skill, "Definition", WHAT)?;
    let (inst_prop, _) = read_obj(vm, skill, "SkillInstigator", WHAT)?;
    let extra_slot = read_opt_obj(vm, skill, "AdditionalSkillTarget", WHAT)?;
    let (grade_prop, _) = read_int_attr(vm, skill, "Grade", WHAT)?;
    let (force_prop, _) = read_bool(vm, skill, "bForceRefreshModifiersNextTick", WHAT)?;
    let (dur_prop, _) = read_float_attr_finite(vm, skill, "Duration", WHAT)?;
    let range_slot = read_opt_float_attr_finite(vm, skill, "Range", WHAT)?.map(|(p, _)| p);
    let (state_prop, _) = read_byte(vm, skill, "SkillState", WHAT)?;

    let (_, init_dur) = read_plain_float_finite(vm, definition, "InitialDuration", WHAT)?;
    let base_range = match opt_prop_scalar(vm, definition, "BaseRange", WHAT)? {
        Some(_) => Some(read_plain_float_finite(vm, definition, "BaseRange", WHAT)?.1),
        None => None,
    };

    let clamped_grade = update_grade(grade);

    // Dry-run all writes before mutating.
    check_write(vm, skill, def_prop, &Value::Object(Some(definition)), WHAT)?;
    check_write(vm, skill, inst_prop, &Value::Object(Some(instigator)), WHAT)?;
    if let Some((ep, _)) = extra_slot {
        check_write(vm, skill, ep, &Value::Object(additional_target), WHAT)?;
    }
    check_write_attr_or_scalar(vm, skill, grade_prop, &Value::Int(clamped_grade), WHAT)?;
    check_write(vm, skill, force_prop, &Value::Bool(true), WHAT)?;
    check_write_attr_or_scalar(vm, skill, dur_prop, &Value::Float(init_dur), WHAT)?;
    if let (Some(rp), Some(br)) = (range_slot, base_range) {
        check_write_attr_or_scalar(vm, skill, rp, &Value::Float(br), WHAT)?;
    }
    check_write(vm, skill, state_prop, &Value::Byte(SkillState::Deactivated.byte()), WHAT)?;

    // Commit.
    vm.space.write(skill, PropAddr::scalar(def_prop), Value::Object(Some(definition)))?;
    vm.space.write(skill, PropAddr::scalar(inst_prop), Value::Object(Some(instigator)))?;
    if let Some((ep, _)) = extra_slot {
        vm.space.write(skill, PropAddr::scalar(ep), Value::Object(additional_target))?;
    }
    write_attr_or_scalar(vm, skill, grade_prop, Value::Int(clamped_grade), WHAT)?;
    vm.space.write(skill, PropAddr::scalar(force_prop), Value::Bool(true))?;
    write_attr_or_scalar(vm, skill, dur_prop, Value::Float(init_dur), WHAT)?;
    if let (Some(rp), Some(br)) = (range_slot, base_range) {
        write_attr_or_scalar(vm, skill, rp, Value::Float(br), WHAT)?;
    }
    vm.space.write(skill, PropAddr::scalar(state_prop), Value::Byte(SkillState::Deactivated.byte()))?;
    Ok(true)
}

/// `Skill.Activate()` in `ParityMode::Off` (§4 steps 1–10 & hub ruling `2026-12-04-24`, UNVERIFIED):
/// strict write-free preflight on constraints, behavior provider registration, effects, modifiers, vision mode, and
/// console actions before committing in exact §4 order.
pub fn skill_activate(vm: &mut Vm, skill: ObjRef) -> Result<bool, VmError> {
    with_partial_writes(vm, |vm| skill_activate_inner(vm, skill))
}

fn skill_activate_inner(vm: &mut Vm, skill: ObjRef) -> Result<bool, VmError> {
    const WHAT: &str = "WillowGame.Skill.Activate";
    ensure_resident(vm, skill, WHAT)?;

    let (state_prop, _) = read_byte(vm, skill, "SkillState", WHAT)?;
    let (_, def_opt) = read_obj(vm, skill, "Definition", WHAT)?;
    let (_, inst_opt) = read_obj(vm, skill, "SkillInstigator", WHAT)?;
    let Some(def) = def_opt else {
        return Err(NotYet::not_read("Skill.Activate on a skill with Definition == None", RECORD).into());
    };
    ensure_resident(vm, def, WHAT)?;

    // Step 1: Constraint check with bActivation = true.
    let new_state = calculate_state_based_on_constraints(vm, skill, true)?;
    if new_state == SkillState::Deactivated {
        check_write(vm, skill, state_prop, &Value::Byte(SkillState::Deactivated.byte()), WHAT)?;
        vm.space.write(skill, PropAddr::scalar(state_prop), Value::Byte(SkillState::Deactivated.byte()))?;
        return Ok(false);
    }

    // --- STRICT PREFLIGHT BEFORE MUTATING ---
    let now = world_time_finite(vm, WHAT)?;
    let activated_slot = match opt_prop_scalar(vm, skill, "ActivatedTime", WHAT)? {
        Some((p, _)) => {
            let _ = read_plain_float_finite(vm, skill, "ActivatedTime", WHAT)?;
            check_write(vm, skill, p, &Value::Float(now), WHAT)?;
            Some(p)
        }
        None => None,
    };

    let duration_type = parse_duration_type(vm, def, WHAT)?;
    let start_prop = if duration_type != DurationType::Infinite {
        let (p, _) = read_plain_float_finite(vm, skill, "StartTime", WHAT)?;
        check_write(vm, skill, p, &Value::Float(now), WHAT)?;
        Some(p)
    } else {
        None
    };

    // Strict BehaviorProviderDefinition ancestry-before-residency check & provider preflight BEFORE consumer
    // registration (hub ruling 2026-12-04-24; Sol r1 finding 9).
    let bpd = read_opt_obj(vm, def, "BehaviorProviderDefinition", WHAT)?.and_then(|(_, o)| o);
    let bk_register = behavior_kernel_fn_bound_load_free(vm, BK_REGISTER);
    let bk_init = behavior_kernel_fn_bound_load_free(vm, BK_INIT_PROVIDER);
    let bk_begin = behavior_kernel_fn_bound_load_free(vm, BK_BEGIN_NONDET);
    let consumer_handle_prop = opt_prop_scalar(vm, skill, "ConsumerHandle", WHAT)?.map(|(p, _)| p);
    if let Some(bpd_obj) = bpd {
        validate_provider_before_residency(vm, bpd_obj, WHAT)?;
        ensure_resident(vm, bpd_obj, WHAT)?;
        if bk_init.is_none() {
            return Err(NotYet::layer_absent(
                "Skill.Activate: BehaviorKernel.IntializeBehaviorProviderForConsumer for BehaviorProviderDefinition",
                "BehaviorKernel",
                RECORD,
            )
            .into());
        }
    }
    if ow_behavior::kernel::natives::kernel_present(vm) && (bk_register.is_some() || bpd.is_some()) {
        ow_behavior::kernel::natives::preflight_register_and_init_provider(vm, skill, bpd)?;
    }

    // Preflight OnSkillStateChanged delegate target and NotifySkillEvent before any write.
    let state_changed_delegate = resolve_state_change_delegate_load_free(vm, skill, WHAT)?;
    preflight_skill_event_transition(vm, skill, SKILL_EVENT_ACTIVATED, WHAT)?;

    // Preflight SkillEffectDefinitions: validate every entry structurally (load-free, zero RNG draws), contexts, and
    // modifier add probes.
    let (effect_instigator, effect_defs) =
        preflight_skill_effect_definitions(vm, skill, def, new_state, true, WHAT)?;

    // Preflight ActionSkillArchetype -> ActionSkillStarted.
    let archetype = read_opt_obj(vm, def, "ActionSkillArchetype", WHAT)?.and_then(|(_, o)| o);
    let inst_pawn = resolve_instigator_pawn(vm, inst_opt, WHAT)?;
    let action_started_fn = if archetype.is_some() {
        if let Some(pawn) = inst_pawn {
            let Some(f) = loaded_method_of(vm, pawn, "ActionSkillStarted", WHAT)? else {
                return Err(NotYet::not_read(
                    "Skill.Activate: WillowPawn.ActionSkillStarted is not declared on instigator pawn",
                    RECORD,
                )
                .into());
            };
            Some((pawn, f))
        } else {
            None
        }
    } else {
        None
    };

    // Preflight SkillActivationActions (ClientConsoleCommand) and SkillVisionModeCoordinatedEffect (AddVisionModeForPawns).
    let is_wpc = match inst_opt {
        Some(inst) => class_is_a(&vm.space, vm.space.heap.get(inst)?.class, "WillowGame.WillowPlayerController"),
        None => false,
    };
    let activation_actions = read_opt_skill_action_commands(vm, def, "SkillActivationActions", WHAT)?;
    if is_wpc && !activation_actions.is_empty() && !headless_presentation(vm) {
        return Err(NotYet::not_ported(
            "Skill.Activate: PlayerController.ClientConsoleCommand for SkillActivationActions (enable HeadlessPresentation in Off)",
            RECORD,
        )
        .into());
    }
    let vision_effect = read_opt_obj(vm, def, "SkillVisionModeCoordinatedEffect", WHAT)?.and_then(|(_, o)| o);
    if vision_effect.is_some() && !headless_presentation(vm) {
        return Err(NotYet::not_ported(
            "Skill.Activate: Skill.AddVisionModeForPawns for SkillVisionModeCoordinatedEffect (enable HeadlessPresentation in Off)",
            RECORD,
        )
        .into());
    }

    if let Some(reg_fn) = bk_register {
        vm.check_call(reg_fn, vec![Value::Object(Some(skill))])?;
        let handle_kind = vm
            .function(reg_fn)
            .and_then(|d| d.result.as_ref().map(|r| r.kind.clone()))
            .or_else(|| {
                consumer_handle_prop
                    .and_then(|hp| vm.space.classes.decl(hp).map(|d| d.kind.clone()))
            });
        let zero_handle = match handle_kind {
            Some(ref k) => safe_zero_value(vm, k, WHAT)?,
            None => Value::None,
        };
        if let Some(hp) = consumer_handle_prop {
            check_write(vm, skill, hp, &zero_handle, WHAT)?;
        }
        if let Some(init_fn) = bk_init {
            vm.check_call(init_fn, vec![zero_handle.clone(), Value::Object(bpd)])?;
        }
        if let Some(begin_fn) = bk_begin {
            vm.check_call(begin_fn, vec![zero_handle])?;
        }
    }
    if let Some((_, f)) = action_started_fn {
        vm.check_call(f, vec![Value::Object(Some(def))])?;
    }
    if let Some((_, del_fn)) = state_changed_delegate {
        vm.check_call(del_fn, vec![Value::Object(Some(skill)), Value::Bool(true)])?;
    }

    check_write(vm, skill, state_prop, &Value::Byte(new_state.byte()), WHAT)?;

    // --- COMMIT (exact §4 / cooked Skill.Activate order) ---
    // 1. Set SkillState.
    vm.space.write(skill, PropAddr::scalar(state_prop), Value::Byte(new_state.byte()))?;
    // 2. Record ActivatedTime.
    if let Some(ap) = activated_slot {
        vm.space.write(skill, PropAddr::scalar(ap), Value::Float(now))?;
    }
    // 3. BehaviorKernel consumer registration (when bound).
    if let Some(reg_fn) = bk_register {
        let handle = vm.call(reg_fn, None, vec![Value::Object(Some(skill))])?.ret;
        if let Some(hp) = consumer_handle_prop {
            vm.space.write(skill, PropAddr::scalar(hp), handle.clone())?;
        }
        if let Some(init_fn) = bk_init {
            vm.call(init_fn, None, vec![handle.clone(), Value::Object(bpd)])?;
        }
        if let Some(begin_fn) = bk_begin {
            vm.call(begin_fn, None, vec![handle])?;
        }
    }
    // 4. BuildSkillEffects -> AddSkillEffect per entry.
    for ed in effect_defs {
        add_skill_effect(vm, skill, effect_instigator, ed)?;
    }
    // 5. When Active: AdjustModifiers mode 0 (InitialAddModifier, includes simple attributes).
    if new_state == SkillState::Active {
        adjust_modifiers(vm, skill, AdjustModifierMode::InitialAddModifier, false)?;
    }
    // 6. When DurationType != Infinite: set StartTime.
    if let Some(sp) = start_prop {
        vm.space.write(skill, PropAddr::scalar(sp), Value::Float(now))?;
    }
    // 7. ActionSkillStarted(Definition) if ActionSkillArchetype != None.
    if let Some((pawn, f)) = action_started_fn {
        vm.call(f, Some(pawn), vec![Value::Object(Some(def))])?;
    }
    // 8. NotifySkillEvent(0 = SkillActivated).
    fire_skill_event_if_declared(vm, skill, SKILL_EVENT_ACTIVATED)?;
    // 9. For WillowPlayerController instigator: ClientConsoleCommand per SkillActivationActions entry.
    if is_wpc && let Some(inst) = inst_opt {
        for cmd in &activation_actions {
            client_console_command(vm, inst, cmd)?;
        }
    }
    // 10. Invoke OnSkillStateChanged(self, true) if bound.
    if let Some((target, del_fn)) = state_changed_delegate {
        vm.call(del_fn, Some(target), vec![Value::Object(Some(skill)), Value::Bool(true)])?;
    }
    // 11. AddVisionModeForPawns if SkillVisionModeCoordinatedEffect != None.
    if vision_effect.is_some() {
        add_vision_mode_for_pawns(vm, skill)?;
    }
    Ok(true)
}

/// `Skill.Deactivate()` in `ParityMode::Off` (§4 & hub ruling `2026-12-04-24`, UNVERIFIED):
/// no-op when already `Deactivated`; otherwise notifies event 1, runs `SkillDeactivationActions`, removes non-simple
/// modifiers (mode 2), nulls every `SkillEffects` entry's `Modifier` and empties `SkillEffects`, sets `SkillState =
/// Deactivated`, calls `ActionSkillEnded` (when `ActionSkillArchetype != None`), and runs `RemoveVisionModeFromPawns`.
pub fn skill_deactivate(vm: &mut Vm, skill: ObjRef) -> Result<(), VmError> {
    with_partial_writes(vm, |vm| skill_deactivate_inner(vm, skill))
}

fn skill_deactivate_inner(vm: &mut Vm, skill: ObjRef) -> Result<(), VmError> {
    const WHAT: &str = "WillowGame.Skill.Deactivate";
    ensure_resident(vm, skill, WHAT)?;

    let current = read_skill_state(vm, skill, WHAT)?;
    if current == SkillState::Deactivated {
        return Ok(());
    }

    let (state_prop, _) = read_byte(vm, skill, "SkillState", WHAT)?;
    let (_, def_opt) = read_obj(vm, skill, "Definition", WHAT)?;
    let (_, inst_opt) = read_obj(vm, skill, "SkillInstigator", WHAT)?;
    let (effects_prop, _, _) = read_struct_array(vm, skill, "SkillEffects", WHAT)?;

    let is_wpc = match inst_opt {
        Some(inst) => class_is_a(&vm.space, vm.space.heap.get(inst)?.class, "WillowGame.WillowPlayerController"),
        None => false,
    };

    let (deactivation_actions, archetype, vision_effect) = match def_opt {
        Some(def) => {
            ensure_resident(vm, def, WHAT)?;
            (
                read_opt_skill_action_commands(vm, def, "SkillDeactivationActions", WHAT)?,
                read_opt_obj(vm, def, "ActionSkillArchetype", WHAT)?.and_then(|(_, o)| o),
                read_opt_obj(vm, def, "SkillVisionModeCoordinatedEffect", WHAT)?.and_then(|(_, o)| o),
            )
        }
        None => (Vec::new(), None, None),
    };

    // --- STRICT PREFLIGHT BEFORE MUTATING ---
    preflight_skill_deactivate_checks(vm, skill, WHAT)?;
    let state_changed_delegate = resolve_state_change_delegate_load_free(vm, skill, WHAT)?;
    let bk_unregister = behavior_kernel_fn_bound_load_free(vm, BK_UNREGISTER);
    let consumer_handle_slot = match opt_prop_scalar(vm, skill, "ConsumerHandle", WHAT)? {
        Some((hp, _)) => Some((hp, vm.space.read(skill, PropAddr::scalar(hp))?.clone())),
        None => None,
    };

    let inst_pawn = resolve_instigator_pawn(vm, inst_opt, WHAT)?;
    let action_ended_fn = if archetype.is_some() {
        if let Some(pawn) = inst_pawn {
            let Some(f) = loaded_method_of(vm, pawn, "ActionSkillEnded", WHAT)? else {
                return Err(NotYet::not_read(
                    "Skill.Deactivate: WillowPawn.ActionSkillEnded is not declared on instigator pawn",
                    RECORD,
                )
                .into());
            };
            Some((pawn, f))
        } else {
            None
        }
    } else {
        None
    };

    if let Some((_, del_fn)) = state_changed_delegate {
        vm.check_call(del_fn, vec![Value::Object(Some(skill)), Value::Bool(false)])?;
    }
    if let Some((_, f)) = action_ended_fn {
        vm.check_call(f, Vec::new())?;
    }
    if let (Some(unreg_fn), Some((_, handle))) = (bk_unregister, &consumer_handle_slot) {
        vm.check_call(unreg_fn, vec![handle.clone()])?;
    }

    let remove_ops = plan_adjust_modifiers(vm, skill, AdjustModifierMode::RemoveModifier, WHAT)?;

    // --- COMMIT (exact §4 / cooked Skill.Deactivate order) ---
    // 1. NotifySkillEvent(1 = SkillDeactivated).
    fire_skill_event_if_declared(vm, skill, SKILL_EVENT_DEACTIVATED)?;
    // 2. SkillDeactivationActions via ClientConsoleCommand.
    if is_wpc && let Some(inst) = inst_opt {
        for cmd in &deactivation_actions {
            client_console_command(vm, inst, cmd)?;
        }
    }
    // 3. Remove non-simple modifiers via AdjustModifiers mode 2.
    commit_adjust_modifiers(vm, skill, &remove_ops, AdjustModifierMode::RemoveModifier, false, WHAT)?;
    // 4. Null every entry's Modifier reference and empty SkillEffects.
    vm.space.write(skill, PropAddr::scalar(effects_prop), Value::array(Vec::new()))?;
    // 5. Set SkillState = Deactivated (0).
    vm.space.write(skill, PropAddr::scalar(state_prop), Value::Byte(SkillState::Deactivated.byte()))?;
    // 6. Invoke OnSkillStateChanged(self, false) if bound.
    if let Some((target, del_fn)) = state_changed_delegate {
        vm.call(del_fn, Some(target), vec![Value::Object(Some(skill)), Value::Bool(false)])?;
    }
    // 7. ActionSkillEnded() if ActionSkillArchetype != None.
    if let Some((pawn, f)) = action_ended_fn {
        vm.call(f, Some(pawn), Vec::new())?;
    }
    // 8. RemoveVisionModeFromPawns() if SkillVisionModeCoordinatedEffect != None.
    if vision_effect.is_some() {
        remove_vision_mode_from_pawns(vm, skill)?;
    }
    // 9. ForceUnregisterBehaviorConsumer(out ConsumerHandle) when bound, writing the updated out handle back.
    if let (Some(unreg_fn), Some((hp, handle))) = (bk_unregister, consumer_handle_slot) {
        let res = vm.call(unreg_fn, None, vec![handle])?;
        if let Some(updated) = res.outs.first() {
            vm.space.write(skill, PropAddr::scalar(hp), updated.clone())?;
        }
    }
    Ok(())
}

/// `Skill.Pause()` in `ParityMode::Off` (§4, UNVERIFIED): when `Active`, preflights `NotifySkillEvent`, modifiers,
/// and writes before removing non-simple modifiers (mode 2), setting `SkillState = Paused`, firing
/// `NotifySkillEvent(2)`, and setting `bForceRefreshModifiersNextTick = true`.
pub fn skill_pause(vm: &mut Vm, skill: ObjRef) -> Result<(), VmError> {
    with_partial_writes(vm, |vm| skill_pause_inner(vm, skill))
}

fn skill_pause_inner(vm: &mut Vm, skill: ObjRef) -> Result<(), VmError> {
    const WHAT: &str = SKILL_PAUSE;
    ensure_resident(vm, skill, WHAT)?;
    if read_skill_state(vm, skill, WHAT)? != SkillState::Active {
        return Ok(());
    }
    let (state_prop, _) = read_byte(vm, skill, "SkillState", WHAT)?;
    let (force_prop, _) = read_bool(vm, skill, "bForceRefreshModifiersNextTick", WHAT)?;
    preflight_skill_event_transition(vm, skill, SKILL_EVENT_PAUSED, WHAT)?;
    let remove_ops = plan_adjust_modifiers(vm, skill, AdjustModifierMode::RemoveModifier, WHAT)?;
    check_write(vm, skill, state_prop, &Value::Byte(SkillState::Paused.byte()), WHAT)?;
    check_write(vm, skill, force_prop, &Value::Bool(true), WHAT)?;

    commit_adjust_modifiers(vm, skill, &remove_ops, AdjustModifierMode::RemoveModifier, false, WHAT)?;
    vm.space.write(skill, PropAddr::scalar(state_prop), Value::Byte(SkillState::Paused.byte()))?;
    fire_skill_event_if_declared(vm, skill, SKILL_EVENT_PAUSED)?;
    vm.space.write(skill, PropAddr::scalar(force_prop), Value::Bool(true))?;
    Ok(())
}

/// `Skill.Resume()` in `ParityMode::Off` (§4, UNVERIFIED): when `Paused`, preflights `NotifySkillEvent`, modifiers,
/// and writes before re-adding non-simple modifiers (mode 1), setting `SkillState = Active`, firing
/// `NotifySkillEvent(3)`, and setting `bForceRefreshModifiersNextTick = true`.
pub fn skill_resume(vm: &mut Vm, skill: ObjRef) -> Result<(), VmError> {
    with_partial_writes(vm, |vm| skill_resume_inner(vm, skill))
}

fn skill_resume_inner(vm: &mut Vm, skill: ObjRef) -> Result<(), VmError> {
    const WHAT: &str = SKILL_RESUME;
    ensure_resident(vm, skill, WHAT)?;
    if read_skill_state(vm, skill, WHAT)? != SkillState::Paused {
        return Ok(());
    }
    let (state_prop, _) = read_byte(vm, skill, "SkillState", WHAT)?;
    let (force_prop, _) = read_bool(vm, skill, "bForceRefreshModifiersNextTick", WHAT)?;
    preflight_skill_event_transition(vm, skill, SKILL_EVENT_RESUMED, WHAT)?;
    let add_ops = plan_adjust_modifiers(vm, skill, AdjustModifierMode::AddModifier, WHAT)?;
    check_write(vm, skill, state_prop, &Value::Byte(SkillState::Active.byte()), WHAT)?;
    check_write(vm, skill, force_prop, &Value::Bool(true), WHAT)?;

    commit_adjust_modifiers(vm, skill, &add_ops, AdjustModifierMode::AddModifier, false, WHAT)?;
    if read_skill_state(vm, skill, WHAT)? == SkillState::Deactivated {
        return Ok(());
    }
    vm.space.write(skill, PropAddr::scalar(state_prop), Value::Byte(SkillState::Active.byte()))?;
    fire_skill_event_if_declared(vm, skill, SKILL_EVENT_RESUMED)?;
    vm.space.write(skill, PropAddr::scalar(force_prop), Value::Bool(true))?;
    Ok(())
}

/// `SkillEffectManager.DeferActivateSkill(...)` in `ParityMode::Off` (§4, UNVERIFIED):
/// validates `manager`, the canonical `WillowGame.SkillEffectManager.DeferredSkillActivationData` struct layout
/// (all 5 reflected fields: `SkillInstigator`, `Definition`, `AdditionalSkillTarget`, `SkillGrade`,
/// `StateChangeDelegate`), and `DeferredSkillActivationList`, then dry-runs and appends the entry to the reflected
/// `DeferredSkillActivationList` read by `ow-combat::skill_event::notify_skill_event`. Returns the 0-based index of
/// the appended entry.
pub fn defer_activate_skill(
    vm: &mut Vm,
    manager: ObjRef,
    instigator: Option<ObjRef>,
    definition: Option<ObjRef>,
    additional_target: Option<ObjRef>,
    grade: i32,
    state_change_delegate: Value,
) -> Result<i32, VmError> {
    const WHAT: &str = MANAGER_DEFER_ACTIVATE_SKILL;
    ensure_resident(vm, manager, WHAT)?;

    // Normalize/validate StateChangeDelegate before touching the destination list.
    let delegate_val = match state_change_delegate {
        Value::None => Value::Delegate(None),
        Value::Delegate(d) => {
            if let Some(dv) = &d
                && let Some(obj) = dv.object
            {
                let _ = vm.space.heap.get(obj)?;
            }
            Value::Delegate(d)
        }
        other => {
            return Err(script_error(
                WHAT,
                format!("StateChangeDelegate holds {}, not a delegate", other.kind_name()),
            ));
        }
    };

    // Validate `DeferredSkillActivationList` matches the canonical `DeferredSkillActivationData` struct.
    let (deferred_prop, elem_sid, mut existing) =
        read_struct_array(vm, manager, "DeferredSkillActivationList", WHAT)?;
    let canonical_sid = vm
        .space
        .classes
        .struct_by_path(DEFERRED_ACTIVATION_STRUCT)
        .ok_or_else(|| script_error(WHAT, format!("{DEFERRED_ACTIVATION_STRUCT} is not declared")))?;
    if elem_sid != canonical_sid {
        let got = vm
            .space
            .classes
            .struct_layout(elem_sid)
            .map_or_else(|| format!("{elem_sid:?}"), |l| l.path().to_string());
        return Err(script_error(
            WHAT,
            format!("DeferredSkillActivationList element struct is {got}, expected {DEFERRED_ACTIVATION_STRUCT}"),
        ));
    }
    for item in &existing {
        match item {
            Value::Struct(s) if s.ty == canonical_sid => {}
            Value::Struct(_) => {
                return Err(script_error(
                    WHAT,
                    "DeferredSkillActivationList contains a struct of the wrong type",
                ));
            }
            other => {
                return Err(script_error(
                    WHAT,
                    format!("DeferredSkillActivationList contains {}, not a struct", other.kind_name()),
                ));
            }
        }
    }

    // Build and validate all 5 reflected fields of `DeferredSkillActivationData`.
    let mut entry = vm
        .space
        .classes
        .struct_layout(canonical_sid)
        .ok_or_else(|| script_error(WHAT, format!("{DEFERRED_ACTIVATION_STRUCT} has no layout")))?
        .zero()
        .clone();

    let (inst_idx, inst_decl, _) = struct_field_decl(vm, &entry, "SkillInstigator", WHAT)?;
    if !matches!(inst_decl.kind, PropKind::Object { .. } | PropKind::Interface { .. }) {
        return Err(script_error(WHAT, "DeferredSkillActivationData.SkillInstigator is not an object"));
    }
    let (def_idx, def_decl, _) = struct_field_decl(vm, &entry, "Definition", WHAT)?;
    if !matches!(def_decl.kind, PropKind::Object { .. } | PropKind::Interface { .. }) {
        return Err(script_error(WHAT, "DeferredSkillActivationData.Definition is not an object"));
    }
    let (extra_idx, extra_decl, _) = struct_field_decl(vm, &entry, "AdditionalSkillTarget", WHAT)?;
    if !matches!(extra_decl.kind, PropKind::Object { .. } | PropKind::Interface { .. }) {
        return Err(script_error(WHAT, "DeferredSkillActivationData.AdditionalSkillTarget is not an object"));
    }
    let (grade_idx, grade_decl, _) = struct_field_decl(vm, &entry, "SkillGrade", WHAT)?;
    if !matches!(grade_decl.kind, PropKind::Int) {
        return Err(script_error(WHAT, "DeferredSkillActivationData.SkillGrade is not an int"));
    }
    let (del_idx, del_decl, _) = struct_field_decl(vm, &entry, "StateChangeDelegate", WHAT)?;
    if !matches!(del_decl.kind, PropKind::Delegate) {
        return Err(script_error(WHAT, "DeferredSkillActivationData.StateChangeDelegate is not a delegate"));
    }

    if let Some(sv) = entry.struct_mut() {
        sv.fields[inst_idx] = Value::Object(instigator);
        sv.fields[def_idx] = Value::Object(definition);
        sv.fields[extra_idx] = Value::Object(additional_target);
        sv.fields[grade_idx] = Value::Int(grade);
        sv.fields[del_idx] = delegate_val;
    }

    let new_index = i32::try_from(existing.len())
        .map_err(|_| script_error(WHAT, "DeferredSkillActivationList length overflowed i32"))?;
    existing.push(entry);
    let updated = Value::array(existing);
    check_write(vm, manager, deferred_prop, &updated, WHAT)?;
    vm.space.write(manager, PropAddr::scalar(deferred_prop), updated)?;
    Ok(new_index)
}

fn defer_activate_skill_native(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = MANAGER_DEFER_ACTIVATE_SKILL;
    let manager = this(c, WHAT)?;
    let inst = arg_opt_obj(c, 0, WHAT)?;
    let def = arg_opt_obj(c, 1, WHAT)?;
    let extra = arg_opt_obj(c, 2, WHAT)?;
    let grade = if c.has(3) {
        match c.arg(3)? {
            Value::Int(i) => *i,
            Value::Byte(b) => i32::from(*b),
            other => return Err(script_error(WHAT, format!("Grade holds {}, not an int", other.kind_name()))),
        }
    } else {
        0
    };
    let delegate = if c.has(4) {
        c.arg(4)?.clone()
    } else {
        Value::Delegate(None)
    };
    let idx = defer_activate_skill(c.vm, manager, inst, def, extra, grade, delegate)?;
    let returns_int = c
        .vm
        .function(c.function)
        .and_then(|d| d.result.as_ref())
        .is_some_and(|r| matches!(r.kind, PropKind::Int));
    Ok(if returns_int { Value::Int(idx) } else { Value::None })
}

/// `SkillEffectManager.RefreshSkillsForInstigator(Controller)` in `ParityMode::Off` (§4, UNVERIFIED):
/// guarded against re-entry per manager; calls `ForceRefresh` on each active (non-Deactivated) skill belonging to
/// `instigator`.
pub fn manager_refresh_for_instigator(
    vm: &mut Vm,
    manager: ObjRef,
    instigator: Option<ObjRef>,
) -> Result<(), VmError> {
    with_partial_writes(vm, |vm| manager_refresh_for_instigator_inner(vm, manager, instigator))
}

fn manager_refresh_for_instigator_inner(
    vm: &mut Vm,
    manager: ObjRef,
    instigator: Option<ObjRef>,
) -> Result<(), VmError> {
    const WHAT: &str = MANAGER_REFRESH_FOR_INSTIGATOR;
    ensure_resident(vm, manager, WHAT)?;
    let state = skill_manager_state(vm)?;
    {
        let mut guard = state
            .try_borrow_mut()
            .map_err(|_| VmError::ServiceBorrowed("SkillManagerState"))?;
        if !guard.refreshing.insert(manager) {
            return Ok(());
        }
    }
    let _release = RefreshGuard { state, manager };

    let (_, skills) = read_obj_array(vm, manager, "ActiveSkills", WHAT)?;
    for s in skills.into_iter().flatten() {
        ensure_resident(vm, s, WHAT)?;
        let (_, owner) = read_obj(vm, s, "SkillInstigator", WHAT)?;
        let st = read_skill_state(vm, s, WHAT)?;
        if owner == instigator && st != SkillState::Deactivated {
            if let Some(f) = loaded_method_of(vm, s, "ForceRefresh", WHAT)? {
                vm.call(f, Some(s), Vec::new())?;
            } else {
                skill_force_refresh(vm, s)?;
            }
        }
    }
    Ok(())
}

fn manager_refresh_for_instigator_native(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let manager = this(c, MANAGER_REFRESH_FOR_INSTIGATOR)?;
    let inst = arg_opt_obj(c, 0, MANAGER_REFRESH_FOR_INSTIGATOR)?;
    manager_refresh_for_instigator(c.vm, manager, inst)?;
    Ok(Value::None)
}

/// `SkillEffectManager.RefreshSkillsAffectingInstigator(Controller)` in `ParityMode::Off` (§4, UNVERIFIED):
/// guarded against re-entry per manager; refreshes every active skill belonging to `instigator` or targeting
/// `instigator` via `AdditionalSkillTarget`, and refuses `NotRead` if another instigator's active skill carries an
/// unread opinion-scanned effect (`Allies` / `Enemies` / `All` / `Pets`).
pub fn manager_refresh_affecting_instigator(
    vm: &mut Vm,
    manager: ObjRef,
    instigator: Option<ObjRef>,
) -> Result<(), VmError> {
    with_partial_writes(vm, |vm| manager_refresh_affecting_instigator_inner(vm, manager, instigator))
}

fn manager_refresh_affecting_instigator_inner(
    vm: &mut Vm,
    manager: ObjRef,
    instigator: Option<ObjRef>,
) -> Result<(), VmError> {
    const WHAT: &str = MANAGER_REFRESH_AFFECTING_INSTIGATOR;
    ensure_resident(vm, manager, WHAT)?;
    let state = skill_manager_state(vm)?;
    {
        let mut guard = state
            .try_borrow_mut()
            .map_err(|_| VmError::ServiceBorrowed("SkillManagerState"))?;
        if !guard.refreshing.insert(manager) {
            return Ok(());
        }
    }
    let _release = RefreshGuard { state, manager };

    let (_, skills) = read_obj_array(vm, manager, "ActiveSkills", WHAT)?;
    let mut to_refresh = Vec::new();
    for s in skills.into_iter().flatten() {
        ensure_resident(vm, s, WHAT)?;
        let st = read_skill_state(vm, s, WHAT)?;
        if st == SkillState::Deactivated {
            continue;
        }
        let (_, owner) = read_obj(vm, s, "SkillInstigator", WHAT)?;
        if owner == instigator {
            to_refresh.push(s);
            continue;
        }
        let extra = read_opt_obj(vm, s, "AdditionalSkillTarget", WHAT)?.and_then(|(_, o)| o);
        if instigator.is_some() && extra == instigator {
            to_refresh.push(s);
            continue;
        }
        // Inspect other instigators' active skill effects for unread opinion-scanned targets.
        let (_, _, rows) = read_struct_array(vm, s, "SkillEffects", WHAT)?;
        for row in &rows {
            let parsed = parse_applied_effect(vm, row, WHAT)?;
            if matches!(
                parsed.effect_data.effect.target,
                EffectTarget::Allies | EffectTarget::Enemies | EffectTarget::All | EffectTarget::Pets
            ) {
                return Err(NotYet::not_read(
                    format!(
                        "{WHAT}: checking opinion-scanned TARGET_{} targets on another instigator's skill",
                        parsed.effect_data.effect.target.label()
                    ),
                    RECORD,
                )
                .into());
            }
        }
    }

    for s in to_refresh {
        ensure_resident(vm, s, WHAT)?;
        if read_skill_state(vm, s, WHAT)? == SkillState::Deactivated {
            continue;
        }
        if let Some(f) = loaded_method_of(vm, s, "ForceRefresh", WHAT)? {
            vm.call(f, Some(s), Vec::new())?;
        } else {
            skill_force_refresh(vm, s)?;
        }
    }
    Ok(())
}

fn manager_refresh_affecting_instigator_native(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let manager = this(c, MANAGER_REFRESH_AFFECTING_INSTIGATOR)?;
    let inst = arg_opt_obj(c, 0, MANAGER_REFRESH_AFFECTING_INSTIGATOR)?;
    manager_refresh_affecting_instigator(c.vm, manager, inst)?;
    Ok(Value::None)
}

/// `SkillEffectManager.ActivateSkill(Instigator, Definition, AdditionalTarget, Grade)` in `ParityMode::Off` (§4,
/// UNVERIFIED): defers when `bAllowSkillActivation` is false; enforces non-None `Definition`, non-None `Instigator`,
/// and `DoesSkillPassMinGradeTest`; applies NO native stack/instance cap; initializes and appends the new `Skill`; for
/// `SKILL_TYPE_Kill` (3) calls `RefreshSkillsForInstigator(Instigator)` BEFORE `Skill.Activate()`.
pub fn manager_activate_skill(
    vm: &mut Vm,
    manager: ObjRef,
    instigator: Option<ObjRef>,
    definition: Option<ObjRef>,
    additional_target: Option<ObjRef>,
    grade: i32,
) -> Result<bool, VmError> {
    with_partial_writes(vm, |vm| {
        manager_activate_skill_inner(vm, manager, instigator, definition, additional_target, grade)
    })
}

fn manager_activate_skill_inner(
    vm: &mut Vm,
    manager: ObjRef,
    instigator: Option<ObjRef>,
    definition: Option<ObjRef>,
    additional_target: Option<ObjRef>,
    grade: i32,
) -> Result<bool, VmError> {
    const WHAT: &str = "WillowGame.SkillEffectManager.ActivateSkill";
    ensure_resident(vm, manager, WHAT)?;
    let allow = read_opt_bool(vm, manager, "bAllowSkillActivation", WHAT)?.map_or(true, |(_, b)| b);
    if !allow {
        let _ = defer_activate_skill(
            vm,
            manager,
            instigator,
            definition,
            additional_target,
            grade,
            Value::Delegate(None),
        )?;
        return Ok(false);
    }
    let (Some(inst), Some(def)) = (instigator, definition) else {
        return Ok(false);
    };
    ensure_resident(vm, inst, WHAT)?;
    ensure_resident(vm, def, WHAT)?;
    let (_, subject) = read_bool(vm, def, "bSubjectToGradeRules", WHAT)?;
    if !passes_min_grade_test(subject, grade) {
        return Ok(false);
    }
    let skill_type = parse_skill_type(vm, def, WHAT)?;

    // Resolve Skill class: `Definition.SkillClass` if declared and non-None (strict `PropKind::Class` and
    // `Value::Class` with load-free `WillowGame.Skill` ancestry validation), else `WillowGame.Skill`.
    let default_skill_class = || {
        vm.space
            .classes
            .by_path("WillowGame.Skill")
            .ok_or_else(|| script_error(WHAT, "WillowGame.Skill class is not registered"))
    };
    let skill_class = match opt_prop_scalar(vm, def, "SkillClass", WHAT)? {
        Some((p, decl)) => {
            if !matches!(decl.kind, PropKind::Class { .. }) {
                return Err(script_error(WHAT, "Definition.SkillClass is not declared as a class reference"));
            }
            let cid = match vm.space.read(def, PropAddr::scalar(p))? {
                Value::Class(Some(cid)) => *cid,
                Value::Class(None) | Value::None => default_skill_class()?,
                other => {
                    return Err(script_error(
                        WHAT,
                        format!("Definition.SkillClass holds {}, not a class reference", other.kind_name()),
                    ));
                }
            };
            if !class_is_a(&vm.space, cid, "WillowGame.Skill") {
                let class_name = vm
                    .space
                    .classes
                    .get_layout(cid)
                    .map_or_else(|| format!("{cid:?}"), |l| l.path().as_str().to_string());
                return Err(script_error(
                    WHAT,
                    format!("Definition.SkillClass {class_name} is not a subclass of WillowGame.Skill"),
                ));
            }
            cid
        }
        None => default_skill_class()?,
    };
    if !vm.space.classes.get_layout(skill_class).is_some_and(|l| l.is_defined()) {
        let class_name = vm
            .space
            .classes
            .get_layout(skill_class)
            .map_or_else(|| format!("{skill_class:?}"), |l| l.path().as_str().to_string());
        return Err(script_error(
            WHAT,
            format!("Definition.SkillClass {class_name} has no defined layout"),
        ));
    }

    let (active_prop, existing) = read_obj_array(vm, manager, "ActiveSkills", WHAT)?;
    let mut probe_active = existing.iter().copied().map(Value::Object).collect::<Vec<_>>();
    probe_active.push(Value::Object(None));
    check_write(vm, manager, active_prop, &Value::array(probe_active), WHAT)?;

    // Preflight post-write script calls (`RefreshSkillsForInstigator` and `Skill.Activate`) BEFORE instantiating
    // the skill or mutating `ActiveSkills`.
    let kill_refresh_fn = if skill_type == SkillType::Kill {
        let f = loaded_method_of(vm, manager, "RefreshSkillsForInstigator", WHAT)?;
        if let Some(f) = f {
            vm.check_call(f, vec![Value::Object(Some(inst))])?;
        }
        f
    } else {
        None
    };
    let activate_fn = match vm.find_loaded_method(skill_class, "Activate", None) {
        Some(Some(f)) => {
            vm.check_call(f, Vec::new())?;
            Some(f)
        }
        Some(None) => None,
        None => {
            let class_name = vm
                .space
                .classes
                .get_layout(skill_class)
                .map_or_else(|| format!("{skill_class:?}"), |l| l.path().as_str().to_string());
            return Err(NotYet::not_read(
                format!("{WHAT}: {class_name}.Activate code is not loaded (a load is a write)"),
                RECORD,
            )
            .into());
        }
    };

    let next_idx = existing.len();
    let skill_name = format!("Skill_{next_idx}");
    let skill = vm.instantiate(skill_class, &skill_name)?;

    if !skill_initialize(vm, skill, def, inst, additional_target, grade)? {
        return Ok(false);
    }

    let mut updated = existing
        .into_iter()
        .map(Value::Object)
        .collect::<Vec<_>>();
    updated.push(Value::Object(Some(skill)));
    let arr = Value::array(updated);
    check_write(vm, manager, active_prop, &arr, WHAT)?;
    vm.space.write(manager, PropAddr::scalar(active_prop), arr)?;

    // §4: for Kill skills, call RefreshSkillsForInstigator(Instigator) BEFORE invoking Skill.Activate().
    if skill_type == SkillType::Kill {
        if let Some(f) = kill_refresh_fn {
            vm.call(f, Some(manager), vec![Value::Object(Some(inst))])?;
        } else {
            manager_refresh_for_instigator(vm, manager, Some(inst))?;
        }
    }

    if let Some(f) = activate_fn {
        match vm.call(f, Some(skill), Vec::new())?.ret {
            Value::Bool(b) => Ok(b),
            other => Err(script_error(WHAT, format!("Skill.Activate returned {}, not a bool", other.kind_name()))),
        }
    } else {
        skill_activate(vm, skill)
    }
}

/// `SkillEffectManager.DeactivateSkill(Instigator, Definition, bIgnoreInstigator)` in `ParityMode::Off` (§4,
/// UNVERIFIED): searches `ActiveSkills` in order, deactivates ONLY the first matching non-Deactivated entry, and stops
/// (leaving pruning to the manager tick).
pub fn manager_deactivate_skill(
    vm: &mut Vm,
    manager: ObjRef,
    instigator: Option<ObjRef>,
    definition: Option<ObjRef>,
    ignore_instigator: bool,
) -> Result<bool, VmError> {
    with_partial_writes(vm, |vm| {
        manager_deactivate_skill_inner(vm, manager, instigator, definition, ignore_instigator)
    })
}

fn manager_deactivate_skill_inner(
    vm: &mut Vm,
    manager: ObjRef,
    instigator: Option<ObjRef>,
    definition: Option<ObjRef>,
    ignore_instigator: bool,
) -> Result<bool, VmError> {
    const WHAT: &str = "WillowGame.SkillEffectManager.DeactivateSkill";
    ensure_resident(vm, manager, WHAT)?;
    let (_, skills) = read_obj_array(vm, manager, "ActiveSkills", WHAT)?;
    for s in skills.into_iter().flatten() {
        ensure_resident(vm, s, WHAT)?;
        let st = read_skill_state(vm, s, WHAT)?;
        if st == SkillState::Deactivated {
            continue;
        }
        let (_, d) = read_obj(vm, s, "Definition", WHAT)?;
        if d != definition {
            continue;
        }
        if !ignore_instigator {
            let (_, owner) = read_obj(vm, s, "SkillInstigator", WHAT)?;
            if owner != instigator {
                continue;
            }
        }
        if let Some(f) = loaded_method_of(vm, s, "Deactivate", WHAT)? {
            vm.call(f, Some(s), Vec::new())?;
        } else {
            skill_deactivate(vm, s)?;
        }
        return Ok(true);
    }
    Ok(false)
}
