//! Owner: lane IMPL-STAGE15-AND-DIALOG-TEMPLATES (decision 2026-12-04-15), extended by lane
//! IMPL-COMBAT-DIALOG-TRIGGER-EVENT (`GearboxFramework.GearboxDialogComponent.TriggerEvent`) and lane
//! IMPL-DIALOG-GROUP-TRIGGER-OFF (hub ruling `2026-12-04-23`, extending `2026-12-04-05`).
//! `WillowDialogGlobalsDefinition.TriggerTemplateEvent`, `StaticTriggerTemplateEvent`, and
//! `GearboxDialogComponent.TriggerEvent` in `ParityMode::Off`.
//! AI-assisted (Antigravity / Gemini 4 Neon).
//!
//! **Clean room.** Implemented from `docs/verification/NATIVE_DIALOG_TEMPLATE_AND_LOOT_GAMESTAGE.md` (#833, section 1),
//! `docs/verification/NATIVE_GUN_SHOTS_AND_DIALOG_GROUP.md` (#845, sections 5-6 and 8),
//! `docs/verification/NATIVE_DIALOG.md` (lines 265 and 280), hub ruling `2026-12-04-11`, and hub ruling
//! `2026-12-04-23` alone; this lane did not read the executable, `local/analysis/`, Ghidra or REA output.
//! **Every rule is UNVERIFIED in the running game.** Reference binds nothing.
//!
//! Strictly read-only, load-free, and dispatch-free on every accepted branch:
//! - `EventTag` is None -> immediate no-op (zero reads, zero writes) on template events;
//! - `StaticTriggerTemplateEvent`: resolves `WorldQuery::globals()` -> `TheGlobalsDefinition` -> `Dialog` (cast to
//!   `WillowDialogGlobalsDefinition`), returning immediately with zero writes if any link is absent or the cast fails
//!   (non-resident link is `NotRead`, wrong declaration or `array_dim != 1` is `VmError::Script`), then runs
//!   `TriggerTemplateEvent`;
//! - `TriggerTemplateEvent`: receiver and `EventTag` resident (`NotRead`), receiver a `WillowDialogGlobalsDefinition`
//!   (`VmError::Script`); reads scalar `DefaultTemplateGroup` (None -> exact no-op; non-resident -> `NotRead`); looks
//!   up `WorldQuery::globals()` -> scalar `TheDialogManager` (absent, None, or not a `WillowDialogManager` -> exact
//!   no-op; non-resident -> `NotRead`);
//! - when both `DefaultTemplateGroup` and a resident `WillowDialogManager` are non-None:
//!   - default (opt-in off): typed `NotRead` ([`LIVE_DIALOG_MANAGER`], hub ruling `2026-12-04-11`);
//!   - explicit Off opt-in ([`HeadlessTemplateDialogChatter`] via [`enable_headless_template_dialog_chatter`], or
//!     [`crate::bleed_natives::HeadlessPresentation`], hub ruling `2026-12-04-23` extending `2026-12-04-05`): logs
//!     [`TRIGGER_TEMPLATE_HEADLESS_LINE`] as a fire-and-forget headless chatter stand-in and returns `Ok(())` with zero
//!     heap writes, loads, or RNG draws. General `TriggerGroupEvent` remains strict.
//! - `GearboxDialogComponent.TriggerEvent(EventTag, optional Other, optional ObjectParameter, optional TemplateEventData)`
//!   (single shared binding owned by `ow-combat`, with `ow-mission`'s director route registered via
//!   [`route_component_trigger_event`] so both packs compose in either registration order with zero shadows):
//!   - in `ParityMode::Reference`, [`register`] binds nothing and a routed `ow-mission` body handles every call as before;
//!   - in `ParityMode::Off`, receiver residency + `GearboxDialogComponent` class check and reflected parameter
//!     validation (below) run BEFORE dispatching: calls whose receiver matches the routed mission director's component
//!     then dispatch to the mission body, and all other receivers run the combat `bEnabled`/absent-manager gate;
//!   - receiver resident (`NotRead`) and a `GearboxFramework.GearboxDialogComponent` (`VmError::Script`);
//!   - `EventTag` (`arg(0)`) is required and any supplied optional args `1..=3` (`Other`, `ObjectParameter`,
//!     `TemplateEventData`) must have a scalar object parameter declaration (`array_dim == 1`, `PropKind::Object`, even
//!     when `None` is supplied) and, when non-None, an object whose class is a child of the reflected parameter class
//!     (`GearboxDialogEventTag`, `Engine.Actor`, `Core.Object`, `GearboxDialogEventData` in cooked `GearboxFramework.upk`),
//!     checked load-free via `ClassTable::is_child_of` (`VmError::Script` on mismatch);
//!   - `EventTag == None` -> exact no-op returning `Value::Object(None)`;
//!   - otherwise resolves `WorldQuery::globals()` -> scalar `TheDialogManager` (absent `WorldQuery`, `globals() == None`,
//!     or `TheDialogManager == None` -> exact no-op returning `Value::Object(None)`; non-resident globals or manager ->
//!     `NotRead`; resident `TheDialogManager` must be a `GearboxFramework.GearboxDialogManager` declaring scalar bool
//!     `bEnabled` with `array_dim == 1`: `bEnabled == false` -> exact no-op returning `Value::Object(None)`;
//!     `bEnabled == true` -> typed `NotRead` [`LIVE_COMPONENT_TRIGGER_EVENT`]).

use std::rc::Rc;

use ow_core::{NotYet, ParityMode};
use ow_object::ids::{ObjRef, PropAddr};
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

/// Setup harness-input log line for [`enable_headless_template_dialog_chatter`] (hub ruling `2026-12-04-23`).
pub const HEADLESS_TEMPLATE_CHATTER_INPUT: &str =
    "harness input: the world turns on headless template dialog chatter stand-in for void TriggerTemplateEvent / \
     StaticTriggerTemplateEvent over a live WillowDialogManager (hub ruling 2026-12-04-23, extending 2026-12-04-05; UNVERIFIED)";

/// Per-call harness-input log line when void template chatter skips a live `WillowDialogManager` under opt-in.
pub const TRIGGER_TEMPLATE_HEADLESS_LINE: &str =
    "harness input: WillowDialogGlobalsDefinition.TriggerTemplateEvent skipped fire-and-forget template chatter over \
     live WillowDialogManager (headless presentation stand-in, hub ruling 2026-12-04-23; UNVERIFIED)";

/// Explicit Off-only VM service enabling the fire-and-forget headless template dialog chatter stand-in for
/// `TriggerTemplateEvent` / `StaticTriggerTemplateEvent` (hub ruling `2026-12-04-23`, extending `2026-12-04-05`).
#[derive(Debug, Clone, Copy, Default)]
pub struct HeadlessTemplateDialogChatter;

/// Enables [`HeadlessTemplateDialogChatter`] in `ParityMode::Off`, logging [`HEADLESS_TEMPLATE_CHATTER_INPUT`].
/// Refuses in `Reference` or if already enabled.
pub fn enable_headless_template_dialog_chatter(vm: &mut Vm) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Err(VmError::Registration {
            key: "HeadlessTemplateDialogChatter".to_string(),
            reason: "headless template dialog chatter stand-in is an Off harness setting; Reference binds nothing",
        });
    }
    vm.add_service(HeadlessTemplateDialogChatter)?;
    vm.log.push(HEADLESS_TEMPLATE_CHATTER_INPUT.to_string());
    Ok(())
}

/// Whether the explicit Off headless template dialog chatter stand-in is active (satisfied by either
/// [`HeadlessTemplateDialogChatter`] or [`crate::bleed_natives::HeadlessPresentation`]).
pub fn headless_template_chatter_enabled(vm: &Vm) -> bool {
    vm.parity == ParityMode::Off
        && (vm.service::<HeadlessTemplateDialogChatter>().is_some()
            || vm.service::<crate::bleed_natives::HeadlessPresentation>().is_some())
}

const WHAT_STATIC: &str = "WillowDialogGlobalsDefinition.StaticTriggerTemplateEvent";
const WHAT_INSTANCE: &str = "WillowDialogGlobalsDefinition.TriggerTemplateEvent";
const WHAT_COMPONENT_TRIGGER: &str = "GearboxDialogComponent.TriggerEvent";
const DIALOG_GLOBALS_CLASS: &str = "WillowGame.WillowDialogGlobalsDefinition";
const DIALOG_MANAGER_CLASS: &str = "WillowGame.WillowDialogManager";
const BASE_DIALOG_MANAGER_CLASS: &str = "GearboxFramework.GearboxDialogManager";
const DIALOG_COMPONENT_CLASS: &str = "GearboxFramework.GearboxDialogComponent";

fn resident(vm: &Vm, o: ObjRef, record: &'static str) -> Result<(), VmError> {
    let x = vm.space.heap.get(o)?;
    let undefined = vm.space.classes.get_layout(x.class).is_none_or(|l| !l.is_defined());
    let short = vm.space.classes.get_layout(x.class).is_some_and(|l| x.slots.len() < l.slot_count() as usize);
    if vm.defs.is_unloaded(&vm.space, o) || vm.defs.is_failed(&vm.space, o) || undefined || short {
        let name = vm.defs.handle_path(o).unwrap_or_else(|| crate::combat_music::path(vm, o));
        return Err(NotYet::not_read(format!("{name}: an object the store has not loaded (a load is a write)"), record).into());
    }
    Ok(())
}

fn scalar_object(vm: &Vm, o: ObjRef, name: &str, what: &str, record: &'static str) -> Result<Option<ObjRef>, VmError> {
    let class = vm.space.heap.get(o)?.class;
    let p = vm.space.prop(class, name).ok_or_else(|| bad(what, format!("declares no {name}")))?;
    match vm.space.classes.decl(p) {
        Some(d) if d.array_dim == 1 && matches!(d.kind, PropKind::Object { .. }) => {}
        other => return Err(bad(what, format!("{name} is declared as {other:?}, not a scalar object"))),
    }
    if vm.defs.is_skipped_or_inherited(&vm.space, o, p) {
        return Err(NotYet::not_read(
            format!("{what}: {}.{name} was skipped on decode (tainted default)", crate::combat_music::path(vm, o)),
            record,
        )
        .into());
    }
    match vm.space.read(o, PropAddr::scalar(p))? {
        Value::Object(r) => Ok(*r),
        other => Err(bad(what, format!("{name} holds {}, not an object", other.kind_name()))),
    }
}

fn scalar_bool(vm: &Vm, o: ObjRef, name: &str, what: &str, record: &'static str) -> Result<bool, VmError> {
    let class = vm.space.heap.get(o)?.class;
    let p = vm.space.prop(class, name).ok_or_else(|| bad(what, format!("declares no {name}")))?;
    match vm.space.classes.decl(p) {
        Some(d) if d.array_dim == 1 && matches!(d.kind, PropKind::Bool) => {}
        other => return Err(bad(what, format!("{name} is declared as {other:?}, not a scalar bool"))),
    }
    if vm.defs.is_skipped_or_inherited(&vm.space, o, p) {
        return Err(NotYet::not_read(
            format!("{what}: {}.{name} was skipped on decode (tainted default)", crate::combat_music::path(vm, o)),
            record,
        )
        .into());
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
    if c.arg_count() < 1 || !c.has(0) {
        return Err(bad(what, "expected EventTag argument"));
    }
    for i in 1..4 {
        if i < c.arg_count() && c.has(i) {
            match c.arg(i)? {
                Value::None | Value::Object(_) | Value::Interface(_) => {}
                other => {
                    return Err(bad(
                        what,
                        format!("argument {i} holds {}, not an object or None", other.kind_name()),
                    ));
                }
            }
        }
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
pub fn trigger_template_event(vm: &mut Vm, dialog_globals: ObjRef, event_tag: Option<ObjRef>) -> Result<(), VmError> {
    let Some(tag) = event_tag else {
        return Ok(());
    };
    resident(vm, dialog_globals, RECORD)?;
    if !is_a(vm, dialog_globals, DIALOG_GLOBALS_CLASS)? {
        return Err(bad(WHAT_INSTANCE, "receiver is not a WillowDialogGlobalsDefinition"));
    }
    resident(vm, tag, RECORD)?;
    let Some(group) = scalar_object(vm, dialog_globals, "DefaultTemplateGroup", WHAT_INSTANCE, RECORD)? else {
        return Ok(());
    };
    resident(vm, group, RECORD)?;
    let Some(globals) = world_globals(vm)? else {
        return Ok(());
    };
    resident(vm, globals, RECORD)?;
    let Some(manager) = scalar_object(vm, globals, "TheDialogManager", WHAT_INSTANCE, RECORD)? else {
        return Ok(());
    };
    resident(vm, manager, RECORD)?;
    if !is_a(vm, manager, DIALOG_MANAGER_CLASS)? {
        return Ok(());
    }
    if headless_template_chatter_enabled(vm) {
        vm.log.push(TRIGGER_TEMPLATE_HEADLESS_LINE.to_string());
        return Ok(());
    }
    Err(NotYet::not_read(LIVE_DIALOG_MANAGER, RECORD).into())
}

/// Core Off rule for `WillowDialogGlobalsDefinition.StaticTriggerTemplateEvent` (module documentation). Read-only, load-free.
pub fn static_trigger_template_event(vm: &mut Vm, event_tag: Option<ObjRef>) -> Result<(), VmError> {
    let Some(tag) = event_tag else {
        return Ok(());
    };
    resident(vm, tag, RECORD)?;
    let Some(globals) = world_globals(vm)? else {
        return Ok(());
    };
    resident(vm, globals, RECORD)?;
    let Some(definition) = scalar_object(vm, globals, "TheGlobalsDefinition", WHAT_STATIC, RECORD)? else {
        return Ok(());
    };
    resident(vm, definition, RECORD)?;
    let Some(dialog) = scalar_object(vm, definition, "Dialog", WHAT_STATIC, RECORD)? else {
        return Ok(());
    };
    resident(vm, dialog, RECORD)?;
    if !is_a(vm, dialog, DIALOG_GLOBALS_CLASS)? {
        return Ok(());
    }
    trigger_template_event(vm, dialog, Some(tag))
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
    let Some(manager) = scalar_object(vm, globals, "TheDialogManager", WHAT_COMPONENT_TRIGGER, RECORD_DIALOG)? else {
        return Ok(None);
    };
    resident(vm, manager, RECORD_DIALOG)?;
    if !is_a(vm, manager, BASE_DIALOG_MANAGER_CLASS)? {
        return Err(bad(WHAT_COMPONENT_TRIGGER, "TheDialogManager is not a GearboxDialogManager"));
    }
    if !scalar_bool(vm, manager, "bEnabled", WHAT_COMPONENT_TRIGGER, RECORD_DIALOG)? {
        return Ok(None);
    }
    Err(NotYet::not_read(LIVE_COMPONENT_TRIGGER_EVENT, RECORD_DIALOG).into())
}

/// Validates parameter `i`'s reflected declaration (`array_dim == 1`, `PropKind::Object { class }`) even when `None`
/// is supplied, and for a non-None object checks its class against the declared class load-free via
/// `ClassTable::is_child_of` (PR #862 r1 finding 2, r2 finding 3).
fn check_reflected_object_arg(c: &NativeCall<'_>, i: usize, obj: Option<ObjRef>, what: &str) -> Result<(), VmError> {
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
    if let Some(obj) = obj {
        let actual = c.vm.space.heap.get(obj)?.class;
        if !c.vm.space.classes.is_child_of(actual, expected) {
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

/// Load-free, write-free validation of receiver and all supplied reflected arguments for
/// `GearboxFramework.GearboxDialogComponent.TriggerEvent` in `Off` (runs before director or combat dispatch, PR #862
/// r2 finding 1 & finding 3).
fn validate_component_trigger_call(c: &NativeCall<'_>) -> Result<(ObjRef, Option<ObjRef>), VmError> {
    let receiver = c.this.ok_or_else(|| bad(WHAT_COMPONENT_TRIGGER, "called without a receiver"))?;
    resident(c.vm, receiver, RECORD_DIALOG)?;
    if !is_a(c.vm, receiver, DIALOG_COMPONENT_CLASS)? {
        return Err(bad(WHAT_COMPONENT_TRIGGER, "receiver is not a GearboxDialogComponent"));
    }
    let tag = arg_event_tag(c, WHAT_COMPONENT_TRIGGER)?;
    check_reflected_object_arg(c, 0, tag, WHAT_COMPONENT_TRIGGER)?;
    for i in 1..=3 {
        if c.has(i) {
            let obj = arg_optional_object(c, i, WHAT_COMPONENT_TRIGGER)?;
            check_reflected_object_arg(c, i, obj, WHAT_COMPONENT_TRIGGER)?;
        }
    }
    Ok((receiver, tag))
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
    // Off mode: validate receiver and reflected arguments BEFORE director dispatch so malformed calls never mutate
    // mission state (PR #862 r2 finding 1).
    let (receiver, tag) = validate_component_trigger_call(c)?;
    if let Some(m) = mission
        && (m.matches_receiver)(receiver)
    {
        return (m.body)(c);
    }
    Ok(Value::Object(component_trigger_event(c.vm, receiver, tag)?))
}

enum TriggerBindOutcome {
    Owned,
    Absent,
    NotNative,
    ForeignOwner,
}

/// Makes [`component_trigger_event_native`] the binding of `GearboxDialogComponent.TriggerEvent` when nothing else
/// owns it. Preserves real `find_function` lookup/load errors unchanged (PR #862 r2 finding 2): when `required` is
/// false, only confirmed absence (no code layer, `GearboxFramework` package absent, or class/function export absent)
/// returns `Ok(TriggerBindOutcome::Absent)`; when `required` is true, `Vm::find_function` errors propagate verbatim.
fn own_component_trigger_event(vm: &mut Vm, required: bool) -> Result<TriggerBindOutcome, VmError> {
    if vm.service::<DialogTriggerRoute>().is_some() {
        return Ok(TriggerBindOutcome::Owned);
    }
    let id = if required {
        vm.find_function(COMPONENT_TRIGGER_EVENT)?
    } else if vm.defs.packages().root().as_os_str().is_empty() {
        match vm.find_function_if_any(COMPONENT_TRIGGER_EVENT)? {
            Some(id) => id,
            None => return Ok(TriggerBindOutcome::Absent),
        }
    } else {
        // Distinguish confirmed missing `GearboxFramework.upk` from real package load/corruption errors before
        // consulting the package store; still allow a manually declared in-memory `TriggerEvent` when the package
        // file is absent.
        let pkg = ow_core::PackageName::parse("GearboxFramework")
            .map_err(|e| bad(COMPONENT_TRIGGER_EVENT, format!("invalid package name: {e}")))?;
        let pkg_present = {
            let (_, store) = vm.defs.code_mut();
            match store.load(&pkg) {
                Ok(_) => true,
                Err(ow_package::store::StoreError::PackageNotFound(_)) => false,
                Err(e) => return Err(bad(COMPONENT_TRIGGER_EVENT, format!("{e}"))),
            }
        };
        if pkg_present {
            match vm.find_function_if_any(COMPONENT_TRIGGER_EVENT)? {
                Some(id) => id,
                None => return Ok(TriggerBindOutcome::Absent),
            }
        } else {
            match vm.find_function_if_any(COMPONENT_TRIGGER_EVENT) {
                Ok(Some(id)) => id,
                Ok(None) | Err(_) => return Ok(TriggerBindOutcome::Absent),
            }
        }
    };
    if !vm.function(id).is_some_and(|d| d.is_native()) {
        return Ok(TriggerBindOutcome::NotNative);
    }
    if vm.is_bound(id) {
        return Ok(TriggerBindOutcome::ForeignOwner);
    }
    vm.register_native_for(id, Rc::new(component_trigger_event_native))?;
    vm.add_service(DialogTriggerRoute::default())?;
    Ok(TriggerBindOutcome::Owned)
}

/// Routes `ow-mission`'s `GearboxFramework.GearboxDialogComponent.TriggerEvent` handler through `ow-combat`'s single
/// binding (PR #862 r1 finding 1, r2 findings 1–2): in `Off`, receiver and reflected argument validation runs first,
/// then calls whose receiver satisfies `matches_receiver` dispatch to `body` and non-matching receivers run the combat
/// `bEnabled`/absent-manager gate, regardless of registration order; in `Reference`, `body` handles every call
/// unchanged. Propagates `Vm::find_function` lookup/load errors verbatim, and returns `VmError::Registration` if the
/// function is non-native, bound by another owner, or already routed by `ow-mission`.
pub fn route_component_trigger_event(
    vm: &mut Vm,
    matches_receiver: Rc<dyn Fn(ObjRef) -> bool>,
    body: NativeFn,
) -> Result<(), VmError> {
    match own_component_trigger_event(vm, true)? {
        TriggerBindOutcome::Owned => {}
        TriggerBindOutcome::Absent => {
            return Err(VmError::Registration {
                key: COMPONENT_TRIGGER_EVENT.to_string(),
                reason: "not declared",
            });
        }
        TriggerBindOutcome::NotNative => {
            return Err(VmError::Registration {
                key: COMPONENT_TRIGGER_EVENT.to_string(),
                reason: "not a native function",
            });
        }
        TriggerBindOutcome::ForeignOwner => {
            return Err(VmError::Registration {
                key: COMPONENT_TRIGGER_EVENT.to_string(),
                reason: "already bound by another owner",
            });
        }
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
    let _ = own_component_trigger_event(vm, false)?;
    Ok(())
}

#[cfg(test)]
#[path = "dialog_templates_tests.rs"]
mod tests;
