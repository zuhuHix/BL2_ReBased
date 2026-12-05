//! Owner: lane IMPL-STAGE15-AND-DIALOG-TEMPLATES (decision 2026-12-04-15), extended by lane
//! IMPL-COMBAT-DIALOG-TRIGGER-EVENT (`GearboxFramework.GearboxDialogComponent.TriggerEvent`).
//! `WillowDialogGlobalsDefinition.TriggerTemplateEvent`, `StaticTriggerTemplateEvent`, and
//! `GearboxDialogComponent.TriggerEvent` in `ParityMode::Off`.
//! AI-assisted (Antigravity / Gemini 4 Neon).
//!
//! **Clean room.** Implemented from `docs/verification/NATIVE_DIALOG_TEMPLATE_AND_LOOT_GAMESTAGE.md` (#833, section 1),
//! hub ruling `2026-12-04-11`, and `docs/verification/NATIVE_DIALOG.md` (lines 265 and 280) alone; this lane did not
//! read the executable, `local/analysis/`, Ghidra or REA output. **Every rule is UNVERIFIED in the running game.**
//! Reference binds nothing.
//!
//! Strictly read-only, load-free, and dispatch-free on every accepted branch:
//! - `EventTag` is None -> immediate no-op (zero reads, zero writes) on template events;
//! - `StaticTriggerTemplateEvent`: resolves `WorldQuery::globals()` -> `TheGlobalsDefinition` -> `Dialog` (cast to
//!   `WillowDialogGlobalsDefinition`), returning immediately with zero writes if any link is absent or the cast fails
//!   (non-resident link is `NotRead`, wrong declaration or `array_dim != 1` is `VmError::Script`), then runs
//!   `TriggerTemplateEvent`;
//! - `TriggerTemplateEvent`: receiver resident (`NotRead`) and a `WillowDialogGlobalsDefinition` (`VmError::Script`);
//!   reads scalar `DefaultTemplateGroup` (None -> exact no-op); looks up `WorldQuery::globals()` -> scalar
//!   `TheDialogManager` (absent, None, or not a `WillowDialogManager` -> exact no-op; non-resident -> `NotRead`);
//! - when both `DefaultTemplateGroup` and a resident `WillowDialogManager` are non-None -> typed `NotRead`
//!   ([`LIVE_DIALOG_MANAGER`], per hub ruling `2026-12-04-11`: no headless stand-in over a live dialog manager);
//! - `GearboxDialogComponent.TriggerEvent(EventTag, optional Other, optional ObjectParameter, optional TemplateEventData)`
//!   (single shared binding owned by `ow-combat`, with `ow-mission`'s director route registered via
//!   [`route_component_trigger_event`] so both packs compose in either registration order with zero shadows):
//!   - in `ParityMode::Reference`, [`register`] binds nothing and a routed `ow-mission` body handles every call as before;
//!   - in `ParityMode::Off`, calls whose receiver matches the routed mission director's component dispatch to the mission
//!     body; all other receivers run the combat gate below:
//!   - receiver resident (`NotRead`) and a `GearboxFramework.GearboxDialogComponent` (`VmError::Script`);
//!   - `EventTag` (`arg(0)`) is required and any supplied optional args `1..=3` (`Other`, `ObjectParameter`,
//!     `TemplateEventData`) must be `None` or an object whose class is a subclass of the reflected parameter class
//!     (`GearboxDialogEventTag`, `Engine.Actor`, `Core.Object`, `GearboxDialogEventData` in cooked `GearboxFramework.upk`),
//!     checked load-free on the object's class (`VmError::Script` on mismatch);
//!   - `EventTag == None` -> exact no-op returning `Value::Object(None)`;
//!   - otherwise resolves `WorldQuery::globals()` -> scalar `TheDialogManager` (absent `WorldQuery`, `globals() == None`,
//!     or `TheDialogManager == None` -> exact no-op returning `Value::Object(None)`; non-resident globals or manager ->
//!     `NotRead`; resident `TheDialogManager` must be a `GearboxFramework.GearboxDialogManager` declaring scalar bool
//!     `bEnabled` with `array_dim == 1`: `bEnabled == false` -> exact no-op returning `Value::Object(None)`;
//!     `bEnabled == true` -> typed `NotRead` [`LIVE_COMPONENT_TRIGGER_EVENT`]).

use std::rc::Rc;

use ow_core::{NotYet, ParityMode};
use ow_object::ids::{ClassId, ObjRef, PropAddr};
use ow_object::layout::PropKind;
use ow_object::value::Value;
use ow_vm::api::{NativeCall, NativeFn, Vm};
use ow_vm::error::VmError;
use ow_world::query::WorldQuery;

use crate::combat_music::{bad, is_a};
use crate::hit::bind_fn;

/// The record of the template-event rules.
pub const RECORD: &str = "docs/verification/NATIVE_DIALOG_TEMPLATE_AND_LOOT_GAMESTAGE.md (section 1)";
/// The record of `GearboxDialogComponent.TriggerEvent` (lines 265 and 280).
pub const RECORD_DIALOG: &str = "docs/verification/NATIVE_DIALOG.md";
pub const STATIC_TRIGGER_TEMPLATE_EVENT: &str = "WillowGame.WillowDialogGlobalsDefinition.StaticTriggerTemplateEvent";
pub const TRIGGER_TEMPLATE_EVENT: &str = "WillowGame.WillowDialogGlobalsDefinition.TriggerTemplateEvent";
pub const COMPONENT_TRIGGER_EVENT: &str = "GearboxFramework.GearboxDialogComponent.TriggerEvent";

/// Refusal text when both `DefaultTemplateGroup` and a live `WillowDialogManager` are present (hub ruling 2026-12-04-11).
pub const LIVE_DIALOG_MANAGER: &str =
    "WillowDialogGlobalsDefinition.TriggerTemplateEvent: TriggerGroupEvent dispatch with a live WillowDialogManager";
/// Refusal text when `GearboxDialogComponent.TriggerEvent` sees a live `GearboxDialogManager` with `bEnabled = true`.
pub const LIVE_COMPONENT_TRIGGER_EVENT: &str =
    "GearboxDialogComponent.TriggerEvent: live GearboxDialogManager dispatch with bEnabled = true";

const WHAT_STATIC: &str = "WillowDialogGlobalsDefinition.StaticTriggerTemplateEvent";
const WHAT_INSTANCE: &str = "WillowDialogGlobalsDefinition.TriggerTemplateEvent";
const WHAT_COMPONENT_TRIGGER: &str = "GearboxDialogComponent.TriggerEvent";
const DIALOG_GLOBALS_CLASS: &str = "WillowGame.WillowDialogGlobalsDefinition";
const DIALOG_MANAGER_CLASS: &str = "WillowGame.WillowDialogManager";
const BASE_DIALOG_MANAGER_CLASS: &str = "GearboxFramework.GearboxDialogManager";
const DIALOG_COMPONENT_CLASS: &str = "GearboxFramework.GearboxDialogComponent";

fn resident(vm: &Vm, o: ObjRef, record: &'static str) -> Result<(), VmError> {
    let x = vm.space.heap.get(o)?;
    let short = vm.space.classes.get_layout(x.class).is_some_and(|l| x.slots.len() < l.slot_count() as usize);
    if vm.defs.is_unloaded(&vm.space, o) || vm.defs.is_failed(&vm.space, o) || short {
        let name = vm.defs.handle_path(o).unwrap_or_else(|| crate::combat_music::path(vm, o));
        return Err(NotYet::not_read(format!("{name}: an object the store has not loaded (a load is a write)"), record).into());
    }
    Ok(())
}

fn scalar_object(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<Option<ObjRef>, VmError> {
    let class = vm.space.heap.get(o)?.class;
    let p = vm.space.prop(class, name).ok_or_else(|| bad(what, format!("declares no {name}")))?;
    match vm.space.classes.decl(p) {
        Some(d) if d.array_dim == 1 && matches!(d.kind, PropKind::Object { .. }) => {}
        other => return Err(bad(what, format!("{name} is declared as {other:?}, not a scalar object"))),
    }
    match vm.space.read(o, PropAddr::scalar(p))? {
        Value::Object(r) => Ok(*r),
        other => Err(bad(what, format!("{name} holds {}, not an object", other.kind_name()))),
    }
}

fn scalar_bool(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<bool, VmError> {
    let class = vm.space.heap.get(o)?.class;
    let p = vm.space.prop(class, name).ok_or_else(|| bad(what, format!("declares no {name}")))?;
    match vm.space.classes.decl(p) {
        Some(d) if d.array_dim == 1 && matches!(d.kind, PropKind::Bool) => {}
        other => return Err(bad(what, format!("{name} is declared as {other:?}, not a scalar bool"))),
    }
    match vm.space.read(o, PropAddr::scalar(p))? {
        Value::Bool(b) => Ok(*b),
        other => Err(bad(what, format!("{name} holds {}, not a bool", other.kind_name()))),
    }
}

fn world_globals(vm: &Vm) -> Result<Option<ObjRef>, VmError> {
    match vm.service::<WorldQuery>() {
        Some(q) => Ok(q.try_borrow().map_err(|_| VmError::ServiceBorrowed("WorldQuery"))?.globals()),
        None => Ok(None),
    }
}

fn arg_event_tag(c: &NativeCall<'_>, what: &str) -> Result<Option<ObjRef>, VmError> {
    if !c.has(0) {
        return Err(bad(what, "expected EventTag argument"));
    }
    match c.arg(0)? {
        Value::None | Value::Object(None) => Ok(None),
        Value::Object(Some(tag)) => Ok(Some(*tag)),
        other => Err(bad(what, format!("EventTag holds {}, not an object or None", other.kind_name()))),
    }
}

fn arg_optional_object(c: &NativeCall<'_>, i: usize, what: &str) -> Result<Option<ObjRef>, VmError> {
    if !c.has(i) {
        return Ok(None);
    }
    match c.arg(i)? {
        Value::None | Value::Object(None) => Ok(None),
        Value::Object(Some(o)) => Ok(Some(*o)),
        other => Err(bad(what, format!("argument {i} holds {}, not an object or None", other.kind_name()))),
    }
}

/// Core Off rule for `WillowDialogGlobalsDefinition.TriggerTemplateEvent` (module documentation). Read-only, load-free.
pub fn trigger_template_event(vm: &Vm, dialog_globals: ObjRef, event_tag: Option<ObjRef>) -> Result<(), VmError> {
    if event_tag.is_none() {
        return Ok(());
    }
    resident(vm, dialog_globals, RECORD)?;
    if !is_a(vm, dialog_globals, DIALOG_GLOBALS_CLASS)? {
        return Err(bad(WHAT_INSTANCE, "receiver is not a WillowDialogGlobalsDefinition"));
    }
    let Some(_group) = scalar_object(vm, dialog_globals, "DefaultTemplateGroup", WHAT_INSTANCE)? else {
        return Ok(());
    };
    let Some(globals) = world_globals(vm)? else {
        return Ok(());
    };
    resident(vm, globals, RECORD)?;
    let Some(manager) = scalar_object(vm, globals, "TheDialogManager", WHAT_INSTANCE)? else {
        return Ok(());
    };
    resident(vm, manager, RECORD)?;
    if !is_a(vm, manager, DIALOG_MANAGER_CLASS)? {
        return Ok(());
    }
    Err(NotYet::not_read(LIVE_DIALOG_MANAGER, RECORD).into())
}

/// Core Off rule for `WillowDialogGlobalsDefinition.StaticTriggerTemplateEvent` (module documentation). Read-only, load-free.
pub fn static_trigger_template_event(vm: &Vm, event_tag: Option<ObjRef>) -> Result<(), VmError> {
    if event_tag.is_none() {
        return Ok(());
    }
    let Some(globals) = world_globals(vm)? else {
        return Ok(());
    };
    resident(vm, globals, RECORD)?;
    let Some(definition) = scalar_object(vm, globals, "TheGlobalsDefinition", WHAT_STATIC)? else {
        return Ok(());
    };
    resident(vm, definition, RECORD)?;
    let Some(dialog) = scalar_object(vm, definition, "Dialog", WHAT_STATIC)? else {
        return Ok(());
    };
    resident(vm, dialog, RECORD)?;
    if !is_a(vm, dialog, DIALOG_GLOBALS_CLASS)? {
        return Ok(());
    }
    trigger_template_event(vm, dialog, event_tag)
}

/// Core Off rule for `GearboxFramework.GearboxDialogComponent.TriggerEvent` (module documentation;
/// `NATIVE_DIALOG.md` lines 265 and 280, UNVERIFIED in the running game). Read-only, load-free, write-free.
pub fn component_trigger_event(
    vm: &Vm,
    component: ObjRef,
    event_tag: Option<ObjRef>,
) -> Result<Option<ObjRef>, VmError> {
    resident(vm, component, RECORD_DIALOG)?;
    if !is_a(vm, component, DIALOG_COMPONENT_CLASS)? {
        return Err(bad(WHAT_COMPONENT_TRIGGER, "receiver is not a GearboxDialogComponent"));
    }
    if event_tag.is_none() {
        return Ok(None);
    }
    let Some(globals) = world_globals(vm)? else {
        return Ok(None);
    };
    resident(vm, globals, RECORD_DIALOG)?;
    let Some(manager) = scalar_object(vm, globals, "TheDialogManager", WHAT_COMPONENT_TRIGGER)? else {
        return Ok(None);
    };
    resident(vm, manager, RECORD_DIALOG)?;
    if !is_a(vm, manager, BASE_DIALOG_MANAGER_CLASS)? {
        return Err(bad(WHAT_COMPONENT_TRIGGER, "TheDialogManager is not a GearboxDialogManager"));
    }
    if !scalar_bool(vm, manager, "bEnabled", WHAT_COMPONENT_TRIGGER)? {
        return Ok(None);
    }
    Err(NotYet::not_read(LIVE_COMPONENT_TRIGGER_EVENT, RECORD_DIALOG).into())
}

fn is_subclass(vm: &Vm, actual: ClassId, expected: ClassId) -> bool {
    let mut cursor = Some(actual);
    let mut steps = 0;
    while let Some(c) = cursor.filter(|_| steps < 256) {
        if c == expected {
            return true;
        }
        steps += 1;
        cursor = vm.space.classes.get_layout(c).and_then(|l| l.super_class());
    }
    false
}

/// Validates a supplied non-None object argument `i` against the reflected parameter's declared `Object` class
/// without loading `obj` (PR #862 r1 finding 2).
fn check_reflected_object_arg(c: &NativeCall<'_>, i: usize, obj: ObjRef, what: &str) -> Result<(), VmError> {
    let decl = c
        .vm
        .function(c.function)
        .and_then(|f| f.params.get(i))
        .ok_or_else(|| bad(what, format!("no reflected declaration for parameter {i}")))?;
    if decl.array_dim != 1 {
        return Err(bad(what, format!("parameter {i} is a fixed-size array of {}", decl.array_dim)));
    }
    let PropKind::Object { class: expected } = decl.kind else {
        return Err(bad(what, format!("parameter {i} is declared as {:?}, not an object", decl.kind)));
    };
    let actual = c.vm.space.heap.get(obj)?.class;
    if !is_subclass(c.vm, actual, expected) {
        let param_name = c.vm.space.names.text(decl.name);
        let expected_path = c
            .vm
            .space
            .classes
            .get_layout(expected)
            .map_or("<unknown>", |l| l.path().as_str());
        let actual_path = c
            .vm
            .space
            .classes
            .get_layout(actual)
            .map_or("<unknown>", |l| l.path().as_str());
        return Err(bad(
            what,
            format!("argument {i} ({param_name}) has class {actual_path}, expected {expected_path}"),
        ));
    }
    Ok(())
}

/// Shared routing service for `GearboxFramework.GearboxDialogComponent.TriggerEvent` so `ow-combat` and `ow-mission`
/// share one binding regardless of registration order with zero shadows (PR #862 r1 finding 1).
#[derive(Default)]
struct DialogTriggerRoute {
    mission: Option<MissionTriggerRoute>,
}

#[derive(Clone)]
struct MissionTriggerRoute {
    matches_receiver: Rc<dyn Fn(ObjRef) -> bool>,
    body: NativeFn,
}

impl std::fmt::Debug for DialogTriggerRoute {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DialogTriggerRoute")
            .field("mission", &self.mission.is_some())
            .finish()
    }
}

fn combat_trigger_event_call(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let receiver = c.this.ok_or_else(|| bad(WHAT_COMPONENT_TRIGGER, "called without a receiver"))?;
    resident(c.vm, receiver, RECORD_DIALOG)?;
    if !is_a(c.vm, receiver, DIALOG_COMPONENT_CLASS)? {
        return Err(bad(WHAT_COMPONENT_TRIGGER, "receiver is not a GearboxDialogComponent"));
    }
    let tag = arg_event_tag(c, WHAT_COMPONENT_TRIGGER)?;
    if let Some(tag_obj) = tag {
        check_reflected_object_arg(c, 0, tag_obj, WHAT_COMPONENT_TRIGGER)?;
    }
    for i in 1..=3 {
        if let Some(obj) = arg_optional_object(c, i, WHAT_COMPONENT_TRIGGER)? {
            check_reflected_object_arg(c, i, obj, WHAT_COMPONENT_TRIGGER)?;
        }
    }
    Ok(Value::Object(component_trigger_event(c.vm, receiver, tag)?))
}

fn component_trigger_event_native(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let mission = match c.vm.service::<DialogTriggerRoute>() {
        Some(s) => s
            .try_borrow()
            .map_err(|_| VmError::ServiceBorrowed("DialogTriggerRoute"))?
            .mission
            .clone(),
        None => None,
    };
    if c.vm.parity != ParityMode::Off {
        return match mission {
            Some(m) => (m.body)(c),
            None => Err(NotYet::layer_absent(
                "GearboxDialogComponent.TriggerEvent in Reference without the mission bridge's body",
                "ow-mission bridge (route_component_trigger_event)",
                RECORD_DIALOG,
            )
            .into()),
        };
    }
    if let Some(m) = mission
        && let Some(receiver) = c.this
        && (m.matches_receiver)(receiver)
    {
        return (m.body)(c);
    }
    combat_trigger_event_call(c)
}

/// Makes [`component_trigger_event_native`] the binding of `GearboxDialogComponent.TriggerEvent` when nothing else
/// owns it: `Ok(true)` when owned (now or already), `Ok(false)` when not declared or bound by another owner.
fn own_component_trigger_event(vm: &mut Vm) -> Result<bool, VmError> {
    if vm.service::<DialogTriggerRoute>().is_some() {
        return Ok(true);
    }
    let Ok(id) = vm.find_function(COMPONENT_TRIGGER_EVENT) else {
        return Ok(false);
    };
    if !vm.function(id).is_some_and(|d| d.is_native()) || vm.is_bound(id) {
        return Ok(false);
    }
    vm.register_native_for(id, Rc::new(component_trigger_event_native))?;
    vm.add_service(DialogTriggerRoute::default())?;
    Ok(true)
}

/// Routes `ow-mission`'s `GearboxFramework.GearboxDialogComponent.TriggerEvent` handler through `ow-combat`'s single
/// binding (PR #862 r1 finding 1): in `Off`, calls whose receiver satisfies `matches_receiver` dispatch to `body` and
/// non-matching receivers run the combat `bEnabled`/absent-manager gate, regardless of registration order; in
/// `Reference`, `body` handles every call unchanged. Refuses if the function is undeclared, bound by another owner, or
/// already routed by `ow-mission`.
pub fn route_component_trigger_event(
    vm: &mut Vm,
    matches_receiver: Rc<dyn Fn(ObjRef) -> bool>,
    body: NativeFn,
) -> Result<(), VmError> {
    if !own_component_trigger_event(vm)? {
        return Err(VmError::Registration {
            key: COMPONENT_TRIGGER_EVENT.to_string(),
            reason: "not declared, or bound by another owner",
        });
    }
    let service = vm
        .service::<DialogTriggerRoute>()
        .ok_or_else(|| bad("route_component_trigger_event", "no DialogTriggerRoute service"))?;
    let mut slot = service
        .try_borrow_mut()
        .map_err(|_| VmError::ServiceBorrowed("DialogTriggerRoute"))?;
    if slot.mission.is_some() {
        return Err(VmError::Registration {
            key: COMPONENT_TRIGGER_EVENT.to_string(),
            reason: "duplicate mission dialog trigger route",
        });
    }
    slot.mission = Some(MissionTriggerRoute { matches_receiver, body });
    Ok(())
}

/// Binds `StaticTriggerTemplateEvent`, `TriggerTemplateEvent`, and `GearboxDialogComponent.TriggerEvent` in Off
/// (shared owner with `ow-mission`'s [`route_component_trigger_event`]). Reference binds nothing.
pub fn register(vm: &mut Vm) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Ok(());
    }
    bind_fn(vm, STATIC_TRIGGER_TEMPLATE_EVENT, |c| {
        let tag = arg_event_tag(c, WHAT_STATIC)?;
        static_trigger_template_event(c.vm, tag)?;
        Ok(Value::None)
    })?;
    bind_fn(vm, TRIGGER_TEMPLATE_EVENT, |c| {
        let receiver = c.this.ok_or_else(|| bad(WHAT_INSTANCE, "called without a receiver"))?;
        let tag = arg_event_tag(c, WHAT_INSTANCE)?;
        trigger_template_event(c.vm, receiver, tag)?;
        Ok(Value::None)
    })?;
    let _ = own_component_trigger_event(vm)?;
    Ok(())
}

#[cfg(test)]
#[path = "dialog_templates_tests.rs"]
mod tests;
