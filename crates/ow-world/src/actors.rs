//! Owner: lane W5-WORLD. Actors: the level's actor list ([`Actors`], a VM service), `Actor.Spawn`, `Actor.Destroy`,
//! the engine's `SetOwner`, script events, and the walks behind `Actor.AllActors` and `Actor.DynamicActors`.
//! AI-assisted (Claude Code).
//!
//! Every rule follows NATIVE_ENGINE_CORE.md ("Spawning and lifetime", "Iterators"), read from the executable and
//! **UNVERIFIED in the running game**. Where the record leaves a step unread, or the step needs a layer this world
//! does not have (collision, physics volumes, Kismet, the state frame), the call is `NotYet` naming it, checked
//! before anything is changed where that can be known in advance.
//!
//! **One level.** The world holds the persistent level only: [`Actors::place_world_info`] puts the `WorldInfo` at
//! index 0, [`Actors::place`] adds map actors before play begins, [`spawn`] appends. Streaming levels (whose walk
//! starts at index 1, and which can be flagged unusable) are not modelled.
//!
//! **Script events** ([`send_event`]) call the function the object sees by name in its state, then its class chain
//! (`Vm::find_method`), with the engine's zeroed parameters filled in. The probe mask (`Disable('Tick')` and the
//! like) belongs to the state frame of lane W5-STATES; until it exists every probe event is sent when a function is
//! found, which is the record's rule for an object whose class or state defines the function and nothing disabled it.
//!
//! **Fields.** The rules read and write the `Engine.Actor` fields the record names (`bStatic`, `Role`, `Owner`, ...)
//! by name. An actor class that does not declare one is a typed error, never a default.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

use ow_core::{FixedHashSet, NotYet, ParityMode};
use ow_object::heap::ObjectSpace;
use ow_object::ids::{ClassId, FuncId, ObjRef, PropAddr, PropId};
use ow_object::layout::PropKind;
use ow_object::value::Value;
use ow_vm::api::{CallResult, NativeCall, Vm};
use ow_vm::error::VmError;
use ow_vm::natives_core::ActorWalk;

mod instancing;
/// The spawn's component update and the world's scene layer (lane IMPL-SPAWN-COMPONENT-ATTACH).
pub mod component_attach;
pub use component_attach::{SceneLayer, add_empty_scene, attached_to, publish_attach, record_ready};
pub use instancing::{COMPONENT_CLASS, Plan, apply_plan, instance_components, plan_components, plan_components_tracked};

/// The record these rules come from.
pub const RECORD: &str = "NATIVE_ENGINE_CORE.md (Spawning and lifetime, Iterators)";
/// The record of the destroy routine's controller and player case (lane FIX-ACTOR-DESTROY, decision 2026-11-16-79).
pub const RECORD_CONTROLLER: &str = "NATIVE_ACTOR_DESTROY.md (the controller and player case)";
/// The record of a controller's and a pawn's destroy, the kill's unlinking (lane IMPL-ACTOR-DESTROY-CONTROLLER,
/// decision 2026-11-19-92).
pub const RECORD_UNLINK: &str = "docs/verification/NATIVE_ACTOR_DESTROY_CONTROLLER.md";
/// The record of the controller list's join (lane IMPL-CONTROLLER-LIST-JOIN, decision 2026-12-04-01).
pub const RECORD_CONTROLLER_JOIN: &str = "docs/verification/NATIVE_CONTROLLER_LIST_AND_SKILL_EVENT.md (sections 2, 4)";
/// The record of the actor destroy engine notification, `GearboxMind` destroy tail, and `EndTouch`
/// (lane IMPL-ACTOR-DESTROY-ENGINE-NOTIFICATION, decision `2026-12-05-07`).
pub const RECORD_ENGINE_NOTIFICATION: &str = "docs/verification/NATIVE_ACTOR_DESTROY_ENGINE_NOTIFICATION.md";
/// The mark of a failure after state was written (the hub's ruling; the same text as the other crates' marks).
pub const PARTIAL_WRITES: &str = "stopped after partial writes";

/// Registration key for [`HeadlessDestroyPresentation`].
pub const HEADLESS_DESTROY_PRESENTATION_KEY: &str = "HeadlessDestroyPresentation";
/// Harness input line logged when [`enable_headless_destroy_presentation`] is enabled in `ParityMode::Off`.
pub const HEADLESS_DESTROY_PRESENTATION_INPUT: &str =
    "harness input: Actor.Destroy headless presentation stand-ins enabled \
     (TheEffectsCoordinator.Processes and TheGFxManager.MoviePools; hub ruling 2026-12-05-07 R1 \
     extending 2026-12-04-05; UNVERIFIED)";
/// Per-call harness input line logged when `WillowEffectCoordinator.PopAllEffects` is skipped under R1.
pub const EFFECTS_COORDINATOR_HEADLESS_LINE: &str =
    "harness input: Actor.Destroy skipped WillowEffectCoordinator.PopAllEffects on non-empty Processes \
     (headless presentation stand-in, hub ruling 2026-12-05-07 R1; UNVERIFIED)";
/// Per-call harness input line logged when `GFxMovieManager.UnregisterTarget` is skipped under R1.
pub const GFX_MANAGER_HEADLESS_LINE: &str =
    "harness input: Actor.Destroy skipped GFxMovieManager.UnregisterTarget on non-empty MoviePools \
     (headless presentation stand-in, hub ruling 2026-12-05-07 R1; UNVERIFIED)";

/// Explicit Off-only VM service enabling Approved Hub Ruling R1 (`2026-12-05-07` extending `2026-12-04-05`) for pure
/// visual/UI manager cleanups (`TheEffectsCoordinator.Processes`, `TheGFxManager.MoviePools` on `IGFxActorMovie`)
/// during `Actor.Destroy`. Default off: without it those non-empty presentation managers refuse write-free with typed
/// `NotPorted`. Gameplay managers (`ThePopulationMaster`, `TheTargetableList`) are NEVER skipped under either setting.
#[derive(Debug, Clone, Copy, Default)]
pub struct HeadlessDestroyPresentation;

/// Enables [`HeadlessDestroyPresentation`] in `ParityMode::Off`, logging [`HEADLESS_DESTROY_PRESENTATION_INPUT`].
/// Refuses in `ParityMode::Reference` or if already enabled.
pub fn enable_headless_destroy_presentation(vm: &mut Vm) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Err(VmError::Registration {
            key: HEADLESS_DESTROY_PRESENTATION_KEY.to_string(),
            reason: "headless destroy presentation stand-ins are an Off harness setting; Reference binds nothing",
        });
    }
    vm.add_service(HeadlessDestroyPresentation)?;
    vm.log.push(HEADLESS_DESTROY_PRESENTATION_INPUT.to_string());
    Ok(())
}

fn headless_destroy_presentation(vm: &Vm) -> bool {
    vm.parity == ParityMode::Off && vm.service::<HeadlessDestroyPresentation>().is_some()
}

/// Registration key for [`EffectsCoordinatorState`].
pub const EFFECTS_COORDINATOR_SERVICE_KEY: &str = "EffectsCoordinatorState";
/// Default maximum number of lifecycle records retained by [`EffectsCoordinatorState`] (Off mode, UNVERIFIED).
pub const DEFAULT_MAX_EFFECT_RECORDS: usize = 1024;
/// Absolute upper bound accepted for [`EffectsCoordinatorState`] / [`GfxManagerNotificationStub`] record caps.
pub const HARD_MAX_EFFECT_RECORDS: usize = 16_384;
/// Maximum byte length retained for an effect or notification record label (UTF-8 char-boundary truncated).
const MAX_RECORD_LABEL_BYTES: usize = 128;
/// Harness input line logged when [`enable_effects_coordinator`] is enabled in `ParityMode::Off`.
pub const EFFECTS_COORDINATOR_ENABLED_LINE: &str =
    "harness input: bounded Off-mode EffectsCoordinator enabled (UNVERIFIED)";
/// Per-call harness input line logged when `WillowEffectCoordinator.PopAllEffects` is recorded in Off mode.
pub const EFFECTS_COORDINATOR_RECORDED_LINE: &str =
    "harness input: Actor.Destroy recorded WillowEffectCoordinator.PopAllEffects (bounded Off-mode coordinator; UNVERIFIED)";

/// Registration key for [`GfxManagerNotificationStub`].
pub const GFX_MANAGER_STUB_KEY: &str = "GfxManagerNotificationStub";
/// Harness input line logged when [`enable_gfx_manager_notifications`] is enabled in `ParityMode::Off`.
pub const GFX_MANAGER_NOTIFICATIONS_ENABLED_LINE: &str =
    "harness input: bounded Off-mode GFxManager actor-destroy notifications enabled (UNVERIFIED)";
/// Per-call harness input line logged when `GFxMovieManager.UnregisterTarget` is recorded in Off mode.
pub const GFX_MANAGER_RECORDED_LINE: &str =
    "harness input: Actor.Destroy recorded GFxMovieManager.UnregisterTarget (bounded Off-mode stub; UNVERIFIED)";

fn truncate_record_label(label: &str) -> String {
    if label.len() <= MAX_RECORD_LABEL_BYTES {
        return label.to_string();
    }
    let mut end = MAX_RECORD_LABEL_BYTES;
    while end > 0 && !label.is_char_boundary(end) {
        end -= 1;
    }
    label[..end].to_string()
}

/// Lifecycle event kind recorded by [`EffectsCoordinatorState`] (`ParityMode::Off` only; **UNVERIFIED**).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EffectEventKind {
    /// A coordinated effect was dispatched or queued against an actor.
    Dispatched,
    /// Active coordinated effects were popped because an actor was destroyed.
    PoppedOnDestroy,
    /// A coordinated effect was explicitly popped/stopped.
    Popped,
}

/// One bounded entry inside [`EffectsCoordinatorState`] (`ParityMode::Off` only; **UNVERIFIED**).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EffectRecord {
    /// Monotonic 0-based sequence number assigned when accepted.
    pub seq: u64,
    /// Lifecycle event kind.
    pub kind: EffectEventKind,
    /// Target actor (or destroyed actor).
    pub actor: ObjRef,
    /// Optional coordinator or process object handle involved.
    pub process: Option<ObjRef>,
    /// Bounded UTF-8 event label.
    pub label: String,
    /// Number of `TheEffectsCoordinator.Processes` entries observed at notification time.
    pub process_count: usize,
}

/// Opt-in, bounded `ParityMode::Off` coordinator for `WillowEffectCoordinator` dispatch and destroy-time
/// `PopAllEffects` recording (**UNVERIFIED** in the running game).
///
/// Never installed automatically: existing `ParityMode::Off` callers that do not opt in (and Hub Ruling R1
/// [`HeadlessDestroyPresentation`] callers) preserve their exact prior behavior, including returning
/// [`EFFECTS_COORDINATOR_NOT_PORTED`]. In `ParityMode::Reference`, [`enable_effects_coordinator`] refuses with
/// [`VmError::Registration`].
///
/// **No invented layouts:** destroy-time handling records the event without mutating unverified fields inside
/// `TheEffectsCoordinator.Processes` entries.
#[derive(Debug)]
pub struct EffectsCoordinatorState {
    max_records: usize,
    next_seq: u64,
    dropped_records: u64,
    records: VecDeque<EffectRecord>,
}

impl EffectsCoordinatorState {
    /// Creates an empty coordinator with record capacity clamped to `0..=HARD_MAX_EFFECT_RECORDS`.
    pub fn new(max_records: usize) -> Self {
        EffectsCoordinatorState {
            max_records: max_records.min(HARD_MAX_EFFECT_RECORDS),
            next_seq: 0,
            dropped_records: 0,
            records: VecDeque::new(),
        }
    }

    pub fn max_records(&self) -> usize {
        self.max_records
    }

    pub fn len(&self) -> usize {
        self.records.len()
    }

    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }

    /// Number of events dropped because `len() == max_records()`.
    pub fn dropped_records(&self) -> u64 {
        self.dropped_records
    }

    /// Returns a deterministic oldest-first snapshot of retained records.
    pub fn snapshot(&self) -> Vec<EffectRecord> {
        self.records.iter().cloned().collect()
    }

    /// Removes and returns all retained records in oldest-first order (sequence numbers keep advancing).
    pub fn drain(&mut self) -> Vec<EffectRecord> {
        self.records.drain(..).collect()
    }

    /// Clears all retained records (sequence and drop counters are preserved).
    pub fn clear(&mut self) {
        self.records.clear();
    }

    /// Appends a bounded record, returning `true` if stored or `false` if capped (incrementing `dropped_records`).
    pub fn record(
        &mut self,
        kind: EffectEventKind,
        actor: ObjRef,
        process: Option<ObjRef>,
        label: &str,
        process_count: usize,
    ) -> bool {
        if self.records.len() >= self.max_records {
            self.dropped_records = self.dropped_records.saturating_add(1);
            return false;
        }
        let seq = self.next_seq;
        self.next_seq = self.next_seq.saturating_add(1);
        self.records.push_back(EffectRecord {
            seq,
            kind,
            actor,
            process,
            label: truncate_record_label(label),
            process_count,
        });
        true
    }

    /// Records a coordinated effect dispatch for `actor`.
    pub fn dispatch_effect(&mut self, actor: ObjRef, process: Option<ObjRef>, label: &str) -> bool {
        self.record(EffectEventKind::Dispatched, actor, process, label, 0)
    }

    /// Records an explicit effect pop/stop for `actor`.
    pub fn pop_effect(&mut self, actor: ObjRef, process: Option<ObjRef>, label: &str) -> bool {
        self.record(EffectEventKind::Popped, actor, process, label, 0)
    }

    /// Records a destroy-time `PopAllEffects` notification for `actor`.
    pub fn pop_all_for_actor(
        &mut self,
        actor: ObjRef,
        coordinator: Option<ObjRef>,
        process_count: usize,
    ) -> bool {
        self.record(
            EffectEventKind::PoppedOnDestroy,
            actor,
            coordinator,
            "PopAllEffects",
            process_count,
        )
    }
}

/// Enables [`EffectsCoordinatorState`] in `ParityMode::Off`, logging [`EFFECTS_COORDINATOR_ENABLED_LINE`].
/// Refuses in `ParityMode::Reference` or if already enabled.
pub fn enable_effects_coordinator(
    vm: &mut Vm,
    max_records: usize,
) -> Result<Rc<RefCell<EffectsCoordinatorState>>, VmError> {
    if vm.parity != ParityMode::Off {
        return Err(VmError::Registration {
            key: EFFECTS_COORDINATOR_SERVICE_KEY.to_string(),
            reason: "bounded EffectsCoordinator dispatch/recording is Off-mode only; Reference binds nothing",
        });
    }
    let service = vm.add_service(EffectsCoordinatorState::new(max_records))?;
    vm.log.push(EFFECTS_COORDINATOR_ENABLED_LINE.to_string());
    Ok(service)
}

/// Returns the installed [`EffectsCoordinatorState`] service in `ParityMode::Off`, if any.
pub fn effects_coordinator(vm: &Vm) -> Option<Rc<RefCell<EffectsCoordinatorState>>> {
    if vm.parity != ParityMode::Off {
        return None;
    }
    vm.service::<EffectsCoordinatorState>()
}

fn effects_coordinator_enabled(vm: &Vm) -> bool {
    vm.parity == ParityMode::Off && vm.service::<EffectsCoordinatorState>().is_some()
}

/// One bounded `GFxMovieManager.UnregisterTarget` record (`ParityMode::Off` only; **UNVERIFIED**).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GfxUnregisterRecord {
    /// Monotonic 0-based sequence number assigned when accepted.
    pub seq: u64,
    /// Destroyed actor implementing `IGFxActorMovie`.
    pub actor: ObjRef,
    /// `TheGFxManager` object handle observed at notification time.
    pub manager: ObjRef,
    /// Number of `MoviePools` entries observed at notification time.
    pub pool_count: usize,
}

/// Opt-in, bounded `ParityMode::Off` recorder for `GFxMovieManager.UnregisterTarget` notifications during
/// `Actor.Destroy` (**UNVERIFIED** in game). Refuses in `ParityMode::Reference`.
#[derive(Debug)]
pub struct GfxManagerNotificationStub {
    max_records: usize,
    next_seq: u64,
    dropped_records: u64,
    records: VecDeque<GfxUnregisterRecord>,
}

impl GfxManagerNotificationStub {
    /// Creates an empty recorder with capacity clamped to `0..=HARD_MAX_EFFECT_RECORDS`.
    pub fn new(max_records: usize) -> Self {
        GfxManagerNotificationStub {
            max_records: max_records.min(HARD_MAX_EFFECT_RECORDS),
            next_seq: 0,
            dropped_records: 0,
            records: VecDeque::new(),
        }
    }

    pub fn max_records(&self) -> usize {
        self.max_records
    }

    pub fn len(&self) -> usize {
        self.records.len()
    }

    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }

    pub fn dropped_records(&self) -> u64 {
        self.dropped_records
    }

    pub fn snapshot(&self) -> Vec<GfxUnregisterRecord> {
        self.records.iter().cloned().collect()
    }

    pub fn drain(&mut self) -> Vec<GfxUnregisterRecord> {
        self.records.drain(..).collect()
    }

    pub fn record_unregister(&mut self, actor: ObjRef, manager: ObjRef, pool_count: usize) -> bool {
        if self.records.len() >= self.max_records {
            self.dropped_records = self.dropped_records.saturating_add(1);
            return false;
        }
        let seq = self.next_seq;
        self.next_seq = self.next_seq.saturating_add(1);
        self.records.push_back(GfxUnregisterRecord {
            seq,
            actor,
            manager,
            pool_count,
        });
        true
    }
}

/// Enables [`GfxManagerNotificationStub`] in `ParityMode::Off`, logging [`GFX_MANAGER_NOTIFICATIONS_ENABLED_LINE`].
/// Refuses in `ParityMode::Reference` or if already enabled.
pub fn enable_gfx_manager_notifications(
    vm: &mut Vm,
    max_records: usize,
) -> Result<Rc<RefCell<GfxManagerNotificationStub>>, VmError> {
    if vm.parity != ParityMode::Off {
        return Err(VmError::Registration {
            key: GFX_MANAGER_STUB_KEY.to_string(),
            reason: "bounded GFxManager actor-destroy notifications are Off-mode only; Reference binds nothing",
        });
    }
    let service = vm.add_service(GfxManagerNotificationStub::new(max_records))?;
    vm.log.push(GFX_MANAGER_NOTIFICATIONS_ENABLED_LINE.to_string());
    Ok(service)
}

/// Returns the installed [`GfxManagerNotificationStub`] service in `ParityMode::Off`, if any.
pub fn gfx_manager_notifications(vm: &Vm) -> Option<Rc<RefCell<GfxManagerNotificationStub>>> {
    if vm.parity != ParityMode::Off {
        return None;
    }
    vm.service::<GfxManagerNotificationStub>()
}

fn gfx_manager_notifications_enabled(vm: &Vm) -> bool {
    vm.parity == ParityMode::Off && vm.service::<GfxManagerNotificationStub>().is_some()
}

/// Registration key for [`NetworkPcDestroyDetach`].
pub const NETWORK_PC_DESTROY_KEY: &str = "NetworkPcDestroyDetach";
/// Harness input line logged when [`enable_network_pc_destroy_detach`] is enabled in `ParityMode::Off`.
pub const NETWORK_PC_DESTROY_ENABLED_LINE: &str =
    "harness input: opt-in Off-mode network PlayerController destroy child-connection detach enabled (UNVERIFIED)";
/// Per-call harness input line logged when a network `PlayerController.Player` is detached on destroy.
pub const NETWORK_PC_DESTROY_DETACHED_LINE: &str =
    "harness input: Actor.Destroy detached network PlayerController.Player (opt-in Off-mode stub; UNVERIFIED)";

/// One bounded record of a detached network `PlayerController.Player` (`ParityMode::Off` only; **UNVERIFIED**).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetworkPcDetachRecord {
    /// Monotonic 0-based sequence number assigned when accepted.
    pub seq: u64,
    /// Destroyed network `PlayerController`.
    pub controller: ObjRef,
    /// Detached `Player` connection handle observed at commit time.
    pub connection: ObjRef,
}

/// Opt-in, bounded `ParityMode::Off` service allowing `Actor.Destroy` of a non-local network `PlayerController`
/// by detaching `Player = None` and recording the event (**UNVERIFIED** in game).
///
/// Never installed automatically: default `ParityMode::Off` and `ParityMode::Reference` preserve the exact
/// `NotYet::not_ported` refusal for network player controllers, and local player controller destroy remains
/// strictly refused with `LayerAbsent` in all configurations.
#[derive(Debug)]
pub struct NetworkPcDestroyDetach {
    max_records: usize,
    next_seq: u64,
    dropped_records: u64,
    records: VecDeque<NetworkPcDetachRecord>,
}

impl NetworkPcDestroyDetach {
    /// Creates an empty recorder with capacity clamped to `0..=HARD_MAX_EFFECT_RECORDS`.
    pub fn new(max_records: usize) -> Self {
        NetworkPcDestroyDetach {
            max_records: max_records.min(HARD_MAX_EFFECT_RECORDS),
            next_seq: 0,
            dropped_records: 0,
            records: VecDeque::new(),
        }
    }

    pub fn max_records(&self) -> usize {
        self.max_records
    }

    pub fn len(&self) -> usize {
        self.records.len()
    }

    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }

    pub fn dropped_records(&self) -> u64 {
        self.dropped_records
    }

    pub fn snapshot(&self) -> Vec<NetworkPcDetachRecord> {
        self.records.iter().cloned().collect()
    }

    pub fn drain(&mut self) -> Vec<NetworkPcDetachRecord> {
        self.records.drain(..).collect()
    }

    pub fn record_detach(&mut self, controller: ObjRef, connection: ObjRef) -> bool {
        if self.records.len() >= self.max_records {
            self.dropped_records = self.dropped_records.saturating_add(1);
            return false;
        }
        let seq = self.next_seq;
        self.next_seq = self.next_seq.saturating_add(1);
        self.records.push_back(NetworkPcDetachRecord {
            seq,
            controller,
            connection,
        });
        true
    }
}

/// Enables [`NetworkPcDestroyDetach`] in `ParityMode::Off`, logging [`NETWORK_PC_DESTROY_ENABLED_LINE`].
/// Refuses in `ParityMode::Reference` or if already enabled.
pub fn enable_network_pc_destroy_detach(
    vm: &mut Vm,
    max_records: usize,
) -> Result<Rc<RefCell<NetworkPcDestroyDetach>>, VmError> {
    if vm.parity != ParityMode::Off {
        return Err(VmError::Registration {
            key: NETWORK_PC_DESTROY_KEY.to_string(),
            reason: "network PlayerController destroy detach is Off-mode only; Reference binds nothing",
        });
    }
    let service = vm.add_service(NetworkPcDestroyDetach::new(max_records))?;
    vm.log.push(NETWORK_PC_DESTROY_ENABLED_LINE.to_string());
    Ok(service)
}

/// Returns the installed [`NetworkPcDestroyDetach`] service in `ParityMode::Off`, if any.
pub fn network_pc_destroy_detach(vm: &Vm) -> Option<Rc<RefCell<NetworkPcDestroyDetach>>> {
    if vm.parity != ParityMode::Off {
        return None;
    }
    vm.service::<NetworkPcDestroyDetach>()
}

fn network_pc_destroy_detach_enabled(vm: &Vm) -> bool {
    vm.parity == ParityMode::Off && vm.service::<NetworkPcDestroyDetach>().is_some()
}

/// `ROLE_Authority` (NATIVE_ENGINE_CORE.md, "Conventions": the value is 3).
pub const ROLE_AUTHORITY: u8 = 3;
/// `ROLE_SimulatedProxy`: 1, the stock UE3 `ENetRole` value. The map load's local-player spawn takes it as the remote
/// role a single-player local player gets: a port answer (NATIVE_MAP_LOAD.md section 6.3), UNVERIFIED.
pub const ROLE_SIMULATED_PROXY: u8 = 1;
/// `WorldInfo.NetMode` of a network client (NATIVE_ENGINE_CORE.md, "World time fields": the value is 3).
pub const NET_MODE_CLIENT: u8 = 3;

// ---------------------------------------------------------------------------------------------------------------
// Fields
// ---------------------------------------------------------------------------------------------------------------

fn rule_error(rule: &str, message: String) -> VmError {
    VmError::Script {
        function: rule.to_string(),
        message,
    }
}

/// The property `name` of `o`'s class, or a typed error naming the class.
pub(crate) fn prop_of(space: &ObjectSpace, o: ObjRef, name: &str) -> Result<PropId, VmError> {
    let class = space.heap.get(o)?.class;
    space.prop(class, name).ok_or_else(|| {
        rule_error(
            name,
            format!(
                "{} declares no {name} ({RECORD})",
                ow_attr::eval::class_path(space, o)
            ),
        )
    })
}

/// The value of property `name` of `o` (element 0).
pub(crate) fn field(space: &ObjectSpace, o: ObjRef, name: &str) -> Result<Value, VmError> {
    let p = prop_of(space, o, name)?;
    Ok(space.read(o, PropAddr::scalar(p))?.clone())
}

fn wrong_kind(space: &ObjectSpace, o: ObjRef, name: &str, wanted: &str, v: &Value) -> VmError {
    rule_error(
        name,
        format!(
            "{}.{name} holds {}, expected {wanted}",
            ow_attr::eval::class_path(space, o),
            v.kind_name()
        ),
    )
}

/// A bool property `name` of `o` whose **declaration** is `PropKind::Bool`, read-only (review r1 of #660, item 2):
/// another declared kind is a `VmError::Script` naming it, whatever the slot holds; then the slot must hold a bool.
pub(crate) fn declared_flag(space: &ObjectSpace, o: ObjRef, name: &str) -> Result<bool, VmError> {
    let p = prop_of(space, o, name)?;
    match space.classes.decl(p).map(|d| &d.kind) {
        Some(ow_object::layout::PropKind::Bool) => flag(space, o, name),
        other => Err(rule_error(
            name,
            format!("{}.{name} is declared as {other:?}, expected a bool", ow_attr::eval::class_path(space, o)),
        )),
    }
}

pub(crate) fn flag(space: &ObjectSpace, o: ObjRef, name: &str) -> Result<bool, VmError> {
    match field(space, o, name)? {
        Value::Bool(b) => Ok(b),
        other => Err(wrong_kind(space, o, name, "a bool", &other)),
    }
}

pub(crate) fn byte(space: &ObjectSpace, o: ObjRef, name: &str) -> Result<u8, VmError> {
    match field(space, o, name)? {
        Value::Byte(b) => Ok(b),
        other => Err(wrong_kind(space, o, name, "a byte", &other)),
    }
}

pub(crate) fn float(space: &ObjectSpace, o: ObjRef, name: &str) -> Result<f32, VmError> {
    match field(space, o, name)? {
        Value::Float(f) => Ok(f),
        other => Err(wrong_kind(space, o, name, "a float", &other)),
    }
}

pub(crate) fn object(
    space: &ObjectSpace,
    o: ObjRef,
    name: &str,
) -> Result<Option<ObjRef>, VmError> {
    match field(space, o, name)? {
        Value::Object(r) => Ok(r),
        other => Err(wrong_kind(space, o, name, "an object", &other)),
    }
}

pub(crate) fn objects(
    space: &ObjectSpace,
    o: ObjRef,
    name: &str,
) -> Result<Vec<Option<ObjRef>>, VmError> {
    let v = field(space, o, name)?;
    let Some(items) = v.elements() else {
        return Err(wrong_kind(space, o, name, "an array", &v));
    };
    items
        .iter()
        .map(|x| match x {
            Value::Object(r) => Ok(*r),
            other => Err(wrong_kind(space, o, name, "an array of objects", other)),
        })
        .collect()
}

pub(crate) fn set_field(
    space: &mut ObjectSpace,
    o: ObjRef,
    name: &str,
    v: Value,
) -> Result<(), VmError> {
    let p = prop_of(space, o, name)?;
    space.write(o, PropAddr::scalar(p), v)?;
    Ok(())
}

/// The name of `o`'s `Physics` value in its enum (`PHYS_None`, `PHYS_Rotating`, ...), read from the property's
/// enum so no enum value is assumed. Borrows directly from the name table without heap allocation for unnumbered
/// enum names.
pub(crate) fn physics_name<'a>(
    space: &'a ObjectSpace,
    o: ObjRef,
) -> Result<std::borrow::Cow<'a, str>, VmError> {
    let p = prop_of(space, o, "Physics")?;
    let b = match space.read(o, PropAddr::scalar(p))? {
        Value::Byte(b) => *b,
        other => return Err(wrong_kind(space, o, "Physics", "a byte", other)),
    };
    let e = match space.classes.decl(p).map(|d| &d.kind) {
        Some(PropKind::Byte { enum_: Some(e) }) => *e,
        _ => {
            return Err(rule_error(
                "Physics",
                format!(
                    "{}.Physics names no enum",
                    ow_attr::eval::class_path(space, o)
                ),
            ));
        }
    };
    let values = space
        .classes
        .enum_layout(e)
        .map(|l| l.values())
        .unwrap_or(&[]);
    match values.get(usize::from(b)) {
        Some(n) => Ok(space.names.text(*n)),
        None => Err(rule_error(
            "Physics",
            format!(
                "{}.Physics is {b}, outside its enum",
                ow_attr::eval::class_path(space, o)
            ),
        )),
    }
}

/// Zero-allocation check for whether `o`'s `Physics` enum value is `PHYS_None`.
pub(crate) fn is_phys_none(space: &ObjectSpace, o: ObjRef) -> Result<bool, VmError> {
    Ok(physics_name(space, o)?.as_ref() == "PHYS_None")
}

/// The name of `o`'s `Physics` value in its enum (`PHYS_None`, `PHYS_Rotating`, ...), read from the property's
/// enum so no enum value is assumed.
pub(crate) fn physics(space: &ObjectSpace, o: ObjRef) -> Result<String, VmError> {
    physics_name(space, o).map(std::borrow::Cow::into_owned)
}

/// Whether `o` is destroyed: freed, marked destroyed in the heap (pending kill), or `bDeleteMe` set on a class that
/// declares it (NATIVE_ENGINE_CORE.md, "Conventions": pending kill).
pub fn is_destroyed(space: &ObjectSpace, o: ObjRef) -> Result<bool, VmError> {
    if !space.heap.contains(o) {
        return Ok(true);
    }
    let x = space.heap.get(o)?;
    if x.destroyed {
        return Ok(true);
    }
    match space.prop(x.class, "bDeleteMe") {
        Some(_) => flag(space, o, "bDeleteMe"),
        None => Ok(false),
    }
}

/// Whether a class named `name` is `class` or one of its super classes.
fn class_named_in_chain(space: &ObjectSpace, class: ClassId, name: &str) -> bool {
    let mut cursor = Some(class);
    let mut steps = 0usize;
    while let Some(c) = cursor {
        let Some(layout) = space.classes.get_layout(c) else {
            return false;
        };
        if layout.path().name().eq_ignore_ascii_case(name) {
            return true;
        }
        steps += 1;
        if steps > space.classes.len() {
            return false; // a chain longer than the table loops; the class table refuses one, so this is a guard
        }
        cursor = layout.super_class();
    }
    false
}

// ---------------------------------------------------------------------------------------------------------------
// The world's controller and pawn lists (lane IMPL-ACTOR-DESTROY-CONTROLLER, decision 2026-11-19-92)
// ---------------------------------------------------------------------------------------------------------------

/// One of the world's two linked lists (NATIVE_ACTOR_DESTROY_CONTROLLER.md sections 2 to 4): its head on the
/// `WorldInfo`, and each member's link to the next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorldList {
    /// `WorldInfo.ControllerList`, linked through `Controller.NextController`.
    Controllers,
    /// `WorldInfo.PawnList`, linked through `Pawn.NextPawn`.
    Pawns,
}

impl WorldList {
    pub fn head(self) -> &'static str {
        match self {
            WorldList::Controllers => "ControllerList",
            WorldList::Pawns => "PawnList",
        }
    }

    pub fn next(self) -> &'static str {
        match self {
            WorldList::Controllers => "NextController",
            WorldList::Pawns => "NextPawn",
        }
    }

    fn named(self) -> &'static str {
        match self {
            WorldList::Controllers => "the world's controller list",
            WorldList::Pawns => "the world's pawn list",
        }
    }

    /// The list `o` belongs in, by its class: a `Controller`, a `Pawn`, or neither.
    pub fn of(space: &ObjectSpace, o: ObjRef) -> Result<Option<WorldList>, VmError> {
        let class = space.heap.get(o)?.class;
        Ok(if class_named_in_chain(space, class, "Controller") {
            Some(WorldList::Controllers)
        } else if class_named_in_chain(space, class, "Pawn") {
            Some(WorldList::Pawns)
        } else {
            None
        })
    }
}

/// The `WorldInfo` that holds `list`: the world's, when its class declares the list's head. None: the world does not
/// hold that list (the port's lists are kept only on a `WorldInfo` that declares them).
pub fn list_holder(space: &ObjectSpace, actors: &Actors, list: WorldList) -> Result<Option<ObjRef>, VmError> {
    let Some(wi) = actors.world_info else {
        return Ok(None);
    };
    Ok(space.prop(space.heap.get(wi)?.class, list.head()).map(|_| wi))
}

/// The members of `list` in link order, from the holder's head. A link that loops, or that runs longer than the heap,
/// is bad data (a typed error).
pub fn list_members(space: &ObjectSpace, holder: ObjRef, list: WorldList) -> Result<Vec<ObjRef>, VmError> {
    let mut out = Vec::new();
    let mut cursor = object(space, holder, list.head())?;
    while let Some(o) = cursor {
        if out.contains(&o) || out.len() > space.heap.len() {
            return Err(rule_error(list.head(), format!("{} loops through {o:?}", list.head())));
        }
        out.push(o);
        cursor = object(space, o, list.next())?;
    }
    Ok(out)
}

/// Adds `o` at the head of `list` (section 4, "Adding": newest first). A pawn already in the list is first removed.
fn link_head(space: &mut ObjectSpace, holder: ObjRef, list: WorldList, o: ObjRef) -> Result<(), VmError> {
    if list == WorldList::Pawns && list_members(space, holder, list)?.contains(&o) {
        unlink(space, holder, list, o)?;
    }
    let head = object(space, holder, list.head())?;
    set_field(space, o, list.next(), Value::Object(head))?;
    set_field(space, holder, list.head(), Value::Object(Some(o)))
}

/// Residency check for the controller-list join (NATIVE_CONTROLLER_LIST_AND_SKILL_EVENT.md section 4.1): an unloaded
/// stand-in, failed load, or short-slot object is a typed `NotRead`, never loaded.
fn resident_for_join(vm: &Vm, o: ObjRef) -> Result<(), VmError> {
    let x = vm.space.heap.get(o)?;
    let short = vm.space.classes.get_layout(x.class).is_some_and(|l| x.slots.len() < l.slot_count() as usize);
    if vm.defs.is_unloaded(&vm.space, o) || vm.defs.is_failed(&vm.space, o) || short {
        let name = vm.defs.handle_path(o).unwrap_or_else(|| crate::pools::object_path(&vm.space, o));
        return Err(NotYet::not_read(
            format!("{name}: an object the store has not loaded (a load is a write)"),
            RECORD_CONTROLLER_JOIN,
        )
        .into());
    }
    Ok(())
}

/// A scalar object property `name` on `o`: declared as `PropKind::Object` with `array_dim == 1` and holding
/// `Value::Object`, else `VmError::Script`. Reads only.
fn declared_object_prop(space: &ObjectSpace, o: ObjRef, name: &str) -> Result<(PropId, Option<ObjRef>), VmError> {
    let p = prop_of(space, o, name)?;
    match space.classes.decl(p) {
        Some(d) if matches!(d.kind, PropKind::Object { .. }) && d.array_dim == 1 => {}
        other => {
            return Err(rule_error(
                name,
                format!(
                    "{}.{name} is declared as {:?}, expected a scalar object",
                    ow_attr::eval::class_path(space, o),
                    other.map(|d| (&d.kind, d.array_dim))
                ),
            ));
        }
    }
    match space.read(o, PropAddr::scalar(p))? {
        Value::Object(r) => Ok((p, *r)),
        other => Err(wrong_kind(space, o, name, "an object", other)),
    }
}

/// A scalar bool property `name` on `o`: declared as `PropKind::Bool` with `array_dim == 1` and holding `Value::Bool`,
/// else `VmError::Script`. Reads only.
fn declared_bool_prop(space: &ObjectSpace, o: ObjRef, name: &str) -> Result<(PropId, bool), VmError> {
    let p = prop_of(space, o, name)?;
    match space.classes.decl(p) {
        Some(d) if matches!(d.kind, PropKind::Bool) && d.array_dim == 1 => {}
        other => {
            return Err(rule_error(
                name,
                format!(
                    "{}.{name} is declared as {:?}, expected a scalar bool",
                    ow_attr::eval::class_path(space, o),
                    other.map(|d| (&d.kind, d.array_dim))
                ),
            ));
        }
    }
    match space.read(o, PropAddr::scalar(p))? {
        Value::Bool(b) => Ok((p, *b)),
        other => Err(wrong_kind(space, o, name, "a bool", other)),
    }
}

/// Validated write plan for [`join_controller`].
struct ControllerJoinPlan {
    holder: ObjRef,
    head_prop: PropId,
    next_prop: PropId,
    old_head: Option<ObjRef>,
}

/// Write-free, load-free preflight of adding controller `c` to the head of `WorldInfo.ControllerList`
/// (NATIVE_CONTROLLER_LIST_AND_SKILL_EVENT.md section 4.1; UNVERIFIED in game):
/// 1. No `Actors` service or no placed `WorldInfo`: `Ok(None)` (no-op).
/// 2. Placed `WorldInfo` residency checked first (`NotRead` if unloaded/failed/short-slot); only if the resident
///    `WorldInfo` declares no `ControllerList` is it a no-op (`Ok(None)`).
/// 3. `c` resident (`NotRead`), `holder.ControllerList` and `c.NextController` declared as scalar objects and
///    `c.bDeleteMe` as a scalar bool (`VmError::Script`).
/// 4. Existing chain walked from `ControllerList`: every entry resident (`NotRead`) with scalar object
///    `NextController` (`VmError::Script`); loop, chain longer than the heap, or `c` already present: `VmError::Script`.
/// 5. `c.bDeleteMe` set: `Ok(None)` (not linked).
/// 6. Dry-run both exact writes via `Heap::check_write_in` (`c.NextController := old_head`,
///    `holder.ControllerList := Some(c)`), reporting any mismatch as `VmError::Script` before either write runs.
fn plan_controller_join(vm: &Vm, c: ObjRef) -> Result<Option<ControllerJoinPlan>, VmError> {
    plan_controller_join_inner(vm, c, true)
}

/// Preflight for joining `c` into `WorldInfo.ControllerList`. When `check_duplicate` is false (pre-allocation
/// template preflight in `spawn_from`), `c` is the spawn template rather than the newly allocated controller, so an
/// existing chain entry equal to `c` is not rejected as a duplicate — the newly spawned controller will have a
/// distinct `ObjRef` and runs `plan_controller_join` (`check_duplicate = true`) right before writing.
fn plan_controller_join_inner(
    vm: &Vm,
    c: ObjRef,
    check_duplicate: bool,
) -> Result<Option<ControllerJoinPlan>, VmError> {
    let Some(actors) = vm.service::<Actors>() else {
        return Ok(None);
    };
    let Some(holder) = actors.try_borrow().map_err(borrow_err)?.world_info else {
        return Ok(None);
    };
    resident_for_join(vm, holder)?;
    let holder_class = vm.space.heap.get(holder)?.class;
    if vm.space.prop(holder_class, "ControllerList").is_none() {
        return Ok(None);
    }
    resident_for_join(vm, c)?;
    let (head_prop, old_head) = declared_object_prop(&vm.space, holder, "ControllerList")?;
    let (next_prop, _) = declared_object_prop(&vm.space, c, "NextController")?;
    let (_, deleted) = declared_bool_prop(&vm.space, c, "bDeleteMe")?;

    let mut visited = FixedHashSet::default();
    let mut cursor = old_head;
    while let Some(cur) = cursor {
        if check_duplicate && cur == c {
            return Err(rule_error(
                "ControllerList",
                format!("controller {c:?} is already in ControllerList"),
            ));
        }
        if !visited.insert(cur) || visited.len() > vm.space.heap.len() {
            return Err(rule_error(
                "ControllerList",
                format!("ControllerList loops through {cur:?}"),
            ));
        }
        resident_for_join(vm, cur)?;
        let (_, next) = declared_object_prop(&vm.space, cur, "NextController")?;
        cursor = next;
    }

    if check_duplicate && deleted {
        return Ok(None);
    }

    vm.space
        .heap
        .check_write_in(&vm.space.classes, c, PropAddr::scalar(next_prop), &[], &Value::Object(old_head))
        .map_err(|e| rule_error("ControllerList", format!("writing NextController: {e}")))?;
    vm.space
        .heap
        .check_write_in(&vm.space.classes, holder, PropAddr::scalar(head_prop), &[], &Value::Object(Some(c)))
        .map_err(|e| rule_error("ControllerList", format!("writing ControllerList: {e}")))?;

    Ok(Some(ControllerJoinPlan {
        holder,
        head_prop,
        next_prop,
        old_head,
    }))
}

/// Inserts controller `c` at the head of the placed `WorldInfo.ControllerList` after a full write-free, load-free
/// preflight ([`plan_controller_join`], NATIVE_CONTROLLER_LIST_AND_SKILL_EVENT.md section 4.1; UNVERIFIED in game).
/// Returns `Ok(true)` if linked, `Ok(false)` on a permitted no-op (no `Actors`, no `WorldInfo`, resident `WorldInfo`
/// without `ControllerList`, or `c.bDeleteMe` set).
pub fn join_controller(vm: &mut Vm, c: ObjRef) -> Result<bool, VmError> {
    let Some(plan) = plan_controller_join(vm, c)? else {
        return Ok(false);
    };
    vm.space.write(c, PropAddr::scalar(plan.next_prop), Value::Object(plan.old_head))?;
    vm.space.write(plan.holder, PropAddr::scalar(plan.head_prop), Value::Object(Some(c)))?;
    Ok(true)
}

/// The harness log line recorded when [`harness_join_controller`] links a controller in `Off` mode.
pub fn harness_join_line(path: &str) -> String {
    format!(
        "harness input: {path} joins WorldInfo.ControllerList at its harness spawn, as the game's controller \
         post-begin-play step does (UNVERIFIED)"
    )
}

/// Approved Off-only harness join (hub ruling 2026-12-04, decision 2026-12-04-01;
/// NATIVE_CONTROLLER_LIST_AND_SKILL_EVENT.md section 4.2): links `c` via [`join_controller`] and logs
/// [`harness_join_line`] when linked. No-op in `ParityMode::Reference`.
pub fn harness_join_controller(vm: &mut Vm, c: ObjRef) -> Result<bool, VmError> {
    if vm.parity != ParityMode::Off {
        return Ok(false);
    }
    let joined = join_controller(vm, c)?;
    if joined {
        let path = crate::pools::object_path(&vm.space, c);
        vm.log.push(harness_join_line(&path));
    }
    Ok(joined)
}

/// Unlinks `o` from `list`: the head, or its predecessor's link, takes `o`'s link. A member not in the list is left
/// alone. `o`'s own link is not changed here.
fn unlink(space: &mut ObjectSpace, holder: ObjRef, list: WorldList, o: ObjRef) -> Result<(), VmError> {
    let members = list_members(space, holder, list)?;
    let Some(at) = members.iter().position(|&m| m == o) else {
        return Ok(());
    };
    let next = object(space, o, list.next())?;
    match at.checked_sub(1).map(|i| members[i]) {
        None => set_field(space, holder, list.head(), Value::Object(next)),
        Some(prev) => set_field(space, prev, list.next(), Value::Object(next)),
    }
}

// ---------------------------------------------------------------------------------------------------------------
// The level's actor list
// ---------------------------------------------------------------------------------------------------------------

/// Default per-walk iteration cap for `ParityMode::Off` actor walk helpers (UNVERIFIED host safety guard).
pub const DEFAULT_MAX_WALK_ITERATIONS: usize = 65_536;
/// Absolute upper bound accepted by [`Actors::set_max_walk_iterations`].
pub const HARD_MAX_WALK_ITERATIONS: usize = 1_048_576;

/// The persistent level's actor list and play state (module documentation). A VM service.
#[derive(Debug)]
pub struct Actors {
    actor_class: ClassId,
    list: Vec<ObjRef>,
    /// Monotonic counter incremented on every push or removal in `list`, enabling O(1) downstream cache validation.
    list_generation: u64,
    first_dynamic: usize,
    begun_play: bool,
    world_info: Option<ObjRef>,
    destroying: Vec<ObjRef>,
    /// The engine's local players' controllers, in player index order (`Actor.LocalPlayerControllers`).
    local_players: Vec<ObjRef>,
    /// Per-walk iteration cap for `ParityMode::Off` walk helpers (`1..=HARD_MAX_WALK_ITERATIONS`).
    max_walk_iterations: usize,
}

impl Actors {
    /// An empty level whose actors are instances of `actor_class` (`Engine.Actor`).
    pub fn new(actor_class: ClassId) -> Self {
        Actors {
            actor_class,
            list: Vec::new(),
            list_generation: 0,
            first_dynamic: 0,
            begun_play: false,
            world_info: None,
            destroying: Vec::new(),
            local_players: Vec::new(),
            max_walk_iterations: DEFAULT_MAX_WALK_ITERATIONS,
        }
    }

    pub fn max_walk_iterations(&self) -> usize {
        self.max_walk_iterations
    }

    /// Sets the per-walk iteration cap used by `ParityMode::Off` actor walk helpers (clamped to
    /// `1..=HARD_MAX_WALK_ITERATIONS`). Does not change `Actors::walk` in `ParityMode::Reference`.
    pub fn set_max_walk_iterations(&mut self, cap: usize) {
        self.max_walk_iterations = cap.clamp(1, HARD_MAX_WALK_ITERATIONS);
    }

    pub fn actor_class(&self) -> ClassId {
        self.actor_class
    }

    #[cfg(test)]
    pub(crate) fn destroying_len(&self) -> usize {
        self.destroying.len()
    }

    pub fn world_info(&self) -> Option<ObjRef> {
        self.world_info
    }

    pub fn begun_play(&self) -> bool {
        self.begun_play
    }

    /// The level's actor list in order: index 0 is the `WorldInfo`, then the map's actors, then spawned ones.
    pub fn list(&self) -> &[ObjRef] {
        &self.list
    }

    /// Monotonic generation counter incremented whenever `list` has an actor added or removed.
    pub fn list_generation(&self) -> u64 {
        self.list_generation
    }

    pub fn first_dynamic(&self) -> usize {
        self.first_dynamic
    }

    fn refuse(what: &str) -> VmError {
        rule_error("Actors", what.to_string())
    }

    /// Adds `controller` as the next local player's controller (the engine's local player list, in player index
    /// order; a single-player world has one). Who logs a local player in, and when, is the engine's (not read); the
    /// caller that makes the player's controller adds it. A controller already listed is refused.
    pub fn add_local_player(&mut self, controller: ObjRef) -> Result<(), VmError> {
        if self.local_players.contains(&controller) {
            return Err(Self::refuse("the controller is already a local player"));
        }
        self.local_players.push(controller);
        Ok(())
    }

    /// The local players' controllers, in player index order.
    pub fn local_players(&self) -> &[ObjRef] {
        &self.local_players
    }

    /// Puts the level's `WorldInfo` at index 0 (the map load does this first).
    pub fn place_world_info(&mut self, world_info: ObjRef) -> Result<(), VmError> {
        if !self.list.is_empty() {
            return Err(Self::refuse(
                "the WorldInfo must be the level's first actor",
            ));
        }
        self.list.push(world_info);
        self.list_generation = self.list_generation.wrapping_add(1);
        self.world_info = Some(world_info);
        Ok(())
    }

    /// Adds a map actor (the map load, before play begins; after that actors come from [`spawn`]).
    pub fn place(&mut self, actor: ObjRef) -> Result<(), VmError> {
        if self.world_info.is_none() {
            return Err(Self::refuse("place the WorldInfo first"));
        }
        if self.begun_play {
            return Err(Self::refuse("map actors are placed before play begins"));
        }
        self.list.push(actor);
        self.list_generation = self.list_generation.wrapping_add(1);
        Ok(())
    }

    /// The level's first-dynamic-actor index, where `DynamicActors` starts. The map load states it: how the game
    /// orders a level's list and computes the index is not in the record (UNVERIFIED); 0 until set.
    pub fn set_first_dynamic(&mut self, index: usize) -> Result<(), VmError> {
        if index > self.list.len() {
            return Err(Self::refuse(
                "the first dynamic index is past the actor list",
            ));
        }
        self.first_dynamic = index;
        Ok(())
    }

    /// Play begins: from now on [`spawn`] runs the begin-play events and refuses static classes. The begin-play pass
    /// the game runs over actors that existed before is not read (NATIVE_ENGINE_CORE.md, "Not read yet"); none is run.
    pub fn begin_play(&mut self) {
        self.begun_play = true;
    }

    /// The candidates of `AllActors` (`ActorWalk::All`: from index 0) or `DynamicActors` (from the first dynamic
    /// index, skipping `bStatic` actors), in list order, destroyed ones skipped. Hidden actors are not skipped.
    /// `ActorWalk::LocalPlayers`: the local players' controllers in player index order, destroyed ones skipped.
    pub fn walk(&self, space: &ObjectSpace, which: ActorWalk) -> Result<Vec<ObjRef>, VmError> {
        let (start, dynamic) = match which {
            ActorWalk::All => (0, false),
            ActorWalk::Dynamic => (self.first_dynamic, true),
            ActorWalk::LocalPlayers => {
                let mut out = Vec::new();
                for &o in &self.local_players {
                    if !is_destroyed(space, o)? {
                        out.push(o);
                    }
                }
                return Ok(out);
            }
            other => {
                return Err(NotYet::not_ported(format!("the actor walk {other:?}"), RECORD).into());
            }
        };
        let mut out = Vec::new();
        for &o in self.list.get(start..).unwrap_or(&[]) {
            if is_destroyed(space, o)? || (dynamic && flag(space, o, "bStatic")?) {
                continue;
            }
            out.push(o);
        }
        Ok(out)
    }

    /// Capped `ParityMode::Off` companion to [`Actors::walk`] (**UNVERIFIED** host safety guard): enforces
    /// [`Actors::max_walk_iterations`] across `All`, `Dynamic`, and `LocalPlayers`. Leaves [`Actors::walk`]
    /// unchanged for `ParityMode::Reference` and existing callers.
    pub fn walk_capped(&self, space: &ObjectSpace, which: ActorWalk) -> Result<Vec<ObjRef>, VmError> {
        let (start, dynamic) = match which {
            ActorWalk::All => (0, false),
            ActorWalk::Dynamic => (self.first_dynamic, true),
            ActorWalk::LocalPlayers => {
                let mut out = Vec::new();
                for &o in self.local_players.iter().take(self.max_walk_iterations) {
                    if !is_destroyed(space, o)? {
                        out.push(o);
                    }
                }
                return Ok(out);
            }
            other => {
                return Err(NotYet::not_ported(format!("the actor walk {other:?}"), RECORD).into());
            }
        };
        let mut out = Vec::new();
        for &o in self
            .list
            .get(start..)
            .unwrap_or(&[])
            .iter()
            .take(self.max_walk_iterations)
        {
            if is_destroyed(space, o)? || (dynamic && flag(space, o, "bStatic")?) {
                continue;
            }
            out.push(o);
        }
        Ok(out)
    }

    /// `Actor.ChildActors` walk (NATIVE_ENGINE_CORE.md, UNVERIFIED in game): walks the level actor list in
    /// deterministic spawn/list order (capped at [`Actors::max_walk_iterations`]), skips destroyed actors, and yields
    /// actors whose `Owner == Some(owner)` and whose class matches `base_class` (or all actor classes when `None`).
    pub fn walk_children(
        &self,
        space: &ObjectSpace,
        owner: ObjRef,
        base_class: Option<ClassId>,
    ) -> Result<Vec<ObjRef>, VmError> {
        let mut out = Vec::new();
        for &o in self.list.iter().take(self.max_walk_iterations) {
            if is_destroyed(space, o)? {
                continue;
            }
            if !class_matches(space, o, base_class)? {
                continue;
            }
            if object(space, o, "Owner")? == Some(owner) {
                out.push(o);
            }
        }
        Ok(out)
    }

    /// `Actor.BasedActors` walk (NATIVE_ENGINE_CORE.md, UNVERIFIED in game): walks `base_actor.Attached` in array
    /// order (capped at [`Actors::max_walk_iterations`]), skips null and destroyed entries, and applies `base_class`.
    pub fn walk_based(
        &self,
        space: &ObjectSpace,
        base_actor: ObjRef,
        base_class: Option<ClassId>,
    ) -> Result<Vec<ObjRef>, VmError> {
        let mut out = Vec::new();
        for o in objects(space, base_actor, "Attached")?
            .into_iter()
            .take(self.max_walk_iterations)
            .flatten()
        {
            if is_destroyed(space, o)? {
                continue;
            }
            if class_matches(space, o, base_class)? {
                out.push(o);
            }
        }
        Ok(out)
    }

    /// `Actor.TouchingActors` walk (NATIVE_ENGINE_CORE.md, UNVERIFIED in game): walks `actor.Touching` in array
    /// order (capped at [`Actors::max_walk_iterations`]), skips null and destroyed entries, and applies `base_class`.
    pub fn walk_touching(
        &self,
        space: &ObjectSpace,
        actor: ObjRef,
        base_class: Option<ClassId>,
    ) -> Result<Vec<ObjRef>, VmError> {
        let mut out = Vec::new();
        for o in objects(space, actor, "Touching")?
            .into_iter()
            .take(self.max_walk_iterations)
            .flatten()
        {
            if is_destroyed(space, o)? {
                continue;
            }
            if class_matches(space, o, base_class)? {
                out.push(o);
            }
        }
        Ok(out)
    }

    /// `Actor.RadiusActors` walk (UNVERIFIED in game): walks the level actor list in deterministic order
    /// (capped at [`Actors::max_walk_iterations`]), returning non-destroyed actors matching `base_class` whose finite
    /// `Location` lies within `radius` of `origin`.
    /// Non-finite/non-positive `radius` or non-finite `origin` yields an empty list.
    pub fn walk_radius(
        &self,
        space: &ObjectSpace,
        origin: [f32; 3],
        radius: f32,
        base_class: Option<ClassId>,
    ) -> Result<Vec<ObjRef>, VmError> {
        if !radius.is_finite() || radius <= 0.0 || !origin.iter().all(|v| v.is_finite()) {
            return Ok(Vec::new());
        }
        let r_sq = f64::from(radius) * f64::from(radius);
        let mut out = Vec::new();
        for &o in self.list.iter().take(self.max_walk_iterations) {
            if is_destroyed(space, o)? || !class_matches(space, o, base_class)? {
                continue;
            }
            let Some(loc) = actor_location(space, o)? else {
                continue;
            };
            if dist_sq_f64(origin, loc) <= r_sq {
                out.push(o);
            }
        }
        Ok(out)
    }

    /// `Actor.CollidingActors` walk (NATIVE_ENGINE_CORE.md, UNVERIFIED in game): walks the level actor list in
    /// deterministic order (capped at [`Actors::max_walk_iterations`]), requiring `bCollideActors == true`, matching
    /// `base_class` and optional `interface_class`, and testing either point-in-sphere (`!use_overlap`) or
    /// cylinder-sphere overlap (`use_overlap`).
    /// Non-finite/non-positive `radius` or non-finite `origin` yields an empty list.
    pub fn walk_colliding(
        &self,
        vm: &Vm,
        origin: [f32; 3],
        radius: f32,
        use_overlap: bool,
        base_class: Option<ClassId>,
        interface_class: Option<ClassId>,
    ) -> Result<Vec<ObjRef>, VmError> {
        if !radius.is_finite() || radius <= 0.0 || !origin.iter().all(|v| v.is_finite()) {
            return Ok(Vec::new());
        }
        let space = &vm.space;
        let mut out = Vec::new();
        for &o in self.list.iter().take(self.max_walk_iterations) {
            if is_destroyed(space, o)?
                || !class_matches(space, o, base_class)?
                || !interface_matches(vm, o, interface_class)?
                || !flag(space, o, "bCollideActors")?
            {
                continue;
            }
            let Some(loc) = actor_location(space, o)? else {
                continue;
            };
            if sphere_hits_actor(space, o, loc, origin, radius, use_overlap) {
                out.push(o);
            }
        }
        Ok(out)
    }

    /// `Actor.OverlappingActors` walk (NATIVE_ENGINE_CORE.md, UNVERIFIED in game): walks the level actor list in
    /// deterministic order (capped at [`Actors::max_walk_iterations`]) without requiring `bCollideActors`, optionally
    /// skipping `bHidden` actors, and testing cylinder-sphere overlap against `(origin, radius)`.
    /// Non-finite/non-positive `radius` or non-finite `origin` yields an empty list.
    pub fn walk_overlapping(
        &self,
        space: &ObjectSpace,
        origin: [f32; 3],
        radius: f32,
        ignore_hidden: bool,
        base_class: Option<ClassId>,
    ) -> Result<Vec<ObjRef>, VmError> {
        if !radius.is_finite() || radius <= 0.0 || !origin.iter().all(|v| v.is_finite()) {
            return Ok(Vec::new());
        }
        let mut out = Vec::new();
        for &o in self.list.iter().take(self.max_walk_iterations) {
            if is_destroyed(space, o)?
                || !class_matches(space, o, base_class)?
                || (ignore_hidden && actor_is_hidden(space, o)?)
            {
                continue;
            }
            let Some(loc) = actor_location(space, o)? else {
                continue;
            };
            if sphere_hits_actor(space, o, loc, origin, radius, true) {
                out.push(o);
            }
        }
        Ok(out)
    }

    /// `Actor.VisibleActors` walk (NATIVE_ENGINE_CORE.md, UNVERIFIED in game): walks the level actor list in
    /// deterministic order (capped at [`Actors::max_walk_iterations`]), skipping destroyed and `bHidden` actors; when
    /// `radius > 0.0`, candidates must be strictly closer than `radius` (radius `0.0` means unlimited); checks line of
    /// sight from `origin` to candidate `Location` via installed `WorldCollisionProvider` (or `SpawnCollision`, else
    /// unobstructed).
    /// Non-finite or negative `radius`, or non-finite `origin`, yields an empty list.
    pub fn walk_visible(
        &self,
        vm: &Vm,
        origin: [f32; 3],
        radius: f32,
        base_class: Option<ClassId>,
    ) -> Result<Vec<ObjRef>, VmError> {
        if !radius.is_finite() || radius < 0.0 || !origin.iter().all(|v| v.is_finite()) {
            return Ok(Vec::new());
        }
        let space = &vm.space;
        let r_sq = if radius > 0.0 {
            Some(f64::from(radius) * f64::from(radius))
        } else {
            None
        };
        let mut out = Vec::new();
        for &o in self.list.iter().take(self.max_walk_iterations) {
            if is_destroyed(space, o)?
                || !class_matches(space, o, base_class)?
                || actor_is_hidden(space, o)?
            {
                continue;
            }
            let Some(loc) = actor_location(space, o)? else {
                continue;
            };
            if let Some(limit_sq) = r_sq
                && dist_sq_f64(origin, loc) >= limit_sq
            {
                continue;
            }
            if line_of_sight_clear(vm, origin, loc, [0.0, 0.0, 0.0])? {
                out.push(o);
            }
        }
        Ok(out)
    }

    /// `Actor.VisibleCollidingActors` walk (NATIVE_ENGINE_CORE.md, UNVERIFIED in game): overlap-style candidate
    /// selection (capped at [`Actors::max_walk_iterations`]) requiring `bCollideActors == true` with optional
    /// `ignore_hidden` and `interface_class`, followed by a line-of-sight sweep (unless `skip_trace_test` is true)
    /// using `extent`.
    /// Non-finite/non-positive `radius`, non-finite `origin`, or non-finite/negative `extent` yields an empty list.
    #[allow(clippy::too_many_arguments)]
    pub fn walk_visible_colliding(
        &self,
        vm: &Vm,
        origin: [f32; 3],
        radius: f32,
        ignore_hidden: bool,
        extent: [f32; 3],
        skip_trace_test: bool,
        base_class: Option<ClassId>,
        interface_class: Option<ClassId>,
    ) -> Result<Vec<ObjRef>, VmError> {
        if !radius.is_finite()
            || radius <= 0.0
            || !origin.iter().all(|v| v.is_finite())
            || !extent.iter().all(|v| v.is_finite() && *v >= 0.0)
        {
            return Ok(Vec::new());
        }
        let space = &vm.space;
        let mut out = Vec::new();
        for &o in self.list.iter().take(self.max_walk_iterations) {
            if is_destroyed(space, o)?
                || !class_matches(space, o, base_class)?
                || !interface_matches(vm, o, interface_class)?
                || !flag(space, o, "bCollideActors")?
                || (ignore_hidden && actor_is_hidden(space, o)?)
            {
                continue;
            }
            let Some(loc) = actor_location(space, o)? else {
                continue;
            };
            if !sphere_hits_actor(space, o, loc, origin, radius, true) {
                continue;
            }
            if skip_trace_test || line_of_sight_clear(vm, origin, loc, extent)? {
                out.push(o);
            }
        }
        Ok(out)
    }

    /// `Actor.ComponentList` walk (`ParityMode::Off` only; **UNVERIFIED** in game): walks `actor.Components` in array
    /// order (capped at [`Actors::max_walk_iterations`]), skips null and destroyed entries, and applies `base_class`.
    /// Returns an empty list if `Components` is undeclared on `actor`.
    pub fn walk_components(
        &self,
        space: &ObjectSpace,
        actor: ObjRef,
        base_class: Option<ClassId>,
    ) -> Result<Vec<ObjRef>, VmError> {
        let mut out = Vec::new();
        for comp in read_opt_object_array(space, actor, "Components")
            .into_iter()
            .take(self.max_walk_iterations)
        {
            if !space.heap.contains(comp) || space.heap.get(comp)?.destroyed {
                continue;
            }
            if class_matches(space, comp, base_class)? {
                out.push(comp);
            }
        }
        Ok(out)
    }

    /// `Actor.AllOwnedComponents` walk (`ParityMode::Off` only; **UNVERIFIED** in game): cycle-safe BFS across
    /// `actor.Components` and `actor.AllOwnedComponents` (and nested `Components` / `AllOwnedComponents` arrays),
    /// capped at [`Actors::max_walk_iterations`] visited nodes/entries so cyclic or hostile graphs always terminate.
    pub fn walk_all_owned_components(
        &self,
        space: &ObjectSpace,
        actor: ObjRef,
        base_class: Option<ClassId>,
    ) -> Result<Vec<ObjRef>, VmError> {
        let limit = self.max_walk_iterations;
        let mut out = Vec::new();
        let mut visited = FixedHashSet::default();
        let mut queue = VecDeque::new();
        let mut steps = 0usize;

        'seed: for prop in ["Components", "AllOwnedComponents"] {
            for comp in read_opt_object_array(space, actor, prop) {
                if steps >= limit {
                    break 'seed;
                }
                steps += 1;
                if visited.insert(comp) {
                    queue.push_back(comp);
                }
            }
        }

        while let Some(comp) = queue.pop_front() {
            if !space.heap.contains(comp) || space.heap.get(comp)?.destroyed {
                continue;
            }
            if class_matches(space, comp, base_class)? {
                out.push(comp);
            }
            if steps >= limit {
                continue;
            }
            'children: for prop in ["Components", "AllOwnedComponents"] {
                for child in read_opt_object_array(space, comp, prop) {
                    if steps >= limit {
                        break 'children;
                    }
                    steps += 1;
                    if visited.insert(child) {
                        queue.push_back(child);
                    }
                }
            }
        }

        Ok(out)
    }

    /// `Actor.TraceActors` walk (`ParityMode::Off` only; **UNVERIFIED** in game): tests segment `[start, end]`
    /// inflated by `extent` against each colliding actor's cylinder (capped at [`Actors::max_walk_iterations`]),
    /// returning hits sorted deterministically front-to-back by entry parameter `t`, tie-broken by level list index.
    /// Non-finite `start`/`end`/`extent` or negative `extent` components yield an empty list.
    pub fn walk_trace(
        &self,
        vm: &Vm,
        start: [f32; 3],
        end: [f32; 3],
        extent: [f32; 3],
        base_class: Option<ClassId>,
    ) -> Result<Vec<ObjRef>, VmError> {
        if !start.iter().all(|v| v.is_finite())
            || !end.iter().all(|v| v.is_finite())
            || !extent.iter().all(|v| v.is_finite() && *v >= 0.0)
        {
            return Ok(Vec::new());
        }
        let space = &vm.space;
        let mut hits: Vec<(f64, usize, ObjRef)> = Vec::new();
        for (idx, &o) in self.list.iter().enumerate().take(self.max_walk_iterations) {
            if is_destroyed(space, o)?
                || !class_matches(space, o, base_class)?
                || !flag(space, o, "bCollideActors")?
            {
                continue;
            }
            let Some(loc) = actor_location(space, o)? else {
                continue;
            };
            let (cyl_r, cyl_hh) = actor_cylinder_dimensions(space, o);
            let r = f64::from(cyl_r) + f64::from(extent[0].max(extent[1]));
            let hh = f64::from(cyl_hh) + f64::from(extent[2]);
            if let Some(t_enter) = segment_hits_cylinder(start, end, loc, r, hh) {
                hits.push((t_enter, idx, o));
            }
        }
        hits.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        Ok(hits.into_iter().map(|(_, _, o)| o).collect())
    }

    fn remove(&mut self, actor: ObjRef) {
        if let Some(i) = self.list.iter().position(|&o| o == actor) {
            self.list.remove(i);
            self.list_generation = self.list_generation.wrapping_add(1);
            if i < self.first_dynamic {
                self.first_dynamic -= 1;
            }
        }
    }
}

/// The world's [`Actors`] service, or `NotYet` when this VM has no world.
pub fn actors_of(vm: &Vm) -> Result<Rc<RefCell<Actors>>, VmError> {
    vm.service::<Actors>().ok_or_else(|| {
        NotYet::layer_absent("the level's actor list", "ow-world (World::new)", RECORD).into()
    })
}

fn borrow_err(_: std::cell::BorrowError) -> VmError {
    VmError::ServiceBorrowed("Actors")
}

fn borrow_mut_err(_: std::cell::BorrowMutError) -> VmError {
    VmError::ServiceBorrowed("Actors")
}

// ---------------------------------------------------------------------------------------------------------------
// Script events
// ---------------------------------------------------------------------------------------------------------------

/// Calls `f` on `this` with `given` first and every further parameter at its kind's zero, all supplied (the engine
/// passes a zeroed parameter block, so optional defaults do not run).
pub(crate) fn call_with_zeros(
    vm: &mut Vm,
    f: FuncId,
    this: Option<ObjRef>,
    mut given: Vec<Value>,
) -> Result<CallResult, VmError> {
    let kinds: Vec<PropKind> = vm
        .function(f)
        .map(|d| d.params.iter().map(|p| p.kind.clone()).collect())
        .unwrap_or_default();
    for k in kinds.iter().skip(given.len()) {
        given.push(vm.space.classes.zero_value(k));
    }
    vm.call(f, this, given)
}

/// Sends the script event `name` to `o` (module documentation): `Ok(false)` when `o` sees no function of that
/// name, which is silent.
pub fn send_event(vm: &mut Vm, o: ObjRef, name: &str, args: Vec<Value>) -> Result<bool, VmError> {
    let (class, state) = {
        let x = vm.space.heap.get(o)?;
        (x.class, x.state)
    };
    let Some(f) = vm.find_method(class, name, state)? else {
        return Ok(false);
    };
    call_with_zeros(vm, f, Some(o), args)?;
    Ok(true)
}

// ---------------------------------------------------------------------------------------------------------------
// SetOwner
// ---------------------------------------------------------------------------------------------------------------

/// The engine's `SetOwner` (NATIVE_ENGINE_CORE.md, "SetOwner", inferred there): nothing when the owner does not
/// change or `actor` is destroyed; an owner whose own owner chain reaches `actor` is refused (nothing changes);
/// otherwise `LostChild(actor)` to the old owner (stopping if script changed the owner meanwhile), the field set,
/// then `GainedChild(actor)` to the new owner.
pub fn set_owner(vm: &mut Vm, actor: ObjRef, owner: Option<ObjRef>) -> Result<(), VmError> {
    set_owner_completed(vm, actor, owner).map(|_| ())
}

/// Whether [`set_owner`] would change nothing: the owner unchanged, `actor` destroyed, or an ownership loop (a looping
/// chain that never reaches `actor` is its data error). Reads only.
pub fn set_owner_is_noop(vm: &Vm, actor: ObjRef, owner: Option<ObjRef>) -> Result<bool, VmError> {
    let old = object(&vm.space, actor, "Owner")?;
    if old == owner || is_destroyed(&vm.space, actor)? {
        return Ok(true);
    }
    let Some(new) = owner else {
        return Ok(false);
    };
    let mut seen = FixedHashSet::default();
    let mut cursor = Some(new);
    while let Some(c) = cursor {
        if c == actor {
            return Ok(true);
        }
        if !seen.insert(c) {
            return Err(rule_error("SetOwner", "the new owner's owner chain loops without reaching the actor".to_string()));
        }
        cursor = object(&vm.space, c, "Owner")?;
    }
    Ok(false)
}

/// [`set_owner`], answering whether it ran to its end (the owner set, and neither event changed it again); `false` for
/// every early stop (NATIVE_UPDATE_AMMO_COUNTS_AND_TAKE.md section 3.7: the native's further steps run only then).
pub fn set_owner_completed(vm: &mut Vm, actor: ObjRef, owner: Option<ObjRef>) -> Result<bool, VmError> {
    // An unchanged owner, a destroyed actor or an ownership loop (refused): nothing (review r1 of #789: one walk).
    if set_owner_is_noop(vm, actor, owner)? {
        return Ok(false);
    }
    let old = object(&vm.space, actor, "Owner")?;
    if let Some(o) = old {
        send_event(vm, o, "LostChild", vec![Value::Object(Some(actor))])?;
        if object(&vm.space, actor, "Owner")? != old {
            return Ok(false);
        }
    }
    set_field(&mut vm.space, actor, "Owner", Value::Object(owner))?;
    if let Some(n) = owner {
        send_event(vm, n, "GainedChild", vec![Value::Object(Some(actor))])?;
        if object(&vm.space, actor, "Owner")? != owner {
            return Ok(false);
        }
    }
    Ok(true)
}

// ---------------------------------------------------------------------------------------------------------------
// Spawn
// ---------------------------------------------------------------------------------------------------------------

/// The arguments of `Actor.Spawn` that the rule uses (`SpawnTag` is read by the native and then not used:
/// NATIVE_ENGINE_CORE.md, UNVERIFIED).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct SpawnRequest {
    pub class: Option<ClassId>,
    pub owner: Option<ObjRef>,
    /// `None`: the spawner's `Location`.
    pub location: Option<Value>,
    /// `None`: the spawner's `Rotation`.
    pub rotation: Option<Value>,
    pub template: Option<ObjRef>,
    pub no_collision_fail: bool,
}

impl SpawnRequest {
    pub fn new(class: Option<ClassId>) -> Self {
        SpawnRequest {
            class,
            owner: None,
            location: None,
            rotation: None,
            template: None,
            no_collision_fail: false,
        }
    }

    pub fn with_owner(mut self, owner: Option<ObjRef>) -> Self {
        self.owner = owner;
        self
    }

    pub fn with_location(mut self, v: Value) -> Self {
        self.location = Some(v);
        self
    }

    pub fn with_rotation(mut self, v: Value) -> Self {
        self.rotation = Some(v);
        self
    }

    pub fn with_template(mut self, t: Option<ObjRef>) -> Self {
        self.template = t;
        self
    }

    pub fn with_no_collision_fail(mut self, b: bool) -> Self {
        self.no_collision_fail = b;
        self
    }
}

fn class_default(vm: &mut Vm, class: ClassId) -> Result<ObjRef, VmError> {
    let path = vm
        .space
        .classes
        .get_layout(class)
        .map(|l| l.path().as_str().to_string())
        .ok_or_else(|| rule_error("Spawn", format!("unknown class {class:?}")))?;
    let made = vm.defs.class_default(&mut vm.space, &path);
    vm.log.extend(vm.defs.take_log());
    Ok(made?)
}

fn collision(what: &'static str) -> VmError {
    NotYet::layer_absent(
        what,
        "collision (the world's collision hash is not modelled)",
        RECORD,
    )
    .into()
}

/// `Actor.Spawn` by `spawner` (NATIVE_ENGINE_CORE.md, "Actor.Spawn" and the spawn routine), in the record's order:
///
/// 1. `None` for: no class; a class that is not an actor class; after play began, a class whose default object is
///    `bStatic` or `bNoDelete`; a template of another class.
/// 2. `NotYet`, before anything is made, for what needs collision, judged on the class defaults: the placement spot
///    search (`bCollideWorld`, or `bCollideWhenPlacing` outside a client, unless `bNoCollisionFail`); after play
///    began, the encroachment check or relocation of an actor that collides with actors (`bCollideActors`), and the
///    base search of step 4. Under `ParityMode::Reference` a template other than the class default object is
///    `NotYet` too (the C++ stand-in does not copy a template's sub-objects). In Off, since decision 2026-11-19-44,
///    the actor is made from it, as public UE3's spawn copies its template's properties (UNVERIFIED in this game);
///    the collision pre-checks still read the class defaults (UNVERIFIED for an
///    archetype whose flags differ). Under Reference an actor that does not collide with actors is taken to pass the
///    encroachment check; in Off that is the check's gate, read (NATIVE_ENCROACHMENT_CHECK.md). The pre-checks are
///    conservative: they refuse with `NotYet` even when the begin-play events would have made the check unnecessary.
///
///    **In `ParityMode::Off`** (lane IMPL-SPAWN-PLACEMENT, decision 2026-11-19-79, NATIVE_SPAWN_PLACEMENT.md,
///    UNVERIFIED): the spot search reads the template's flags (`crate::placement::search_runs`) and runs through the
///    world's collision service (`crate::placement::spot_search`): without one, `NotYet { LayerAbsent }`; for an
///    extent whose rule is not read (`crate::placement::extent`), and for a query the service does not support,
///    `NotYet { NotRead }`. The extent's component loads run just before the search
///    (`crate::placement::load_extent_components`, NATIVE_SPAWN_EXTENT.md section 5, step 5.3): once one ran, every
///    `NotYet` up to the actor's insertion is marked "stopped after partial writes: ". A failed search returns
///    `None` with nothing made, a successful one gives the location the actor is made at. There is no eager
///    `bCollideActors` refusal in Off: the encroachment check (or the relocation step for a `bNoCollisionFail` spawn)
///    is decided on the live actor after `PreBeginPlay` (`crate::placement::after_pre_begin_play`, the check from
///    NATIVE_ENCROACHMENT_CHECK.md), terminal and marked "stopped after partial writes" by the post-insertion
///    boundary (the actor stays made). A check that finds no encroachment lets the spawn go on to `PostBeginPlay`.
/// 3. The actor is made from the class defaults (in `ParityMode::Off`, from the template: the class defaults or an
///    archetype of the class) and appended to the level list. In Off it gets its own copy of each component the
///    template owns ([`instance_components`]: public UE3 component instancing, UNVERIFIED in this game; decision
///    2026-11-19-44). Then `CreationTime` = the world's
///    `TimeSeconds`, `WorldInfo`, `Location` and `Rotation` (the spawner's when omitted), the owner through
///    [`set_owner`] (`GainedChild`), then `Instigator` = **the spawner's** `Instigator`.
/// 4. After play began: `PreBeginPlay`, `PostBeginPlay`, then `SetInitialState`; a base search when the actor has
///    no `Base`, collides with the world, `bShouldBaseAtStartup` and `Physics` is `PHYS_None` or `PHYS_Rotating`
///    (`NotYet`: collision). Before play began none of these run (the game's later begin-play pass is not read).
///
/// An event that destroys the actor makes the spawn return `None`. The begin-play events can change the fields the
/// collision refusals read, so `bCollideActors` is checked again after `PreBeginPlay` and the base search after
/// `SetInitialState`. A `NotYet` from one of those post-event checks leaves the actor made, in the level list and
/// past the events that ran; the run is meant to stop there, as at any `NotYet`.
///
/// `bTicked` (step 5, set from the level's tick state) is not written; its effect is the tick's rule that an actor
/// spawned during a tick is first ticked in the next one ([`crate::world::World::tick`], UNVERIFIED). The unread
/// alternative is step 11's list of newly spawned actors, which in public UE3 ticks them in the same frame.
///
/// Not modelled, each a step the record leaves unread or a layer this world lacks: `PhysicsVolume`, the
/// physics-body and state-frame set-up of step 6, the zone and tick-group changes after `PreBeginPlay`, the
/// per-component call of step 8.
///
/// In Off nothing is left behind by a refusal before the actor joins the level list (review r2 of #435): the
/// instancing's refusals and the fields written run before the actor is made, and a failure while making it frees
/// it and its copies. A `NotYet` of the begin-play steps after that leaves the actor made, as step 4 says.
///
/// **The commit boundary** (review r1 of #463, item 1, also review r1 of #478, item 4): in Off the actor's
/// registration in the level list is the spawn's first committed write. Any `NotYet` after it is terminal: its text
/// starts "stopped after partial writes", its kind and record kept ([`crate::pools::after_partial_writes`]).
/// Reference is unchanged.
///
/// **Writes before the actor is made** (review r2 of #478, review r1 of #528, item 4): before the actor is made, an Off
/// spawn can build the class default object, and load definitions (the archetype in [`archetype`], the template's
/// components and stand-ins in the plan, the actor's own definitions in [`load_own_definitions`]). Whether any of that
/// happened is read from the write tracker's counters ([`crate::pools::Counters`]: heap writes, random draws, load
/// transitions), taken when the spawn starts: if one moved, every `NotYet` the spawn returns is terminal and prefixed
/// the same way, its kind and record kept; if none moved (a warm class default, loaded or cached-failed handles), a
/// refusal is unmarked. A load that fails afresh is a transition, so it counts; a cached failure returned again does not.
///
/// Not checked: the abstract and "not instantiable" class-flag refusals. The class table holds no class flags and
/// the record does not identify the bits (open item, decision 2026-11-15-26).
/// Outcome of [`spawn_tracking_inserted`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpawnTracked {
    /// No actor was inserted (refused/empty pre-insertion check).
    NotInserted,
    /// The actor was inserted and survived begin-play.
    Live(ObjRef),
    /// The actor was inserted, then `PreBeginPlay`, `PostBeginPlay`, or `SetInitialState` marked it destroyed
    /// (either via `Actor.Destroy` or by setting `bDeleteMe = true` directly) and returned normally.
    DestroyedDuringBeginPlay(ObjRef),
}

pub fn spawn(vm: &mut Vm, spawner: ObjRef, req: &SpawnRequest) -> Result<Option<ObjRef>, VmError> {
    match spawn_tracking_inserted(vm, spawner, req) {
        Ok(SpawnTracked::Live(actor)) => Ok(Some(actor)),
        Ok(SpawnTracked::NotInserted | SpawnTracked::DestroyedDuringBeginPlay(_)) => Ok(None),
        Err((_, e)) => Err(e),
    }
}

/// Like [`spawn`], except preserves the exact inserted actor handle both when begin-play marks the actor destroyed
/// and returns normally ([`SpawnTracked::DestroyedDuringBeginPlay`]) and on error (`(Option<ObjRef>, VmError)`).
/// Callers that roll back a spawn use this exact handle rather than slicing `Actors.list` from a saved offset, so
/// callbacks that destroy earlier actors or spawn unrelated actors cannot misidentify the target.
pub fn spawn_tracking_inserted(
    vm: &mut Vm,
    spawner: ObjRef,
    req: &SpawnRequest,
) -> Result<SpawnTracked, (Option<ObjRef>, VmError)> {
    let before = crate::pools::Counters::read(vm);
    let mut inserted = None;
    match spawn_from(vm, spawner, req, &mut inserted) {
        Ok(Some(actor)) => Ok(SpawnTracked::Live(actor)),
        Ok(None) => Ok(match inserted {
            Some(actor) => SpawnTracked::DestroyedDuringBeginPlay(actor),
            None => SpawnTracked::NotInserted,
        }),
        Err(e) => {
            let e = if vm.parity == ParityMode::Off {
                crate::pools::after_counted_writes(vm, before, e)
            } else {
                e
            };
            Err((inserted, e))
        }
    }
}

fn spawn_from(
    vm: &mut Vm,
    spawner: ObjRef,
    req: &SpawnRequest,
    inserted: &mut Option<ObjRef>,
) -> Result<Option<ObjRef>, VmError> {
    let Some(class) = req.class else {
        return Ok(None);
    };
    let actors = actors_of(vm)?;
    let (actor_class, begun, world_info) = {
        let a = actors.try_borrow().map_err(borrow_err)?;
        (a.actor_class, a.begun_play, a.world_info)
    };
    if !vm.space.classes.is_child_of(class, actor_class) {
        return Ok(None);
    }
    let Some(world_info) = world_info else {
        return Err(NotYet::layer_absent(
            "Spawn in a level without its WorldInfo actor",
            "the map load (Actors::place_world_info)",
            RECORD,
        )
        .into());
    };
    let off = vm.parity == ParityMode::Off;
    // Off: verify `world_info` is resident before allocating class defaults or reading `NetMode` / `TimeSeconds`,
    // so a short-slot or unloaded `WorldInfo` holder surfaces the typed `NotRead` refusal cleanly with zero writes
    // rather than a raw `VmError::Heap` (review r1 of #830).
    if off {
        resident_for_join(vm, world_info)?;
    }
    // A class default built here is published in the store's cache: in Off a cold build is a write, so every later
    // `NotYet` of the spawn is marked (review r1 of #514, item 3). Building allocates the default object, which moves
    // the spawn's write counters (`spawn`); a cached default allocates nothing.
    let defaults = class_default(vm, class)?;
    let space = &vm.space;
    if begun && (flag(space, defaults, "bStatic")? || flag(space, defaults, "bNoDelete")?) {
        return Ok(None);
    }
    let mut source = defaults;
    if let Some(t) = req.template {
        if space.heap.get(t)?.class != class {
            return Ok(None);
        }
        if t != defaults {
            if vm.parity != ParityMode::Off {
                return Err(NotYet::not_read(
                    "Spawn with an ActorTemplate other than the class default object (how the template's instanced \
                     subobjects are copied)",
                    RECORD,
                )
                .into());
            }
            source = archetype(vm, &actors, class, t)?;
        }
    }
    let space = &vm.space;
    // The pre-checks read the class defaults and, for an archetype, the archetype too: either one asking for the
    // check refuses (review r1 of #435; which of the two the game reads is not read, UNVERIFIED).
    let either = |name: &str| -> Result<bool, VmError> {
        Ok(flag(space, defaults, name)? || (source != defaults && flag(space, source, name)?))
    };
    let client = byte(space, world_info, "NetMode")? == NET_MODE_CLIENT;
    if !off && !req.no_collision_fail && (either("bCollideWorld")? || (either("bCollideWhenPlacing")? && !client)) {
        return Err(collision("the spawn placement spot search"));
    }
    if !off && begun && either("bCollideActors")? {
        return Err(collision(
            "the post-spawn encroachment check (or relocation) of an actor that collides with actors",
        ));
    }
    // Reference keeps the base precheck at its original place, before the reads below (review r2 of #463).
    if !off && begun && (needs_base_search(space, defaults)? || (source != defaults && needs_base_search(space, source)?)) {
        return Err(collision("the base search after PostBeginPlay"));
    }
    let time = float(space, world_info, "TimeSeconds")?;
    let requested = match &req.location {
        Some(v) => v.clone(),
        None => field(space, spawner, "Location")?,
    };
    let rotation = match &req.rotation {
        Some(v) => v.clone(),
        None => field(space, spawner, "Rotation")?,
    };
    let instigator = object(space, spawner, "Instigator")?;
    // Off: the spot search on the template alone (NATIVE_SPAWN_PLACEMENT.md, crate::placement), before the actor is
    // made; a failed search makes nothing. The extent's loads run first (NATIVE_SPAWN_EXTENT.md section 5, step 5.3):
    // a load is a store write, so once one ran, every `NotYet` up to the actor's insertion is marked "stopped after
    // partial writes: ", its kind kept, nothing rolled back: a load moves the spawn's counters, which `spawn` turns
    // into the mark for every later error (review r1 of #498, item 2).
    // When no `SpawnCollision` service is installed but a 3D `WorldCollisionProvider` is installed in `Off` mode
    // (UNVERIFIED host collision path), run the provider-backed spot search before allocating the actor.
    let use_world_provider = off
        && crate::placement::collision_model(vm)?.is_none()
        && crate::world::physics::world_collision_provider(vm).is_some();
    let location = if off && crate::placement::search_runs(&vm.space, source, req.no_collision_fail, client)? {
        if let Some(provider) = use_world_provider
            .then(|| crate::world::physics::world_collision_provider(vm))
            .flatten()
        {
            match world_provider_spot_search(&vm.space, provider.as_ref(), source, &requested) {
                Some(l) => l,
                None => return Ok(None),
            }
        } else {
            crate::placement::load_extent_components(vm, source)?;
            match crate::placement::spot_search(vm, source, &requested)? {
                Some(l) => l,
                None => return Ok(None),
            }
        }
    } else {
        requested
    };
    // In Off the base precheck comes after the placement check (review r1 of #463, item 2), both before anything is
    // made, so a template that needs both meets the placement refusal first. Under the explicit opt-in
    // `NoLevelBaseSearch` + `holds_no_geometry()` harness service (same gate as `set_physics.rs`), or when a 3D
    // `WorldCollisionProvider` is installed in `Off` mode to perform the post-`SetInitialState` floor probe, the
    // eager base-search refusal is bypassed cleanly (Off only; UNVERIFIED).
    let skip_no_level_base = off
        && vm.service::<crate::world::set_physics::NoLevelBaseSearch>().is_some()
        && vm
            .service::<crate::placement::CollisionService>()
            .and_then(|s| s.try_borrow().ok().map(|c| c.0.holds_no_geometry()))
            .unwrap_or(false);
    let space = &vm.space;
    if off
        && begun
        && !skip_no_level_base
        && !use_world_provider
        && (needs_base_search(space, defaults)? || (source != defaults && needs_base_search(space, source)?))
    {
        return Err(collision("the base search after PostBeginPlay"));
    }

    // The fields written below exist before anything is made (review r2 of #435): a class without one fails here,
    // with nothing left behind.
    for name in ["CreationTime", "WorldInfo", "Location", "Rotation", "Instigator", "Owner"] {
        prop_of(&vm.space, source, name)?;
    }
    // The world list the actor will join, checked before anything is made (review r1 of #481, item 4;
    // NATIVE_CONTROLLER_LIST_AND_SKILL_EVENT.md section 4.2): controllers preflight `ControllerList`, `NextController`,
    // `bDeleteMe`, chain residency/cycles, and write compatibility via `plan_controller_join` (and re-check right
    // before writing after `SetInitialState` and the base search); pawns keep their pre-`PostBeginPlay` join.
    let mut joins_controller = false;
    let joins_pawn = match (vm.parity, WorldList::of(&vm.space, source)?) {
        (ParityMode::Off, Some(WorldList::Controllers)) => {
            // Template preflight checks residency, declarations, cycles, and write compatibility before allocation,
            // leaving duplicate-membership checking to `join_controller(vm, actor)` on the freshly allocated ObjRef
            // (review r1 of #830).
            if plan_controller_join_inner(vm, source, false)?.is_some() {
                joins_controller = true;
            }
            None
        }
        (ParityMode::Off, Some(WorldList::Pawns)) => {
            let holder = list_holder(&vm.space, &*actors.try_borrow().map_err(borrow_err)?, WorldList::Pawns)?;
            if let Some(holder) = holder {
                prop_of(&vm.space, source, WorldList::Pawns.next())?;
                list_members(&vm.space, holder, WorldList::Pawns)?;
            }
            holder
        }
        _ => None,
    };
    // The level list is borrowed for the registration before anything is made (review r3 of #435, item 2): a list
    // another caller holds is refused here, with nothing allocated; the borrow ends right after the insertion, before
    // any event runs.
    let mut level = actors.try_borrow_mut().map_err(borrow_mut_err)?;
    // Off: the spawn's component update, planned before the actor is made, and this spawn's component copies.
    let mut attach: Option<(component_attach::Plan, Vec<(ObjRef, ObjRef)>)> = None;
    let actor = match vm.parity {
        ParityMode::Reference => ow_vm::interp::instantiate_from_defaults(vm, class)?,
        ParityMode::Off => {
            // Every refusal of the instancing, and the actor's own definition loads, run before the actor is made
            // (review r1 of #528, items 2 and 3). A failure while making it frees the actor; `apply_plan` frees the
            // copies it made before it fails (review r2 of #528: nothing can fail after it returns).
            let plan = instancing::plan_components(vm, source)?;
            load_own_definitions(vm, source, &plan)?;
            // The spawn's component update is decided here, on the source mapped through the instancing plan, so a
            // refusal leaves no actor (NATIVE_SPAWN_COMPONENT_ATTACH.md; the hub's final rules on #605 r1, item 1).
            let attach_plan = component_attach::plan(vm, source, &plan)?;
            let actor = vm.instantiate(class, "")?;
            let made = vm.space.heap.get(source).map(|o| o.slots.clone()).map_err(VmError::from).and_then(|slots| {
                vm.space.heap.get_mut(actor)?.slots = slots;
                apply_plan(vm, &plan, actor)
            });
            match made {
                Err(e) => {
                    let _ = vm.space.free(actor);
                    return Err(e);
                }
                Ok(pairs) => {
                    vm.defs.inherit_skipped_taints(&vm.space, actor, source);
                    attach = Some((attach_plan, pairs));
                }
            }
            actor
        }
    };
    level.list.push(actor);
    level.list_generation = level.list_generation.wrapping_add(1);
    drop(level);
    *inserted = Some(actor);
    // The actor is registered: in Off, every error from here on goes through the partial-write rule (review r1 of
    // #463, item 1): a `NotYet` is terminal and prefixed, its kind kept; any other error propagates unchanged; the actor
    // stays (no rollback). Reference keeps its errors as they were.
    let rest = after_insertion(vm, actor, begun, off, req, time, world_info, location, rotation, instigator, joins_pawn, joins_controller, attach);
    if off {
        rest.map_err(crate::pools::after_partial_writes)
    } else {
        rest
    }
}

/// Off: the spawn completes the actor before any script runs on it (hub ruling, lane SPAWN-COMPLETE): every definition
/// the new actor's own object properties point to that the store has not loaded is loaded now, one level deep (the
/// loaded definitions' own references are not followed), through the store; a load is a write, so a later refusal of
/// the spawn is marked "stopped after partial writes" through the spawn's counters. Natives stay load-free: Maya's
/// `BodyClass` is loaded here, before `InitializePawnMeshes` reads it. UNVERIFIED in game (when the game loads a
/// pawn's definitions is not read; the game's packages are loaded with the map).
///
/// Run on the source (the class default or the archetype) after the plan and **before the actor is made** (review r1
/// of #528, items 2 and 3): the actor's slots are the source's with the plan's components re-pointed to their copies,
/// so its definitions are the source's object slots less the plan's originals and inherited references. A failure
/// leaves no actor and no copies behind.
///
/// Only object-valued slots are read (a property holding one reference; arrays and structs are not walked). Every
/// reference is required (review r1 of #528, item 3, the conservative choice): a fresh load failure is the spawn's
/// error, and a handle whose load already failed returns that same error again, its kind kept (a definition `NotYet`
/// stays `VmError::NotYet`). The retry of a cached failure moves no counter, so it alone does not mark the refusal.
fn load_own_definitions(vm: &mut Vm, source: ObjRef, plan: &instancing::Plan) -> Result<(), VmError> {
    let mut refs: Vec<ObjRef> = Vec::new();
    for v in &vm.space.heap.get(source)?.slots {
        if let Value::Object(Some(r)) = v
            && !refs.contains(r)
            && !plan.originals.contains(r)
            && !plan.inherited.iter().any(|p| p.0 == *r)
        {
            refs.push(*r);
        }
    }
    for r in refs {
        if vm.defs.is_unloaded(&vm.space, r) {
            let done = vm.defs.ensure_loaded(&mut vm.space, r);
            vm.log.extend(vm.defs.take_log());
            done.map_err(VmError::from)?;
        }
    }
    Ok(())
}

/// The spawn's steps after the actor joined the level list (module documentation, steps 3 and 4).
#[allow(clippy::too_many_arguments)]
fn after_insertion(
    vm: &mut Vm,
    actor: ObjRef,
    begun: bool,
    off: bool,
    req: &SpawnRequest,
    time: f32,
    world_info: ObjRef,
    location: Value,
    rotation: Value,
    instigator: Option<ObjRef>,
    joins_pawn: Option<ObjRef>,
    joins_controller: bool,
    attach: Option<(component_attach::Plan, Vec<(ObjRef, ObjRef)>)>,
) -> Result<Option<ObjRef>, VmError> {
    set_field(&mut vm.space, actor, "CreationTime", Value::Float(time))?;
    set_field(
        &mut vm.space,
        actor,
        "WorldInfo",
        Value::Object(Some(world_info)),
    )?;
    // The spawn's passed location and rotation, which the encroachment check compares with the live actor's.
    let (placed, rotated) = (location.clone(), rotation.clone());
    set_field(&mut vm.space, actor, "Location", location)?;
    set_field(&mut vm.space, actor, "Rotation", rotation)?;
    // Off: the spawn's component update (NATIVE_SPAWN_COMPONENT_ATTACH.md, lane IMPL-SPAWN-COMPONENT-ATTACH): each of
    // the new actor's components gets the actor as Owner, before the owner, Instigator and any script event. Its
    // preflight ran before the actor was made; only the writes are here.
    if let Some((plan, pairs)) = &attach {
        component_attach::apply(vm, actor, plan, pairs)?;
    }
    set_owner(vm, actor, req.owner)?;
    if is_destroyed(&vm.space, actor)? {
        return Ok(None);
    }
    set_field(
        &mut vm.space,
        actor,
        "Instigator",
        Value::Object(instigator),
    )?;
    if !begun {
        return Ok(Some(actor));
    }
    send_event(vm, actor, "PreBeginPlay", Vec::new())?;
    if is_destroyed(&vm.space, actor)? {
        return Ok(None);
    }
    if flag(&vm.space, actor, "bCollideActors")? {
        if !off {
            return Err(collision(
                "the post-spawn encroachment check of an actor that PreBeginPlay made collide with actors",
            ));
        }
        let use_world_provider = crate::placement::collision_model(vm)?.is_none()
            && crate::world::physics::world_collision_provider(vm).is_some();
        if let Some(provider) = use_world_provider
            .then(|| crate::world::physics::world_collision_provider(vm))
            .flatten()
        {
            if !req.no_collision_fail {
                let live_loc = field(&vm.space, actor, "Location")?;
                let Some(loc) = read_vector_opt(&vm.space, &live_loc) else {
                    teardown_for_rollback(vm, actor)?;
                    return Ok(None);
                };
                let (r, hh) = actor_cylinder_dimensions(&vm.space, actor);
                let world_hit = provider.encroaches_world(loc, r, hh);
                let actor_hit = if world_hit {
                    false
                } else {
                    let actors = actors_of(vm)?;
                    let guard = actors.try_borrow().map_err(borrow_err)?;
                    world_provider_encroaches_actors(&vm.space, &guard, actor, loc, r, hh)?
                };
                if world_hit || actor_hit {
                    teardown_for_rollback(vm, actor)?;
                    return Ok(None);
                }
            }
        } else {
            // On the live actor, after the destroyed check (crate::placement): its refusals are unmarked here and marked
            // by the spawn's post-insertion boundary; no encroachment goes on to PostBeginPlay.
            crate::placement::after_pre_begin_play(vm, actor, req.no_collision_fail, &placed, &rotated)?;
            if is_destroyed(&vm.space, actor)? {
                return Ok(None);
            }
        }
    }
    // The world's pawn list (decision 2026-11-19-92; NATIVE_ACTOR_DESTROY_CONTROLLER.md section 4): the pawn's join
    // step is not read in NATIVE_CONTROLLER_LIST_AND_SKILL_EVENT.md, so it stays here, after PreBeginPlay and the
    // encroachment check (UNVERIFIED). Controllers now join below, after PostBeginPlay, SetInitialState and the base
    // search.
    if let Some(holder) = joins_pawn {
        link_head(&mut vm.space, holder, WorldList::Pawns, actor)?;
    }
    send_event(vm, actor, "PostBeginPlay", Vec::new())?;
    if is_destroyed(&vm.space, actor)? {
        return Ok(None);
    }
    send_event(vm, actor, "SetInitialState", Vec::new())?;
    if is_destroyed(&vm.space, actor)? {
        return Ok(None);
    }
    let skip_no_level_base = off
        && vm.service::<crate::world::set_physics::NoLevelBaseSearch>().is_some()
        && vm
            .service::<crate::placement::CollisionService>()
            .and_then(|s| s.try_borrow().ok().map(|c| c.0.holds_no_geometry()))
            .unwrap_or(false);
    if !skip_no_level_base && needs_base_search(&vm.space, actor)? {
        let use_world_provider = off
            && crate::placement::collision_model(vm)?.is_none()
            && crate::world::physics::world_collision_provider(vm).is_some();
        if let Some(provider) = use_world_provider
            .then(|| crate::world::physics::world_collision_provider(vm))
            .flatten()
        {
            let live_loc = field(&vm.space, actor, "Location")?;
            if let Some(loc) = read_vector_opt(&vm.space, &live_loc) {
                let (r, hh) = actor_cylinder_dimensions(&vm.space, actor);
                let max_drop = (hh * 2.0).max(128.0);
                if let Some(hit) = provider.find_floor(loc, r, hh, max_drop)
                    && hit.walkable
                    && hit.floor_z.is_finite()
                    && !provider.encroaches_world([loc[0], loc[1], hit.floor_z + hh], r, hh)
                    && let Some(snapped) = write_vector_xyz(&vm.space, &live_loc, [loc[0], loc[1], hit.floor_z + hh])
                {
                    set_field(&mut vm.space, actor, "Location", snapped)?;
                }
            }
        } else {
            return Err(collision(
                "the base search of an actor that its begin-play events made need one",
            ));
        }
    }
    // Controller post-begin-play step (NATIVE_CONTROLLER_LIST_AND_SKILL_EVENT.md sections 2 and 4.2; UNVERIFIED):
    // re-reads the live `ControllerList` head and re-runs all section 4.1 checks right before writing, since
    // `PreBeginPlay`, `PostBeginPlay` or `SetInitialState` may have spawned or destroyed controllers. Any `NotYet`
    // inherits `after_insertion`'s partial-writes prefix.
    if joins_controller {
        join_controller(vm, actor)?;
    }
    Ok(Some(actor))
}

/// The archetype `t` of `class` an Off spawn is made from (decision 2026-11-19-44, review r1 of #435), loaded, or
/// `NotYet { NotRead }` before anything is made:
/// - a live actor (one in the level list) as the template: whether its run-time state is copied is not read;
/// - a template whose properties are not loaded (a resource stand-in, its slots not the class layout's);
/// - a destroyed or pending-delete template (`bDeleteMe`, `bPendingDelete`), and one whose `Owner` is set.
fn archetype(vm: &mut Vm, actors: &Rc<RefCell<Actors>>, class: ClassId, t: ObjRef) -> Result<ObjRef, VmError> {
    if actors.try_borrow().map_err(borrow_err)?.list.contains(&t) {
        return Err(NotYet::not_read(
            "Spawn with a live actor as its ActorTemplate (whether its run-time state is copied)",
            RECORD,
        )
        .into());
    }
    // A destroyed or pending-delete template (review r2 of #435): what the game does with one is not read.
    if vm.space.heap.get(t)?.destroyed {
        return Err(NotYet::not_read("Spawn with a destroyed actor as its ActorTemplate", RECORD).into());
    }
    // A lazy load is a committed write (review r1 of #481, item 4): a refusal after it is marked by the spawn's counters
    // (a fresh load moves them, the retry of a cached failure does not; review r1 of #528, item 4).
    if vm.defs.is_unloaded(&vm.space, t) {
        let loaded = vm.defs.ensure_loaded(&mut vm.space, t);
        vm.log.extend(vm.defs.take_log());
        loaded?;
    }
    let want = vm
        .space
        .classes
        .get_layout(class)
        .map(|l| l.slot_count())
        .ok_or_else(|| rule_error("Spawn", format!("unknown class {class:?}")))?;
    if u32::try_from(vm.space.heap.get(t)?.slots.len()).ok() != Some(want) {
        return Err(NotYet::not_read(
            "Spawn with an ActorTemplate whose properties are not loaded (a stand-in with no slots)",
            RECORD,
        )
        .into());
    }
    if flag(&vm.space, t, "bDeleteMe")? || flag(&vm.space, t, "bPendingDelete")? {
        return Err(NotYet::not_read("Spawn with a pending-delete actor as its ActorTemplate", RECORD).into());
    }
    // The copied Owner would become the new actor's previous owner for the owner change (a spurious LostChild, a
    // missing GainedChild): until the spawn's owner rules for a template are read, a template with an Owner waits.
    if object(&vm.space, t, "Owner")?.is_some() {
        return Err(NotYet::not_read(
            "Spawn with an ActorTemplate whose Owner is set (the spawn's owner rules for a template are not read)",
            RECORD,
        )
        .into());
    }
    Ok(t)
}

/// Step 10's base search condition: no `Base`, collides with the world, `bShouldBaseAtStartup`, and `Physics`
/// `PHYS_None` or `PHYS_Rotating`.
pub(crate) fn needs_base_search(space: &ObjectSpace, o: ObjRef) -> Result<bool, VmError> {
    Ok(object(space, o, "Base")?.is_none()
        && flag(space, o, "bCollideWorld")?
        && flag(space, o, "bShouldBaseAtStartup")?
        && matches!(physics(space, o)?.as_str(), "PHYS_None" | "PHYS_Rotating"))
}

// ---------------------------------------------------------------------------------------------------------------
// Destroy
// ---------------------------------------------------------------------------------------------------------------

/// `Actor.Destroy` (NATIVE_ENGINE_CORE.md, "Actor.Destroy" and the destroy routine):
///
/// - `true` for an actor already destroyed; `false` for a `bStatic` or `bNoDelete` actor, and for one whose `Role`
///   is below authority and that is not `bNetTemporary`.
/// - A `Controller`: in `ParityMode::Reference` the C++ stand-in (`src/combat_death.cpp`, `Actor.Destroy`: the
///   actor is marked `bDeleteMe` and the answer is true; nothing else runs, it stays in the level list), decision
///   2026-11-16-79. In `ParityMode::Off` (lane IMPL-ACTOR-DESTROY-CONTROLLER, decision 2026-11-19-92, from
///   NATIVE_ACTOR_DESTROY.md and NATIVE_ACTOR_DESTROY_CONTROLLER.md): a player controller whose `Player` is a
///   `LocalPlayer` gets `bPendingDestroy` and answers false; one with another `Player` (a network connection) is
///   `NotYet { NotPorted }`; any other controller takes the generic routine below.
/// - **Off, the world-drop step** ([`plan_world_drop`], [`world_drop`]; decisions `2026-11-19-92` and `2026-12-05-07`):
///   preflighted load-free and write-free before any write across all actors. Checks `WillowGlobals` / `GearboxGlobals`
///   / `GearboxEngineGlobals`'s four nullable managers (`TheEffectsCoordinator.Processes`, `ThePopulationMaster`,
///   `TheGFxManager.MoviePools` gated load-free on `IGFxActorMovie`, `TheTargetableList.FullTargetableList` gated
///   load-free on `ITargetable`): exact no-op when absent/empty or interface-mismatched; under Approved Hub Ruling R1
///   (`HeadlessDestroyPresentation`), non-empty visual/UI managers log and skip (refusing write-free with `NotPorted`
///   when disabled); non-empty gameplay managers always refuse write-free with `NotRead`. A `GearboxMind`'s dead
///   `TheAIFactory` lookup is a no-op, and an idle `MyRuleEngine` clears `RunningRules`/`RuleSetStack` and writes
///   `MyRuleEngine = None` (else refuses write-free with `NotRead`). A controller or pawn in a world whose `WorldInfo`
///   does not declare `ControllerList`/`PawnList` is `NotYet { LayerAbsent }`. A `NotYet` after the first write is
///   marked [`PARTIAL_WRITES`] (kind kept); nothing is rolled back. All UNVERIFIED in the running game.
/// - `NotYet`, before anything changes, for the parts this world cannot run: an actor with Kismet events in `GeneratedEvents` (the destroyed-event class is not
///   confirmed: W5-KISMET), an actor in a state (`EndState` and the state frame: W5-STATES), an actor with a `Base`,
///   with attached actors based on it, or touching others (the unbase and untouch routines are physics natives, not
///   read), and a `Destroy` of an actor whose own destroy routine is running.
/// - Otherwise: `bPendingDelete`, script `Destroyed()`, `SetOwner(None)` (`LostChild` to the old owner), then the
///   actor leaves the level list, `bDeleteMe` is set, the heap marks it destroyed and its timer entries are dropped.
///   It is not freed here.
pub fn destroy(vm: &mut Vm, actor: ObjRef) -> Result<bool, VmError> {
    let actors = actors_of(vm)?;
    let off = vm.parity == ParityMode::Off;
    let drop = match destroy_preflight(vm, &actors, actor)? {
        Preflight::Answer(b) => return Ok(b),
        Preflight::ReferenceStandIn => {
            // The C++ stand-in (module documentation): marked, nothing else.
            set_field(&mut vm.space, actor, "bDeleteMe", Value::Bool(true))?;
            return Ok(true);
        }
        Preflight::Run(drop) => drop,
    };
    // The empty-`EndState` lift, logged on every lifted destroy (the preflight let it through).
    if off && let Some(state) = vm.space.heap.get(actor)?.state {
        let name = vm.space.names.text(state).into_owned();
        vm.log.push(lifted_destroy_line(&name));
    }
    set_field(&mut vm.space, actor, "bPendingDelete", Value::Bool(true))?;
    actors
        .try_borrow_mut()
        .map_err(borrow_mut_err)?
        .destroying
        .push(actor);
    let events = (|| -> Result<bool, VmError> {
        send_event(vm, actor, "Destroyed", Vec::new())?;
        if let Some(drop) = &drop {
            world_drop(vm, actor, drop)?;
        }
        // Unbasing (NATIVE_ACTOR_DESTROY_ENGINE_NOTIFICATION.md §4.2; Off only, UNVERIFIED):
        // right after Destroyed() / PostScriptDestroyed and before untouching and SetOwner(None).
        if off {
            if object(&vm.space, actor, "Base")?.is_some() {
                crate::world::set_base::commit_unbase(vm, actor)?;
                if is_destroyed(&vm.space, actor)? {
                    return Ok(true);
                }
            }
            let attached_snapshot: Vec<ObjRef> =
                objects(&vm.space, actor, "Attached")?.into_iter().flatten().collect();
            for child in attached_snapshot {
                // Skip children already freed or heap-destroyed by an earlier callback before checking residency.
                if !vm.space.heap.contains(child) || vm.space.heap.get(child)?.destroyed {
                    continue;
                }
                crate::world::set_base::resident(vm, child)?;
                if !is_destroyed(&vm.space, child)? && object(&vm.space, child, "Base")? == Some(actor) {
                    crate::world::set_base::commit_unbase(vm, child)?;
                }
            }
            if !objects(&vm.space, actor, "Attached")?.is_empty() {
                set_field(&mut vm.space, actor, "Attached", Value::array(Vec::new()))?;
            }
            if is_destroyed(&vm.space, actor)? {
                return Ok(true);
            }
            // Recheck live contacts after Destroyed() and unbase callbacks (Detach/BaseChange) before SetOwner(None):
            // until EndTouch is implemented, a newly added Touching contact must not leave a live neighbor dangling.
            check_no_live_touching(vm, actor)?;
        }
        set_owner(vm, actor, None)?;
        if off && is_destroyed(&vm.space, actor)? {
            return Ok(true);
        }
        Ok(false)
    })();
    // A NotYet after the first write is terminal (the hub's ruling): marked, its kind kept; nothing rolled back.
    let events = if off { events.map_err(after_writes) } else { events };
    pop_destroying_frame(&actors, actor)?;
    if events? {
        return Ok(true);
    }
    finish_destroy_teardown(vm, &actors, actor, off)?;
    Ok(true)
}

/// Completes world-owned registry cleanup for `actor` without running script (`Actors` removal, `bDeleteMe`, heap
/// destroy, state frame, `SceneLayer`, and `Timers` cleanup).
fn finish_destroy_teardown(
    vm: &mut Vm,
    actors: &Rc<RefCell<Actors>>,
    actor: ObjRef,
    off: bool,
) -> Result<(), VmError> {
    actors
        .try_borrow_mut()
        .map_err(borrow_mut_err)?
        .remove(actor);
    set_field(&mut vm.space, actor, "bDeleteMe", Value::Bool(true))?;
    vm.space.heap.destroy(actor)?;
    // A lifted destroy's state frame goes with it (review of #800, item 5), in Off.
    if off {
        ow_vm::states::forget(vm, actor)?;
    }
    // The attach record drops the destroyed actor's entries, as owner and as component (lane IMPL-COMPONENT-BOUNDS).
    // The preflight checked the layer is not borrowed (review r1 of #643, item 3).
    if let Some(layer) = vm.service::<SceneLayer>() {
        layer
            .try_borrow_mut()
            .map_err(|_| VmError::ServiceBorrowed("SceneLayer"))?
            .forget(actor);
    }
    // The destroyed actor's timer entries go with it (its update pass never runs again).
    if let Some(timers) = vm.service::<crate::timers::Timers>() {
        timers
            .try_borrow_mut()
            .map_err(|_| VmError::ServiceBorrowed("Timers"))?
            .forget(actor);
    }
    Ok(())
}

/// Whether `actor` still requires rollback teardown: true when `actor` is still registered in `Actors` (`list` or
/// `destroying`) or its heap slot is still live and not marked `destroyed`.
///
/// Unlike [`is_destroyed`], a bare `bDeleteMe = true` write without running [`destroy`] still returns `true` so
/// rollback cannot be bypassed by setting the flag alone.
pub fn needs_rollback_teardown(vm: &Vm, actor: ObjRef) -> Result<bool, VmError> {
    let actors = actors_of(vm)?;
    let in_actors = {
        let a = actors.try_borrow().map_err(borrow_err)?;
        a.list.contains(&actor) || a.destroying.contains(&actor)
    };
    let live_not_destroyed = match vm.space.heap.get(actor) {
        Ok(o) => !o.destroyed,
        Err(_) => false,
    };
    Ok(in_actors || live_not_destroyed)
}

/// Script-free cleanup of both sides of the `Base` / `Attached` / `Touching` relationships for `actor` during
/// rollback teardown: works even when `actor` is already marked `destroyed` in the heap (for example, when a
/// succeeding `Destroyed()` or `LostChild()` callback created a `Base`/`Attached`/`Touching` link after `Destroy`'s
/// checks ran, or when `BaseChange` added a `Touching` contact that forced rollback).
///
/// Removes `actor` from its surviving `Base`'s `Attached` array and clears `actor`'s `Base`, `BaseSkelComponent`, and
/// `BaseBoneName`; clears `Base`, `BaseSkelComponent`, and `BaseBoneName` for every child in `actor.Attached` before
/// emptying `actor.Attached`; removes `actor` from every neighbor's `Touching` array before emptying `actor.Touching`;
/// and sweeps surviving `Actors` entries for any remaining one-sided `Base`/`Attached`/`Touching` references to
/// `actor`.
pub fn unlink_base_and_attached_for_rollback(vm: &mut Vm, actor: ObjRef) -> Result<(), VmError> {
    let remove_from_array = |space: &mut ObjectSpace, holder: ObjRef, prop_name: &str| -> Result<(), VmError> {
        let Ok(holder_obj) = space.heap.get(holder) else {
            return Ok(());
        };
        let holder_class = holder_obj.class;
        if let Some(arr_p) = space.prop(holder_class, prop_name)
            && space
                .classes
                .decl(arr_p)
                .is_some_and(|d| d.array_dim == 1 && matches!(d.kind, PropKind::Array(_)))
            && let Ok(Value::Array(items)) = space.read(holder, PropAddr::scalar(arr_p))
            && items.iter().any(|v| *v == Value::Object(Some(actor)))
        {
            let kept: Vec<Value> = items
                .iter()
                .filter(|v| **v != Value::Object(Some(actor)))
                .cloned()
                .collect();
            space.write(holder, PropAddr::scalar(arr_p), Value::array(kept))?;
        }
        Ok(())
    };
    let clear_base_fields = |space: &mut ObjectSpace, target: ObjRef| -> Result<(), VmError> {
        let Ok(target_obj) = space.heap.get(target) else {
            return Ok(());
        };
        let target_class = target_obj.class;
        if let Some(base_p) = space.prop(target_class, "Base")
            && space
                .classes
                .decl(base_p)
                .is_some_and(|d| d.array_dim == 1 && matches!(d.kind, PropKind::Object { .. }))
        {
            space.write(target, PropAddr::scalar(base_p), Value::Object(None))?;
        }
        if let Some(skel_p) = space.prop(target_class, "BaseSkelComponent")
            && space
                .classes
                .decl(skel_p)
                .is_some_and(|d| d.array_dim == 1 && matches!(d.kind, PropKind::Object { .. }))
        {
            space.write(target, PropAddr::scalar(skel_p), Value::Object(None))?;
        }
        if let Some(bone_p) = space.prop(target_class, "BaseBoneName")
            && space
                .classes
                .decl(bone_p)
                .is_some_and(|d| d.array_dim == 1 && matches!(d.kind, PropKind::Name))
        {
            space.write(
                target,
                PropAddr::scalar(bone_p),
                Value::Name(ow_object::ids::NameId::NONE),
            )?;
        }
        Ok(())
    };
    let clear_base_if_actor = |space: &mut ObjectSpace, child: ObjRef| -> Result<(), VmError> {
        let Ok(child_obj) = space.heap.get(child) else {
            return Ok(());
        };
        let child_class = child_obj.class;
        if let Some(child_base_p) = space.prop(child_class, "Base")
            && space
                .classes
                .decl(child_base_p)
                .is_some_and(|d| d.array_dim == 1 && matches!(d.kind, PropKind::Object { .. }))
            && matches!(
                space.read(child, PropAddr::scalar(child_base_p)),
                Ok(Value::Object(Some(b))) if *b == actor
            )
        {
            clear_base_fields(space, child)?;
        }
        Ok(())
    };

    if let Ok(obj) = vm.space.heap.get(actor) {
        let class = obj.class;
        if let Some(base_p) = vm.space.prop(class, "Base")
            && vm
                .space
                .classes
                .decl(base_p)
                .is_some_and(|d| d.array_dim == 1 && matches!(d.kind, PropKind::Object { .. }))
            && let Ok(Value::Object(Some(base))) = vm.space.read(actor, PropAddr::scalar(base_p)).cloned()
        {
            remove_from_array(&mut vm.space, base, "Attached")?;
            clear_base_fields(&mut vm.space, actor)?;
        }
        if let Some(att_p) = vm.space.prop(class, "Attached")
            && vm
                .space
                .classes
                .decl(att_p)
                .is_some_and(|d| d.array_dim == 1 && matches!(d.kind, PropKind::Array(_)))
            && let Ok(Value::Array(items)) = vm.space.read(actor, PropAddr::scalar(att_p))
            && !items.is_empty()
        {
            let children: Vec<ObjRef> = items
                .iter()
                .filter_map(|v| match v {
                    Value::Object(Some(o)) => Some(*o),
                    _ => None,
                })
                .collect();
            for child in children {
                clear_base_if_actor(&mut vm.space, child)?;
            }
            vm.space
                .write(actor, PropAddr::scalar(att_p), Value::array(Vec::new()))?;
        }
        if let Some(touch_p) = vm.space.prop(class, "Touching")
            && vm
                .space
                .classes
                .decl(touch_p)
                .is_some_and(|d| d.array_dim == 1 && matches!(d.kind, PropKind::Array(_)))
            && let Ok(Value::Array(items)) = vm.space.read(actor, PropAddr::scalar(touch_p))
            && !items.is_empty()
        {
            let neighbors: Vec<ObjRef> = items
                .iter()
                .filter_map(|v| match v {
                    Value::Object(Some(o)) => Some(*o),
                    _ => None,
                })
                .collect();
            for neighbor in neighbors {
                remove_from_array(&mut vm.space, neighbor, "Touching")?;
            }
            vm.space
                .write(actor, PropAddr::scalar(touch_p), Value::array(Vec::new()))?;
        }
    }

    // Also sweep surviving actors in `Actors` so a one-sided link created by a callback cannot linger.
    let surviving: Vec<ObjRef> = {
        let actors = actors_of(vm)?;
        let a = actors.try_borrow().map_err(borrow_err)?;
        a.list.iter().copied().filter(|&o| o != actor).collect()
    };
    for other in surviving {
        remove_from_array(&mut vm.space, other, "Attached")?;
        remove_from_array(&mut vm.space, other, "Touching")?;
        clear_base_if_actor(&mut vm.space, other)?;
    }
    Ok(())
}

/// Script-free world teardown used by rollback paths when [`destroy`] cannot finish (for example when `Destroyed()`
/// hits `VmError::StepLimit`, `Actor.Destroy` refuses on a modified flag or `Base`/`Attached` link, or a callback set
/// `bDeleteMe = true` without completing `Actor.Destroy`): unlinks `actor` from `PawnList` / `ControllerList`, cleans
/// both sides of `Base` / `Attached`, clears `Owner` without firing `LostChild`, removes `actor` from `Actors`, marks
/// `bPendingDelete` and `bDeleteMe`, destroys its heap slot, and forgets its state frame, `SceneLayer`, and `Timers`
/// entries.
pub fn teardown_for_rollback(vm: &mut Vm, actor: ObjRef) -> Result<(), VmError> {
    let actors = actors_of(vm)?;
    let off = vm.parity == ParityMode::Off;
    if vm.space.heap.get(actor).is_err() {
        {
            let mut a = actors.try_borrow_mut().map_err(borrow_mut_err)?;
            a.destroying.retain(|&o| o != actor);
            a.remove(actor);
        }
        if off {
            ow_vm::states::forget(vm, actor)?;
        }
        if let Some(layer) = vm.service::<SceneLayer>() {
            layer
                .try_borrow_mut()
                .map_err(|_| VmError::ServiceBorrowed("SceneLayer"))?
                .forget(actor);
        }
        if let Some(timers) = vm.service::<crate::timers::Timers>() {
            timers
                .try_borrow_mut()
                .map_err(|_| VmError::ServiceBorrowed("Timers"))?
                .forget(actor);
        }
        return Ok(());
    }
    if let Some(list) = WorldList::of(&vm.space, actor)? {
        let holder = {
            let a = actors.try_borrow().map_err(borrow_err)?;
            list_holder(&vm.space, &a, list)?
        };
        if let Some(holder) = holder {
            unlink(&mut vm.space, holder, list, actor)?;
            if list == WorldList::Controllers {
                set_field(&mut vm.space, actor, list.next(), Value::Object(None))?;
            }
        }
    }
    unlink_base_and_attached_for_rollback(vm, actor)?;
    let class = vm.space.heap.get(actor)?.class;
    if vm.space.prop(class, "Owner").is_some() {
        set_field(&mut vm.space, actor, "Owner", Value::Object(None))?;
    }
    if vm.space.prop(class, "bPendingDelete").is_some() {
        set_field(&mut vm.space, actor, "bPendingDelete", Value::Bool(true))?;
    }
    actors
        .try_borrow_mut()
        .map_err(borrow_mut_err)?
        .destroying
        .retain(|&o| o != actor);
    finish_destroy_teardown(vm, &actors, actor, off)
}

/// Removes the most recent active destroy frame for `actor` (leaving any outer frames intact).
fn pop_destroying_frame(actors: &Rc<RefCell<Actors>>, actor: ObjRef) -> Result<(), VmError> {
    let mut a = actors.try_borrow_mut().map_err(borrow_mut_err)?;
    if let Some(pos) = a.destroying.iter().rposition(|&o| o == actor) {
        a.destroying.remove(pos);
    }
    Ok(())
}

/// A failure after a first write (the hub's ruling): a `NotYet` gets the partial-writes mark once (`ow_core::notyet`),
/// its kind and record kept; any other error is returned as it is.
pub fn after_writes(e: VmError) -> VmError {
    match e {
        VmError::NotYet(n) => n.after_partial_writes().into(),
        other => other,
    }
}

/// Whether the `EndState` Off event dispatch would resolve for `actor`, without a load, is a script function whose
/// body is a bare return (the destroy's lift; module documentation). The lookup is the state frame's
/// ([`ow_vm::states::find_loaded_event`]: the active state, its parent states, then the class chain; review of #800,
/// item 1); no frame, a lookup that would need a load, no function, or any other body is no lift.
pub(crate) fn bare_end_state(vm: &Vm, actor: ObjRef) -> Result<bool, VmError> {
    Ok(match ow_vm::states::find_loaded_event(vm, actor, "EndState")? {
        Some(Some(f)) => vm.script_is_bare_return(f) == Some(true),
        _ => false,
    })
}

/// The line a lifted destroy logs (the hub's ruling), a harness input so the slice gate lists it.
pub fn lifted_destroy_line(state: &str) -> String {
    format!("harness input: hub ruling: destroy in state {state}, its EndState a bare return; EndState not sent (UNVERIFIED)")
}

/// What a destroy will do, decided before its first write ([`destroy_preflight`]).
#[derive(Debug)]
pub(crate) enum Preflight {
    /// The routine answers at once, writing nothing.
    Answer(bool),
    /// `ParityMode::Reference`'s C++ stand-in for a controller (it marks `bDeleteMe`).
    ReferenceStandIn,
    /// The generic routine runs; in Off with the class's world-drop step.
    Run(Option<WorldDrop>),
}

/// Refuses if `actor.Touching` holds any live (non-destroyed) neighbor (`EndTouch` not read yet).
fn check_no_live_touching(vm: &Vm, actor: ObjRef) -> Result<(), VmError> {
    for t in objects(&vm.space, actor, "Touching")?.into_iter().flatten() {
        if !is_destroyed(&vm.space, t)? {
            return Err(NotYet::not_read("the untouch routine for a destroyed actor's neighbours", RECORD).into());
        }
    }
    Ok(())
}

/// The destroy's checks, **read only** (review r1 of #481, item 1): every early answer and every refusal the routine
/// makes before its first write, in order. [`destroy`] runs it, and so does the kill's earliest certain point (the
/// `Dying.BeginState` wrapper, [`register`]).
pub(crate) fn destroy_preflight(vm: &Vm, actors: &Rc<RefCell<Actors>>, actor: ObjRef) -> Result<Preflight, VmError> {
    let space = &vm.space;
    let off = vm.parity == ParityMode::Off;
    // Heap-only freed / pending-kill short-circuit MUST precede residency checks so retrying Destroy on an already-
    // freed handle returns Ok(true) instead of HeapError::Stale, while live unloaded handles still refuse NotRead
    // before reading bDeleteMe.
    if !space.heap.contains(actor) || space.heap.get(actor)?.destroyed {
        return Ok(Preflight::Answer(true));
    }
    if off {
        ensure_resident_for_destroy(vm, actor, "Actor.Destroy")?;
    }
    if is_destroyed(space, actor)? {
        return Ok(Preflight::Answer(true));
    }
    if flag(space, actor, "bStatic")? || flag(space, actor, "bNoDelete")? {
        return Ok(Preflight::Answer(false));
    }
    if byte(space, actor, "Role")? < ROLE_AUTHORITY && !flag(space, actor, "bNetTemporary")? {
        return Ok(Preflight::Answer(false));
    }
    // The attach record is changed after the writes: the scene layer must not be borrowed (review r1 of #643).
    record_ready(vm)?;
    let a = actors.try_borrow().map_err(borrow_err)?;
    if !off && a.destroying.contains(&actor) {
        return Err(NotYet::not_read("Destroy of an actor whose destroy routine is running", RECORD).into());
    }
    if off && a.destroying.len() >= usize::try_from(vm.limits.max_call_depth).unwrap_or(usize::MAX) {
        return Err(VmError::Script {
            function: "Actor.Destroy".to_string(),
            message: format!(
                "call depth limit reached ({}) during re-entrant Actor.Destroy",
                vm.limits.max_call_depth
            ),
        });
    }
    let x = space.heap.get(actor)?;
    if class_named_in_chain(space, x.class, "Controller") {
        if !off {
            return Ok(Preflight::ReferenceStandIn);
        }
        // The controller and player case (NATIVE_ACTOR_DESTROY.md section 3; review r1 of #481, item 3). The world's
        // own local-player identity decides: a local player's controller is not destroyed, and the engine is asked to
        // drop the player (the host's viewport). The port has no host effect for it and no read-back check, so it is
        // refused before any write.
        if a.local_players.contains(&actor) {
            return Err(NotYet::layer_absent(
                "the destroy of a local player's controller (the engine drops the player from the viewport)",
                "the host's viewport (ow-host)",
                RECORD_CONTROLLER,
            )
            .into());
        }
        if class_named_in_chain(space, x.class, "PlayerController")
            && object(space, actor, "Player")?.is_some()
            && !network_pc_destroy_detach_enabled(vm)
        {
            return Err(NotYet::not_ported(
                "the destroy of a network player's controller (its child connections)",
                RECORD_CONTROLLER,
            )
            .into());
        }
    }
    drop(a);
    // The empty-`EndState` lift (NATIVE_ACTOR_SETBASE.md section 4.3; the hub's ruling, UNVERIFIED), Off only: the
    // `EndState` the lookup resolves for the actor's state, without a load, a script whose body is a bare return.
    if off && x.state.is_some() && bare_end_state(vm, actor)? {
    } else if x.state.is_some() {
        return Err(NotYet::layer_absent(
            "EndState when an actor in a state is destroyed",
            "ow-vm states (lane W5-STATES)",
            RECORD,
        )
        .into());
    }
    if objects(space, actor, "GeneratedEvents")?.iter().any(Option::is_some) {
        return Err(NotYet::layer_absent(
            "the Kismet destroyed events of a destroyed actor (event class not confirmed)",
            "ow-mission kismet (lane W5-KISMET)",
            RECORD,
        )
        .into());
    }
    if object(space, actor, "Base")?.is_some() {
        if off {
            crate::world::set_base::preflight_unbase(vm, actor)?;
        } else {
            return Err(NotYet::not_read("unbasing a destroyed actor (SetBase)", RECORD).into());
        }
    }
    for b in objects(space, actor, "Attached")?.into_iter().flatten() {
        if !space.heap.contains(b) || space.heap.get(b)?.destroyed {
            continue;
        }
        if off {
            crate::world::set_base::resident(vm, b)?;
        }
        if !is_destroyed(space, b)? && object(space, b, "Base")? == Some(actor) {
            if off {
                crate::world::set_base::preflight_unbase(vm, b)?;
            } else {
                return Err(NotYet::not_read("unbasing the actors attached to a destroyed actor", RECORD).into());
            }
        }
    }
    check_no_live_touching(vm, actor)?;
    // The class's world-drop step, preflighted (Off; decision 2026-11-19-92).
    Ok(Preflight::Run(if off { Some(plan_world_drop(vm, actors, actor)?) } else { None }))
}

/// The scripts the kill's earliest certain point wraps (NATIVE_ACTOR_DESTROY_CONTROLLER.md section 5.1): the pawn's
/// `Dying.BeginState`, `Pawn`'s and `WillowPawn`'s (which replaces it and does not call it).
pub const DYING_BEGIN_STATE: [&str; 2] = ["Engine.Pawn.Dying.BeginState", "WillowGame.WillowPawn.Dying.BeginState"];

/// The wrapper of [`DYING_BEGIN_STATE`] (Off; review r1 of #481, item 1). At the entry of the pawn's `Dying.BeginState`,
/// before its first write: when the pawn has a `Controller` whose `Pawn` is this pawn and which is not a player
/// (`bIsPlayer` false), `Controller.PawnDied` will reach `Destroy()` on that controller. So that destroy's read-only
/// checks ([`destroy_preflight`]) run here, and a refusal stops the kill before the body runs, the pawn's dying writes
/// and both possession links untouched. It comes after `Pawn.Died`'s and `PlayDying`'s writes, so a `NotYet` is marked
/// (kind and record kept). Otherwise the body runs as script.
fn dying_begin_state(vm: &mut Vm, this: Option<ObjRef>, body: &mut ow_vm::api::ScriptBody<'_>) -> Result<CallResult, VmError> {
    if vm.parity == ParityMode::Off
        && let Some(pawn) = this
        && let Some(c) = object(&vm.space, pawn, "Controller")?
        && object(&vm.space, c, "Pawn")? == Some(pawn)
        && !flag(&vm.space, c, "bIsPlayer")?
    {
        let actors = actors_of(vm)?;
        destroy_preflight(vm, &actors, c).map_err(after_writes)?;
    }
    body(vm)
}

/// Commit-time actions staged by [`plan_engine_notification`] (pure preflight never logs or records).
#[derive(Debug, Default, Clone, Copy)]
struct NotifyPlan {
    log_effects_coordinator: bool,
    record_effects_coordinator: Option<(ObjRef, usize)>,
    log_gfx_manager: bool,
    record_gfx_manager: Option<(ObjRef, usize)>,
}

/// Staged `GearboxMind.MyRuleEngine` teardown for an idle `RuleEngine` (`NATIVE_ACTOR_DESTROY_ENGINE_NOTIFICATION.md`
/// §2.2; UNVERIFIED).
#[derive(Debug)]
struct RuleEngineTeardown {
    engine: ObjRef,
    running_prop: PropId,
    clear_running: bool,
    stack_prop: PropId,
    clear_stack: bool,
    mind_prop: PropId,
}

/// The world-drop step of one destroy, checked before the destroy's first write.
#[derive(Debug)]
pub(crate) struct WorldDrop {
    /// `PlayerController` pre-§1 clears (`CheatManager`, `PlayerInput`, `NavigationHandle`, when declared).
    pc_clears: Vec<PropId>,
    /// Opt-in Off-mode detach of a non-local network `PlayerController.Player` at commit time.
    detach_net_player: bool,
    /// The list the actor leaves, and its holder.
    list: Option<(WorldList, ObjRef)>,
    /// A controller: whether it is the authority (its pool manager is destroyed then).
    authority: bool,
    /// A `WillowMind`: whether its `InteractionProxy` is destroyed.
    proxy: bool,
}

/// Refusal texts for `Actor.Destroy`'s engine notification and `RuleEngine` teardown
/// (`NATIVE_ACTOR_DESTROY_ENGINE_NOTIFICATION.md` §§1.2, 2.2, 5; UNVERIFIED).
pub const EFFECTS_COORDINATOR_NOT_PORTED: &str =
    "Actor.Destroy: WillowEffectCoordinator.PopAllEffects on non-empty Processes";
pub const POPULATION_MASTER_NOT_READ: &str =
    "Actor.Destroy: PopulationMaster actor-destroyed tracking on non-empty OpportunityList / VehicleSpawnStationSlots";
pub const GFX_MANAGER_NOT_PORTED: &str =
    "Actor.Destroy: GFxMovieManager.UnregisterTarget on non-empty MoviePools";
pub const TARGETABLE_LIST_NOT_READ: &str =
    "Actor.Destroy: TargetableList.UnRegisterTargetable on non-empty TargetableList";
pub const TARGETABLE_ALLEGIANCE_MAP_NOT_READ: &str =
    "Actor.Destroy: TargetableList.UnRegisterTargetable on non-empty or opaque TargetableAllegianceMap";
pub const RULE_ENGINE_ACTIVE_NOT_READ: &str =
    "the rule engine's active rules or AI-factory rule-set release at its mind's destroy";

const IGFX_ACTOR_MOVIE_IFACE: &str = "GearboxFramework.IGFxActorMovie";
const ITARGETABLE_IFACE: &str = "Engine.ITargetable";

/// Strictly load-free residency check for destroy preflight: unloaded, failed, or short-slot handles refuse `NotRead`
/// before any load or write.
fn ensure_resident_for_destroy(vm: &Vm, o: ObjRef, what: &str) -> Result<(), VmError> {
    let entry = vm.space.heap.get(o)?;
    let short = vm
        .space
        .classes
        .get_layout(entry.class)
        .is_some_and(|l| entry.slots.len() < l.slot_count() as usize);
    if vm.defs.is_unloaded(&vm.space, o) || vm.defs.is_failed(&vm.space, o) || short {
        let name = vm
            .defs
            .handle_path(o)
            .unwrap_or_else(|| ow_attr::eval::object_path(&vm.space, o));
        return Err(NotYet::not_read(
            format!("{what}: {name} is an unloaded handle (a load is a write)"),
            RECORD_ENGINE_NOTIFICATION,
        )
        .into());
    }
    Ok(())
}

/// Strictly scalar (`array_dim == 1`) property lookup on `o`.
fn strict_scalar_prop<'a>(
    space: &'a ObjectSpace,
    o: ObjRef,
    name: &str,
) -> Result<(PropId, &'a ow_object::layout::PropertyDecl), VmError> {
    let p = prop_of(space, o, name)?;
    let decl = space
        .classes
        .decl(p)
        .ok_or_else(|| rule_error(name, format!("{}.{name} has no declaration", ow_attr::eval::class_path(space, o))))?;
    if decl.array_dim != 1 {
        return Err(rule_error(
            name,
            format!(
                "{}.{name} must be scalar (array_dim == 1), found {}",
                ow_attr::eval::class_path(space, o),
                decl.array_dim
            ),
        ));
    }
    Ok((p, decl))
}

/// Optional strictly scalar (`array_dim == 1`) object property on `o`: `Ok(None)` when undeclared, typed error when
/// declared with wrong `array_dim` / `PropKind` / stored kind.
fn opt_strict_object(space: &ObjectSpace, o: ObjRef, name: &str) -> Result<Option<(PropId, Option<ObjRef>)>, VmError> {
    let class = space.heap.get(o)?.class;
    let Some(p) = space.prop(class, name) else {
        return Ok(None);
    };
    let decl = space
        .classes
        .decl(p)
        .ok_or_else(|| rule_error(name, format!("{}.{name} has no declaration", ow_attr::eval::class_path(space, o))))?;
    if decl.array_dim != 1 {
        return Err(rule_error(
            name,
            format!(
                "{}.{name} must be scalar (array_dim == 1), found {}",
                ow_attr::eval::class_path(space, o),
                decl.array_dim
            ),
        ));
    }
    if !matches!(decl.kind, PropKind::Object { .. } | PropKind::Interface { .. }) {
        return Err(rule_error(
            name,
            format!(
                "{}.{name} is declared as {:?}, expected an object reference",
                ow_attr::eval::class_path(space, o),
                decl.kind
            ),
        ));
    }
    match space.read(o, PropAddr::scalar(p))? {
        Value::Object(r) | Value::Interface(r) => Ok(Some((p, *r))),
        other => Err(wrong_kind(space, o, name, "an object", other)),
    }
}

/// Required strictly scalar (`array_dim == 1`) object property on `o`.
fn strict_object(space: &ObjectSpace, o: ObjRef, name: &str) -> Result<(PropId, Option<ObjRef>), VmError> {
    let (p, decl) = strict_scalar_prop(space, o, name)?;
    if !matches!(decl.kind, PropKind::Object { .. } | PropKind::Interface { .. }) {
        return Err(rule_error(
            name,
            format!(
                "{}.{name} is declared as {:?}, expected an object reference",
                ow_attr::eval::class_path(space, o),
                decl.kind
            ),
        ));
    }
    match space.read(o, PropAddr::scalar(p))? {
        Value::Object(r) | Value::Interface(r) => Ok((p, *r)),
        other => Err(wrong_kind(space, o, name, "an object", other)),
    }
}

/// Required strictly scalar (`array_dim == 1`) dynamic array property on `o`, returning `(PropId, elements)`.
fn strict_array<'a>(space: &'a ObjectSpace, o: ObjRef, name: &str) -> Result<(PropId, &'a [Value]), VmError> {
    let (p, decl) = strict_scalar_prop(space, o, name)?;
    if !matches!(decl.kind, PropKind::Array(_)) {
        return Err(rule_error(
            name,
            format!(
                "{}.{name} is declared as {:?}, expected a dynamic array",
                ow_attr::eval::class_path(space, o),
                decl.kind
            ),
        ));
    }
    match space.read(o, PropAddr::scalar(p))? {
        Value::Array(items) => Ok((p, items.as_slice())),
        other => Err(wrong_kind(space, o, name, "an array", other)),
    }
}

/// Dry-run write check for scalar property `p` on `o`.
fn dry_run_write(space: &ObjectSpace, o: ObjRef, p: PropId, v: &Value) -> Result<(), VmError> {
    space
        .heap
        .check_write_in(&space.classes, o, PropAddr::scalar(p), &[], v)?;
    Ok(())
}

/// Strictly load-free interface check for `actor` implementing `iface_path` (`GearboxFramework.IGFxActorMovie` or
/// `Engine.ITargetable`), zero class-code loads and zero interface-entry resolution.
///
/// Follows the read-only rules of `world::anim_node_init::owner_implements`:
/// - in a hand-built world with no package code layer (`code.classes().next().is_none()`), checks
///   `ClassTable::is_child_of` directly (an undeclared interface answers `Ok(false)`);
/// - in a package-backed world, refuses `NotRead` if the interface class is not loaded, a class body on the chain is
///   not decoded, an interface entry is unresolved (`implements_resolved_chain` returns `Err`), or an entry resolved
///   to nothing (`interface_target_missing`), never silently guessing `false`.
fn actor_implements_interface_load_free(vm: &Vm, actor: ObjRef, iface_path: &str) -> Result<bool, VmError> {
    let class = vm.space.heap.get(actor)?.class;
    let code = vm.defs.code();
    let has_code_layer = code.classes().next().is_some();
    let Some(iface) = vm.space.classes.by_path(iface_path) else {
        if !has_code_layer {
            return Ok(false);
        }
        return Err(NotYet::not_read(
            format!("Actor.Destroy: {iface_path} is not loaded (a load is a write)"),
            RECORD_ENGINE_NOTIFICATION,
        )
        .into());
    };
    if !has_code_layer {
        return Ok(vm.space.classes.is_child_of(class, iface));
    }
    let Some(c) = code.key_of(class) else {
        if vm.space.classes.is_child_of(class, iface) {
            return Ok(true);
        }
        vm.is_child_checked(class, iface)?;
        return Ok(false);
    };
    let Some(i) = code.key_of(iface) else {
        return Err(NotYet::not_read(
            format!("Actor.Destroy: {iface_path} has no package code key"),
            RECORD_ENGINE_NOTIFICATION,
        )
        .into());
    };
    let decoded = code.class(i).body_decoded() && code.super_chain(c).all(|k| code.class(k).body_decoded());
    if !decoded {
        return Err(NotYet::not_read(
            format!(
                "Actor.Destroy: class body on {} or {iface_path} is not decoded",
                ow_attr::eval::class_path(&vm.space, actor)
            ),
            RECORD_ENGINE_NOTIFICATION,
        )
        .into());
    }
    match code.implements_resolved_chain(c, i) {
        Ok(true) => Ok(true),
        Ok(false) => {
            if let Some(at) = code.interface_target_missing(c) {
                return Err(NotYet::not_read(
                    format!(
                        "Actor.Destroy: {} has an interface entry resolved to nothing",
                        code.class(at).path.as_str()
                    ),
                    RECORD_ENGINE_NOTIFICATION,
                )
                .into());
            }
            vm.is_child_checked(class, iface)?;
            Ok(false)
        }
        Err(at) => Err(NotYet::not_read(
            format!(
                "Actor.Destroy: interface table of {} has an unresolved entry (a load is a write)",
                code.class(at).path.as_str()
            ),
            RECORD_ENGINE_NOTIFICATION,
        )
        .into()),
    }
}

/// Checks `WillowPopulationMaster.VehicleSpawnStationSlots` (static array of 2 `VehicleSpawnStationSlot` structs,
/// each with `PooledVehicles` dynamic array): returns `Ok(true)` if any slot has a non-empty `PooledVehicles` array.
fn population_vehicle_slots_non_empty(space: &ObjectSpace, pm: ObjRef) -> Result<bool, VmError> {
    let pm_class = space.heap.get(pm)?.class;
    let is_willow_pm = class_named_in_chain(space, pm_class, "WillowPopulationMaster");
    let Some(p) = space.prop(pm_class, "VehicleSpawnStationSlots") else {
        if is_willow_pm {
            return Err(rule_error(
                "VehicleSpawnStationSlots",
                format!("{} declares no VehicleSpawnStationSlots ({RECORD_ENGINE_NOTIFICATION})", ow_attr::eval::class_path(space, pm)),
            ));
        }
        return Ok(false);
    };
    let decl = space.classes.decl(p).ok_or_else(|| {
        rule_error(
            "VehicleSpawnStationSlots",
            format!("{}.VehicleSpawnStationSlots has no declaration", ow_attr::eval::class_path(space, pm)),
        )
    })?;
    if !matches!(decl.kind, PropKind::Struct(_)) || decl.array_dim != 2 {
        return Err(rule_error(
            "VehicleSpawnStationSlots",
            format!(
                "{}.VehicleSpawnStationSlots must be a 2-element static array of structs, found {:?}[{}]",
                ow_attr::eval::class_path(space, pm),
                decl.kind,
                decl.array_dim
            ),
        ));
    }
    for idx in 0u32..2u32 {
        let slot_val = space.read(pm, PropAddr::element(p, idx))?;
        let Some(sv) = slot_val.as_struct() else {
            return Err(wrong_kind(space, pm, "VehicleSpawnStationSlots", "a struct", slot_val));
        };
        let slayout = space.classes.struct_layout(sv.ty).ok_or_else(|| {
            rule_error("VehicleSpawnStationSlots", "VehicleSpawnStationSlot struct has no layout".to_string())
        })?;
        let pv_name = space.names.find("PooledVehicles").ok_or_else(|| {
            rule_error("PooledVehicles", "VehicleSpawnStationSlot declares no PooledVehicles".to_string())
        })?;
        let (fidx, fdecl) = slayout.field(pv_name).ok_or_else(|| {
            rule_error("PooledVehicles", "VehicleSpawnStationSlot declares no PooledVehicles".to_string())
        })?;
        if fdecl.array_dim != 1 || !matches!(fdecl.kind, PropKind::Array(_)) {
            return Err(rule_error(
                "PooledVehicles",
                format!(
                    "VehicleSpawnStationSlot.PooledVehicles must be a scalar dynamic array, found {:?}[{}]",
                    fdecl.kind, fdecl.array_dim
                ),
            ));
        }
        let field_val = sv.fields.get(fidx as usize).ok_or_else(|| {
            rule_error("PooledVehicles", "VehicleSpawnStationSlot.PooledVehicles field missing".to_string())
        })?;
        match field_val {
            Value::Array(items) => {
                if !items.is_empty() {
                    return Ok(true);
                }
            }
            other => {
                return Err(rule_error(
                    "PooledVehicles",
                    format!("VehicleSpawnStationSlot.PooledVehicles holds {}, expected an array", other.kind_name()),
                ));
            }
        }
    }
    Ok(false)
}

/// Occupancy of `TargetableList.TargetableAllegianceMap` (`Core.Object.MultiMap_Mirror` in cooked packages).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MapOccupancy {
    /// Confirmed 0 live elements (ignoring retained hash/capacity/free-list bookkeeping metadata).
    Empty,
    /// Confirmed >= 1 live element.
    Occupied,
    /// Opaque non-zero native mirror struct whose occupancy cannot be established from its declared fields.
    OpaqueNonZero,
}

enum StructFieldLookup<'a> {
    Absent,
    Scalar(&'a ow_object::layout::PropertyDecl, &'a Value),
}

/// Strictly scalar (`array_dim == 1`) struct field lookup on `sv`: rejects non-scalar fixed arrays (e.g. `Pairs[2]`)
/// with `VmError::Script` instead of silently reading element 0.
fn struct_scalar_field<'a>(
    space: &'a ObjectSpace,
    tl: ObjRef,
    sv: &'a ow_object::value::StructValue,
    name: &str,
) -> Result<StructFieldLookup<'a>, VmError> {
    let Some(nid) = space.names.find(name) else {
        return Ok(StructFieldLookup::Absent);
    };
    let Some(layout) = space.classes.struct_layout(sv.ty) else {
        return Err(rule_error(
            "TargetableAllegianceMap",
            format!(
                "{}.TargetableAllegianceMap struct has no layout",
                ow_attr::eval::class_path(space, tl)
            ),
        ));
    };
    let Some((idx, decl)) = layout.field(nid) else {
        return Ok(StructFieldLookup::Absent);
    };
    if decl.array_dim != 1 {
        return Err(rule_error(
            "TargetableAllegianceMap",
            format!(
                "{}.TargetableAllegianceMap.{name} is declared as a fixed array [{}], expected a scalar",
                ow_attr::eval::class_path(space, tl),
                decl.array_dim
            ),
        ));
    }
    let val = sv.fields.get(idx as usize).ok_or_else(|| {
        rule_error(
            "TargetableAllegianceMap",
            format!(
                "{}.TargetableAllegianceMap.{name} field slot {idx} out of bounds",
                ow_attr::eval::class_path(space, tl)
            ),
        )
    })?;
    Ok(StructFieldLookup::Scalar(decl, val))
}

/// Evaluates live element count from a `Core.Object.SparseArray_Mirror` (or simplified struct holding scalar `Elements`
/// and optional scalar `NumFreeIndices`). Returns `Ok(None)` when the struct has no recognized `Elements` field.
fn sparse_elements_occupancy(
    space: &ObjectSpace,
    tl: ObjRef,
    sv: &ow_object::value::StructValue,
) -> Result<Option<MapOccupancy>, VmError> {
    let StructFieldLookup::Scalar(elems_decl, elems_val) = struct_scalar_field(space, tl, sv, "Elements")? else {
        return Ok(None);
    };
    let total: usize = match &elems_decl.kind {
        PropKind::Array(_) => match elems_val {
            Value::Array(items) => items.len(),
            other => {
                return Err(wrong_kind(
                    space,
                    tl,
                    "TargetableAllegianceMap.Elements",
                    "an array",
                    other,
                ));
            }
        },
        PropKind::Struct(arr_sid) => {
            let arr_sv = match elems_val {
                Value::Struct(s) if s.ty == *arr_sid => s,
                other => {
                    return Err(wrong_kind(
                        space,
                        tl,
                        "TargetableAllegianceMap.Elements",
                        "a matching Array_Mirror struct",
                        other,
                    ));
                }
            };
            match struct_scalar_field(space, tl, arr_sv, "ArrayNum")? {
                StructFieldLookup::Absent => return Ok(None),
                StructFieldLookup::Scalar(an_decl, an_val) => {
                    if !matches!(an_decl.kind, PropKind::Int) {
                        return Err(rule_error(
                            "TargetableAllegianceMap",
                            format!(
                                "{}.TargetableAllegianceMap.ArrayNum is declared as {:?}, expected an int",
                                ow_attr::eval::class_path(space, tl),
                                an_decl.kind
                            ),
                        ));
                    }
                    match an_val {
                        Value::Int(n) if *n >= 0 => *n as usize,
                        Value::Int(n) => {
                            return Err(rule_error(
                                "TargetableAllegianceMap",
                                format!("TargetableAllegianceMap ArrayNum is negative ({n})"),
                            ));
                        }
                        other => {
                            return Err(wrong_kind(space, tl, "TargetableAllegianceMap.ArrayNum", "an int", other));
                        }
                    }
                }
            }
        }
        other => {
            return Err(rule_error(
                "TargetableAllegianceMap",
                format!(
                    "{}.TargetableAllegianceMap.Elements is declared as {other:?}, expected an array or Array_Mirror struct",
                    ow_attr::eval::class_path(space, tl)
                ),
            ));
        }
    };
    let free: usize = match struct_scalar_field(space, tl, sv, "NumFreeIndices")? {
        StructFieldLookup::Absent => 0,
        StructFieldLookup::Scalar(nf_decl, nf_val) => {
            if !matches!(nf_decl.kind, PropKind::Int) {
                return Err(rule_error(
                    "TargetableAllegianceMap",
                    format!(
                        "{}.TargetableAllegianceMap.NumFreeIndices is declared as {:?}, expected an int",
                        ow_attr::eval::class_path(space, tl),
                        nf_decl.kind
                    ),
                ));
            }
            match nf_val {
                Value::Int(n) if *n >= 0 && (*n as usize) <= total => *n as usize,
                Value::Int(n) => {
                    return Err(rule_error(
                        "TargetableAllegianceMap",
                        format!("TargetableAllegianceMap NumFreeIndices ({n}) out of range 0..={total}"),
                    ));
                }
                other => {
                    return Err(wrong_kind(
                        space,
                        tl,
                        "TargetableAllegianceMap.NumFreeIndices",
                        "an int",
                        other,
                    ));
                }
            }
        }
    };
    Ok(Some(if total > free {
        MapOccupancy::Occupied
    } else {
        MapOccupancy::Empty
    }))
}

/// Checks `TargetableList.TargetableAllegianceMap` (cooked `Core.Object.MultiMap_Mirror` struct property, or an
/// array in minimal synthetic fixtures):
/// - Cooked `MultiMap_Mirror` (`Pairs: Set_Mirror -> Elements: SparseArray_Mirror -> Elements + NumFreeIndices`)
///   and simplified `Elements` structs require scalar (`array_dim == 1`) declarations with expected kinds at every
///   step and compute live occupancy (`total - free`), ignoring retained hash/capacity bookkeeping (`HashSize`,
///   `Hash`, `InlineHash`, `FirstFreeIndex`, `AllocationFlags`).
/// - An opaque native mirror struct without recognized `Pairs`/`Elements` count fields is `Empty` when all-zero
///   and `OpaqueNonZero` otherwise (refused as typed `NotRead` naming `TargetableAllegianceMap`).
fn targetable_allegiance_map_state(space: &ObjectSpace, tl: ObjRef) -> Result<MapOccupancy, VmError> {
    let (p, decl) = strict_scalar_prop(space, tl, "TargetableAllegianceMap")?;
    let val = space.read(tl, PropAddr::scalar(p))?;
    match &decl.kind {
        PropKind::Struct(sid) => {
            let sv = match val {
                Value::Struct(sv) if sv.ty == *sid => sv,
                other => {
                    return Err(wrong_kind(
                        space,
                        tl,
                        "TargetableAllegianceMap",
                        "a matching MultiMap_Mirror struct",
                        other,
                    ));
                }
            };
            // Cooked `Core.Object.MultiMap_Mirror`: scalar `Pairs` (`Set_Mirror`) -> scalar `Elements`
            // (`SparseArray_Mirror`). Non-scalar or mistyped `Pairs` / `Pairs.Elements` is refused with VmError::Script.
            if let StructFieldLookup::Scalar(pairs_decl, pairs_val) = struct_scalar_field(space, tl, sv, "Pairs")? {
                let PropKind::Struct(pairs_sid) = &pairs_decl.kind else {
                    return Err(rule_error(
                        "TargetableAllegianceMap",
                        format!(
                            "{}.TargetableAllegianceMap.Pairs is declared as {:?}, expected a Set_Mirror struct",
                            ow_attr::eval::class_path(space, tl),
                            pairs_decl.kind
                        ),
                    ));
                };
                let pairs_sv = match pairs_val {
                    Value::Struct(s) if s.ty == *pairs_sid => s,
                    other => {
                        return Err(wrong_kind(
                            space,
                            tl,
                            "TargetableAllegianceMap.Pairs",
                            "a matching Set_Mirror struct",
                            other,
                        ));
                    }
                };
                if let StructFieldLookup::Scalar(sparse_decl, sparse_val) =
                    struct_scalar_field(space, tl, pairs_sv, "Elements")?
                {
                    let PropKind::Struct(sparse_sid) = &sparse_decl.kind else {
                        return Err(rule_error(
                            "TargetableAllegianceMap",
                            format!(
                                "{}.TargetableAllegianceMap.Pairs.Elements is declared as {:?}, expected a SparseArray_Mirror struct",
                                ow_attr::eval::class_path(space, tl),
                                sparse_decl.kind
                            ),
                        ));
                    };
                    let sparse_sv = match sparse_val {
                        Value::Struct(s) if s.ty == *sparse_sid => s,
                        other => {
                            return Err(wrong_kind(
                                space,
                                tl,
                                "TargetableAllegianceMap.Pairs.Elements",
                                "a matching SparseArray_Mirror struct",
                                other,
                            ));
                        }
                    };
                    if let Some(occ) = sparse_elements_occupancy(space, tl, sparse_sv)? {
                        return Ok(occ);
                    }
                }
            }
            // Direct `Elements` (+ optional `NumFreeIndices`) struct layout.
            if let Some(occ) = sparse_elements_occupancy(space, tl, sv)? {
                return Ok(occ);
            }
            // Opaque native mirror without recognized occupancy fields: only all-zero proves empty.
            let zero = space
                .classes
                .struct_layout(*sid)
                .ok_or_else(|| {
                    rule_error(
                        "TargetableAllegianceMap",
                        "TargetableAllegianceMap struct has no layout".to_string(),
                    )
                })?
                .zero();
            Ok(if ow_object::value::same_value(val, zero) {
                MapOccupancy::Empty
            } else {
                MapOccupancy::OpaqueNonZero
            })
        }
        PropKind::Array(_) => match val {
            Value::Array(items) => Ok(if items.is_empty() {
                MapOccupancy::Empty
            } else {
                MapOccupancy::Occupied
            }),
            other => Err(wrong_kind(space, tl, "TargetableAllegianceMap", "an array", other)),
        },
        other => Err(rule_error(
            "TargetableAllegianceMap",
            format!(
                "{}.TargetableAllegianceMap is declared as {other:?}, expected a struct or array",
                ow_attr::eval::class_path(space, tl)
            ),
        )),
    }
}

/// Uniform load-free, write-free preflight of `AActor::PostScriptDestroyed`'s `NotifyActorDestroyed` across
/// `WillowGlobals` / `GearboxGlobals` / `GearboxEngineGlobals`'s four nullable managers
/// (`NATIVE_ACTOR_DESTROY_ENGINE_NOTIFICATION.md` §1.2 & Approved Hub Ruling R1; UNVERIFIED).
fn plan_engine_notification(vm: &Vm, actor: ObjRef) -> Result<NotifyPlan, VmError> {
    let globals = match vm.service::<crate::query::WorldQuery>() {
        Some(q) => q
            .try_borrow()
            .map_err(|_| VmError::ServiceBorrowed("WorldQuery"))?
            .globals(),
        None => None,
    };
    let Some(globals) = globals else {
        return Ok(NotifyPlan::default());
    };
    ensure_resident_for_destroy(vm, globals, "Actor.Destroy: WillowGlobals")?;

    let space = &vm.space;
    let mut plan = NotifyPlan::default();

    // Layer 1: WillowGlobals.TheEffectsCoordinator -> Processes (visual/audio; Hub Ruling R1 or bounded Off coordinator).
    if let Some((_, Some(ec))) = opt_strict_object(space, globals, "TheEffectsCoordinator")? {
        ensure_resident_for_destroy(vm, ec, "Actor.Destroy: TheEffectsCoordinator")?;
        let (_, procs) = strict_array(space, ec, "Processes")?;
        if !procs.is_empty() {
            if effects_coordinator_enabled(vm) {
                plan.record_effects_coordinator = Some((ec, procs.len()));
            } else if headless_destroy_presentation(vm) {
                plan.log_effects_coordinator = true;
            } else {
                return Err(NotYet::not_ported(EFFECTS_COORDINATOR_NOT_PORTED, RECORD_ENGINE_NOTIFICATION).into());
            }
        }
    }

    // Layer 2: GearboxGlobals.ThePopulationMaster -> OpportunityList (+ VehicleSpawnStationSlots on
    // WillowPopulationMaster). Gameplay manager: ALWAYS typed NotRead when non-empty.
    if let Some((_, Some(pm))) = opt_strict_object(space, globals, "ThePopulationMaster")? {
        ensure_resident_for_destroy(vm, pm, "Actor.Destroy: ThePopulationMaster")?;
        let (_, opp) = strict_array(space, pm, "OpportunityList")?;
        if !opp.is_empty() || population_vehicle_slots_non_empty(space, pm)? {
            return Err(NotYet::not_read(POPULATION_MASTER_NOT_READ, RECORD_ENGINE_NOTIFICATION).into());
        }
    }

    // Layer 3: GearboxGlobals.TheGFxManager -> MoviePools (gated load-free on IGFxActorMovie; Hub Ruling R1).
    // Check manager residency, run the load-free interface check FIRST, skip MoviePools validation on a confirmed
    // mismatch, and preserve the empty-manager no-op when interface metadata is unresolved.
    if let Some((_, Some(gfx))) = opt_strict_object(space, globals, "TheGFxManager")? {
        ensure_resident_for_destroy(vm, gfx, "Actor.Destroy: TheGFxManager")?;
        match actor_implements_interface_load_free(vm, actor, IGFX_ACTOR_MOVIE_IFACE) {
            Ok(false) => {}
            Ok(true) => {
                let (_, pools) = strict_array(space, gfx, "MoviePools")?;
                if !pools.is_empty() {
                    if gfx_manager_notifications_enabled(vm) {
                        plan.record_gfx_manager = Some((gfx, pools.len()));
                    } else if headless_destroy_presentation(vm) {
                        plan.log_gfx_manager = true;
                    } else {
                        return Err(NotYet::not_ported(GFX_MANAGER_NOT_PORTED, RECORD_ENGINE_NOTIFICATION).into());
                    }
                }
            }
            Err(iface_err) => {
                let (_, pools) = strict_array(space, gfx, "MoviePools")?;
                if !pools.is_empty() {
                    return Err(iface_err);
                }
            }
        }
    }

    // Layer 4: GearboxEngineGlobals.TheTargetableList -> BOTH FullTargetableList AND TargetableAllegianceMap
    // (gated load-free on ITargetable). Check manager residency, run the load-free interface check FIRST, skip
    // field validation on a confirmed mismatch, and preserve the empty-manager no-op when interface metadata is
    // unresolved.
    if let Some((_, Some(tl))) = opt_strict_object(space, globals, "TheTargetableList")? {
        ensure_resident_for_destroy(vm, tl, "Actor.Destroy: TheTargetableList")?;
        match actor_implements_interface_load_free(vm, actor, ITARGETABLE_IFACE) {
            Ok(false) => {}
            Ok(true) => {
                let (_, list) = strict_array(space, tl, "FullTargetableList")?;
                if !list.is_empty() {
                    return Err(NotYet::not_read(TARGETABLE_LIST_NOT_READ, RECORD_ENGINE_NOTIFICATION).into());
                }
                if targetable_allegiance_map_state(space, tl)? != MapOccupancy::Empty {
                    return Err(
                        NotYet::not_read(TARGETABLE_ALLEGIANCE_MAP_NOT_READ, RECORD_ENGINE_NOTIFICATION).into(),
                    );
                }
            }
            Err(iface_err) => {
                let (_, list) = strict_array(space, tl, "FullTargetableList")?;
                if !list.is_empty() || targetable_allegiance_map_state(space, tl)? != MapOccupancy::Empty {
                    return Err(iface_err);
                }
            }
        }
    }

    Ok(plan)
}

/// Load-free, write-free preflight of `AGearboxMind::PostScriptDestroyed`'s `MyRuleEngine` teardown
/// (`NATIVE_ACTOR_DESTROY_ENGINE_NOTIFICATION.md` §2.2; UNVERIFIED).
fn plan_rule_engine_teardown(vm: &Vm, mind: ObjRef) -> Result<Option<RuleEngineTeardown>, VmError> {
    let space = &vm.space;
    let (mind_prop, engine_opt) = strict_object(space, mind, "MyRuleEngine")?;
    let Some(engine) = engine_opt else {
        return Ok(None);
    };
    ensure_resident_for_destroy(vm, engine, "Actor.Destroy: GearboxMind.MyRuleEngine")?;

    let (running_prop, running_decl) = strict_scalar_prop(space, engine, "RunningRules")?;
    if !matches!(
        &running_decl.kind,
        PropKind::Array(inner) if matches!(**inner, PropKind::Object { .. } | PropKind::Interface { .. })
    ) {
        return Err(rule_error(
            "RunningRules",
            format!(
                "{}.RunningRules is declared as {:?}, expected an array of object references",
                ow_attr::eval::class_path(space, engine),
                running_decl.kind
            ),
        ));
    }
    let running_elems = match space.read(engine, PropAddr::scalar(running_prop))? {
        Value::Array(items) => items.as_slice(),
        other => return Err(wrong_kind(space, engine, "RunningRules", "an array", other)),
    };
    let mut has_running = false;
    for item in running_elems {
        match item {
            Value::Object(Some(_)) | Value::Interface(Some(_)) => has_running = true,
            Value::Object(None) | Value::Interface(None) | Value::None => {}
            other => {
                return Err(wrong_kind(space, engine, "RunningRules", "an array of objects", other));
            }
        }
    }

    let (_, ai_factory) = strict_object(space, engine, "TheAIFactory")?;
    let (_, cur_rule_set) = strict_object(space, engine, "CurRuleSet")?;
    let (stack_prop, stack_elems) = strict_array(space, engine, "RuleSetStack")?;

    let has_factory_release = ai_factory.is_some() && (cur_rule_set.is_some() || !stack_elems.is_empty());
    if has_running || has_factory_release {
        return Err(NotYet::not_read(RULE_ENGINE_ACTIVE_NOT_READ, RECORD_ENGINE_NOTIFICATION).into());
    }

    let clear_running = !running_elems.is_empty();
    let clear_stack = !stack_elems.is_empty();
    if clear_running {
        dry_run_write(space, engine, running_prop, &Value::array(Vec::new()))?;
    }
    if clear_stack {
        dry_run_write(space, engine, stack_prop, &Value::array(Vec::new()))?;
    }
    dry_run_write(space, mind, mind_prop, &Value::Object(None))?;

    Ok(Some(RuleEngineTeardown {
        engine,
        running_prop,
        clear_running,
        stack_prop,
        clear_stack,
        mind_prop,
    }))
}

/// The world-drop step's preflight (`NATIVE_ACTOR_DESTROY_CONTROLLER.md` §5.2 &
/// `NATIVE_ACTOR_DESTROY_ENGINE_NOTIFICATION.md` §§1–3; UNVERIFIED), strictly load-free and write-free before any
/// mutation:
/// 1. Actor residency and uniform `WillowGlobals` / `GearboxGlobals` / `GearboxEngineGlobals` engine notification
///    across all actors (generic actors, pawns, and controllers);
/// 2. For a `PlayerController`: validate and dry-run clearing `CheatManager`, `PlayerInput`, `NavigationHandle`
///    (when declared);
/// 3. For a `Controller`: validate `ResourcePoolManager`, `ControllerList` (refusing `LayerAbsent` if unmodelled),
///    `GearboxMind.MyRuleEngine` (exact dead-code no-op for the former `LOOKUPS_NOT_READ`; idle `RuleEngine` teardown
///    or typed `NotRead` when active/pool-releasing), and `WillowMind.InteractionProxy`;
/// 4. For a `Pawn`: validate `PawnList` (refusing `LayerAbsent` if unmodelled).
pub(crate) fn plan_world_drop(vm: &Vm, actors: &Rc<RefCell<Actors>>, actor: ObjRef) -> Result<WorldDrop, VmError> {
    ensure_resident_for_destroy(vm, actor, "Actor.Destroy")?;
    let space = &vm.space;
    let class = space.heap.get(actor)?.class;

    // PlayerController pre-§1 clears (CheatManager, PlayerInput, NavigationHandle — all 3 required scalar objects).
    let mut pc_clears = Vec::new();
    let mut detach_net_player = false;
    if class_named_in_chain(space, class, "PlayerController") {
        for field_name in ["CheatManager", "PlayerInput", "NavigationHandle"] {
            let (p, _) = strict_object(space, actor, field_name)?;
            dry_run_write(space, actor, p, &Value::Object(None))?;
            pc_clears.push(p);
        }
        if vm.parity == ParityMode::Off
            && let Some(state) = network_pc_destroy_detach(vm)
        {
            let _ = state
                .try_borrow_mut()
                .map_err(|_| VmError::ServiceBorrowed(NETWORK_PC_DESTROY_KEY))?;
            if let Some((player_prop, _)) = opt_strict_object(space, actor, "Player")? {
                dry_run_write(space, actor, player_prop, &Value::Object(None))?;
                detach_net_player = true;
            }
        }
    }

    // Uniform §1 engine notification across ALL actors (Actor, Pawn, Controller, L3/L5 subclasses);
    // re-checked live in `world_drop` after `Destroyed()` so R1 logs emit only at commit time and any mid-destroy
    // manager activation by a script callback is caught with `PARTIAL_WRITES`.
    let _ = plan_engine_notification(vm, actor)?;

    let Some(list) = WorldList::of(space, actor)? else {
        return Ok(WorldDrop {
            pc_clears,
            detach_net_player,
            list: None,
            authority: false,
            proxy: false,
        });
    };

    if list == WorldList::Controllers {
        let (pool_prop, pool_opt) = strict_object(space, actor, "ResourcePoolManager")?;
        let authority = byte(space, actor, "Role")? >= ROLE_AUTHORITY;
        if authority && let Some(pool) = pool_opt {
            if !is_destroyed(space, pool)? {
                ensure_resident_for_destroy(vm, pool, "Actor.Destroy: Controller.ResourcePoolManager")?;
            }
            dry_run_write(space, actor, pool_prop, &Value::Object(None))?;
        }

        let holder = list_ready(space, actors, actor, WorldList::Controllers)?;
        let (next_prop, _) = strict_object(space, actor, WorldList::Controllers.next())?;
        dry_run_write(space, actor, next_prop, &Value::Object(None))?;

        if class_named_in_chain(space, class, "GearboxMind") {
            let _ = plan_rule_engine_teardown(vm, actor)?;
        }

        let proxy = if class_named_in_chain(space, class, "WillowMind") {
            let (_, proxy_opt) = strict_object(space, actor, "InteractionProxy")?;
            if let Some(p) = proxy_opt && !is_destroyed(space, p)? {
                ensure_resident_for_destroy(vm, p, "Actor.Destroy: WillowMind.InteractionProxy")?;
            }
            true
        } else {
            false
        };

        return Ok(WorldDrop {
            pc_clears,
            detach_net_player,
            list: Some((WorldList::Controllers, holder)),
            authority,
            proxy,
        });
    }

    Ok(WorldDrop {
        pc_clears,
        detach_net_player,
        list: Some((list, list_ready(space, actors, actor, list)?)),
        authority: false,
        proxy: false,
    })
}

/// The holder of `list` for `actor`, checked: the world holds the list (else `NotYet { LayerAbsent }`), the actor
/// declares the link, and the list walks.
fn list_ready(space: &ObjectSpace, actors: &Rc<RefCell<Actors>>, actor: ObjRef, list: WorldList) -> Result<ObjRef, VmError> {
    let holder = list_holder(space, &*actors.try_borrow().map_err(borrow_err)?, list)?;
    let Some(holder) = holder else {
        return Err(NotYet::layer_absent(list.named(), "ow-world (the WorldInfo's list)", RECORD_UNLINK).into());
    };
    object(space, actor, list.next())?;
    list_members(space, holder, list)?;
    Ok(holder)
}

/// The class's world-drop step, run right after `Destroyed()` (`NATIVE_ACTOR_DESTROY_CONTROLLER.md` §2 step 4 &
/// `NATIVE_ACTOR_DESTROY_ENGINE_NOTIFICATION.md` §§1–3; UNVERIFIED), in order:
/// - `PlayerController`: clears `CheatManager`, `PlayerInput`, `NavigationHandle` (when declared) to `None`;
/// - uniform `Actor` engine notification: re-checks live state of the 4 `WillowGlobals` managers after `Destroyed()`
///   (so any manager activated mid-destroy refuses with `PARTIAL_WRITES`), and emits R1 headless presentation logs
///   only at commit time;
/// - `Controller`: destroys and clears `ResourcePoolManager` when set on authority, unlinks `ControllerList`, and
///   clears `NextController = None`;
/// - `GearboxMind`: re-checks live `MyRuleEngine` after `Destroyed()`; empties `RunningRules`/`RuleSetStack` (if
///   non-empty) and clears `MyRuleEngine = None` when idle (dead `TheAIFactory` lookups are an exact no-op);
/// - `WillowMind`: destroys `InteractionProxy` when set (field kept as is);
/// - `Pawn`: unlinks `PawnList` (`NextPawn` left as is).
pub(crate) fn world_drop(vm: &mut Vm, actor: ObjRef, drop: &WorldDrop) -> Result<(), VmError> {
    for &p in &drop.pc_clears {
        vm.space.write(actor, PropAddr::scalar(p), Value::Object(None))?;
    }
    if drop.detach_net_player
        && network_pc_destroy_detach_enabled(vm)
        && let Some((player_prop, Some(conn))) = opt_strict_object(&vm.space, actor, "Player")?
    {
        vm.space
            .write(actor, PropAddr::scalar(player_prop), Value::Object(None))?;
        if let Some(state) = network_pc_destroy_detach(vm) {
            state
                .try_borrow_mut()
                .map_err(|_| VmError::ServiceBorrowed(NETWORK_PC_DESTROY_KEY))?
                .record_detach(actor, conn);
        }
        vm.log.push(NETWORK_PC_DESTROY_DETACHED_LINE.to_string());
    }
    let live_notify = plan_engine_notification(vm, actor)?;
    if let Some((ec, proc_count)) = live_notify.record_effects_coordinator {
        if let Some(state) = effects_coordinator(vm) {
            state
                .try_borrow_mut()
                .map_err(|_| VmError::ServiceBorrowed(EFFECTS_COORDINATOR_SERVICE_KEY))?
                .pop_all_for_actor(actor, Some(ec), proc_count);
        }
        vm.log.push(EFFECTS_COORDINATOR_RECORDED_LINE.to_string());
    } else if live_notify.log_effects_coordinator {
        vm.log.push(EFFECTS_COORDINATOR_HEADLESS_LINE.to_string());
    }
    if let Some((gfx, pool_count)) = live_notify.record_gfx_manager {
        if let Some(stub) = gfx_manager_notifications(vm) {
            stub.try_borrow_mut()
                .map_err(|_| VmError::ServiceBorrowed(GFX_MANAGER_STUB_KEY))?
                .record_unregister(actor, gfx, pool_count);
        }
        vm.log.push(GFX_MANAGER_RECORDED_LINE.to_string());
    } else if live_notify.log_gfx_manager {
        vm.log.push(GFX_MANAGER_HEADLESS_LINE.to_string());
    }
    let Some((list, holder)) = drop.list else {
        return Ok(());
    };
    if list == WorldList::Controllers {
        if drop.authority
            && let Some(pool) = object(&vm.space, actor, "ResourcePoolManager")?
        {
            destroy(vm, pool)?;
            set_field(&mut vm.space, actor, "ResourcePoolManager", Value::Object(None))?;
        }
        unlink(&mut vm.space, holder, list, actor)?;
        set_field(&mut vm.space, actor, list.next(), Value::Object(None))?;
        if class_named_in_chain(&vm.space, vm.space.heap.get(actor)?.class, "GearboxMind")
            && let Some(teardown) = plan_rule_engine_teardown(vm, actor)?
        {
            if teardown.clear_running {
                vm.space.write(teardown.engine, PropAddr::scalar(teardown.running_prop), Value::array(Vec::new()))?;
            }
            if teardown.clear_stack {
                vm.space.write(teardown.engine, PropAddr::scalar(teardown.stack_prop), Value::array(Vec::new()))?;
            }
            vm.space.write(actor, PropAddr::scalar(teardown.mind_prop), Value::Object(None))?;
        }
        if drop.proxy
            && let Some(proxy) = object(&vm.space, actor, "InteractionProxy")?
        {
            destroy(vm, proxy)?;
        }
    } else {
        unlink(&mut vm.space, holder, list, actor)?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------------------------
// Natives
// ---------------------------------------------------------------------------------------------------------------

fn this(c: &NativeCall<'_>, native: &str) -> Result<ObjRef, VmError> {
    c.this
        .ok_or_else(|| rule_error(native, "called without an actor".to_string()))
}

fn bad(native: &str, index: usize, reason: &'static str) -> VmError {
    VmError::BadArgument {
        function: native.to_string(),
        index,
        reason,
    }
}

/// An object argument; omitted or `Value::None` is None.
pub(crate) fn arg_object(
    c: &NativeCall<'_>,
    native: &str,
    i: usize,
) -> Result<Option<ObjRef>, VmError> {
    if !c.has(i) {
        return Ok(None);
    }
    match c.arg(i)? {
        Value::Object(o) => Ok(*o),
        Value::None => Ok(None),
        _ => Err(bad(native, i, "expected an object")),
    }
}

/// A bool argument; omitted or `Value::None` is false.
pub(crate) fn arg_bool(c: &NativeCall<'_>, native: &str, i: usize) -> Result<bool, VmError> {
    if !c.has(i) {
        return Ok(false);
    }
    match c.arg(i)? {
        Value::Bool(b) => Ok(*b),
        Value::None => Ok(false),
        _ => Err(bad(native, i, "expected a bool")),
    }
}

const SPAWN: &str = "Actor.Spawn(class,object,name,vector,rotator,object,bool)";
const DESTROY: &str = "Actor.Destroy()";

/// Native iterator keys for first-hour UE3 actor walk variants (Off only; `ParityMode::Reference` leaves all of
/// these unbound). Every walk rule is **UNVERIFIED** in the running game.
pub const CHILD_ACTORS_KEY: &str = "Actor.ChildActors(class,object)";
pub const BASED_ACTORS_KEY: &str = "Actor.BasedActors(class,object)";
pub const TOUCHING_ACTORS_KEY: &str = "Actor.TouchingActors(class,object)";
pub const RADIUS_ACTORS_KEY: &str = "Actor.RadiusActors(class,object,float,vector)";
pub const COLLIDING_ACTORS_KEY: &str = "Actor.CollidingActors(class,object,float,vector,bool,class,tracehitinfo)";
pub const OVERLAPPING_ACTORS_KEY: &str = "Actor.OverlappingActors(class,object,float,vector,bool)";
pub const VISIBLE_ACTORS_KEY: &str = "Actor.VisibleActors(class,object,float,vector)";
pub const VISIBLE_COLLIDING_ACTORS_KEY: &str =
    "Actor.VisibleCollidingActors(class,object,float,vector,bool,vector,bool,class,tracehitinfo,bool)";
/// Note: `World::new` binds [`COMPONENT_LIST_KEY`] via `world::actor_take`; [`Actors::walk_components`] offers the
/// direct capped helper. `ALL_OWNED_COMPONENTS_KEY` and `TRACE_ACTORS_KEY` are bound here in `ParityMode::Off` only.
pub const COMPONENT_LIST_KEY: &str = "Actor.ComponentList(class,object)";
pub const ALL_OWNED_COMPONENTS_KEY: &str = "Actor.AllOwnedComponents(class,object)";
pub const TRACE_ACTORS_KEY: &str =
    "Actor.TraceActors(class,object,vector,vector,vector,vector,vector,tracehitinfo,int)";

fn read_opt_object_array(space: &ObjectSpace, o: ObjRef, name: &str) -> Vec<ObjRef> {
    let Ok(entry) = space.heap.get(o) else {
        return Vec::new();
    };
    let Some(prop) = space.prop(entry.class, name) else {
        return Vec::new();
    };
    let Ok(Value::Array(items)) = space.read(o, PropAddr::scalar(prop)) else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|v| match v {
            Value::Object(Some(r)) => Some(*r),
            _ => None,
        })
        .collect()
}

/// Exact segment-vs-upright-cylinder entry parameter `t` in `[0.0, 1.0]` (computed in `f64`).
/// Returns `None` on miss or non-finite inputs.
fn segment_hits_cylinder(
    start: [f32; 3],
    end: [f32; 3],
    center: [f32; 3],
    radius: f64,
    half_height: f64,
) -> Option<f64> {
    if !radius.is_finite() || radius < 0.0 || !half_height.is_finite() || half_height < 0.0 {
        return None;
    }
    let sx = f64::from(start[0]);
    let sy = f64::from(start[1]);
    let sz = f64::from(start[2]);
    let dx = f64::from(end[0]) - sx;
    let dy = f64::from(end[1]) - sy;
    let dz = f64::from(end[2]) - sz;
    let cx = f64::from(center[0]);
    let cy = f64::from(center[1]);
    let cz = f64::from(center[2]);

    let (mut t_lo, mut t_hi) = (0.0_f64, 1.0_f64);
    if dz == 0.0 {
        if (sz - cz).abs() > half_height {
            return None;
        }
    } else {
        let t0 = (cz - half_height - sz) / dz;
        let t1 = (cz + half_height - sz) / dz;
        t_lo = t_lo.max(t0.min(t1));
        t_hi = t_hi.min(t0.max(t1));
        if t_lo > t_hi {
            return None;
        }
    }

    let ox = sx - cx;
    let oy = sy - cy;
    let r_sq = radius * radius;
    let horiz_sq = |t: f64| -> f64 {
        let px = ox + t * dx;
        let py = oy + t * dy;
        px * px + py * py
    };
    if horiz_sq(t_lo) <= r_sq {
        return Some(t_lo);
    }
    let a = dx * dx + dy * dy;
    if a == 0.0 {
        return None;
    }
    let b = ox * dx + oy * dy;
    let c = ox * ox + oy * oy - r_sq;
    let disc = b * b - a * c;
    if disc < 0.0 {
        return None;
    }
    let t_enter = (-b - ow_core::num::sqrt_f64(disc)) / a;
    if t_enter >= t_lo && t_enter <= t_hi {
        Some(t_enter)
    } else {
        None
    }
}

fn class_matches(space: &ObjectSpace, o: ObjRef, base_class: Option<ClassId>) -> Result<bool, VmError> {
    let Some(base) = base_class else {
        return Ok(true);
    };
    let own = space.heap.get(o)?.class;
    Ok(space.classes.is_child_of(own, base))
}

fn interface_matches(vm: &Vm, o: ObjRef, interface_class: Option<ClassId>) -> Result<bool, VmError> {
    let Some(iface) = interface_class else {
        return Ok(true);
    };
    let own = vm.space.heap.get(o)?.class;
    if vm.space.classes.is_child_of(own, iface) {
        return Ok(true);
    }
    let code = vm.defs.code();
    if let (Some(c), Some(i)) = (code.key_of(own), code.key_of(iface))
        && matches!(code.implements_resolved_chain(c, i), Ok(true))
    {
        return Ok(true);
    }
    Ok(false)
}

fn actor_is_hidden(space: &ObjectSpace, o: ObjRef) -> Result<bool, VmError> {
    let class = space.heap.get(o)?.class;
    if space.prop(class, "bHidden").is_none() {
        return Ok(false);
    }
    flag(space, o, "bHidden")
}

fn read_vector_opt(space: &ObjectSpace, value: &Value) -> Option<[f32; 3]> {
    let Value::Struct(sv) = value else {
        return None;
    };
    let layout = space.classes.struct_layout(sv.ty)?;
    let axis = |name: &str| -> Option<f32> {
        let nid = space.names.find(name)?;
        let (idx, _) = layout.field(nid)?;
        match sv.fields.get(idx as usize)? {
            Value::Float(f) if f.is_finite() => Some(*f),
            _ => None,
        }
    };
    Some([axis("X")?, axis("Y")?, axis("Z")?])
}

fn write_vector_xyz(space: &ObjectSpace, template: &Value, xyz: [f32; 3]) -> Option<Value> {
    if !xyz.iter().all(|v| v.is_finite()) {
        return None;
    }
    let Value::Struct(sv) = template else {
        return None;
    };
    let layout = space.classes.struct_layout(sv.ty)?;
    let mut updated = (**sv).clone();
    for (name, val) in [("X", xyz[0]), ("Y", xyz[1]), ("Z", xyz[2])] {
        let nid = space.names.find(name)?;
        let (idx, _) = layout.field(nid)?;
        let slot = updated.fields.get_mut(idx as usize)?;
        *slot = Value::Float(val);
    }
    Some(Value::Struct(Rc::new(updated)))
}

fn actor_location(space: &ObjectSpace, o: ObjRef) -> Result<Option<[f32; 3]>, VmError> {
    let class = space.heap.get(o)?.class;
    if space.prop(class, "Location").is_none() {
        return Ok(None);
    }
    let v = field(space, o, "Location")?;
    Ok(read_vector_opt(space, &v))
}

fn actor_cylinder_dimensions(space: &ObjectSpace, o: ObjRef) -> (f32, f32) {
    let Ok(obj) = space.heap.get(o) else {
        return (0.0, 0.0);
    };
    let Some(cc_prop) = space.prop(obj.class, "CollisionComponent") else {
        return (0.0, 0.0);
    };
    let Ok(Value::Object(Some(comp))) = space.read(o, PropAddr::scalar(cc_prop)) else {
        return (0.0, 0.0);
    };
    let Ok(comp_obj) = space.heap.get(*comp) else {
        return (0.0, 0.0);
    };
    if comp_obj.destroyed {
        return (0.0, 0.0);
    }
    let read_dim = |name: &str| -> f32 {
        let Some(p) = space.prop(comp_obj.class, name) else {
            return 0.0;
        };
        match space.read(*comp, PropAddr::scalar(p)) {
            Ok(Value::Float(f)) if f.is_finite() && *f >= 0.0 => *f,
            _ => 0.0,
        }
    };
    (read_dim("CollisionRadius"), read_dim("CollisionHeight"))
}

fn dist_sq_f64(a: [f32; 3], b: [f32; 3]) -> f64 {
    let dx = f64::from(a[0]) - f64::from(b[0]);
    let dy = f64::from(a[1]) - f64::from(b[1]);
    let dz = f64::from(a[2]) - f64::from(b[2]);
    dx * dx + dy * dy + dz * dz
}

fn sphere_hits_actor(
    space: &ObjectSpace,
    actor: ObjRef,
    actor_loc: [f32; 3],
    origin: [f32; 3],
    radius: f32,
    use_overlap: bool,
) -> bool {
    let r = f64::from(radius);
    if !use_overlap {
        return dist_sq_f64(origin, actor_loc) <= r * r;
    }
    let (cyl_r, cyl_hh) = actor_cylinder_dimensions(space, actor);
    let dx = f64::from(actor_loc[0]) - f64::from(origin[0]);
    let dy = f64::from(actor_loc[1]) - f64::from(origin[1]);
    let dz = (f64::from(actor_loc[2]) - f64::from(origin[2])).abs();
    let eff_dz = (dz - f64::from(cyl_hh)).max(0.0);
    if eff_dz > r {
        return false;
    }
    let rem_sq = r * r - eff_dz * eff_dz;
    let horiz_sq = dx * dx + dy * dy;
    let cr = f64::from(cyl_r);
    let cr_sq = cr * cr;
    if horiz_sq <= cr_sq + rem_sq {
        return true;
    }
    let diff = horiz_sq - cr_sq - rem_sq;
    diff * diff <= 4.0 * cr_sq * rem_sq
}

fn line_of_sight_clear(
    vm: &Vm,
    origin: [f32; 3],
    target: [f32; 3],
    extent: [f32; 3],
) -> Result<bool, VmError> {
    let delta = [target[0] - origin[0], target[1] - origin[1], target[2] - origin[2]];
    if !delta.iter().all(|v| v.is_finite()) {
        return Ok(false);
    }
    if delta == [0.0, 0.0, 0.0] {
        return Ok(true);
    }
    if let Some(provider) = crate::world::physics::world_collision_provider(vm) {
        let sweep_r = extent[0].max(extent[1]).max(0.0);
        let sweep_hh = extent[2].max(0.0);
        let hit = provider.sweep_capsule(origin, delta, sweep_r, sweep_hh);
        return Ok(!hit.hit || (!hit.start_penetrating && hit.fraction >= 0.999));
    }
    if let Some(model) = crate::placement::collision_model(vm)? {
        let sweep = if extent == [0.0, 0.0, 0.0] {
            model.point_sweep(origin, target)?
        } else {
            model.box_sweep(extent, origin, target)?
        };
        return Ok(matches!(sweep, crate::placement::Sweep::Clear));
    }
    Ok(true)
}

fn world_provider_spot_search(
    space: &ObjectSpace,
    provider: &dyn crate::world::physics::WorldCollisionProvider,
    source: ObjRef,
    requested: &Value,
) -> Option<Value> {
    let base = read_vector_opt(space, requested)?;
    let (radius, half_height) = actor_cylinder_dimensions(space, source);
    if !provider.encroaches_world(base, radius, half_height) {
        return Some(requested.clone());
    }
    let lift_small = half_height.max(16.0);
    let lift_large = (half_height * 2.0).max(32.0);
    let step = radius.max(16.0);
    let offsets = [
        [0.0, 0.0, lift_small],
        [0.0, 0.0, lift_large],
        [step, 0.0, 0.0],
        [-step, 0.0, 0.0],
        [0.0, step, 0.0],
        [0.0, -step, 0.0],
    ];
    for [dx, dy, dz] in offsets {
        let cand = [base[0] + dx, base[1] + dy, base[2] + dz];
        if cand.iter().all(|v| v.is_finite()) && !provider.encroaches_world(cand, radius, half_height) {
            return write_vector_xyz(space, requested, cand);
        }
    }
    None
}

fn world_provider_encroaches_actors(
    space: &ObjectSpace,
    actors: &Actors,
    actor: ObjRef,
    loc: [f32; 3],
    radius: f32,
    half_height: f32,
) -> Result<bool, VmError> {
    let blocks = |o: ObjRef| -> Result<bool, VmError> {
        let class = space.heap.get(o)?.class;
        if space.prop(class, "bBlockActors").is_none() {
            return Ok(true);
        }
        flag(space, o, "bBlockActors")
    };
    if !blocks(actor)? {
        return Ok(false);
    }
    for &other in &actors.list {
        if other == actor || Some(other) == actors.world_info || is_destroyed(space, other)? {
            continue;
        }
        if !flag(space, other, "bCollideActors")? || !blocks(other)? {
            continue;
        }
        let Some(other_loc) = actor_location(space, other)? else {
            continue;
        };
        let (or, oh) = actor_cylinder_dimensions(space, other);
        let r_sum = f64::from(radius) + f64::from(or);
        let h_sum = f64::from(half_height) + f64::from(oh);
        if r_sum <= 0.0 || h_sum <= 0.0 {
            continue;
        }
        let dx = f64::from(loc[0]) - f64::from(other_loc[0]);
        let dy = f64::from(loc[1]) - f64::from(other_loc[1]);
        let dz = (f64::from(loc[2]) - f64::from(other_loc[2])).abs();
        if dx * dx + dy * dy < r_sum * r_sum && dz < h_sum {
            return Ok(true);
        }
    }
    Ok(false)
}

fn arg_class(c: &NativeCall<'_>, native: &str, i: usize) -> Result<Option<ClassId>, VmError> {
    if !c.has(i) {
        return Ok(None);
    }
    match c.arg(i)? {
        Value::Class(k) => Ok(*k),
        Value::Object(None) | Value::None => Ok(None),
        _ => Err(bad(native, i, "expected a class")),
    }
}

fn arg_float(c: &NativeCall<'_>, native: &str, i: usize) -> Result<f32, VmError> {
    if !c.has(i) {
        return Ok(0.0);
    }
    match c.arg(i)? {
        Value::Float(f) => Ok(*f),
        Value::None => Ok(0.0),
        _ => Err(bad(native, i, "expected a float")),
    }
}

fn arg_vector_or_actor_loc(
    c: &NativeCall<'_>,
    native: &str,
    i: usize,
    actor: ObjRef,
) -> Result<Option<[f32; 3]>, VmError> {
    if c.has(i) {
        match c.arg(i)? {
            Value::None => {}
            v @ Value::Struct(_) => return Ok(read_vector_opt(&c.vm.space, v)),
            _ => return Err(bad(native, i, "expected a vector")),
        }
    }
    actor_location(&c.vm.space, actor)
}

fn arg_vector_or_zero(c: &NativeCall<'_>, native: &str, i: usize) -> Result<Option<[f32; 3]>, VmError> {
    if !c.has(i) {
        return Ok(Some([0.0, 0.0, 0.0]));
    }
    match c.arg(i)? {
        Value::None => Ok(Some([0.0, 0.0, 0.0])),
        v @ Value::Struct(_) => Ok(read_vector_opt(&c.vm.space, v)),
        _ => Err(bad(native, i, "expected a vector")),
    }
}

fn register_iterator_keep_existing(
    vm: &mut Vm,
    key: &str,
    f: ow_vm::api::IteratorFn,
) -> Result<(), VmError> {
    match vm.register_iterator(key, f) {
        Ok(()) | Err(VmError::Registration { .. }) => Ok(()),
        Err(e) => Err(e),
    }
}

/// Registers `Actor.Spawn`, `Actor.Destroy`, and (in `ParityMode::Off` only) the first-hour UE3 actor walk
/// iterators (`ChildActors`, `BasedActors`, `TouchingActors`, `RadiusActors`, `CollidingActors`,
/// `OverlappingActors`, `VisibleActors`, `VisibleCollidingActors`).
pub(crate) fn register(vm: &mut Vm) -> Result<(), VmError> {
    vm.register_native(
        SPAWN,
        Rc::new(|c: &mut NativeCall<'_>| {
            let spawner = this(c, SPAWN)?;
            let class = if c.has(0) {
                match c.arg(0)? {
                    Value::Class(k) => *k,
                    Value::None => None,
                    _ => return Err(bad(SPAWN, 0, "expected a class")),
                }
            } else {
                None
            };
            let mut req = SpawnRequest::new(class)
                .with_owner(arg_object(c, SPAWN, 1)?)
                .with_template(arg_object(c, SPAWN, 5)?)
                .with_no_collision_fail(arg_bool(c, SPAWN, 6)?);
            if c.has(3) {
                req = req.with_location(c.arg(3)?.clone());
            }
            if c.has(4) {
                req = req.with_rotation(c.arg(4)?.clone());
            }
            Ok(Value::Object(spawn(c.vm, spawner, &req)?))
        }),
    )?;
    vm.register_native(
        DESTROY,
        Rc::new(|c: &mut NativeCall<'_>| {
            let actor = this(c, DESTROY)?;
            Ok(Value::Bool(destroy(c.vm, actor)?))
        }),
    )?;
    if vm.parity == ParityMode::Off {
        register_iterator_keep_existing(
            vm,
            CHILD_ACTORS_KEY,
            Rc::new(|c: &mut NativeCall<'_>| {
                let me = this(c, CHILD_ACTORS_KEY)?;
                let base = arg_class(c, CHILD_ACTORS_KEY, 0)?;
                let actors = actors_of(c.vm)?;
                let found = actors
                    .try_borrow()
                    .map_err(borrow_err)?
                    .walk_children(&c.vm.space, me, base)?;
                Ok(ow_vm::api::IteratorResult::new(
                    1,
                    found.into_iter().map(|o| Value::Object(Some(o))).collect(),
                ))
            }),
        )?;
        register_iterator_keep_existing(
            vm,
            BASED_ACTORS_KEY,
            Rc::new(|c: &mut NativeCall<'_>| {
                let me = this(c, BASED_ACTORS_KEY)?;
                let base = arg_class(c, BASED_ACTORS_KEY, 0)?;
                let actors = actors_of(c.vm)?;
                let found = actors
                    .try_borrow()
                    .map_err(borrow_err)?
                    .walk_based(&c.vm.space, me, base)?;
                Ok(ow_vm::api::IteratorResult::new(
                    1,
                    found.into_iter().map(|o| Value::Object(Some(o))).collect(),
                ))
            }),
        )?;
        register_iterator_keep_existing(
            vm,
            TOUCHING_ACTORS_KEY,
            Rc::new(|c: &mut NativeCall<'_>| {
                let me = this(c, TOUCHING_ACTORS_KEY)?;
                let base = arg_class(c, TOUCHING_ACTORS_KEY, 0)?;
                let actors = actors_of(c.vm)?;
                let found = actors
                    .try_borrow()
                    .map_err(borrow_err)?
                    .walk_touching(&c.vm.space, me, base)?;
                Ok(ow_vm::api::IteratorResult::new(
                    1,
                    found.into_iter().map(|o| Value::Object(Some(o))).collect(),
                ))
            }),
        )?;
        register_iterator_keep_existing(
            vm,
            RADIUS_ACTORS_KEY,
            Rc::new(|c: &mut NativeCall<'_>| {
                let me = this(c, RADIUS_ACTORS_KEY)?;
                let base = arg_class(c, RADIUS_ACTORS_KEY, 0)?;
                let radius = arg_float(c, RADIUS_ACTORS_KEY, 2)?;
                let Some(origin) = arg_vector_or_actor_loc(c, RADIUS_ACTORS_KEY, 3, me)? else {
                    return Ok(ow_vm::api::IteratorResult::new(1, Vec::new()));
                };
                let actors = actors_of(c.vm)?;
                let found = actors
                    .try_borrow()
                    .map_err(borrow_err)?
                    .walk_radius(&c.vm.space, origin, radius, base)?;
                Ok(ow_vm::api::IteratorResult::new(
                    1,
                    found.into_iter().map(|o| Value::Object(Some(o))).collect(),
                ))
            }),
        )?;
        register_iterator_keep_existing(
            vm,
            COLLIDING_ACTORS_KEY,
            Rc::new(|c: &mut NativeCall<'_>| {
                let me = this(c, COLLIDING_ACTORS_KEY)?;
                let base = arg_class(c, COLLIDING_ACTORS_KEY, 0)?;
                let radius = arg_float(c, COLLIDING_ACTORS_KEY, 2)?;
                let Some(origin) = arg_vector_or_actor_loc(c, COLLIDING_ACTORS_KEY, 3, me)? else {
                    return Ok(ow_vm::api::IteratorResult::new(1, Vec::new()));
                };
                let use_overlap = arg_bool(c, COLLIDING_ACTORS_KEY, 4)?;
                let iface = arg_class(c, COLLIDING_ACTORS_KEY, 5)?;
                let actors = actors_of(c.vm)?;
                let found = actors
                    .try_borrow()
                    .map_err(borrow_err)?
                    .walk_colliding(c.vm, origin, radius, use_overlap, base, iface)?;
                Ok(ow_vm::api::IteratorResult::new(
                    1,
                    found.into_iter().map(|o| Value::Object(Some(o))).collect(),
                ))
            }),
        )?;
        register_iterator_keep_existing(
            vm,
            OVERLAPPING_ACTORS_KEY,
            Rc::new(|c: &mut NativeCall<'_>| {
                let me = this(c, OVERLAPPING_ACTORS_KEY)?;
                let base = arg_class(c, OVERLAPPING_ACTORS_KEY, 0)?;
                let radius = arg_float(c, OVERLAPPING_ACTORS_KEY, 2)?;
                let Some(origin) = arg_vector_or_actor_loc(c, OVERLAPPING_ACTORS_KEY, 3, me)? else {
                    return Ok(ow_vm::api::IteratorResult::new(1, Vec::new()));
                };
                let ignore_hidden = arg_bool(c, OVERLAPPING_ACTORS_KEY, 4)?;
                let actors = actors_of(c.vm)?;
                let found = actors
                    .try_borrow()
                    .map_err(borrow_err)?
                    .walk_overlapping(&c.vm.space, origin, radius, ignore_hidden, base)?;
                Ok(ow_vm::api::IteratorResult::new(
                    1,
                    found.into_iter().map(|o| Value::Object(Some(o))).collect(),
                ))
            }),
        )?;
        register_iterator_keep_existing(
            vm,
            VISIBLE_ACTORS_KEY,
            Rc::new(|c: &mut NativeCall<'_>| {
                let me = this(c, VISIBLE_ACTORS_KEY)?;
                let base = arg_class(c, VISIBLE_ACTORS_KEY, 0)?;
                let radius = arg_float(c, VISIBLE_ACTORS_KEY, 2)?;
                let Some(origin) = arg_vector_or_actor_loc(c, VISIBLE_ACTORS_KEY, 3, me)? else {
                    return Ok(ow_vm::api::IteratorResult::new(1, Vec::new()));
                };
                let actors = actors_of(c.vm)?;
                let found = actors
                    .try_borrow()
                    .map_err(borrow_err)?
                    .walk_visible(c.vm, origin, radius, base)?;
                Ok(ow_vm::api::IteratorResult::new(
                    1,
                    found.into_iter().map(|o| Value::Object(Some(o))).collect(),
                ))
            }),
        )?;
        register_iterator_keep_existing(
            vm,
            VISIBLE_COLLIDING_ACTORS_KEY,
            Rc::new(|c: &mut NativeCall<'_>| {
                let me = this(c, VISIBLE_COLLIDING_ACTORS_KEY)?;
                let base = arg_class(c, VISIBLE_COLLIDING_ACTORS_KEY, 0)?;
                let radius = arg_float(c, VISIBLE_COLLIDING_ACTORS_KEY, 2)?;
                let Some(origin) = arg_vector_or_actor_loc(c, VISIBLE_COLLIDING_ACTORS_KEY, 3, me)? else {
                    return Ok(ow_vm::api::IteratorResult::new(1, Vec::new()));
                };
                let ignore_hidden = arg_bool(c, VISIBLE_COLLIDING_ACTORS_KEY, 4)?;
                let Some(extent) = arg_vector_or_zero(c, VISIBLE_COLLIDING_ACTORS_KEY, 5)? else {
                    return Ok(ow_vm::api::IteratorResult::new(1, Vec::new()));
                };
                let iface = arg_class(c, VISIBLE_COLLIDING_ACTORS_KEY, 7)?;
                let skip_trace_test = arg_bool(c, VISIBLE_COLLIDING_ACTORS_KEY, 9)?;
                let actors = actors_of(c.vm)?;
                let found = actors
                    .try_borrow()
                    .map_err(borrow_err)?
                    .walk_visible_colliding(c.vm, origin, radius, ignore_hidden, extent, skip_trace_test, base, iface)?;
                Ok(ow_vm::api::IteratorResult::new(
                    1,
                    found.into_iter().map(|o| Value::Object(Some(o))).collect(),
                ))
            }),
        )?;
        register_iterator_keep_existing(
            vm,
            ALL_OWNED_COMPONENTS_KEY,
            Rc::new(|c: &mut NativeCall<'_>| {
                let me = this(c, ALL_OWNED_COMPONENTS_KEY)?;
                let base = arg_class(c, ALL_OWNED_COMPONENTS_KEY, 0)?;
                let actors = actors_of(c.vm)?;
                let found = actors
                    .try_borrow()
                    .map_err(borrow_err)?
                    .walk_all_owned_components(&c.vm.space, me, base)?;
                Ok(ow_vm::api::IteratorResult::new(
                    1,
                    found.into_iter().map(|o| Value::Object(Some(o))).collect(),
                ))
            }),
        )?;
        register_iterator_keep_existing(
            vm,
            TRACE_ACTORS_KEY,
            Rc::new(|c: &mut NativeCall<'_>| {
                let me = this(c, TRACE_ACTORS_KEY)?;
                let base = arg_class(c, TRACE_ACTORS_KEY, 0)?;
                if !c.has(4) {
                    return Ok(ow_vm::api::IteratorResult::new(1, Vec::new()));
                }
                let Some(end) = (match c.arg(4)? {
                    Value::None => None,
                    v @ Value::Struct(_) => read_vector_opt(&c.vm.space, v),
                    _ => return Err(bad(TRACE_ACTORS_KEY, 4, "expected a vector")),
                }) else {
                    return Ok(ow_vm::api::IteratorResult::new(1, Vec::new()));
                };
                let Some(start) = arg_vector_or_actor_loc(c, TRACE_ACTORS_KEY, 5, me)? else {
                    return Ok(ow_vm::api::IteratorResult::new(1, Vec::new()));
                };
                let Some(extent) = arg_vector_or_zero(c, TRACE_ACTORS_KEY, 6)? else {
                    return Ok(ow_vm::api::IteratorResult::new(1, Vec::new()));
                };
                let actors = actors_of(c.vm)?;
                let found = actors
                    .try_borrow()
                    .map_err(borrow_err)?
                    .walk_trace(c.vm, start, end, extent, base)?;
                Ok(ow_vm::api::IteratorResult::new(
                    1,
                    found.into_iter().map(|o| Value::Object(Some(o))).collect(),
                ))
            }),
        )?;
    }
    // The kill's earliest certain point (review r1 of #481, item 1); a package set without the script binds nothing.
    for path in DYING_BEGIN_STATE {
        let script = vm.find_function(path).ok().and_then(|f| vm.function(f)).is_some_and(|d| !d.is_native());
        if script {
            vm.wrap_script(path, Rc::new(dying_begin_state))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod destroy_notification_tests;
