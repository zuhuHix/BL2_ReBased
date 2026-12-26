//! Owner: lane W5-BEHAVIOR. The behavior kernel over one decoded provider: sequence enabling, event dispatch, behavior
//! threads, output links, delayed links and latent behaviors. AI-assisted (Claude Code). The port of the run half of
//! `src/behavior.cpp` (`BehaviorProvider`).
//!
//! Every rule below is read from the executable (docs/verification/NATIVE_MISSION_DISPATCH.md A1/A2 and
//! docs/verification/NATIVE_BEHAVIOR_POPULATION.md sections C and G) and is **UNVERIFIED in the running game**.
//!
//! **A1, firing an event** ([`Provider::fire_event`]). Every enabled sequence is visited in provider order; in it,
//! every event entry whose name matches (not only the first) is gated: skipped when `bEnabled` is false, when
//! `MaxTriggerCount > 0` and the trigger count has reached it, or when it has fired before and less than
//! `ReTriggerDelay` seconds have passed. Otherwise its count goes up, its time is set, its output variables are
//! published, and its links are walked in data order: a link is taken when the caller's link-id filter is -1 or equals
//! the link's id, and starts a thread due at now + `ActivateDelay`. A due thread runs at once, depth-first, before the
//! next link is considered. `FilterObject` is not evaluated (G3: the callers read pass no filter callback).
//!
//! **A2, running a thread.** Behaviors run until the thread ends or waits, at most 60 per call (a capped thread waits
//! for the next [`Provider::tick`]; what the game does with it was read only as "continues on the next runner pass").
//! A behavior's handler (`crate::registry`) returns the ids it selected; -1 is appended when the behavior's
//! `Context.bSupportsDefaultOutputLink` is set. For each id in order, every link of the behavior with that id is
//! selected, in data order; links with other ids are not followed. The first selected link continues this thread
//! (after its delay), every other one starts a new thread first. No deduplication: a behavior reached twice runs twice.
//! A runaway guard ends a public call after 10,000 behaviors (`behavior execution limit exceeded`, the waiting
//! threads dropped): the C++ guard, not a game rule.
//!
//! **Depth-first without recursion.** The C++ runs a started thread by recursion, so package data (a behavior that
//! links back to itself twice) drives the recursion up to the 10,000-behavior guard, deeper than a Rust stack takes.
//! Here a public call keeps an explicit stack of work (a link taken, the next behavior of a thread, a thread waiting on
//! its first link's delay, a latent behavior's wait) and always runs the most recently pushed item first. A behavior's
//! follow-up is pushed in reverse of the order the C++ performs it (the continuation or the wait first, then the other
//! selected links from last to first), so the operations happen in the C++ order: the same trace, the same parks and
//! the same order numbers. A handler that calls back into the kernel (a nested event) drains only the work it adds.
//!
//! **Latent behaviors** (G2). A handler may set [`RunInfo::wait`]: its selected links all start new threads now, and
//! the behavior runs again on this thread at [`ow_vm::latent::kernel_resume_at`] (`now + max(wait, 1/60)`), with
//! `initial_run` false and the same `state`. A negative wait means finished.
//!
//! **G1 is applied only in part, as in the C++.** The record ends every thread of a sequence that is no longer
//! enabled, at its start and before each behavior. Here only a resumed latent thread of a disabled sequence ends
//! without running. A thread waiting on a delayed link and a thread parked by the 60-behavior cap still run after
//! their sequence was disabled, and a running thread is not stopped between behaviors. That is the C++ behaviour,
//! kept for parity; the record's rule is UNVERIFIED in the game and an open item (decision 2026-11-15-30).
//!
//! **Section C, enabling.** Enabling a sequence fires `OnBehaviorSequenceEnabled` on it after its enabled bit is set;
//! disabling fires `OnBehaviorSequenceDisabled` before the bit is cleared. Enabling a sequence with
//! `bSequenceEnabledMutex` first disables one other enabled sequence of the provider that has it (at most one).
//! [`Provider::register_consumer`] (`IntializeBehaviorProviderForConsumer` pass 1) disables every sequence, then enables
//! each one with `bEnabledOnSpawn` in order. Sequences are addressed by name; every sequence of that name is changed,
//! as the C++ does.
//!
//! **Time.** The kernel keeps its own time ([`Provider::now`], seconds as a double), advanced by [`Provider::tick`];
//! due threads run in due-time order and time advances to each due time, so a thread that parks during the call and
//! falls due before its end runs in the same call. A thread parked at the current time (the 60-behavior cap) waits for
//! the next call. Which clock the game's kernel reads is UNVERIFIED.
//!
//! **An N9 exception** (architecture 5.1). Game time is to come only from `Vm::clock`; this kernel keeps the C++
//! provider's own `f64` time, for parity with `--behavior-run`'s `tick:<s>` steps. Moving it onto `Vm::clock` is a
//! follow-up; [`Provider::tick`] already takes `&mut Vm`, so the switch changes no signature.
//!
//! **Context objects and input bindings** (G2, read coarsely). The objects a behavior runs on ([`Provider::contexts`])
//! are those of its Context-type variable link, else the consumer's own object. Before a handler runs, each Input link
//! whose property is a `...BehaviorContextData` struct gets the first linked object in its `ContextObject` and its
//! `BehaviorContext` selector set to 4 (`UseContextObject`); after the run `ContextObject` is None again and the
//! selector stays 4 (the C++ reading, NATIVE_BEHAVIOR_CONTEXT.md). The kernel runs on the behavior definitions the
//! store loaded, so these writes land on the shared definition object, as the record says the game's runner writes
//! the shared behavior object and clears it after (the C++ ran on a per-provider copy). The game's per-thread copy of a
//! latent behavior is the handler's `state` here.
//!
//! **Errors.** A handler, a boundary description or the bind itself may fail; the run then stops with that error
//! (as a C++ exception unwinds), and the properties the bind wrote get their earlier values back first, so a failed
//! run leaves the shared definition as it was. A sequence whose disabled event fails stays enabled.
//!
//! **The behavior's `Outer` is the store's.** The C++ sets each behavior copy's `Outer` to its provider
//! (`src/behavior.cpp`, for `BehaviorHelpers`' outer fallback). The kernel runs on the shared definitions, whose
//! outer is the export's own (the provider, for a behavior cooked as its subobject), and does not rewrite it: forcing
//! one provider as the outer of a definition another provider may share would be wrong.
//!
//! **Names.** Event and sequence names compare case-insensitively (FNames). The C++ compares the texts exactly; the
//! two differ only for a caller that spells a name in another case.

use std::any::Any;
use std::rc::Rc;

use ow_core::{DetMap, Missing, NotYet, ParityMode};
use ow_object::heap::Step;
use ow_object::ids::{ObjRef, PropAddr, PropId};
use ow_object::value::Value;
use ow_vm::api::Vm;
use ow_vm::error::VmError;
use ow_vm::latent::kernel_resume_at;

use crate::provider::{
    self, Behavior, BehaviorError, ProviderData, Variable, VariableLink, stock_path,
};
use crate::registry::{self, Handler, Registry};

pub mod natives;
pub mod run;
pub mod variables;

pub use run::{register_get_behavior_context, require_get_behavior_context};

/// The records of the kernel rules.
pub const RECORD_DISPATCH: &str = "docs/verification/NATIVE_MISSION_DISPATCH.md (A1, A2)";
pub const RECORD_KERNEL: &str = "docs/verification/NATIVE_BEHAVIOR_POPULATION.md (sections C, G)";
/// The record of a script event's `Parameters` (lane IMPL-ACTIVATE-EVENT-PARAMETERS, #549).
pub const RECORD_PARAMETERS: &str = "docs/verification/NATIVE_ACTIVATE_BEHAVIOR_EVENT_PARAMETERS.md";

/// One element of an event's payload (NATIVE_ACTIVATE_BEHAVIOR_EVENT_PARAMETERS.md section 2): the element's
/// `VariableType` name (`BVAR_None` for an element no setter wrote) and, for a `BVAR_Object` element, its object.
/// UNVERIFIED in the running game.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PayloadElement {
    pub var_type: String,
    pub object: Option<ObjRef>,
}

impl PayloadElement {
    /// A `BVAR_Object` element holding `object` (None included).
    pub fn object(object: Option<ObjRef>) -> Self {
        PayloadElement { var_type: "BVAR_Object".to_string(), object }
    }
}

/// An event's payload, by route.
#[derive(Clone, Copy)]
enum Payload<'a> {
    /// No payload: the named outputs are written (the existing route).
    Absent,
    /// The existing object-payload route ([`Provider::fire_event`]): object elements into object variables, any other
    /// target skipped silently.
    Objects(&'a [PayloadElement]),
    /// The script `Parameters` route ([`Provider::fire_event_with`]): the typed binding rule ([`payload_binding`]).
    Typed(&'a [PayloadElement]),
}

impl<'a> Payload<'a> {
    /// The elements and whether the typed rule applies; `None` for no payload.
    fn elements(self) -> Option<(&'a [PayloadElement], bool)> {
        match self {
            Payload::Absent => None,
            Payload::Objects(p) => Some((p, false)),
            Payload::Typed(p) => Some((p, true)),
        }
    }
}

/// What a payload element does to one target variable (section 2, item 3): `Ok(true)` binds the object, `Ok(false)`
/// writes nothing (a type that does not match). The bindings the port does not do are refused: a same-typed bool,
/// int, float or vector is `NotPorted` (the port's variables keep only object values), an attribute or
/// direction-vector variable taking its float or vector is `NotRead`, and a named Kismet variable target is
/// `NotRead`.
fn payload_binding(element: &str, variable: &str) -> Result<bool, NotYet> {
    if variable == "BVAR_NamedKismetVariable" {
        return Err(NotYet::not_read(
            "ActivateBehaviorEventFromScript: a Parameters entry into a Kismet variable",
            RECORD_PARAMETERS,
        ));
    }
    match (element, variable) {
        ("BVAR_Object", "BVAR_Object") => Ok(true),
        (a, b) if a == b && matches!(a, "BVAR_Bool" | "BVAR_Int" | "BVAR_Float" | "BVAR_Vector") => {
            Err(NotYet::not_ported(
                format!("ActivateBehaviorEventFromScript: binding a {a} Parameters entry"),
                RECORD_PARAMETERS,
            ))
        }
        ("BVAR_Float", "BVAR_Attribute") | ("BVAR_Vector", "BVAR_DirectionVector") => Err(NotYet::not_read(
            "ActivateBehaviorEventFromScript: a Parameters entry into an attribute or direction variable",
            RECORD_PARAMETERS,
        )),
        _ => Ok(false),
    }
}

/// Immutable event output variable-link schema of a behavior provider, used for write-free, load-free payload
/// preflight both on cold definitions and while a cached [`Provider`] is lent out on the stack.
#[derive(Debug, Clone)]
pub struct PayloadSchema {
    sequences: Vec<provider::PayloadSequence>,
}

/// Opt-in `ParityMode::Off` VM service permitting `ActivateBehaviorEventFromScript` same-typed scalar/vector
/// `Parameters` entries (`BVAR_Bool`, `BVAR_Int`, `BVAR_Float`, `BVAR_Vector`) to skip binding cleanly instead of
/// returning `NotYet { NotPorted }` (UNVERIFIED in the running game).
///
/// `BVAR_NamedKismetVariable`, `BVAR_Float -> BVAR_Attribute`, and `BVAR_Vector -> BVAR_DirectionVector` (`NotRead`)
/// remain strictly refused even when enabled. Disabled by default and never enabled in `ParityMode::Reference`.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct ScalarPayloadFallbackOff {
    enabled: bool,
    skipped_bindings: u64,
}

impl ScalarPayloadFallbackOff {
    pub const fn is_enabled(&self) -> bool {
        self.enabled
    }

    pub const fn skipped_bindings(&self) -> u64 {
        self.skipped_bindings
    }
}

/// Enables [`ScalarPayloadFallbackOff`] on `vm` in `ParityMode::Off` (UNVERIFIED in the running game).
/// Returns `Ok(false)` and leaves `vm` untouched in `ParityMode::Reference`.
pub fn enable_scalar_payload_fallback_off(vm: &mut Vm) -> Result<bool, VmError> {
    if vm.parity != ParityMode::Off {
        return Ok(false);
    }
    let cell = match vm.service::<ScalarPayloadFallbackOff>() {
        Some(c) => c,
        None => vm.add_service(ScalarPayloadFallbackOff::default())?,
    };
    cell.try_borrow_mut()
        .map_err(|_| VmError::ServiceBorrowed("ow_behavior::kernel::ScalarPayloadFallbackOff"))?
        .enabled = true;
    Ok(true)
}

fn scalar_payload_fallback_enabled(vm: &Vm) -> bool {
    vm.parity == ParityMode::Off
        && vm
            .service::<ScalarPayloadFallbackOff>()
            .and_then(|c| c.try_borrow().ok().map(|f| f.enabled))
            .unwrap_or(false)
}

fn payload_binding_for_vm(
    vm: Option<&Vm>,
    element: &str,
    variable: &str,
    record_skip: bool,
) -> Result<bool, NotYet> {
    match payload_binding(element, variable) {
        Ok(b) => Ok(b),
        Err(n)
            if n.missing == Missing::NotPorted
                && vm.is_some_and(scalar_payload_fallback_enabled) =>
        {
            if record_skip
                && let Some(vm) = vm
                && let Some(cell) = vm.service::<ScalarPayloadFallbackOff>()
                && let Ok(mut fb) = cell.try_borrow_mut()
            {
                fb.skipped_bindings = fb.skipped_bindings.saturating_add(1);
            }
            Ok(false)
        }
        Err(n) => Err(n),
    }
}

impl PayloadSchema {
    /// Checks every sequence event entry matching `event` against `payload` through [`payload_binding`].
    pub fn check_payload(&self, event: &str, payload: &[PayloadElement]) -> Result<(), BehaviorError> {
        self.check_payload_inner(None, event, payload)
    }

    /// Variant of [`PayloadSchema::check_payload`] honoring [`ScalarPayloadFallbackOff`] in `ParityMode::Off`
    /// without mutating telemetry counters (UNVERIFIED).
    pub fn check_payload_with_vm(
        &self,
        vm: &Vm,
        event: &str,
        payload: &[PayloadElement],
    ) -> Result<(), BehaviorError> {
        self.check_payload_inner(Some(vm), event, payload)
    }

    fn check_payload_inner(
        &self,
        vm: Option<&Vm>,
        event: &str,
        payload: &[PayloadElement],
    ) -> Result<(), BehaviorError> {
        for sequence in &self.sequences {
            for entry in &sequence.events {
                if !entry.name.eq_ignore_ascii_case(event) {
                    continue;
                }
                for (connection, vars) in &entry.output_links {
                    let Some(element) = usize::try_from(*connection).ok().and_then(|c| payload.get(c)) else {
                        continue;
                    };
                    for &v in vars {
                        let var_type = sequence.variable_types.get(v).ok_or_else(|| {
                            BehaviorError::Data(format!(
                                "variable index {v} out of range for event {event}"
                            ))
                        })?;
                        payload_binding_for_vm(vm, &element.var_type, var_type, false)
                            .map_err(|n| BehaviorError::Vm(n.into()))?;
                    }
                }
            }
        }
        Ok(())
    }
}

/// Write-free, load-free payload preflight directly against a `BehaviorProviderDefinition` /
/// `AIBehaviorProviderDefinition` handle (resident or unloaded): previews the effective `BehaviorSequences`
/// (including class defaults, struct defaults, archetypes, and pending overlays) and checks every sequence event entry
/// matching `event` against `payload` through [`payload_binding`] (honoring [`ScalarPayloadFallbackOff`] only when
/// explicitly enabled in `ParityMode::Off`) without calling [`Provider::new`] or mutating VM residency.
pub fn check_payload_definition(
    vm: &Vm,
    definition: ObjRef,
    event: &str,
    payload: &[PayloadElement],
) -> Result<(), BehaviorError> {
    let schema = PayloadSchema {
        sequences: provider::decode_payload_schema(vm, definition)?,
    };
    schema.check_payload_with_vm(vm, event, payload)
}

/// Behaviors one thread runs per call before it waits for the next tick (A2).
pub const THREAD_BEHAVIOR_CAP: usize = 60;

/// Behaviors one outermost public call may run (the C++ runaway guard).
pub const CALL_BUDGET: usize = 10_000;

/// Maximum nested re-entrant calls into a single [`Provider`] in `ParityMode::Off` (guards against stack overflow
/// from cyclic mutex sequence toggles or re-entrant event dispatch before [`CALL_BUDGET`] runs out). UNVERIFIED.
pub const MAX_CALL_DEPTH: u32 = 64;

/// The selector `BehaviorContextData.BehaviorContext` is set to for a bound input (`UseContextObject`).
pub const USE_CONTEXT_OBJECT: u8 = 4;

/// Whether a link with `delay` runs its behavior at once rather than parking it: any delay that is not above zero,
/// a NaN included, as the firing has always run it. The firing and [`Provider::certain_first_behavior`] share it
/// (review r2 of #456, item 4).
pub fn starts_now(delay: f64) -> bool {
    delay <= 0.0 || delay.is_nan()
}

/// The event fired on a sequence that was just enabled / is being disabled.
pub const SEQUENCE_ENABLED_EVENT: &str = "OnBehaviorSequenceEnabled";
pub const SEQUENCE_DISABLED_EVENT: &str = "OnBehaviorSequenceDisabled";

/// One behavior of the provider: its sequence index and its index in that sequence.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct BehaviorId {
    pub sequence: usize,
    pub index: usize,
}

/// A behavior's view of its current run (G2 call information, UNVERIFIED). A handler that sets `wait` (not negative)
/// becomes latent (module documentation); `state` survives the wait.
#[non_exhaustive]
#[derive(Clone)]
pub struct RunInfo {
    /// The first run of this behavior in its thread.
    pub initial_run: bool,
    /// The behavior has any output link.
    pub has_linked_outputs: bool,
    /// Seconds to wait before running again; negative means finished.
    pub wait: f64,
    pub state: Option<Rc<dyn Any>>,
}

impl Default for RunInfo {
    fn default() -> Self {
        RunInfo {
            initial_run: true,
            has_linked_outputs: false,
            wait: -1.0,
            state: None,
        }
    }
}

impl std::fmt::Debug for RunInfo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RunInfo")
            .field("initial_run", &self.initial_run)
            .field("has_linked_outputs", &self.has_linked_outputs)
            .field("wait", &self.wait)
            .field("state", &self.state.is_some())
            .finish()
    }
}

/// A behavior reached but not run (a boundary class), with the decoded fields the host needs to run it.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoundaryCall {
    pub event: String,
    pub class: String,
    pub name: String,
    pub sequence: String,
    pub fields: DetMap<String, String>,
}

/// Called with the kernel's time each time [`Provider::tick`] advances it (to a thread's due time, and to the end of
/// the call), before the thread runs.
pub type TimeHook = Rc<dyn Fn(&mut Vm, f64)>;

#[derive(Debug, Clone, Copy, PartialEq)]
struct EventState {
    trigger_count: i32,
    last_trigger_time: f64,
}

#[derive(Clone)]
struct Thread {
    due: f64,
    order: u64,
    sequence: usize,
    behavior: usize,
    event: String,
    resumed: bool,
    state: Option<Rc<dyn Any>>,
}

/// One unit of the runner's work (module documentation, "Depth-first without recursion").
enum Work {
    /// A link taken: parked when it has a delay, else a new thread at its behavior.
    Start {
        s: usize,
        b: usize,
        delay: f64,
        event: String,
    },
    /// The next behavior of a running thread.
    Run {
        s: usize,
        b: usize,
        event: String,
        resumed: bool,
        state: Option<Rc<dyn Any>>,
        ran: usize,
    },
    /// A thread's first selected link has a delay: the thread waits for it.
    ParkAfter {
        delay: f64,
        s: usize,
        b: usize,
        event: String,
    },
    /// A latent behavior waits, after the links it selected have started.
    Wait {
        wait: f64,
        s: usize,
        b: usize,
        event: String,
        state: Option<Rc<dyn Any>>,
    },
}

/// Where a thread is: its behavior, its event, whether it resumes a latent behavior, the latent state, and how
/// many behaviors it ran in this call.
struct ThreadAt {
    s: usize,
    b: usize,
    event: String,
    resumed: bool,
    state: Option<Rc<dyn Any>>,
    ran: usize,
}

/// Snapshot of committed state on a [`Provider`], for detecting whether a failing operation left provider-side
/// mutations behind (a consumed event trigger count, flipped sequence bit, written variable, parked thread, or
/// trace/error/boundary entry).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderMark {
    mutations: u64,
    trace: usize,
    errors: usize,
    not_yet: usize,
    boundary: usize,
    boundary_calls: usize,
    waiting: usize,
}

/// The kernel over one provider (module documentation).
pub struct Provider {
    data: ProviderData,
    /// Per sequence: enabled, and each event's trigger state.
    enabled: Vec<bool>,
    events: Vec<Vec<EventState>>,
    local: Registry,
    kismet: DetMap<String, ObjRef>,
    waiting: Vec<Thread>,
    work: Vec<Work>,
    now: f64,
    order: u64,
    mutations: u64,
    budget: usize,
    depth: u32,
    registered: bool,
    /// The consumer the provider is registered on, when its registrar says (module `natives`).
    consumer: Option<ObjRef>,
    run: RunInfo,
    /// Unhandled behavior classes, the execution limit, unknown inputs (the C++ texts).
    pub errors: Vec<String>,
    /// The `NotYet` of each unregistered class reached, in order.
    pub not_yet: Vec<NotYet>,
    /// Boundary behaviors reached (`event -> class:name`).
    pub boundary: Vec<String>,
    pub boundary_calls: Vec<BoundaryCall>,
    /// `event -> behavior` in execution order.
    pub trace: Vec<String>,
    pub on_time: Option<TimeHook>,
}

impl std::fmt::Debug for Provider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Provider")
            .field("path", &self.data.path)
            .field("now", &self.now)
            .field("errors", &self.errors)
            .field("trace", &self.trace)
            .finish_non_exhaustive()
    }
}

/// Snapshot of a [`Provider`]'s mutable event/variable/queue state for partial-write detection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderStateSnapshot {
    enabled: Vec<bool>,
    events: Vec<Vec<(i32, u64)>>,
    variables: Vec<Vec<(Option<ObjRef>, String)>>,
    waiting: usize,
    work: usize,
    trace: usize,
}

impl Provider {
    /// Extracts this provider's immutable payload schema (sequence variable types and event output variable links)
    /// so callers can preflight re-entrant events against the cached provider's own decoded schema even while the
    /// `Provider` is lent out.
    pub fn payload_schema(&self) -> PayloadSchema {
        let sequences = self
            .data
            .sequences
            .iter()
            .map(|seq| provider::PayloadSequence {
                variable_types: seq.variables.iter().map(|v| v.var_type.clone()).collect(),
                events: seq
                    .events
                    .iter()
                    .map(|e| provider::PayloadEvent {
                        name: e.name.clone(),
                        output_links: e
                            .variables
                            .iter()
                            .filter(|l| l.link_type == "BVARLINK_Output")
                            .map(|l| (l.connection, l.variables.clone()))
                            .collect(),
                    })
                    .collect(),
            })
            .collect();
        PayloadSchema { sequences }
    }

    /// Captures a snapshot of mutable provider event/variable/queue state for partial-write detection.
    pub fn state_snapshot(&self) -> ProviderStateSnapshot {
        ProviderStateSnapshot {
            enabled: self.enabled.clone(),
            events: self
                .events
                .iter()
                .map(|seq| {
                    seq.iter()
                        .map(|e| (e.trigger_count, f64::from(e.last_trigger_time).to_bits()))
                        .collect()
                })
                .collect(),
            variables: self
                .data
                .sequences
                .iter()
                .map(|s| s.variables.iter().map(|v| (v.live, v.object.clone())).collect())
                .collect(),
            waiting: self.waiting.len(),
            work: self.work.len(),
            trace: self.trace.len(),
        }
    }

    /// Decodes `definition` ([`provider::decode`]) and starts the kernel over it: each sequence enabled as its
    /// `bEnabledOnSpawn` says, time 0, nothing waiting.
    pub fn new(vm: &mut Vm, definition: ObjRef) -> Result<Self, BehaviorError> {
        Ok(Self::from_data(provider::decode(vm, definition)?))
    }

    /// The kernel over already decoded data.
    ///
    /// Precondition: `data` keeps the invariants [`provider::decode`] checks: every event's and behavior's
    /// `start..start + length` lies inside its sequence's links, every link names a behavior of the sequence, and
    /// every variable link names variables of the sequence. Data edited past them makes the kernel panic when it
    /// follows the bad range or index.
    pub fn from_data(data: ProviderData) -> Self {
        let enabled = data.sequences.iter().map(|s| s.enabled_on_spawn).collect();
        let events = data
            .sequences
            .iter()
            .map(|s| {
                vec![
                    EventState {
                        trigger_count: 0,
                        last_trigger_time: 0.0,
                    };
                    s.events.len()
                ]
            })
            .collect();
        Provider {
            data,
            enabled,
            events,
            local: Registry::new(),
            kismet: DetMap::new(),
            waiting: Vec::new(),
            work: Vec::new(),
            now: 0.0,
            order: 0,
            mutations: 0,
            budget: 0,
            depth: 0,
            registered: false,
            consumer: None,
            run: RunInfo::default(),
            errors: Vec::new(),
            not_yet: Vec::new(),
            boundary: Vec::new(),
            boundary_calls: Vec::new(),
            trace: Vec::new(),
            on_time: None,
        }
    }

    /// A kernel over no sequences for `definition`: nothing to fire, nothing waiting, no handlers. A caller that has to
    /// move a running provider out of its `&mut` place for a while (ow-combat lends a running provider back to its
    /// service so a raise can re-enter it) leaves this in that place and puts the provider back before the kernel's
    /// frames use it again. Not a provider to run.
    pub fn vacant(definition: ObjRef) -> Self {
        Self::from_data(ProviderData {
            path: String::new(),
            definition,
            sequences: Vec::new(),
            values_decoded: false,
            diagnostics: Vec::new(),
        })
    }

    /// Snapshot of committed state on this provider (`ProviderMark`), for callers checking whether a failing call
    /// left provider-side state mutated behind.
    pub fn state_mark(&self) -> ProviderMark {
        ProviderMark {
            mutations: self.mutations,
            trace: self.trace.len(),
            errors: self.errors.len(),
            not_yet: self.not_yet.len(),
            boundary: self.boundary.len(),
            boundary_calls: self.boundary_calls.len(),
            waiting: self.waiting.len(),
        }
    }

    fn note_mutation(&mut self) {
        self.mutations = self.mutations.wrapping_add(1);
    }

    // ---- handlers ------------------------------------------------------------------------------------------------

    /// Sets this provider's own handler for `class` (consulted before the VM's registry).
    pub fn handle(&mut self, class: &str, handler: Handler) {
        self.local.set(class, handler);
    }

    /// The class acts on the world and has no binding yet (`crate::registry`, [`Handler::Boundary`]).
    pub fn report_at_boundary(
        &mut self,
        class: &str,
        describe: Option<registry::DescribeFn>,
        outputs: Vec<i32>,
    ) {
        self.local
            .set(class, Handler::Boundary { describe, outputs });
    }

    fn handler_for(&self, vm: &Vm, class: &str) -> Result<Handler, NotYet> {
        match self.local.get(class) {
            Ok(h) => Ok(h),
            Err(_) => registry::lookup_with_off_fallback(vm, class),
        }
    }

    // ---- reading ----------------------------------------------------------------------------------------------------

    pub fn data(&self) -> &ProviderData {
        &self.data
    }

    /// The definition's path in its package.
    pub fn path(&self) -> &str {
        &self.data.path
    }

    /// The provider definition object.
    pub fn definition(&self) -> ObjRef {
        self.data.definition
    }

    pub fn values_decoded(&self) -> bool {
        self.data.values_decoded
    }

    pub fn diagnostics(&self) -> &[String] {
        &self.data.diagnostics
    }

    pub fn registered(&self) -> bool {
        self.registered
    }

    /// The consumer the provider is registered on (the script's `SelfObject`), when its registrar set it: the kernel
    /// natives do (`natives`); a crate that builds its own providers may. The additive route of decision
    /// 2026-11-15-30 for handlers that need the consumer.
    pub fn consumer(&self) -> Option<ObjRef> {
        self.consumer
    }

    /// Sets the consumer [`Provider::consumer`] answers.
    pub fn set_consumer(&mut self, consumer: Option<ObjRef>) {
        self.consumer = consumer;
    }

    /// The kernel's time in seconds.
    pub fn now(&self) -> f64 {
        self.now
    }

    /// The running behavior's call information.
    pub fn run_info(&mut self) -> &mut RunInfo {
        &mut self.run
    }

    /// Behavior `id`.
    ///
    /// # Panics
    /// If `id` names no behavior of this provider. The ids the kernel hands to handlers always do; use
    /// [`Provider::get_behavior`] for an id from elsewhere.
    pub fn behavior(&self, id: BehaviorId) -> &Behavior {
        &self.data.sequences[id.sequence].behaviors[id.index]
    }

    /// Behavior `id`, or `None` when the provider has no such behavior.
    pub fn get_behavior(&self, id: BehaviorId) -> Option<&Behavior> {
        self.data
            .sequences
            .get(id.sequence)?
            .behaviors
            .get(id.index)
    }

    /// The name of the sequence `id` belongs to.
    ///
    /// # Panics
    /// If `id.sequence` names no sequence of this provider.
    pub fn sequence_name(&self, id: BehaviorId) -> &str {
        &self.data.sequences[id.sequence].name
    }

    /// The sequence names in provider order (repeated names repeated).
    pub fn sequence_names(&self) -> Vec<String> {
        self.data.sequences.iter().map(|s| s.name.clone()).collect()
    }

    fn first_named(&self, name: &str) -> Option<usize> {
        self.data
            .sequences
            .iter()
            .position(|s| s.name.eq_ignore_ascii_case(name))
    }

    /// Whether the first sequence of that name is enabled (false when there is none).
    pub fn sequence_enabled(&self, name: &str) -> bool {
        self.first_named(name).is_some_and(|s| self.enabled[s])
    }

    /// The first sequence of that name's `CustomEnableCondition`.
    pub fn enable_condition(&self, name: &str) -> Option<ObjRef> {
        self.first_named(name)
            .and_then(|s| self.data.sequences[s].condition)
    }

    /// The first sequence of that name's variables (empty when there is none).
    pub fn variables(&self, name: &str) -> &[Variable] {
        self.first_named(name)
            .map_or(&[], |s| &self.data.sequences[s].variables)
    }

    /// The first sequence of that name's behaviors (empty when there is none).
    pub fn behaviors(&self, name: &str) -> &[Behavior] {
        self.first_named(name)
            .map_or(&[], |s| &self.data.sequences[s].behaviors)
    }

    /// The wiring of every sequence of that name as text lines (`--behavior-dump`): each event's links, then each
    /// behavior's, as `<from> -> <behavior> id=<id> delay=<delay>` with the delay as `std::to_string` prints it.
    pub fn graph(&self, name: &str) -> Vec<String> {
        let mut lines = Vec::new();
        for sequence in self
            .data
            .sequences
            .iter()
            .filter(|s| s.name.eq_ignore_ascii_case(name))
        {
            let mut describe = |from: &str, start: usize, length: usize| {
                for link in &sequence.links[start..start + length] {
                    lines.push(format!(
                        "{from} -> {} id={} delay={}",
                        sequence.behaviors[link.behavior].name,
                        link.id,
                        ow_core::fmt::fmt_f(link.delay, 6)
                    ));
                }
            };
            for event in &sequence.events {
                describe(&format!("event {}", event.name), event.start, event.length);
            }
            for behavior in &sequence.behaviors {
                describe(
                    &format!("{}:{}", behavior.class, behavior.name),
                    behavior.start,
                    behavior.length,
                );
            }
        }
        lines
    }

    /// Whether any sequence has an event of that name.
    pub fn has_event(&self, event: &str) -> bool {
        self.data
            .sequences
            .iter()
            .any(|s| s.events.iter().any(|e| e.name.eq_ignore_ascii_case(event)))
    }

    // ---- the call guard -------------------------------------------------------------------------------------------

    /// One public call; the outermost refills the runaway budget. A call made while a behavior of this provider runs
    /// (a handler firing an event on it) keeps that behavior's run information.
    fn enter(&mut self) -> (bool, RunInfo) {
        let nested = self.depth > 0;
        let saved = self.run.clone();
        if self.depth == 0 {
            self.budget = CALL_BUDGET;
        }
        self.depth += 1;
        (nested, saved)
    }

    fn leave(&mut self, (nested, saved): (bool, RunInfo)) {
        self.depth -= 1;
        if nested {
            self.run = saved;
        }
    }

    fn call<T>(
        &mut self,
        vm: &mut Vm,
        body: impl FnOnce(&mut Self, &mut Vm) -> Result<T, BehaviorError>,
    ) -> Result<T, BehaviorError> {
        // In ParityMode::Off, cap re-entrant provider calls before CALL_BUDGET so cyclic mutex toggles or nested
        // event dispatch fail cleanly instead of overflowing the host stack (UNVERIFIED).
        if vm.parity == ow_core::ParityMode::Off && self.depth >= MAX_CALL_DEPTH {
            return Err(BehaviorError::Data(format!(
                "behavior call depth limit exceeded in {}",
                self.data.path
            )));
        }
        // RAII guard: unwinds restore `depth` and `run` on panic as well as normal return (review r1 of #826).
        struct CallGuard<'a> {
            provider: &'a mut Provider,
            nested: bool,
            saved: RunInfo,
        }
        impl Drop for CallGuard<'_> {
            fn drop(&mut self) {
                self.provider.leave((self.nested, std::mem::take(&mut self.saved)));
            }
        }
        let (nested, saved) = self.enter();
        let guard = CallGuard { provider: self, nested, saved };
        body(guard.provider, vm)
    }

    // ---- enabling ---------------------------------------------------------------------------------------------------

    /// Enables or disables every sequence of that name (section C, module documentation). False when there is none.
    pub fn set_sequence_enabled(
        &mut self,
        vm: &mut Vm,
        name: &str,
        enabled: bool,
    ) -> Result<bool, BehaviorError> {
        let mut found = false;
        for s in 0..self.data.sequences.len() {
            if !self.data.sequences[s].name.eq_ignore_ascii_case(name) {
                continue;
            }
            found = true;
            self.set_index_enabled(vm, s, enabled)?;
        }
        Ok(found)
    }

    /// Whether sequence `s` (by index) is enabled; false past the end.
    pub fn index_enabled(&self, s: usize) -> bool {
        self.enabled.get(s).copied().unwrap_or(false)
    }

    /// Enables or disables sequence `s` (by index) as [`Provider::set_sequence_enabled`] does for each sequence of a
    /// name: nothing when it is already so; the events fire only on a change (lane IMPL-BEHAVIOR-KERNEL-PASS2, whose
    /// records are per sequence). Nothing past the end.
    pub fn set_index_enabled(&mut self, vm: &mut Vm, s: usize, enabled: bool) -> Result<(), BehaviorError> {
        {
            if s >= self.data.sequences.len() || self.enabled[s] == enabled {
                return Ok(());
            }
            self.call(vm, |p, vm| {
                if enabled {
                    if p.data.sequences[s].mutex {
                        let other = (0..p.data.sequences.len())
                            .find(|&o| o != s && p.enabled[o] && p.data.sequences[o].mutex);
                        if let Some(o) = other {
                            let other_name = p.data.sequences[o].name.clone();
                            p.set_sequence_enabled(vm, &other_name, false)?;
                        }
                    }
                    // The enabled event is delivered after the bit is set ...
                    p.enabled[s] = true;
                    p.note_mutation();
                    p.fire_in(vm, s, SEQUENCE_ENABLED_EVENT, &DetMap::new(), -1, Payload::Absent)
                } else {
                    // ... the disabled event before it is cleared.
                    // A failed event leaves the bit set, as the C++ exception skips the clear.
                    p.fire_in(vm, s, SEQUENCE_DISABLED_EVENT, &DetMap::new(), -1, Payload::Absent)?;
                    p.enabled[s] = false;
                    p.note_mutation();
                    Ok(())
                }
            })?;
        }
        Ok(())
    }

    /// Registering the provider on a consumer (`IntializeBehaviorProviderForConsumer` pass 1, section C): every
    /// sequence disabled, then every sequence with `bEnabledOnSpawn` enabled in order (its enabled event fires). The
    /// caller then applies the enable conditions (pass 2) and only then fires `OnSpawned`. Once per provider.
    pub fn register_consumer(&mut self, vm: &mut Vm) -> Result<(), BehaviorError> {
        if self.registered {
            return Ok(());
        }
        self.registered = true;
        self.enabled.iter_mut().for_each(|e| *e = false);
        self.note_mutation();
        let on_spawn: Vec<String> = self
            .data
            .sequences
            .iter()
            .filter(|s| s.enabled_on_spawn)
            .map(|s| s.name.clone())
            .collect();
        for name in on_spawn {
            self.set_sequence_enabled(vm, &name, true)?;
        }
        Ok(())
    }

    // ---- variables and inputs --------------------------------------------------------------------------------------

    /// Binds a named Kismet variable (`BVAR_NamedKismetVariable`): the level sequence's object variable of that name,
    /// which the kernel reads when a behavior is applied. The owner of the world binds it; `None` clears the name. An
    /// unbound name resolves to no object (UNVERIFIED: docs/verification/FIRE_MISSION_GOLDEN_TRACE.md, lane L4).
    pub fn bind_kismet_variable(&mut self, name: &str, object: Option<ObjRef>) {
        match object {
            Some(o) => {
                self.kismet.insert(name.to_string(), o);
            }
            None => {
                self.kismet.remove(name);
            }
        }
        self.note_mutation();
    }

    /// The objects variable link `link` of behavior `id` resolves to: a named-variable reference resolves to the
    /// first same-named variable of the sequence that is not itself a reference; an object variable contributes its
    /// live object when it has one; a named Kismet variable contributes the object bound to that name, if any.
    ///
    /// # Panics
    /// If `id.sequence` names no sequence, or `link` names a variable index outside it. The links of the provider's
    /// own behaviors and events always fit (`provider::decode` checks them).
    pub fn linked_objects(&self, id: BehaviorId, link: &VariableLink) -> Vec<ObjRef> {
        let variables = &self.data.sequences[id.sequence].variables;
        let mut result = Vec::new();
        for &index in &link.variables {
            let mut variable = &variables[index];
            if variable.var_type == "BVAR_NamedKismetVariable" {
                if let Some(&o) = self.kismet.get(&variable.name) {
                    result.push(o);
                }
                continue;
            }
            if variable.var_type == "BVAR_NamedVariable" {
                let name = &variable.name;
                match variables.iter().find(|c| {
                    &c.name == name
                        && c.var_type != "BVAR_NamedVariable"
                        && c.var_type != "BVAR_NamedKismetVariable"
                }) {
                    Some(c) => variable = c,
                    None => continue,
                }
            }
            if variable.var_type == "BVAR_Object"
                && let Some(o) = variable.live
            {
                result.push(o);
            }
        }
        result
    }

    /// Reference selection: those of the Context-type variable link, else `own` (the consumer's own
    /// object). G2, UNVERIFIED. An empty list means the behavior does not run.
    ///
    /// # Panics
    /// If `id` names no behavior of this provider (as [`Provider::behavior`]).
    pub fn contexts(&self, id: BehaviorId, own: ObjRef) -> Vec<ObjRef> {
        let behavior = self.behavior(id);
        match behavior
            .variables
            .iter()
            .find(|l| l.link_type == "BVARLINK_Context")
        {
            Some(link) => self.linked_objects(id, link),
            None => vec![own],
        }
    }

    /// Checked runner selection. Reference retains the reference runner's link-or-consumer rule.
    /// Off also uses the behavior's explicit Context.ContextObject when there is no Context link.
    /// UNVERIFIED in the running game: NATIVE_BEHAVIOR_CONTEXT lines 100-130 and
    /// NATIVE_BEHAVIOR_POPULATION G2. An empty Context link is authoritative.
    pub fn contexts_for(
        &self,
        vm: &Vm,
        id: BehaviorId,
        own: ObjRef,
    ) -> Result<Vec<ObjRef>, ow_vm::error::VmError> {
        use ow_core::ParityMode;
        use ow_vm::error::VmError;

        if vm.parity == ParityMode::Reference {
            return Ok(self.contexts(id, own));
        }
        let behavior = self.behavior(id);
        let class = vm.space.heap.get(behavior.object)?.class;
        let contexts = if let Some(link) = behavior
            .variables
            .iter()
            .find(|l| l.link_type == "BVARLINK_Context")
        {
            self.linked_objects(id, link)
        } else {
            let context = vm
                .space
                .prop(class, "Context")
                .map(|p| vm.space.read(behavior.object, PropAddr::scalar(p)))
                .transpose()?;
            let explicit = match context {
                None => None,
                Some(value @ Value::Struct(_)) => {
                    match provider::field(&vm.space, value, "ContextObject") {
                        None | Some(Value::Object(None)) => None,
                        Some(Value::Object(Some(object))) => Some(*object),
                        _ => {
                            return Err(VmError::Decode(
                                "behavior Context.ContextObject is not an object".into(),
                            ));
                        }
                    }
                }
                _ => return Err(VmError::Decode("behavior Context is not a struct".into())),
            };
            vec![explicit.unwrap_or(own)]
        };
        for &object in &contexts {
            vm.space.heap.get(object)?;
        }
        Ok(contexts)
    }

    /// A property linked with a type that is neither Input nor Output means the link data was not understood: an
    /// error, never a silent fall back to the behavior's own property.
    fn unexpected_link(&mut self, id: BehaviorId, property: &str) -> bool {
        let behavior = self.behavior(id);
        if let Some(link) = behavior.variables.iter().find(|l| {
            l.property == property
                && l.link_type != "BVARLINK_Input"
                && l.link_type != "BVARLINK_Output"
        }) {
            let text = format!(
                "unexpected variable link type {} for {}.{property}",
                link.link_type, behavior.name
            );
            self.errors.push(text);
            return true;
        }
        false
    }

    /// The input variable behind `property` of behavior `id`, or `Ok(None)` when the property has no Input link
    /// (`Err(())` when the value is unknown: the error is recorded).
    fn input_variable(
        &mut self,
        id: BehaviorId,
        property: &str,
    ) -> Result<Option<Option<Variable>>, ()> {
        let behavior = self.behavior(id);
        let Some(link) = behavior
            .variables
            .iter()
            .find(|l| l.property == property && l.link_type == "BVARLINK_Input")
        else {
            return Ok(None);
        };
        if !self.data.values_decoded {
            let text = format!(
                "variable values not decoded for {}.{property} in {}",
                behavior.name, self.data.path
            );
            self.errors.push(text);
            return Err(());
        }
        // UNVERIFIED: an input linked to several variables reads the first one (none observed on the slice route).
        Ok(Some(link.variables.first().map(|&v| {
            self.data.sequences[id.sequence].variables[v].clone()
        })))
    }

    /// The object behavior property `property` reads, as a stock path (`""` is None): through its Input variable link
    /// if it has one (the variable's current value), else the behavior object's own property. `Ok(None)` (and an
    /// entry in `errors`) when the linked value is unknown.
    ///
    /// # Panics
    /// If `id` names no behavior of this provider (as [`Provider::behavior`]).
    pub fn object_input(
        &mut self,
        vm: &Vm,
        id: BehaviorId,
        property: &str,
    ) -> Result<Option<String>, BehaviorError> {
        if self.unexpected_link(id, property) {
            return Ok(None);
        }
        match self.input_variable(id, property) {
            Err(()) => Ok(None),
            Ok(Some(None)) => Ok(Some(String::new())),
            Ok(Some(Some(variable))) => {
                if variable.var_type != "BVAR_Object" {
                    let text = format!(
                        "object input {}.{property} is linked to a {} variable",
                        self.behavior(id).name,
                        variable.var_type
                    );
                    self.errors.push(text);
                    return Ok(None);
                }
                Ok(Some(variable.object))
            }
            Ok(None) => match provider::property(&vm.space, self.behavior(id).object, property)? {
                Some(Value::Object(Some(o))) => Ok(Some(stock_path(vm, o)?)),
                _ => Ok(Some(String::new())),
            },
        }
    }

    /// The same for an int property; the second value tells whether it came from a variable.
    ///
    /// # Panics
    /// If `id` names no behavior of this provider (as [`Provider::behavior`]).
    pub fn int_input(
        &mut self,
        vm: &Vm,
        id: BehaviorId,
        property: &str,
    ) -> Result<(Option<i32>, bool), BehaviorError> {
        if self.unexpected_link(id, property) {
            return Ok((None, false));
        }
        match self.input_variable(id, property) {
            Err(()) => Ok((None, true)),
            Ok(Some(None)) => Ok((Some(0), true)),
            Ok(Some(Some(variable))) => {
                if variable.var_type != "BVAR_Int" {
                    let text = format!(
                        "int input {}.{property} is linked to a {} variable",
                        self.behavior(id).name,
                        variable.var_type
                    );
                    self.errors.push(text);
                    return Ok((None, true));
                }
                Ok((Some(variable.word), true))
            }
            Ok(None) => {
                let own = provider::property(&vm.space, self.behavior(id).object, property)?;
                let value = match own {
                    Some(Value::Int(i)) => i,
                    Some(Value::Byte(b)) => i32::from(b),
                    Some(Value::Bool(b)) => i32::from(b),
                    // The C++ `int32_t(own->integer())`: int64_t(float), then kept to 32 bits (N5).
                    Some(Value::Float(f)) => ow_core::num::trunc_i64_wrap_i32(f64::from(f)),
                    _ => 0,
                };
                Ok((Some(value), false))
            }
        }
    }

    /// Whether `v` is a `...BehaviorContextData` struct (any case), the C++ `isContextData`.
    fn is_context_data(vm: &Vm, v: &Value) -> bool {
        v.as_struct()
            .and_then(|s| vm.space.classes.struct_layout(s.ty))
            .is_some_and(|l| {
                l.path()
                    .as_str()
                    .to_ascii_lowercase()
                    .ends_with("behaviorcontextdata")
            })
    }

    /// Writes field `name` of struct property `prop` of `o` (when both exist).
    fn write_context_field(
        vm: &mut Vm,
        o: ObjRef,
        prop: &str,
        name: &str,
        v: Value,
    ) -> Result<(), BehaviorError> {
        let class = vm.space.heap.get(o)?.class;
        let Some(p) = vm.space.prop(class, prop) else {
            return Ok(());
        };
        let addr = PropAddr::scalar(p);
        let entry = match vm.space.read(o, addr)? {
            Value::Struct(s) => vm
                .space
                .names
                .find(name)
                .and_then(|n| vm.space.classes.struct_layout(s.ty)?.field(n))
                .map(|(entry, _)| entry),
            _ => None,
        };
        if let Some(entry) = entry {
            vm.space.write_in(o, addr, &[Step::Field(entry)], v)?;
        }
        Ok(())
    }

    /// The runner's input binding of `BehaviorContextData` properties (module documentation), before a run. Each
    /// property's value is pushed to `saved` before it is first written, so a failure can be undone
    /// ([`Self::restore_context_inputs`]).
    fn bind_context_inputs(
        &mut self,
        vm: &mut Vm,
        id: BehaviorId,
        saved: &mut Vec<(PropId, Value)>,
    ) -> Result<(), BehaviorError> {
        let behavior = self.behavior(id).clone();
        for link in behavior
            .variables
            .iter()
            .filter(|l| l.link_type == "BVARLINK_Input")
        {
            let Some(value) = provider::property(&vm.space, behavior.object, &link.property)?
            else {
                continue;
            };
            if !Self::is_context_data(vm, &value) {
                continue;
            }
            let class = vm.space.heap.get(behavior.object)?.class;
            if let Some(p) = vm.space.prop(class, &link.property)
                && !saved.iter().any(|(q, _)| *q == p)
            {
                saved.push((p, value.clone()));
            }
            let first = self.linked_objects(id, link).first().copied();
            Self::write_context_field(
                vm,
                behavior.object,
                &link.property,
                "ContextObject",
                Value::Object(first),
            )?;
            Self::write_context_field(
                vm,
                behavior.object,
                &link.property,
                "BehaviorContext",
                Value::Byte(USE_CONTEXT_OBJECT),
            )?;
        }
        Ok(())
    }

    /// After a failed run: the properties the bind wrote get back the values `saved` holds, last saved first. The
    /// writes put back a value the same slot held a moment before, so they meet the slot's checks; should one fail
    /// all the same, the run's own error is the one returned and the rest are still restored.
    fn restore_context_inputs(vm: &mut Vm, o: ObjRef, saved: Vec<(PropId, Value)>) {
        for (p, value) in saved.into_iter().rev() {
            let _ = vm.space.write(o, PropAddr::scalar(p), value);
        }
    }

    /// After a run: `ContextObject` is None again (the selector stays).
    fn clear_context_inputs(&mut self, vm: &mut Vm, id: BehaviorId) -> Result<(), BehaviorError> {
        let behavior = self.behavior(id).clone();
        for link in behavior
            .variables
            .iter()
            .filter(|l| l.link_type == "BVARLINK_Input")
        {
            let Some(value) = provider::property(&vm.space, behavior.object, &link.property)?
            else {
                continue;
            };
            if Self::is_context_data(vm, &value) {
                Self::write_context_field(
                    vm,
                    behavior.object,
                    &link.property,
                    "ContextObject",
                    Value::Object(None),
                )?;
            }
        }
        Ok(())
    }

    // ---- events -----------------------------------------------------------------------------------------------------

    /// Fires `event` on every enabled sequence (A1, module documentation). `outputs` are the event's output values by
    /// property name (a stock object path each), written to the object variables the event links as outputs (a
    /// property the caller did not supply is None). `link_id` is the caller's filter: -1 follows every link.
    /// `payload` is the objects the raiser attached: when given, an Output link whose connection index is below its
    /// length takes that element into its object variables, by index and not by property name
    /// (NATIVE_MARCUS_USE_CHAIN.md, "Event payload to named variable", UNVERIFIED); `outputs` is then not consulted.
    pub fn fire_event(
        &mut self,
        vm: &mut Vm,
        event: &str,
        outputs: &DetMap<String, String>,
        link_id: i32,
        payload: &[Option<ObjRef>],
    ) -> Result<(), BehaviorError> {
        // The existing object-payload route keeps its rule (review r1 of #555, the hub's ruling): an element binds
        // into the object variables its link targets, and any other target is skipped silently, in both modes.
        let elements: Vec<PayloadElement> = payload.iter().map(|&o| PayloadElement::object(o)).collect();
        let payload = if elements.is_empty() { Payload::Absent } else { Payload::Objects(&elements) };
        self.fire_all(vm, event, outputs, link_id, payload)
    }

    /// [`Provider::fire_event`] with a typed payload, the script `Parameters` route: `None` is no payload (the named
    /// `outputs` are written, the port's existing behavior), `Some` a payload, which binds by connection index and type
    /// and may be empty (it then binds nothing). Call [`Provider::check_payload`] first. The refusal of a binding the
    /// port does not do, here inside the firing, is defensive: `check_payload` covers every sequence with the event, so
    /// after it this refusal is unreachable (it would be marked as after partial writes).
    pub fn fire_event_with(
        &mut self,
        vm: &mut Vm,
        event: &str,
        outputs: &DetMap<String, String>,
        link_id: i32,
        payload: Option<&[PayloadElement]>,
    ) -> Result<(), BehaviorError> {
        let payload = match payload {
            Some(p) => Payload::Typed(p),
            None => Payload::Absent,
        };
        self.fire_all(vm, event, outputs, link_id, payload)
    }

    fn fire_all(
        &mut self,
        vm: &mut Vm,
        event: &str,
        outputs: &DetMap<String, String>,
        link_id: i32,
        payload: Payload<'_>,
    ) -> Result<(), BehaviorError> {
        self.call(vm, |p, vm| {
            for s in 0..p.data.sequences.len() {
                if p.enabled[s] {
                    p.fire_in(vm, s, event, outputs, link_id, payload)?;
                }
            }
            Ok(())
        })
    }

    /// Whether event entry `e` of sequence `s` has an outgoing link matching `link_id` (`-1` matches any entry).
    fn event_has_link(&self, s: usize, e: usize, link_id: i32) -> bool {
        if link_id == -1 {
            return true;
        }
        let entry = &self.data.sequences[s].events[e];
        entry
            .start
            .checked_add(entry.length)
            .and_then(|end| self.data.sequences[s].links.get(entry.start..end))
            .is_some_and(|links| links.iter().any(|l| l.id == link_id))
    }

    /// Write-free payload preflight restricted to event entries matching both `event` and `link_id` (enabled or
    /// disabled sequences, open or closed entries), so an unsupported variable target on an unrelated output link does
    /// not refuse this call (PR #881 r1 finding 1).
    pub fn check_payload_for_link(
        &self,
        event: &str,
        link_id: i32,
        payload: &[PayloadElement],
    ) -> Result<(), BehaviorError> {
        self.check_payload_for_link_inner(None, event, link_id, payload)
    }

    /// Variant of [`Provider::check_payload_for_link`] honoring [`ScalarPayloadFallbackOff`] in `ParityMode::Off`
    /// without mutating telemetry counters (UNVERIFIED).
    pub fn check_payload_for_link_with_vm(
        &self,
        vm: &Vm,
        event: &str,
        link_id: i32,
        payload: &[PayloadElement],
    ) -> Result<(), BehaviorError> {
        self.check_payload_for_link_inner(Some(vm), event, link_id, payload)
    }

    fn check_payload_for_link_inner(
        &self,
        vm: Option<&Vm>,
        event: &str,
        link_id: i32,
        payload: &[PayloadElement],
    ) -> Result<(), BehaviorError> {
        for (s, sequence) in self.data.sequences.iter().enumerate() {
            for (e, entry) in sequence.events.iter().enumerate() {
                if !entry.name.eq_ignore_ascii_case(event) || !self.event_has_link(s, e, link_id) {
                    continue;
                }
                for link in entry.variables.iter().filter(|l| l.link_type == "BVARLINK_Output") {
                    let Some(element) = usize::try_from(link.connection).ok().and_then(|c| payload.get(c)) else {
                        continue;
                    };
                    for &v in &link.variables {
                        let variable = sequence.variables.get(v).ok_or_else(|| {
                            BehaviorError::Data(format!(
                                "variable index {v} out of range for event {event} in {}",
                                self.data.path
                            ))
                        })?;
                        payload_binding_for_vm(vm, &element.var_type, &variable.var_type, false)
                            .map_err(|n| BehaviorError::Vm(n.into()))?;
                    }
                }
            }
        }
        Ok(())
    }

    /// Like [`Provider::fire_event_with`], but selects only open event entries matching both `event` and `link_id`
    /// BEFORE incrementing trigger counts or binding output variables, and pre-resolves all `BVAR_Object` payload
    /// paths before any kernel mutation (PR #881 r1 finding 1). Call [`Provider::check_payload_for_link`] first.
    pub fn fire_event_for_link(
        &mut self,
        vm: &mut Vm,
        event: &str,
        link_id: i32,
        payload: &[PayloadElement],
    ) -> Result<(), BehaviorError> {
        // Pre-resolve every BVAR_Object payload path before touching trigger counts or sequence variables.
        let mut resolved_paths: Vec<String> = Vec::with_capacity(payload.len());
        for element in payload {
            let path = match element.object {
                Some(o) if element.var_type == "BVAR_Object" => stock_path(vm, o)?,
                _ => String::new(),
            };
            resolved_paths.push(path);
        }
        self.call(vm, |p, vm| {
            for s in 0..p.data.sequences.len() {
                if !p.enabled[s] {
                    continue;
                }
                for e in 0..p.data.sequences[s].events.len() {
                    if !p.event_open(s, e, event) || !p.event_has_link(s, e, link_id) {
                        continue;
                    }
                    let entry = &p.data.sequences[s].events[e];
                    let state = p.events[s][e];
                    p.events[s][e] = EventState {
                        trigger_count: state.trigger_count.saturating_add(1),
                        last_trigger_time: p.now,
                    };
                    let links: Vec<VariableLink> = entry.variables.clone();
                    let (start, length) = (entry.start, entry.length);
                    for link in links.iter().filter(|l| l.link_type == "BVARLINK_Output") {
                        let Some(conn) = usize::try_from(link.connection).ok() else {
                            continue;
                        };
                        let Some(element) = payload.get(conn) else {
                            continue;
                        };
                        let path = &resolved_paths[conn];
                        for &v in &link.variables {
                            let var_type = p
                                .data
                                .sequences[s]
                                .variables
                                .get(v)
                                .ok_or_else(|| {
                                    BehaviorError::Data(format!(
                                        "variable index {v} out of range for event {event} in {}",
                                        p.data.path
                                    ))
                                })?
                                .var_type
                                .clone();
                            let binds = payload_binding_for_vm(Some(vm), &element.var_type, &var_type, true)
                                .map_err(|n| BehaviorError::Vm(n.after_partial_writes().into()))?;
                            if binds {
                                let variable = &mut p.data.sequences[s].variables[v];
                                variable.live = element.object;
                                variable.object = path.clone();
                            }
                        }
                    }
                    if let Some(end) = start.checked_add(length)
                        && let Some(links) = p.data.sequences[s].links.get(start..end)
                    {
                        let links: Vec<_> = links.to_vec();
                        for link in links {
                            if link_id == -1 || link.id == link_id {
                                p.start(vm, s, link.behavior, link.delay, event)?;
                            }
                        }
                    }
                }
            }
            Ok(())
        })
    }

    /// The write-free preflight of a payload (NATIVE_ACTIVATE_BEHAVIOR_EVENT_PARAMETERS.md section 4; the hub's ruling
    /// on #549's review): every sequence with an entry named `event`, **enabled or not, open or not**, since the firing
    /// checks each sequence's state only when it reaches it and an earlier behavior may enable a later sequence or
    /// reopen an entry. Every Output link whose connection index is below the payload's length, every target variable,
    /// through the binding rule ([`payload_binding`]). Reads only.
    pub fn check_payload(&self, event: &str, payload: &[PayloadElement]) -> Result<(), BehaviorError> {
        self.check_payload_inner(None, event, payload)
    }

    /// Variant of [`Provider::check_payload`] honoring [`ScalarPayloadFallbackOff`] in `ParityMode::Off`
    /// without mutating telemetry counters (UNVERIFIED).
    pub fn check_payload_with_vm(
        &self,
        vm: &Vm,
        event: &str,
        payload: &[PayloadElement],
    ) -> Result<(), BehaviorError> {
        self.check_payload_inner(Some(vm), event, payload)
    }

    fn check_payload_inner(
        &self,
        vm: Option<&Vm>,
        event: &str,
        payload: &[PayloadElement],
    ) -> Result<(), BehaviorError> {
        for sequence in &self.data.sequences {
            for entry in &sequence.events {
                if !entry.name.eq_ignore_ascii_case(event) {
                    continue;
                }
                for link in entry.variables.iter().filter(|l| l.link_type == "BVARLINK_Output") {
                    let Some(element) = usize::try_from(link.connection).ok().and_then(|c| payload.get(c)) else {
                        continue;
                    };
                    for &v in &link.variables {
                        let variable = sequence.variables.get(v).ok_or_else(|| {
                            BehaviorError::Data(format!(
                                "variable index {v} out of range for event {event} in {}",
                                self.data.path
                            ))
                        })?;
                        payload_binding_for_vm(vm, &element.var_type, &variable.var_type, false)
                            .map_err(|n| BehaviorError::Vm(n.into()))?;
                    }
                }
            }
        }
        Ok(())
    }

    /// Whether event entry `e` of sequence `s` is `event` and would trigger now: enabled, under its trigger count,
    /// and past its retrigger delay.
    fn event_open(&self, s: usize, e: usize, event: &str) -> bool {
        let entry = &self.data.sequences[s].events[e];
        if !entry.name.eq_ignore_ascii_case(event) || !entry.enabled {
            return false;
        }
        let state = self.events[s][e];
        if entry.max_trigger_count > 0 && state.trigger_count >= entry.max_trigger_count {
            return false;
        }
        !(state.trigger_count >= 1 && self.now - state.last_trigger_time < entry.re_trigger_delay)
    }

    /// The behavior that [`Provider::fire_event`] with `event` and `link_id` runs before any other, when what it runs
    /// on is fixed before the firing; else `None`. Reads only, so a caller can check that behavior before the firing
    /// writes the event state (review r2 of #456: preflight only what is cheap and certain).
    ///
    /// It is the first link without a delay ([`starts_now`]) in firing order: the sequences enabled now, each open
    /// event entry, its links. Nothing runs before it, so its sequence is still enabled and its event still open when
    /// the firing reaches it; a later behavior may be skipped or changed by an earlier one and is never certain. It is
    /// given only when it has no variable links at all: the firing writes the event's outputs into the sequence's
    /// variables and binds a linked behavior's context and inputs from them, so a linked behavior's context is known
    /// only once the firing runs. A behavior this leaves out is checked by the firing itself.
    pub fn certain_first_behavior(&self, event: &str, link_id: i32) -> Option<BehaviorId> {
        for s in 0..self.data.sequences.len() {
            if !self.enabled[s] {
                continue;
            }
            for e in 0..self.data.sequences[s].events.len() {
                if !self.event_open(s, e, event) {
                    continue;
                }
                let entry = &self.data.sequences[s].events[e];
                for i in entry.start..entry.start + entry.length {
                    let link = self.data.sequences[s].links[i];
                    if (link_id == -1 || link.id == link_id) && starts_now(link.delay) {
                        let id = BehaviorId { sequence: s, index: link.behavior };
                        return self.behavior(id).variables.is_empty().then_some(id);
                    }
                }
            }
        }
        None
    }

    /// How many times `event` has triggered on this provider, over every sequence.
    pub fn event_trigger_count(&self, event: &str) -> i64 {
        let mut total = 0;
        for (s, sequence) in self.data.sequences.iter().enumerate() {
            for (e, entry) in sequence.events.iter().enumerate() {
                if entry.name.eq_ignore_ascii_case(event) {
                    total += i64::from(self.events[s][e].trigger_count);
                }
            }
        }
        total
    }

    fn fire_in(
        &mut self,
        vm: &mut Vm,
        s: usize,
        event: &str,
        outputs: &DetMap<String, String>,
        link_id: i32,
        payload: Payload<'_>,
    ) -> Result<(), BehaviorError> {
        for e in 0..self.data.sequences[s].events.len() {
            if !self.event_open(s, e, event) {
                continue;
            }
            let entry = &self.data.sequences[s].events[e];
            let state = self.events[s][e];
            self.events[s][e] = EventState {
                trigger_count: state.trigger_count.saturating_add(1),
                last_trigger_time: self.now,
            };
            // The event publishes its outputs into the variables it links.
            let links: Vec<VariableLink> = entry.variables.clone();
            let (start, length) = (entry.start, entry.length);
            self.note_mutation();
            for link in links.iter().filter(|l| l.link_type == "BVARLINK_Output") {
                if let Some((payload, typed)) = payload.elements() {
                    // By connection index, then by type (section 2, item 3); a link past the payload is skipped.
                    let Some(element) = usize::try_from(link.connection)
                        .ok()
                        .and_then(|c| payload.get(c))
                        .cloned()
                    else {
                        continue;
                    };
                    let path = match element.object {
                        Some(o) if element.var_type == "BVAR_Object" => stock_path(vm, o)?,
                        _ => String::new(),
                    };
                    for &v in &link.variables {
                        let var_type = self
                            .data
                            .sequences[s]
                            .variables
                            .get(v)
                            .ok_or_else(|| {
                                BehaviorError::Data(format!(
                                    "variable index {v} out of range for event {event} in {}",
                                    self.data.path
                                ))
                            })?
                            .var_type
                            .clone();
                        let binds = if typed {
                            payload_binding_for_vm(Some(vm), &element.var_type, &var_type, true)
                                .map_err(|n| BehaviorError::Vm(n.after_partial_writes().into()))?
                        } else {
                            var_type == "BVAR_Object"
                        };
                        if binds {
                            let variable = &mut self.data.sequences[s].variables[v];
                            variable.live = element.object;
                            variable.object = path.clone();
                        }
                    }
                    continue;
                }
                let value = outputs.get(&link.property).cloned().unwrap_or_default();
                for &v in &link.variables {
                    let variable = self.data.sequences[s].variables.get_mut(v).ok_or_else(|| {
                        BehaviorError::Data(format!(
                            "variable index {v} out of range for event {event} in {}",
                            self.data.path
                        ))
                    })?;
                    if variable.var_type == "BVAR_Object" {
                        variable.object = value.clone();
                        variable.live = None;
                    }
                }
            }
            if let Some(end) = start.checked_add(length)
                && let Some(links) = self.data.sequences[s].links.get(start..end)
            {
                let links: Vec<_> = links.to_vec();
                for link in links {
                    if link_id == -1 || link.id == link_id {
                        self.start(vm, s, link.behavior, link.delay, event)?;
                    }
                }
            }
        }
        Ok(())
    }

    /// Starts a thread at behavior `b` of sequence `s`: parked when the link has a delay, else run at once,
    /// depth-first, before this returns.
    fn start(
        &mut self,
        vm: &mut Vm,
        s: usize,
        b: usize,
        delay: f64,
        event: &str,
    ) -> Result<(), BehaviorError> {
        let base = self.work.len();
        self.work.push(Work::Start {
            s,
            b,
            delay,
            event: event.to_string(),
        });
        self.drain(vm, base)
    }

    fn park(
        &mut self,
        due: f64,
        s: usize,
        b: usize,
        event: &str,
        resumed: bool,
        state: Option<Rc<dyn Any>>,
    ) {
        self.waiting.push(Thread {
            due,
            order: self.order,
            sequence: s,
            behavior: b,
            event: event.to_string(),
            resumed,
            state,
        });
        self.order += 1;
        self.note_mutation();
    }

    /// Advances the kernel's time by `seconds`, running the threads that fall due in due-time order (module
    /// documentation). In `ParityMode::Off`, non-finite or negative `seconds` and non-finite target times are refused
    /// before mutating state so kernel time stays monotonic and finite (UNVERIFIED).
    pub fn tick(&mut self, vm: &mut Vm, seconds: f64) -> Result<(), BehaviorError> {
        let target = self.now + seconds;
        if vm.parity == ow_core::ParityMode::Off && (!seconds.is_finite() || seconds < 0.0 || !target.is_finite()) {
            return Err(BehaviorError::Data(format!(
                "invalid behavior tick delta {seconds} in {}",
                self.data.path
            )));
        }
        self.call(vm, |p, vm| {
            let horizon = p.order;
            loop {
                let mut next: Option<usize> = None;
                for (i, t) in p.waiting.iter().enumerate() {
                    if !(t.due <= target && (t.order < horizon || t.due > p.now)) {
                        continue;
                    }
                    let better = match next {
                        None => true,
                        Some(n) => {
                            let best = &p.waiting[n];
                            t.due < best.due || (t.due == best.due && t.order < best.order)
                        }
                    };
                    if better {
                        next = Some(i);
                    }
                }
                let Some(n) = next else { break };
                let thread = p.waiting.remove(n);
                // std::max(now, due): the due time when it is later.
                if p.now < thread.due {
                    p.now = thread.due;
                }
                p.note_mutation();
                if let Some(hook) = p.on_time.clone() {
                    hook(vm, p.now);
                }
                // A latent thread whose sequence was disabled while it waited ends without running (G1).
                if thread.resumed && !p.enabled[thread.sequence] {
                    continue;
                }
                let base = p.work.len();
                p.work.push(Work::Run {
                    s: thread.sequence,
                    b: thread.behavior,
                    event: thread.event,
                    resumed: thread.resumed,
                    state: thread.state,
                    ran: 0,
                });
                p.drain(vm, base)?;
            }
            if p.now != target {
                p.now = target;
                p.note_mutation();
            }
            if let Some(hook) = p.on_time.clone() {
                hook(vm, p.now);
            }
            Ok(())
        })
    }

    /// Runs the work above `base` until none is left (module documentation, "Depth-first without recursion"). An
    /// error or panic unwind drops the rest of that work, as the C++ exception unwinds its recursion.
    fn drain(&mut self, vm: &mut Vm, base: usize) -> Result<(), BehaviorError> {
        struct WorkGuard<'a> {
            provider: &'a mut Provider,
            base: usize,
        }
        impl Drop for WorkGuard<'_> {
            fn drop(&mut self) {
                self.provider.work.truncate(self.base);
            }
        }
        let guard = WorkGuard { provider: self, base };
        while guard.provider.work.len() > base {
            let Some(item) = guard.provider.work.pop() else {
                break;
            };
            guard.provider.step(vm, item)?;
        }
        Ok(())
    }

    /// One unit of work.
    fn step(&mut self, vm: &mut Vm, item: Work) -> Result<(), BehaviorError> {
        match item {
            Work::Start { s, b, delay, event } => {
                if !starts_now(delay) {
                    let due = self.now + delay;
                    if vm.parity == ow_core::ParityMode::Off && !due.is_finite() {
                        return Err(BehaviorError::Data(format!(
                            "non-finite behavior link delay {delay} in {}",
                            self.data.path
                        )));
                    }
                    self.park(due, s, b, &event, false, None);
                } else {
                    self.work.push(Work::Run {
                        s,
                        b,
                        event,
                        resumed: false,
                        state: None,
                        ran: 0,
                    });
                }
                Ok(())
            }
            Work::ParkAfter { delay, s, b, event } => {
                let due = self.now + delay;
                if vm.parity == ow_core::ParityMode::Off && !due.is_finite() {
                    return Err(BehaviorError::Data(format!(
                        "non-finite behavior link delay {delay} in {}",
                        self.data.path
                    )));
                }
                self.park(due, s, b, &event, false, None);
                Ok(())
            }
            Work::Wait {
                wait,
                s,
                b,
                event,
                state,
            } => {
                // Pushed only for a wait that is not negative; the due time is taken now, after the links ran.
                if let Some(due) = kernel_resume_at(self.now, wait) {
                    if vm.parity == ow_core::ParityMode::Off && !due.is_finite() {
                        return Err(BehaviorError::Data(format!(
                            "non-finite behavior latent wait {wait} in {}",
                            self.data.path
                        )));
                    }
                    self.park(due, s, b, &event, true, state);
                }
                Ok(())
            }
            Work::Run {
                s,
                b,
                event,
                resumed,
                state,
                ran,
            } => self.run_behavior(
                vm,
                ThreadAt {
                    s,
                    b,
                    event,
                    resumed,
                    state,
                    ran,
                },
            ),
        }
    }

    /// Runs `handler` for behavior `id`: its selected ids (a boundary class lists the call and selects its fixed
    /// outputs).
    fn call_handler(
        &mut self,
        vm: &mut Vm,
        handler: Handler,
        id: BehaviorId,
        event: &str,
        class: &str,
        name: &str,
    ) -> Result<Vec<i32>, BehaviorError> {
        match handler {
            Handler::Run(f) => f(vm, self, id, event),
            Handler::Boundary { describe, outputs } => {
                self.boundary.push(format!("{event} -> {class}:{name}"));
                let fields = match describe {
                    Some(d) => d(vm, self, id)?,
                    None => DetMap::new(),
                };
                self.boundary_calls.push(BoundaryCall {
                    event: event.to_string(),
                    class: class.to_string(),
                    name: name.to_string(),
                    sequence: self.data.sequences[id.sequence].name.clone(),
                    fields,
                });
                Ok(outputs)
            }
        }
    }

    /// A2 (module documentation): one behavior of a thread; what follows it is pushed as work.
    fn run_behavior(&mut self, vm: &mut Vm, at: ThreadAt) -> Result<(), BehaviorError> {
        let ThreadAt {
            s,
            b,
            event,
            resumed,
            state,
            ran,
        } = at;
        if ran == THREAD_BEHAVIOR_CAP {
            self.park(self.now, s, b, &event, resumed, state);
            return Ok(());
        }
        if self.budget == 0 {
            let text = format!("behavior execution limit exceeded in {}", self.data.path);
            if !self.errors.contains(&text) {
                self.errors.push(text);
            }
            self.waiting.clear();
            return Ok(());
        }
        self.budget -= 1;
        let id = BehaviorId {
            sequence: s,
            index: b,
        };
        let (class, name, length, default_output) = {
            let behavior = self.behavior(id);
            (
                behavior.class.clone(),
                behavior.name.clone(),
                behavior.length,
                behavior.default_output,
            )
        };
        self.trace.push(format!("{event} -> {name}"));
        let handler = match self.handler_for(vm, &class) {
            Ok(h) => h,
            Err(n) => {
                self.errors
                    .push(format!("unsupported behavior class {class} ({name})"));
                self.not_yet.push(n);
                return Ok(());
            }
        };
        self.run = RunInfo {
            initial_run: !resumed,
            has_linked_outputs: length > 0,
            wait: -1.0,
            state,
        };
        // The bind writes into the shared behavior definition: whatever fails or unwinds after the first write (the
        // bind itself, the handler, the description, the clear), the properties it wrote get their earlier values back
        // before returning or unwinding, so a failed or panicking run leaves the definition as it found it.
        struct ContextInputGuard<'a> {
            vm: &'a mut Vm,
            object: ObjRef,
            saved: Vec<(PropId, Value)>,
            disarmed: bool,
        }
        impl Drop for ContextInputGuard<'_> {
            fn drop(&mut self) {
                if !self.disarmed {
                    let saved = std::mem::take(&mut self.saved);
                    Provider::restore_context_inputs(self.vm, self.object, saved);
                }
            }
        }
        let object = self.behavior(id).object;
        let mut input_guard = ContextInputGuard {
            vm,
            object,
            saved: Vec::new(),
            disarmed: false,
        };
        let result = match self.bind_context_inputs(input_guard.vm, id, &mut input_guard.saved) {
            Ok(()) => self.call_handler(input_guard.vm, handler, id, &event, &class, &name),
            Err(e) => Err(e),
        };
        let mut ids = match result.and_then(|ids| self.clear_context_inputs(input_guard.vm, id).map(|()| ids)) {
            Ok(ids) => {
                input_guard.disarmed = true;
                drop(input_guard);
                ids
            }
            Err(e) => {
                drop(input_guard);
                return Err(e);
            }
        };
        let wait = self.run.wait;
        let state = self.run.state.take();
        if default_output {
            ids.push(-1);
        }
        let behavior = self.behavior(id);
        let links = &self.data.sequences[s].links[behavior.start..behavior.start + behavior.length];
        let selected: Vec<_> = ids
            .iter()
            .flat_map(|&want| links.iter().filter(move |l| l.id == want).copied())
            .collect();
        // Work runs last pushed first, so what must happen last is pushed first.
        if kernel_resume_at(self.now, wait).is_some() {
            // Latent: every selected link starts a new thread, in order, then this one waits.
            self.work.push(Work::Wait {
                wait,
                s,
                b,
                event: event.clone(),
                state,
            });
            for link in selected.iter().rev() {
                self.work.push(Work::Start {
                    s,
                    b: link.behavior,
                    delay: link.delay,
                    event: event.clone(),
                });
            }
            return Ok(());
        }
        let Some((first, rest)) = selected.split_first() else {
            return Ok(());
        };
        // The first selected link continues this thread once the others have started (each depth-first).
        if !starts_now(first.delay) {
            self.work.push(Work::ParkAfter {
                delay: first.delay,
                s,
                b: first.behavior,
                event: event.clone(),
            });
        } else {
            self.work.push(Work::Run {
                s,
                b: first.behavior,
                event: event.clone(),
                resumed: false,
                state: None,
                ran: ran + 1,
            });
        }
        for link in rest.iter().rev() {
            self.work.push(Work::Start {
                s,
                b: link.behavior,
                delay: link.delay,
                event: event.clone(),
            });
        }
        Ok(())
    }
}

#[cfg(test)]
pub(crate) mod fixtures;
#[cfg(test)]
mod tests;

#[cfg(test)]
mod wave25_tests {
    use super::*;
    use crate::provider::{Behavior, Event, Link, Sequence};
    use crate::registry::{enable_unregistered_fallback_off, lookup};
    use ow_attr::registry::AttributeSystem;
    use ow_defs::DefStore;
    use ow_object::heap::{ObjectSpace, Origin};

    fn empty_vm(mode: ParityMode) -> (Vm, ObjRef) {
        let mut space = ObjectSpace::new();
        let obj_cls = space.classes.define("Core.Object", None, vec![]).unwrap();
        let name = space.names.intern("BehObj");
        let beh_obj = space
            .heap
            .alloc(&space.classes, obj_cls, name, None, Origin::Runtime)
            .unwrap();
        let vm = Vm::new(
            space,
            DefStore::new_empty(),
            Rc::new(AttributeSystem::new_empty()),
            mode,
        );
        (vm, beh_obj)
    }

    fn synth_provider(beh_obj: ObjRef, var_type: &str, beh_class: &str) -> Provider {
        let seq = Sequence {
            name: "Seq0".to_string(),
            enabled_on_spawn: true,
            mutex: false,
            condition: None,
            events: vec![Event {
                name: "OnTest".to_string(),
                start: 0,
                length: 1,
                variables: vec![VariableLink {
                    property: "Param0".to_string(),
                    link_type: "BVARLINK_Output".to_string(),
                    connection: 0,
                    variables: vec![0],
                }],
                enabled: true,
                max_trigger_count: 0,
                re_trigger_delay: 0.0,
            }],
            behaviors: vec![Behavior {
                object: beh_obj,
                class: beh_class.to_string(),
                name: "Beh0".to_string(),
                start: 0,
                length: 0,
                sequence: 0,
                default_output: true,
                variables: Vec::new(),
            }],
            links: vec![Link {
                behavior: 0,
                id: 0,
                delay: 0.0,
            }],
            variables: vec![Variable {
                name: "PayloadVar".to_string(),
                var_type: var_type.to_string(),
                object: String::new(),
                word: 0,
                live: None,
            }],
        };
        Provider::from_data(ProviderData {
            path: "Synth.Provider".to_string(),
            definition: beh_obj,
            sequences: vec![seq],
            values_decoded: true,
            diagnostics: Vec::new(),
        })
    }

    #[test]
    fn wave25_reference_and_default_off_keep_strict_not_ported() {
        // Reference mode ignores both opt-ins.
        let (mut vm_ref, beh_ref) = empty_vm(ParityMode::Reference);
        assert_eq!(enable_unregistered_fallback_off(&mut vm_ref), Ok(false));
        assert_eq!(enable_scalar_payload_fallback_off(&mut vm_ref), Ok(false));
        let mut p_ref = synth_provider(beh_ref, "BVAR_Int", "WillowGame.Behavior_Unknown");
        let int_payload = [PayloadElement {
            var_type: "BVAR_Int".to_string(),
            object: None,
        }];
        assert!(matches!(
            p_ref.check_payload_with_vm(&vm_ref, "OnTest", &int_payload),
            Err(BehaviorError::Vm(VmError::NotYet(n))) if n.missing == Missing::NotPorted
        ));
        p_ref
            .fire_event(&mut vm_ref, "OnTest", &DetMap::new(), -1, &[])
            .unwrap();
        assert_eq!(p_ref.errors.len(), 1);
        assert_eq!(p_ref.not_yet.len(), 1);
        assert!(p_ref.boundary.is_empty());

        // Default Off stays strict without opt-in.
        let (mut vm_off, beh_off) = empty_vm(ParityMode::Off);
        let mut p_off = synth_provider(beh_off, "BVAR_Float", "WillowGame.Behavior_Unknown");
        let float_payload = [PayloadElement {
            var_type: "BVAR_Float".to_string(),
            object: None,
        }];
        assert!(matches!(
            p_off.check_payload_with_vm(&vm_off, "OnTest", &float_payload),
            Err(BehaviorError::Vm(VmError::NotYet(n))) if n.missing == Missing::NotPorted
        ));
        p_off
            .fire_event(&mut vm_off, "OnTest", &DetMap::new(), -1, &[])
            .unwrap();
        assert_eq!(p_off.errors.len(), 1);
        assert_eq!(p_off.not_yet.len(), 1);
    }

    #[test]
    fn wave25_opt_in_off_skips_scalar_payloads_and_routes_unregistered_to_boundary() {
        let (mut vm_off, beh_off) = empty_vm(ParityMode::Off);
        assert_eq!(enable_unregistered_fallback_off(&mut vm_off), Ok(true));
        assert_eq!(enable_scalar_payload_fallback_off(&mut vm_off), Ok(true));
        // Direct lookup remains strict even with opt-in enabled.
        assert!(matches!(
            lookup(&vm_off, "WillowGame.Behavior_Unknown"),
            Err(n) if n.missing == Missing::NotPorted
        ));

        for scalar in ["BVAR_Bool", "BVAR_Int", "BVAR_Float", "BVAR_Vector"] {
            let mut p = synth_provider(beh_off, scalar, "WillowGame.Behavior_Unknown");
            let payload = [PayloadElement {
                var_type: scalar.to_string(),
                object: None,
            }];
            assert!(p.check_payload_with_vm(&vm_off, "OnTest", &payload).is_ok());
            assert!(
                p.check_payload_for_link_with_vm(&vm_off, "OnTest", 0, &payload)
                    .is_ok()
            );
            let before = vm_off
                .service::<ScalarPayloadFallbackOff>()
                .unwrap()
                .borrow()
                .skipped_bindings();
            p.fire_event_with(&mut vm_off, "OnTest", &DetMap::new(), -1, Some(&payload))
                .unwrap();
            let after = vm_off
                .service::<ScalarPayloadFallbackOff>()
                .unwrap()
                .borrow()
                .skipped_bindings();
            assert_eq!(after, before + 1);
            assert!(p.errors.is_empty());
            assert!(p.not_yet.is_empty());
            assert_eq!(p.boundary.len(), 1);
            assert_eq!(p.boundary_calls.len(), 1);
        }

        // NotRead targets stay strictly refused even with ScalarPayloadFallbackOff enabled.
        for (elem, var) in [
            ("BVAR_Object", "BVAR_NamedKismetVariable"),
            ("BVAR_Float", "BVAR_Attribute"),
            ("BVAR_Vector", "BVAR_DirectionVector"),
        ] {
            let p = synth_provider(beh_off, var, "WillowGame.Behavior_Unknown");
            let payload = [PayloadElement {
                var_type: elem.to_string(),
                object: None,
            }];
            assert!(matches!(
                p.check_payload_with_vm(&vm_off, "OnTest", &payload),
                Err(BehaviorError::Vm(VmError::NotYet(n))) if n.missing == Missing::NotRead
            ));
        }

        // BVAR_Object -> BVAR_Object still binds normally.
        let mut p_obj = synth_provider(beh_off, "BVAR_Object", "WillowGame.Behavior_Unknown");
        let obj_payload = [PayloadElement::object(Some(beh_off))];
        p_obj
            .fire_event_with(&mut vm_off, "OnTest", &DetMap::new(), -1, Some(&obj_payload))
            .unwrap();
        assert_eq!(p_obj.data.sequences[0].variables[0].live, Some(beh_off));
        assert!(p_obj.errors.is_empty());
    }
}
