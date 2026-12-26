//! Owner: lane FIX-KERNEL-NATIVES. The behavior kernel's script-facing natives (`GearboxFramework.BehaviorKernel.*`
//! and `WillowPawn.GetBehaviorConsumerHandle`), bound by one pack, with the shared state the crates above use instead
//! of binding these natives themselves. AI-assisted (Claude Code). Decision 2026-11-16-50.
//!
//! **One owner.** [`Pack`] is the only binder of the keys below. `ow-mission` and `ow-combat` (and `ow-skills`, once
//! W6-SKILLS lands) register it from their own registration and never bind these keys: registering the pack again is
//! a no-op, and a key another pack already bound is refused (`duplicate native registration`), so no registration
//! order decides behaviour. A key whose function the package set does not declare is skipped and bound by a later
//! registration once it is declared.
//!
//! **The output-link collector** ([`collect`]). `ActivateBehaviorOutputLink(KernelInfo, OutputLinkId)` appends the
//! id to the innermost running script behavior's list, in call order, duplicates kept; with no behavior running it
//! keeps nothing (NATIVE_MISSION_DISPATCH.md A2, the C++ `mission_script.cpp` and `combat_death.cpp`). A crate that
//! runs a behavior's `ApplyBehaviorToContext` wraps the run in [`collect`] and gets the ids back.
//!
//! **The consumer table.** Every consumer handle's `PID` has at most one owner ([`Owner`]): a crate that hands out
//! handles claims each one ([`claim`], [`allocate`]); the kernel owns the handles it gives out itself
//! (`RegisterBehaviorConsumer`, Off only). The natives that take a consumer handle ([`ROUTED`]) go to the owner of
//! its `PID`:
//! - a crate's handle runs that crate's body for the native ([`route`]); a crate that gave no body for it gets the
//!   VM's unbound-native behaviour (the stub policy: the `UNIMPLEMENTED <key>` line and the zero value, or
//!   `UnboundNative`). On a VM holding that crate alone this is what the call got before the pack existed (the
//!   crate did not bind the native); where another crate bound it, the call used to reach that crate's body;
//! - a kernel handle runs the kernel's own rule, below;
//! - a handle nobody owns (-1, the invalid handle, among them):
//!   - **Off**: a consumer with no process: false, and nothing fires or changes (NATIVE_BEHAVIOR_CONTEXT.md, "kernel
//!     entry points given -1"; NATIVE_BEHAVIOR_POPULATION.md section C, "only continues if [the process] exists");
//!   - **Reference**: what the C++ does, which is the body of the one crate that binds the native in the C++
//!     ([`fallback`]: `ow-mission` for `IsBehaviorSequenceEnabled` and `ActivateBehaviorEventFromScript`, `ow-combat`
//!     for `BroadcastBehaviorEventFromScript`, whose C++ body logs for every `PID`), else the stub policy (the C++
//!     binds nothing there). Two crates' fallbacks for one native have no C++ counterpart: `NotYet { NotPorted }`.
//!
//! **`WillowPawn.GetBehaviorConsumerHandle`.** Off: the record's plain read of the object's `ConsumerHandle`, for
//! every object. Reference: routed like the others, by the `PID` in the object's own `ConsumerHandle` (the C++ mission
//! bridge reads the director's and stubs every other pawn; the C++ combat pack reads every pawn's).
//!
//! | Native | Rule | Modes | Status |
//! |---|---|---|---|
//! | `ActivateBehaviorOutputLink` | the collector | both | UNVERIFIED (NATIVE_MISSION_DISPATCH.md A2) |
//! | `WillowPawn.GetBehaviorConsumerHandle` | Off: a plain read of the object's `ConsumerHandle`; Reference: routed | both | UNVERIFIED (NATIVE_BEHAVIOR_CONTEXT.md) |
//! | `IsBehaviorSequenceEnabled` | routed; kernel: the registered provider's enabled bit, else false | both | UNVERIFIED (NATIVE_MARCUS_USE_CHAIN.md) |
//! | `ActivateBehaviorEventFromScript` | Off: a None provider fires nothing; routed; kernel: fired on the registered provider, an omitted filter -1; Off: `Parameters` is the event's typed payload, object bindings only, after a write-free preflight (NATIVE_ACTIVATE_BEHAVIOR_EVENT_PARAMETERS.md) | both | UNVERIFIED (NATIVE_MARCUS_USE_CHAIN.md) |
//! | `BroadcastBehaviorEventFromScript` | routed; kernel: fired on every provider of the consumer, in registration order | both | UNVERIFIED (COMBAT_DEATH.md) |
//! | `RegisterBehaviorConsumer` | None: handle -1; else a new process at the lowest free non-negative `PID` | Off | UNVERIFIED; the allocator is not read |
//! | `IntializeBehaviorProviderForConsumer` | routed; kernel: decode, pass 1, refuse pass 2 | Off | UNVERIFIED (NATIVE_BEHAVIOR_POPULATION.md section C) |
//! | `ChangeBehaviorSequenceActivationStatus` | routed; kernel: Enable / Disable / Toggle through the provider | Off | UNVERIFIED (section C) |
//! | `BeginNondeterministicProviderRegistration` | nothing a script sees; the handle is not written | Off | UNVERIFIED (NATIVE_BEHAVIOR_PROVIDERS.md 2, 4) |
//! | `WillowWeapon.OnCreate` | the weapon's own `ConsumerHandle`; kernel: `OnCreate` fired on every provider (the broadcast's shared step); a crate: its route body or the stub; unowned or released: nothing; a `Providers` array `NotRead` | Off | UNVERIFIED (NATIVE_WEAPON_ON_CREATE.md) |
//! | `WillowPawn.InitializeBehaviorProviders` | `PID` -1 only: register the pawn, then its body class's provider definitions (six sources, in order) by the `IntializeBehaviorProviderForConsumer` rule; a write-free preflight first (module `pawn_providers`) | Off | UNVERIFIED (NATIVE_INITIALIZE_BEHAVIOR_PROVIDERS.md section 2) |
//! | `ForceUnregisterBehaviorConsumer` | kernel: the process goes (its providers, so their threads and pending work, with it) and its `PID` is kept out of the allocator; a crate's handle `NotYet`; the handle always comes back -1 | Off | UNVERIFIED (NATIVE_BEHAVIOR_PROVIDERS.md 3, 4) |
//!
//! **Reference mode** binds only what the C++ reference binds (the first five rows); the last six stay unbound
//! there, as in the C++, so the VM's stub policy answers them. The other kernel natives (`Publish*OutputVariable`,
//! `ProcessReplicated*`, ...) are bound in neither mode: their rules are not read, so the stub policy answers them
//! (decision 2026-11-16-50 lists them).
//!
//! **What is fitted, not read.** The `PID` the kernel gives out: the record reads "a non-negative slot index of the
//! process table" and "probably 0" for the first; the lowest free index from 0 is this pack's choice, UNVERIFIED (an
//! analyst question). A consumer registered twice, a provider registered twice on one consumer, a None provider and
//! a provider with a `CustomEnableCondition` (pass 2 links the condition, which the condition's owner does) are
//! `NotYet`, never guessed.
//!
//! **Kernel providers.** A provider the kernel registers keeps its consumer ([`Provider::consumer`]) and runs its
//! behaviors through the VM's handler registry. [`with_provider`] lends one out (for its owner to read its errors or
//! set handlers). A native that reaches a provider that is lent out (a behavior of it is running) is `NotYet`: the
//! re-entrant call is not modelled.

use std::cell::RefCell;
use std::rc::Rc;

use ow_core::{DetMap, DetSet, NotYet, ParityMode};
use ow_object::ids::{ObjRef, PropAddr};
use ow_object::layout::PropKind;
use ow_object::value::Value;
use ow_vm::api::{NativeCall, NativeFn, NativePack, Vm};
use ow_vm::error::VmError;

use crate::kernel::{PayloadElement, Provider};
use crate::provider::{self, BehaviorError, stock_path};

mod pass2;
mod pawn_providers;
#[cfg(test)]
mod tests;

pub use pass2::{
    BASE_CONDITION_CLASS, CONDITION_CLASS, CONDITION_NOT_LOADED, HeadlessWaypointStandIn,
    MISSION_NOT_LOADED, MULTI_CONDITION_CLASS, NO_ANSWERS, NO_ANSWERS_LAYER, OBJECTIVE_NOT_LOADED,
    RECORD_PASS2, RECORD_PASS2_870, TRACKER_NOT_LOADED, WAYPOINT, WAYPOINT_LAYER,
    WAYPOINT_STAND_IN_LINE, WAYPOINT_STAND_IN_SETUP, WORLD_NOT_LOADED,
    enable_headless_waypoint_stand_in, other_condition, reevaluate_conditions,
};

pub use pawn_providers::{
    AI_INITIALIZE_BEHAVIOR_PROVIDERS, INITIALIZE_BEHAVIOR_PROVIDERS,
    NOT_LOADED as PROVIDERS_NOT_LOADED, PROCESS_REPLICATED_STATE,
    RECEIVER_NOT_LOADED as PROVIDERS_RECEIVER_NOT_LOADED, RECORD_PAWN_PROVIDERS,
    RECORD_PAWN_PROVIDERS_870,
};

/// The decision that records this pack.
pub const RECORD: &str =
    "docs/decisions/2026-11/2026-11-16-50-rust-behavior-kernel-natives-one-pack-the-shared-collector.md";
/// The records of the rules.
pub const RECORD_OUTPUT_LINK: &str = "docs/verification/NATIVE_MISSION_DISPATCH.md (A2)";
pub const RECORD_HANDLE: &str = "docs/verification/NATIVE_BEHAVIOR_CONTEXT.md (GetBehaviorConsumerHandle)";
pub const RECORD_USE_CHAIN: &str = "docs/verification/NATIVE_MARCUS_USE_CHAIN.md";
pub const RECORD_SECTION_C: &str = "docs/verification/NATIVE_BEHAVIOR_POPULATION.md (section C)";

pub const OUTPUT_LINK: &str = "GearboxFramework.BehaviorKernel.ActivateBehaviorOutputLink";
pub const CONSUMER_HANDLE: &str = "WillowGame.WillowPawn.GetBehaviorConsumerHandle";
pub const IS_SEQUENCE_ENABLED: &str = "GearboxFramework.BehaviorKernel.IsBehaviorSequenceEnabled";
pub const EVENT_FROM_SCRIPT: &str = "GearboxFramework.BehaviorKernel.ActivateBehaviorEventFromScript";
pub const BROADCAST_FROM_SCRIPT: &str =
    "GearboxFramework.BehaviorKernel.BroadcastBehaviorEventFromScript";
pub const REGISTER_CONSUMER: &str = "GearboxFramework.BehaviorKernel.RegisterBehaviorConsumer";
pub const INITIALIZE_PROVIDER: &str =
    "GearboxFramework.BehaviorKernel.IntializeBehaviorProviderForConsumer";
pub const CHANGE_SEQUENCE: &str =
    "GearboxFramework.BehaviorKernel.ChangeBehaviorSequenceActivationStatus";
pub const BEGIN_NONDETERMINISTIC: &str =
    "GearboxFramework.BehaviorKernel.BeginNondeterministicProviderRegistration";
pub const FORCE_UNREGISTER: &str = "GearboxFramework.BehaviorKernel.ForceUnregisterBehaviorConsumer";
pub const RECORD_PROVIDERS: &str = "docs/verification/NATIVE_BEHAVIOR_PROVIDERS.md";
/// Record of `BehaviorKernel` allocators, `PID` reuse, `ProcessDeathList` drain, and unregister sweep (#833 §4).
pub const RECORD_ALLOCATORS: &str = "docs/verification/NATIVE_DIALOG_TEMPLATE_AND_LOOT_GAMESTAGE.md (section 4)";
/// `WillowWeapon.OnCreate` (lane IMPL-WEAPON-ONCREATE, NATIVE_WEAPON_ON_CREATE.md section 4).
pub const ON_CREATE: &str = "WillowGame.WillowWeapon.OnCreate";
pub const RECORD_ON_CREATE: &str = "docs/verification/NATIVE_WEAPON_ON_CREATE.md";
/// `OnCreate` given a `Providers` array.
pub const ON_CREATE_PROVIDERS: &str =
    "WillowWeapon.OnCreate with a Providers argument (how a non-variable argument is passed is not read)";

/// The natives that take a consumer handle first and go to its owner (module documentation).
pub const ROUTED: [&str; 5] = [
    IS_SEQUENCE_ENABLED,
    EVENT_FROM_SCRIPT,
    BROADCAST_FROM_SCRIPT,
    INITIALIZE_PROVIDER,
    CHANGE_SEQUENCE,
];

/// The natives a crate may give a body for ([`route`], [`fallback`]).
pub const ROUTABLE: [&str; 7] = [
    IS_SEQUENCE_ENABLED,
    EVENT_FROM_SCRIPT,
    BROADCAST_FROM_SCRIPT,
    INITIALIZE_PROVIDER,
    CHANGE_SEQUENCE,
    CONSUMER_HANDLE,
    ON_CREATE,
];

/// The invalid consumer handle's `PID` (NATIVE_BEHAVIOR_CONTEXT.md: the constructor's value, all bits set).
pub const INVALID_PID: i32 = -1;

/// Who answers the natives for one consumer handle.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Owner {
    /// A process the kernel made (`RegisterBehaviorConsumer`).
    Kernel,
    /// A crate that hands out its own handles (`"ow-mission"`, `"ow-combat"`).
    Crate(&'static str),
    /// A kernel process that `ForceUnregisterBehaviorConsumer` released and queued onto `ProcessDeathList`. No
    /// consumer answers for it (a handle nobody owns), and its `PID` is NOT reused in the same tick; the next
    /// [`tick`] drains `ProcessDeathList` onto the LIFO `free_pids` stack for reuse (#833 §4.2).
    Released,
}

/// Sequence-owner cleanup notification callback invoked with `(vm, pid, provider_def, sequence_name)` when a
/// provider is removed via `ProviderRemovalList` or `ForceUnregisterBehaviorConsumer` (#833 §4.3 step 2; UNVERIFIED).
pub type SequenceCleanupCallback = Rc<dyn Fn(&mut Vm, i32, ObjRef, &str) -> Result<(), VmError>>;

/// One initialized provider binding on a kernel [`Process`]: its unique binding id, stock path, provider definition
/// identity, shared slot index in `Kernel.providers_table`, sequence names (for cleanup notifications), per-sequence
/// enabled flags & replication bit indices (`0..31` deterministic, `32` non-replicated, #870 §4.3), top-level
/// `CustomEnableCondition` per sequence, queued re-entrant enable/disable updates while lent out (#870 §2.6), and
/// [`Provider`] instance (`None` while lent out).
pub(super) struct ProviderBinding {
    pub(super) binding_id: u64,
    pub(super) path: String,
    pub(super) definition: ObjRef,
    pub(super) provider_index: usize,
    pub(super) sequence_names: Vec<String>,
    pub(super) seq_enabled: Vec<bool>,
    pub(super) seq_rep_bits: Vec<u8>,
    pub(super) seq_conditions: Vec<Option<ObjRef>>,
    pub(super) pending_seq_updates: Vec<(usize, bool)>,
    pub(super) provider: Option<Provider>,
}

/// Shared provider table slot (`Providers` + `ProvidersIndexFreeList`, #833 §4.3), keyed by `ProviderDef` identity.
struct ProviderSlot {
    path: String,
    definition: ObjRef,
    ref_count: u32,
}

/// A consumer the kernel registered: its object, its providers in registration order, its owned object-variable
/// slots `(slot, optional provider_index)`, its dynamic behavior runtime objects `(obj, optional provider_index)`,
/// replication slot tracking (`nondeterministic`, `next_rep_bit`, `suspended`, #870 §4.3), and pending deferred
/// provider registrations (#870 §4.2).
pub(super) struct Process {
    pub(super) consumer: ObjRef,
    pub(super) providers: Vec<ProviderBinding>,
    pub(super) object_var_slots: Vec<(usize, Option<usize>)>,
    pub(super) dynamic_behaviors: Vec<(ObjRef, Option<usize>)>,
    pub(super) nondeterministic: bool,
    pub(super) next_rep_bit: u8,
    pub(super) suspended: bool,
    pub(super) deferred_registrations: Vec<ObjRef>,
}

/// The pack's VM service (module documentation).
pub struct Kernel {
    /// The keys this pack bound.
    bound: DetSet<String>,
    /// One list per running script behavior, innermost last.
    frames: Vec<Vec<i32>>,
    owners: DetMap<i32, Owner>,
    /// (owner crate, native path) -> the owner's body.
    routes: DetMap<(&'static str, &'static str), NativeFn>,
    /// native path -> the crates' Reference bodies for a handle nobody owns, by owner.
    fallbacks: DetMap<&'static str, DetMap<&'static str, NativeFn>>,
    pub(super) processes: DetMap<i32, Process>,
    /// High-water mark for `RegisterBehaviorConsumer` when `free_pids` is empty (#833 §4.2).
    next_pid: i32,
    /// Monotonic id assigned to each [`ProviderBinding`] so pass-1 rollback and `lend` never confuse bindings.
    next_binding_id: u64,
    /// Intrusive LIFO free list (`FirstFreeIndex`) populated when [`tick`] drains `process_death_list` (#833 §4.2).
    free_pids: Vec<i32>,
    /// FIFO queue of unregistered kernel `PID`s awaiting the next [`tick`] drain (#833 §4.2).
    process_death_list: Vec<i32>,
    /// Debug watch `PID` (`bwatch` / `bunwatch`, `-1` when none; cleared on unregister of that `PID`, #833 §4.2).
    watched_pid: i32,
    /// Queued `(PID, provider_index)` provider removals drained before `process_death_list` on [`tick`] (#833 §4.2).
    provider_removal_list: Vec<(i32, usize)>,
    /// Shared `(ProviderDef, RefCount)` table (`Providers`, #833 §4.3), keyed by `ProviderDef` identity.
    providers_table: Vec<Option<ProviderSlot>>,
    /// Free indices in `providers_table` (`ProvidersIndexFreeList`, #833 §4.3).
    providers_free_list: Vec<usize>,
    /// Consumer-owned object-typed variable slots (`ObjectVariables`, #833 §4.3): `None` = free slot, `Some(val)` =
    /// occupied slot holding `val`.
    object_variables: Vec<Option<Option<ObjRef>>>,
    /// Free indices in `object_variables` (`ObjectVariablesIndexFreeList`, #833 §4.3).
    object_variables_free_list: Vec<usize>,
    /// Sequence-owner cleanup callbacks keyed by `ProviderDef` identity (#833 §4.3 step 2).
    sequence_owner_cleanups: DetMap<ObjRef, SequenceCleanupCallback>,
    /// Pass 2's links (lane IMPL-BEHAVIOR-KERNEL-PASS2): per `CustomEnableCondition` object, the state records linked
    /// to it, in link order. Native state, shared by every consumer of the condition's definition; one kernel per
    /// world plays the instance tag's part (NATIVE_BEHAVIOR_KERNEL_PASS2.md section 4, commit step A).
    condition_links: DetMap<ObjRef, Vec<pass2::Record>>,
}

impl Default for Kernel {
    fn default() -> Self {
        Kernel {
            bound: DetSet::new(),
            frames: Vec::new(),
            owners: DetMap::new(),
            routes: DetMap::new(),
            fallbacks: DetMap::new(),
            processes: DetMap::new(),
            next_pid: 0,
            next_binding_id: 1,
            free_pids: Vec::new(),
            process_death_list: Vec::new(),
            watched_pid: INVALID_PID,
            provider_removal_list: Vec::new(),
            providers_table: Vec::new(),
            providers_free_list: Vec::new(),
            object_variables: Vec::new(),
            object_variables_free_list: Vec::new(),
            sequence_owner_cleanups: DetMap::new(),
            condition_links: DetMap::new(),
        }
    }
}

impl std::fmt::Debug for Kernel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Kernel")
            .field("bound", &self.bound)
            .field("frames", &self.frames)
            .field("owners", &self.owners)
            .field("routes", &self.routes.keys().collect::<Vec<_>>())
            .field(
                "fallbacks",
                &self
                    .fallbacks
                    .iter()
                    .map(|(n, o)| (*n, o.keys().collect::<Vec<_>>()))
                    .collect::<Vec<_>>(),
            )
            .field("processes", &self.processes.keys().collect::<Vec<_>>())
            .finish()
    }
}

/// Binds the kernel natives (module documentation). Registering it again binds only keys declared since.
#[derive(Debug, Clone, Copy, Default)]
pub struct Pack;

impl NativePack for Pack {
    fn register(&self, vm: &mut Vm) -> Result<(), VmError> {
        if vm.service::<Kernel>().is_none() {
            vm.add_service(Kernel::default())?;
        }
        bind(vm, OUTPUT_LINK, Rc::new(output_link))?;
        let handle: NativeFn = match vm.parity {
            ParityMode::Off => Rc::new(consumer_handle),
            ParityMode::Reference => Rc::new(consumer_handle_reference),
        };
        bind(vm, CONSUMER_HANDLE, handle)?;
        for path in [IS_SEQUENCE_ENABLED, EVENT_FROM_SCRIPT, BROADCAST_FROM_SCRIPT] {
            bind(vm, path, routed(path))?;
        }
        if vm.parity == ParityMode::Off {
            bind(vm, REGISTER_CONSUMER, Rc::new(register_consumer))?;
            for path in [INITIALIZE_PROVIDER, CHANGE_SEQUENCE] {
                bind(vm, path, routed(path))?;
            }
            bind(vm, BEGIN_NONDETERMINISTIC, Rc::new(begin_nondeterministic))?;
            bind(vm, FORCE_UNREGISTER, Rc::new(force_unregister))?;
            // WillowWeapon.OnCreate (NATIVE_WEAPON_ON_CREATE.md; lane IMPL-WEAPON-ONCREATE).
            bind(vm, ON_CREATE, Rc::new(on_create))?;
            // WillowPawn / WillowAIPawn.InitializeBehaviorProviders and ProcessReplicatedBehaviorConsumerState
            // (NATIVE_INITIALIZE_BEHAVIOR_PROVIDERS.md; NATIVE_BEHAVIOR_KERNEL_PASS2_AND_INSTANCEDATA.md §4).
            bind(vm, INITIALIZE_BEHAVIOR_PROVIDERS, Rc::new(pawn_providers::native))?;
            bind(vm, AI_INITIALIZE_BEHAVIOR_PROVIDERS, Rc::new(pawn_providers::native))?;
            bind(vm, PROCESS_REPLICATED_STATE, Rc::new(pawn_providers::process_replicated_native))?;
            // Running behavior lists outside the kernel (NATIVE_RUN_BEHAVIORS.md; decision 2026-11-19-54).
            super::run::register(vm)?;
            // The behavior-variable setters (NATIVE_SET_BEHAVIOR_VARIABLE.md; decision 2026-11-19-159).
            super::variables::register(vm)?;
            // Wire kernel tick into World::tick (and combat Run::tick) in Off so ProcessDeathList drain,
            // ProviderRemovalList drain, and delayed behavior threads run automatically on world advancement.
            ow_world::world::add_tick_hook(
                vm,
                "ow_behavior::kernel::natives::tick",
                Rc::new(|vm, dt| tick(vm, f64::from(dt))),
            )?;
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------------------------------------------
// The API of the crates above
// ---------------------------------------------------------------------------------------------------------------

/// Runs `run` as one script behavior and returns its result with the output links its script selected
/// (`ActivateBehaviorOutputLink`, in call order, duplicates kept). Runs nest: an inner behavior's links are its own.
/// `NotYet { LayerAbsent }` without [`Pack`].
pub fn collect<T>(vm: &mut Vm, run: impl FnOnce(&mut Vm) -> T) -> Result<(T, Vec<i32>), VmError> {
    struct FrameGuard {
        k: Rc<RefCell<Kernel>>,
        depth: usize,
        disarmed: bool,
    }
    impl Drop for FrameGuard {
        fn drop(&mut self) {
            if !self.disarmed
                && let Ok(mut state) = self.k.try_borrow_mut()
            {
                state.frames.truncate(self.depth);
            }
        }
    }
    let k = kernel(vm)?;
    let depth = {
        let mut state = borrow(&k)?;
        let d = state.frames.len();
        state.frames.push(Vec::new());
        d
    };
    let mut guard = FrameGuard {
        k: Rc::clone(&k),
        depth,
        disarmed: false,
    };
    let value = run(vm);
    guard.disarmed = true;
    let ids = borrow(&k)?.frames.pop().unwrap_or_default();
    Ok((value, ids))
}

/// Gives `owner`'s body for the routed native `native` ([`ROUTABLE`]), run for the handles `owner` holds. Registers
/// [`Pack`] first. A second body for the same owner and native is refused.
pub fn route(vm: &mut Vm, owner: &'static str, native: &'static str, body: NativeFn) -> Result<(), VmError> {
    routable(native)?;
    Pack.register(vm)?;
    let k = kernel(vm)?;
    let mut k = borrow(&k)?;
    if k.routes.contains_key(&(owner, native)) {
        return Err(VmError::Registration {
            key: native.to_string(),
            reason: "this owner already routes this kernel native",
        });
    }
    k.routes.insert((owner, native), body);
    Ok(())
}

/// Gives `owner`'s Reference body for `native` ([`ROUTABLE`]) on a handle nobody owns: the crate binds this native in
/// the C++ reference (module documentation). Off never runs it. Registers [`Pack`] first. A second fallback of the same
/// owner for one native is refused.
pub fn fallback(
    vm: &mut Vm,
    owner: &'static str,
    native: &'static str,
    body: NativeFn,
) -> Result<(), VmError> {
    routable(native)?;
    Pack.register(vm)?;
    let k = kernel(vm)?;
    let mut k = borrow(&k)?;
    let bodies = k.fallbacks.entry(native).or_default();
    if bodies.contains_key(owner) {
        return Err(VmError::Registration {
            key: native.to_string(),
            reason: "this owner already gave a fallback for this kernel native",
        });
    }
    bodies.insert(owner, body);
    Ok(())
}

fn routable(native: &str) -> Result<(), VmError> {
    if ROUTABLE.contains(&native) {
        Ok(())
    } else {
        Err(VmError::Registration {
            key: native.to_string(),
            reason: "not a routed kernel native",
        })
    }
}

/// Claims `pid` for `owner`. Claiming a `PID` one already holds is a no-op; a `PID` another owner holds, and the
/// invalid `PID`, are refused. Registers [`Pack`] first.
pub fn claim(vm: &mut Vm, pid: i32, owner: &'static str) -> Result<(), VmError> {
    Pack.register(vm)?;
    let k = kernel(vm)?;
    let mut k = borrow(&k)?;
    claim_in(&mut k, pid, Owner::Crate(owner))
}

/// Claims the lowest `PID` from `from` up that no one holds, for `owner`, and returns it. Registers [`Pack`] first.
pub fn allocate(vm: &mut Vm, owner: &'static str, from: i32) -> Result<i32, VmError> {
    Pack.register(vm)?;
    let k = kernel(vm)?;
    let mut k = borrow(&k)?;
    let pid = free_pid(&k, from)?;
    claim_in(&mut k, pid, Owner::Crate(owner))?;
    Ok(pid)
}

/// The owner of `pid`, if any (without [`Pack`]: none).
pub fn owner_of(vm: &Vm, pid: i32) -> Result<Option<Owner>, VmError> {
    match vm.service::<Kernel>() {
        Some(k) => Ok(borrow(&k)?.owners.get(&pid).copied()),
        None => Ok(None),
    }
}

/// The `PID` of the kernel process of `consumer`, if the kernel registered it.
pub fn process_of(vm: &Vm, consumer: ObjRef) -> Result<Option<i32>, VmError> {
    match vm.service::<Kernel>() {
        Some(k) => Ok(borrow(&k)?
            .processes
            .iter()
            .find(|(_, p)| p.consumer == consumer)
            .map(|(pid, _)| *pid)),
        None => Ok(None),
    }
}

/// The stock paths of the providers the kernel registered on process `pid`, in registration order (lane
/// FIX-PHASELOCK-CAST part B); `None` when the kernel holds no process `pid`, or without [`Pack`].
pub fn provider_paths(vm: &Vm, pid: i32) -> Result<Option<Vec<String>>, VmError> {
    match vm.service::<Kernel>() {
        Some(k) => Ok(borrow(&k)?
            .processes
            .get(&pid)
            .map(|p| p.providers.iter().map(|b| b.path.clone()).collect())),
        None => Ok(None),
    }
}

/// The `PID` of a `BehaviorConsumerHandle` struct value; `None` for anything else (lane FIX-PHASELOCK-CAST part B).
pub fn consumer_pid(vm: &Vm, handle: &Value) -> Option<i32> {
    handle_pid(vm, handle)
}

/// Whether the behavior kernel service (`Pack`) is installed on `vm`.
pub fn kernel_present(vm: &Vm) -> bool {
    vm.service::<Kernel>().is_some()
}

/// Write-free, load-free preflight of `RegisterBehaviorConsumer(consumer)` followed by
/// `IntializeBehaviorProviderForConsumer(handle, definition)` in `ParityMode::Off`: checks that the kernel service is
/// installed, that `consumer` is not already registered, and (when `definition` is `Some`) that the provider
/// definition is resident, belongs to [`provider::PROVIDER_CLASSES`], and passes `pass2::plan` when its
/// `BehaviorSequences` array is non-empty. Refusing here prevents `RegisterBehaviorConsumer` from leaking a registered
/// handle when provider initialization would fail, so subsequent retries do not hit duplicate registration.
pub fn preflight_register_and_init_provider(
    vm: &Vm,
    consumer: ObjRef,
    definition: Option<ObjRef>,
) -> Result<(), VmError> {
    let k = kernel(vm)?;
    if borrow(&k)?.processes.values().any(|p| p.consumer == consumer) {
        return Err(registered_twice());
    }
    let Some(def) = definition else {
        return Ok(());
    };
    let class = provider::class_path_of(vm, def).map_err(to_vm)?;
    if !provider::PROVIDER_CLASSES.contains(&class.as_str()) {
        let path = stock_path(vm, def).map_err(to_vm)?;
        return Err(error(format!("not a behavior provider: {path} ({class})")));
    }
    if !definition_resident(vm, def)? {
        let name = vm
            .defs
            .handle_path(def)
            .filter(|p| !p.is_empty())
            .or_else(|| stock_path(vm, def).ok().filter(|p| !p.is_empty()))
            .unwrap_or_else(|| format!("{def:?}"));
        return Err(NotYet::not_read(
            format!("IntializeBehaviorProviderForConsumer: {name} is not loaded (a load is a write)"),
            RECORD_SECTION_C,
        )
        .into());
    }
    let def_class = vm.space.heap.get(def)?.class;
    if let Some(p_seq) = vm.space.prop(def_class, "BehaviorSequences")
        && vm.defs.is_skipped_or_inherited(&vm.space, def, p_seq)
    {
        return Err(NotYet::not_read(
            format!("IntializeBehaviorProviderForConsumer: {class}.BehaviorSequences was skipped during decode"),
            RECORD_SECTION_C,
        )
        .into());
    }
    if no_sequences(vm, def)? {
        return Ok(());
    }
    if !matches!(
        vm.space.heap.get(def)?.origin,
        ow_object::heap::Origin::Export { .. } | ow_object::heap::Origin::Resource { .. }
    ) {
        return Err(VmError::Def(ow_defs::store::DefError::NotADefinition(format!(
            "object {def:?} was not made by this definition store"
        ))));
    }
    let _ = pass2::plan(vm, consumer, def)?;
    Ok(())
}

/// Lends out the provider at `path` that the kernel registered on process `pid`, runs `f` on it and puts it back.
/// `None` when the process has no such provider; `NotYet` when it is already lent out.
pub fn with_provider<T>(
    vm: &mut Vm,
    pid: i32,
    path: &str,
    f: impl FnOnce(&mut Vm, &mut Provider) -> T,
) -> Result<Option<T>, VmError> {
    let k = kernel(vm)?;
    let slot = borrow(&k)?
        .processes
        .get(&pid)
        .and_then(|p| p.providers.iter().position(|b| b.path == path));
    match slot {
        Some(slot) => lend(vm, pid, slot, |vm, p| Ok(f(vm, p))).map(Some),
        None => Ok(None),
    }
}

/// Fires `event` on every provider binding registered on kernel process `pid` whose provider definition equals
/// `definition` (by `ObjRef` identity), in registration order, with `link_filter` and `payload`
/// (NATIVE_MAYA_SKILL_TREE_GAPS.md §4.2; UNVERIFIED).
///
/// Preflights borrow availability across all matching bindings before firing any (an already lent-out re-entrant
/// provider refuses write-free with `NotYet`). Zero matching bindings is a silent no-op. Any `NotYet` raised after a
/// prior matching binding has already fired carries `after_partial_writes` semantics (no rollback).
pub fn fire_provider_event_for_definition(
    vm: &mut Vm,
    pid: i32,
    definition: ObjRef,
    event: &str,
    link_filter: i32,
    payload: &[Option<ObjRef>],
) -> Result<(), VmError> {
    let k = kernel(vm)?;
    let matching: Vec<u64> = {
        let guard = borrow(&k)?;
        let Some(proc) = guard.processes.get(&pid) else {
            return Ok(());
        };
        let mut ids = Vec::new();
        for b in &proc.providers {
            if b.definition == definition {
                if b.provider.is_none() {
                    return Err(NotYet::not_read(
                        "a kernel native reaching a provider whose behavior is running (re-entrant use is not modelled)",
                        RECORD,
                    )
                    .into());
                }
                ids.push(b.binding_id);
            }
        }
        ids
    };
    let entry_marks = (
        vm.space.heap.committed_writes(),
        vm.rng.draws(),
        vm.defs.load_transitions(),
        vm.class_code_loads(),
    );
    let mut fired_any = false;
    for binding_id in matching {
        let slot = {
            let guard = borrow(&k)?;
            guard
                .processes
                .get(&pid)
                .and_then(|p| p.providers.iter().position(|b| b.binding_id == binding_id))
        };
        let Some(slot) = slot else {
            continue;
        };
        let res = lend(vm, pid, slot, |vm, p| {
            p.fire_event(vm, event, &Default::default(), link_filter, payload).map_err(|e| match e {
                BehaviorError::Vm(v) => v,
                other => VmError::Script {
                    function: event.to_string(),
                    message: other.to_string(),
                },
            })
        });
        match res {
            Ok(()) => fired_any = true,
            Err(VmError::NotYet(n)) => {
                let moved = (
                    vm.space.heap.committed_writes(),
                    vm.rng.draws(),
                    vm.defs.load_transitions(),
                    vm.class_code_loads(),
                ) != entry_marks;
                if fired_any || moved {
                    return Err(n.after_partial_writes().into());
                }
                return Err(n.into());
            }
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

/// Runs one `BehaviorKernel` tick (#833 §4.2, §4.4; UNVERIFIED):
/// 1. drains `ProviderRemovalList` (removing pending providers from still-active consumers and releasing their
///    `Providers` refcounts into `ProvidersIndexFreeList`);
/// 2. drains `ProcessDeathList` head to tail (freeing each `Released` `PID` and pushing it onto the LIFO `free_pids`
///    stack so the last drained `PID` is reused first on subsequent `RegisterBehaviorConsumer` calls);
/// 3. ticks active threads on all remaining live kernel consumers' providers in deterministic order.
pub fn tick(vm: &mut Vm, seconds: f64) -> Result<(), VmError> {
    // Preflight finite non-negative delta in ParityMode::Off before draining removal/death lists (UNVERIFIED).
    if vm.parity == ParityMode::Off && (!seconds.is_finite() || seconds < 0.0) {
        return Err(VmError::Script {
            function: "BehaviorKernel.Tick".to_string(),
            message: format!("invalid behavior tick delta {seconds}"),
        });
    }
    let k = kernel(vm)?;
    let (cleanups, to_tick): (Vec<(SequenceCleanupCallback, i32, ObjRef, String)>, Vec<(i32, u64)>) = {
        let mut guard = borrow(&k)?;
        let mut cleanups = Vec::new();
        // Phase 1: drain ProviderRemovalList (sequence-owner cleanups, refcount release, provider-specific
        // ObjectVariables / dynamic-behavior / condition-link cleanup).
        let removals = std::mem::take(&mut guard.provider_removal_list);
        for (pid, provider_index) in removals {
            if guard.owners.get(&pid) != Some(&Owner::Kernel) {
                continue;
            }
            let mut removed_paths = Vec::new();
            let mut removed_defs: Vec<(ObjRef, Vec<String>)> = Vec::new();
            let mut removed_any = false;
            let mut freed_obj_vars = Vec::new();
            if let Some(proc) = guard.processes.get_mut(&pid) {
                let mut i = 0;
                while i < proc.providers.len() {
                    if proc.providers[i].provider_index == provider_index {
                        let b = proc.providers.remove(i);
                        removed_defs.push((b.definition, b.sequence_names));
                        removed_paths.push(b.path);
                        removed_any = true;
                    } else {
                        i += 1;
                    }
                }
                if removed_any {
                    proc.object_var_slots.retain(|&(slot, owner_idx)| {
                        if owner_idx == Some(provider_index) {
                            freed_obj_vars.push(slot);
                            false
                        } else {
                            true
                        }
                    });
                    proc.dynamic_behaviors
                        .retain(|&(_, owner_idx)| owner_idx != Some(provider_index));
                }
            }
            if removed_any {
                for (def, seq_names) in removed_defs {
                    if let Some(cb) = guard.sequence_owner_cleanups.get(&def) {
                        for seq_name in seq_names {
                            cleanups.push((Rc::clone(cb), pid, def, seq_name));
                        }
                    }
                }
                release_provider_slot(&mut guard, provider_index);
                for slot in freed_obj_vars {
                    if let Some(entry) = guard.object_variables.get_mut(slot)
                        && entry.take().is_some()
                    {
                        guard.object_variables_free_list.push(slot);
                    }
                }
                for path in &removed_paths {
                    pass2::unlink_provider(&mut guard, pid, path);
                }
            }
        }
        // Phase 2: drain ProcessDeathList head-to-tail onto LIFO `free_pids`.
        let deaths = std::mem::take(&mut guard.process_death_list);
        for pid in deaths {
            if guard.owners.get(&pid) == Some(&Owner::Released) {
                guard.owners.remove(&pid);
                guard.free_pids.push(pid);
            }
        }
        // Snapshot live (pid, binding_id) pairs for Phase 3 thread tick.
        let mut list = Vec::new();
        for (&pid, proc) in &guard.processes {
            for b in &proc.providers {
                list.push((pid, b.binding_id));
            }
        }
        (cleanups, list)
    };
    // Invoke sequence-owner cleanup notifications after releasing the Kernel borrow.
    for (cb, pid, def, seq_name) in cleanups {
        cb(vm, pid, def, &seq_name)?;
    }
    // Phase 3: tick active threads on remaining live consumers.
    for (pid, binding_id) in to_tick {
        // Re-check liveness by binding_id in case an earlier callback/thread unregistered `pid` or removed a provider.
        let slot = {
            let guard = borrow(&k)?;
            guard
                .processes
                .get(&pid)
                .and_then(|p| p.providers.iter().position(|b| b.binding_id == binding_id))
        };
        let Some(slot) = slot else {
            continue;
        };
        lend(vm, pid, slot, |vm, p| p.tick(vm, seconds).map_err(to_vm))?;
    }
    Ok(())
}

/// Sets the kernel's debug watch `PID` (`bwatch` / `bunwatch`; cleared to `-1` when that `PID` unregisters).
pub fn set_watched_pid(vm: &mut Vm, pid: i32) -> Result<(), VmError> {
    let k = kernel(vm)?;
    borrow(&k)?.watched_pid = pid;
    Ok(())
}

/// Returns the kernel's debug watch `PID` (`-1` when none).
pub fn watched_pid(vm: &Vm) -> Result<i32, VmError> {
    match vm.service::<Kernel>() {
        Some(k) => Ok(borrow(&k)?.watched_pid),
        None => Ok(INVALID_PID),
    }
}

/// Queues `(pid, provider_index)` onto `ProviderRemovalList` for drain at the next [`tick`] (or dropped on
/// `ForceUnregisterBehaviorConsumer`). Returns `false` if `pid` is not an active kernel process.
pub fn queue_provider_removal(vm: &mut Vm, pid: i32, provider_index: usize) -> Result<bool, VmError> {
    let k = kernel(vm)?;
    let mut guard = borrow(&k)?;
    if guard.owners.get(&pid) != Some(&Owner::Kernel) || !guard.processes.contains_key(&pid) {
        return Ok(false);
    }
    guard.provider_removal_list.push((pid, provider_index));
    Ok(true)
}

/// Registers a sequence-owner cleanup callback for `definition`, invoked for each sequence of `definition` when
/// removed by `ProviderRemovalList` or `ForceUnregisterBehaviorConsumer` (#833 §4.3 step 2).
pub fn set_sequence_owner_cleanup(
    vm: &mut Vm,
    definition: ObjRef,
    callback: SequenceCleanupCallback,
) -> Result<(), VmError> {
    let k = kernel(vm)?;
    borrow(&k)?.sequence_owner_cleanups.insert(definition, callback);
    Ok(())
}

/// Returns `(provider_index, ref_count)` for an active `ProviderDef` identity in `Providers`, or `None`.
pub fn provider_slot_of_def(vm: &Vm, definition: ObjRef) -> Result<Option<(usize, u32)>, VmError> {
    match vm.service::<Kernel>() {
        Some(k) => {
            let guard = borrow(&k)?;
            Ok(guard
                .providers_table
                .iter()
                .enumerate()
                .find_map(|(i, s)| s.as_ref().filter(|e| e.definition == definition).map(|e| (i, e.ref_count))))
        }
        None => Ok(None),
    }
}

/// Returns `(provider_index, ref_count)` for an active provider stock path in `Providers`, or `None`.
pub fn provider_slot_of(vm: &Vm, path: &str) -> Result<Option<(usize, u32)>, VmError> {
    match vm.service::<Kernel>() {
        Some(k) => {
            let guard = borrow(&k)?;
            Ok(guard
                .providers_table
                .iter()
                .enumerate()
                .find_map(|(i, s)| s.as_ref().filter(|e| e.path == path).map(|e| (i, e.ref_count))))
        }
        None => Ok(None),
    }
}

/// Snapshot of `ProvidersIndexFreeList`.
pub fn provider_free_list(vm: &Vm) -> Result<Vec<usize>, VmError> {
    match vm.service::<Kernel>() {
        Some(k) => Ok(borrow(&k)?.providers_free_list.clone()),
        None => Ok(Vec::new()),
    }
}

/// Allocates an `ObjectVariables` slot for consumer `pid` (popping `ObjectVariablesIndexFreeList` if non-empty, else
/// appending). Returns `None` if `pid` is not an active kernel process.
pub fn alloc_object_variable(vm: &mut Vm, pid: i32, obj: Option<ObjRef>) -> Result<Option<usize>, VmError> {
    alloc_object_variable_for(vm, pid, None, obj)
}

/// Allocates an `ObjectVariables` slot tagged with `provider_index` on consumer `pid`, so removing that provider via
/// `ProviderRemovalList` releases it immediately into `ObjectVariablesIndexFreeList`.
pub fn alloc_provider_object_variable(
    vm: &mut Vm,
    pid: i32,
    provider_index: usize,
    obj: Option<ObjRef>,
) -> Result<Option<usize>, VmError> {
    alloc_object_variable_for(vm, pid, Some(provider_index), obj)
}

fn alloc_object_variable_for(
    vm: &mut Vm,
    pid: i32,
    provider_index: Option<usize>,
    obj: Option<ObjRef>,
) -> Result<Option<usize>, VmError> {
    let k = kernel(vm)?;
    let mut guard = borrow(&k)?;
    if !guard.processes.contains_key(&pid) {
        return Ok(None);
    }
    let slot = match guard.object_variables_free_list.pop() {
        Some(idx) => {
            guard.object_variables[idx] = Some(obj);
            idx
        }
        None => {
            let idx = guard.object_variables.len();
            guard.object_variables.push(Some(obj));
            idx
        }
    };
    if let Some(proc) = guard.processes.get_mut(&pid) {
        proc.object_var_slots.push((slot, provider_index));
    }
    Ok(Some(slot))
}

/// Reads an `ObjectVariables` slot (`None` if freed or out of bounds; `Some(val)` if occupied).
pub fn object_variable_at(vm: &Vm, slot: usize) -> Result<Option<Option<ObjRef>>, VmError> {
    match vm.service::<Kernel>() {
        Some(k) => Ok(borrow(&k)?.object_variables.get(slot).copied().flatten()),
        None => Ok(None),
    }
}

/// Snapshot of `ObjectVariablesIndexFreeList`.
pub fn object_variable_free_list(vm: &Vm) -> Result<Vec<usize>, VmError> {
    match vm.service::<Kernel>() {
        Some(k) => Ok(borrow(&k)?.object_variables_free_list.clone()),
        None => Ok(Vec::new()),
    }
}

/// Records a dynamic behavior/event object owned by consumer `pid` (cleared on `ForceUnregisterBehaviorConsumer`).
pub fn add_dynamic_behavior(vm: &mut Vm, pid: i32, obj: ObjRef) -> Result<bool, VmError> {
    add_dynamic_behavior_for(vm, pid, None, obj)
}

/// Records a dynamic behavior/event object tagged with `provider_index` on consumer `pid` (cleared when that provider
/// is removed via `ProviderRemovalList` or on `ForceUnregisterBehaviorConsumer`).
pub fn add_provider_dynamic_behavior(
    vm: &mut Vm,
    pid: i32,
    provider_index: usize,
    obj: ObjRef,
) -> Result<bool, VmError> {
    add_dynamic_behavior_for(vm, pid, Some(provider_index), obj)
}

fn add_dynamic_behavior_for(
    vm: &mut Vm,
    pid: i32,
    provider_index: Option<usize>,
    obj: ObjRef,
) -> Result<bool, VmError> {
    let k = kernel(vm)?;
    let mut guard = borrow(&k)?;
    let Some(proc) = guard.processes.get_mut(&pid) else {
        return Ok(false);
    };
    proc.dynamic_behaviors.push((obj, provider_index));
    Ok(true)
}

/// Snapshot of dynamic behavior objects currently owned by consumer `pid`.
pub fn dynamic_behaviors_of(vm: &Vm, pid: i32) -> Result<Vec<ObjRef>, VmError> {
    match vm.service::<Kernel>() {
        Some(k) => Ok(borrow(&k)?
            .processes
            .get(&pid)
            .map(|p| p.dynamic_behaviors.iter().map(|(o, _)| *o).collect())
            .unwrap_or_default()),
        None => Ok(Vec::new()),
    }
}

/// Whether `BeginNondeterministicProviderRegistration` capped consumer `pid`'s replication slot counter to 32.
pub fn is_nondeterministic(vm: &Vm, pid: i32) -> Result<bool, VmError> {
    match vm.service::<Kernel>() {
        Some(k) => Ok(borrow(&k)?.processes.get(&pid).is_some_and(|p| p.nondeterministic)),
        None => Ok(false),
    }
}

/// Whether kernel process `pid` is currently suspended (`ReplicatedBehaviorConsumerState.bIsProcessSuspended`, #870 §4.3).
pub fn is_process_suspended(vm: &Vm, pid: i32) -> Result<bool, VmError> {
    match vm.service::<Kernel>() {
        Some(k) => Ok(borrow(&k)?.processes.get(&pid).is_some_and(|p| p.suspended)),
        None => Ok(false),
    }
}

/// Queues a pending deferred provider registration on consumer `pid` (consumed when repeat
/// `IntializeBehaviorProviderForConsumer` sees the provider already registered, #870 §4.2).
pub fn queue_deferred_registration(vm: &mut Vm, pid: i32, definition: ObjRef) -> Result<bool, VmError> {
    let k = kernel(vm)?;
    let mut guard = borrow(&k)?;
    let Some(proc) = guard.processes.get_mut(&pid) else {
        return Ok(false);
    };
    proc.deferred_registrations.push(definition);
    Ok(true)
}

/// Snapshot of pending deferred provider registrations on consumer `pid` (#870 §4.2).
pub fn deferred_registrations_of(vm: &Vm, pid: i32) -> Result<Vec<ObjRef>, VmError> {
    match vm.service::<Kernel>() {
        Some(k) => Ok(borrow(&k)?
            .processes
            .get(&pid)
            .map(|p| p.deferred_registrations.clone())
            .unwrap_or_default()),
        None => Ok(Vec::new()),
    }
}

// ---------------------------------------------------------------------------------------------------------------
// The natives
// ---------------------------------------------------------------------------------------------------------------

// ActivateBehaviorOutputLink(KernelInfo, OutputLinkId): appended to the innermost running behavior's list.
fn output_link(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    // An output link id is an int; the low 32 bits, as the C++ `int(integer())`.
    let id = integer(c.arg(1)?) as i32;
    let k = kernel(c.vm)?;
    if let Some(top) = borrow(&k)?.frames.last_mut() {
        top.push(id);
    }
    Ok(Value::None)
}

// IBehaviorConsumer.GetBehaviorConsumerHandle on the pawn: its own ConsumerHandle, whatever it holds.
fn consumer_handle(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let Some(me) = c.this else {
        return Err(error("GetBehaviorConsumerHandle called without an object".to_string()));
    };
    let class = c.vm.space.heap.get(me)?.class;
    let Some(p) = c.vm.space.prop(class, "ConsumerHandle") else {
        return Err(error(format!(
            "{} has no property ConsumerHandle",
            provider::class_path_of(c.vm, me).map_err(to_vm)?
        )));
    };
    Ok(c.vm.space.read(me, PropAddr::scalar(p))?.clone())
}

// GetBehaviorConsumerHandle in Reference: routed by the PID of the object's own ConsumerHandle (module documentation).
fn consumer_handle_reference(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let pid = match c.this {
        Some(me) => {
            let class = c.vm.space.heap.get(me)?.class;
            match c.vm.space.prop(class, "ConsumerHandle") {
                Some(p) => handle_pid(c.vm, c.vm.space.read(me, PropAddr::scalar(p))?),
                None => None,
            }
        }
        None => None,
    };
    dispatch(c, CONSUMER_HANDLE, pid)
}

// RegisterBehaviorConsumer(Consumer) -> BehaviorConsumerHandle (Off only, #833 §4.2).
// Allocates from the LIFO `free_pids` stack (populated by `tick` draining `process_death_list`), else advances
// `next_pid` high-water mark (skipping any PID already claimed by a crate or still awaiting drain).
fn register_consumer(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    if !c.has(0) {
        return Err(error("RegisterBehaviorConsumer: missing Consumer argument".to_string()));
    }
    let consumer = match c.arg(0)? {
        Value::Object(o) | Value::Interface(o) => *o,
        Value::None => None,
        other => {
            return Err(error(format!(
                "RegisterBehaviorConsumer: Consumer holds {}, expected an object or interface",
                other.kind_name()
            )));
        }
    };
    let pid = match consumer {
        None => INVALID_PID,
        Some(o) => {
            let k = kernel(c.vm)?;
            let mut k = borrow(&k)?;
            if k.processes.values().any(|p| p.consumer == o) {
                return Err(registered_twice());
            }
            let pid = allocate_kernel_pid(&mut k)?;
            claim_in(&mut k, pid, Owner::Kernel)?;
            k.processes.insert(
                pid,
                Process {
                    consumer: o,
                    providers: Vec::new(),
                    object_var_slots: Vec::new(),
                    dynamic_behaviors: Vec::new(),
                    nondeterministic: false,
                    next_rep_bit: 0,
                    suspended: false,
                    deferred_registrations: Vec::new(),
                },
            );
            pid
        }
    };
    handle_value(c, pid)
}

// BeginNondeterministicProviderRegistration(out ConsumerHandle), Off only (#833 §4.1, NATIVE_BEHAVIOR_PROVIDERS.md):
// replication-only slot counter cap (32 = no slot); recorded on live kernel processes without affecting single-player
// execution, and the caller's handle is never written.
fn begin_nondeterministic(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let pid = c.arg(0).ok().and_then(|v| handle_pid(c.vm, v));
    if let Some(p) = pid
        && let Ok(k) = kernel(c.vm)
        && let Ok(mut guard) = borrow(&k)
        && guard.owners.get(&p) == Some(&Owner::Kernel)
        && let Some(proc) = guard.processes.get_mut(&p)
    {
        proc.nondeterministic = true;
        proc.next_rep_bit = 32;
    }
    Ok(Value::None)
}

// ForceUnregisterBehaviorConsumer(out ConsumerHandle), Off only (#833 §4.2–§4.4, NATIVE_BEHAVIOR_PROVIDERS.md).
// Preflights handle shape and out-write writability BEFORE mutating kernel state. For a kernel process: queues PID
// onto `process_death_list` (marked `Owner::Released`, NOT pushed to `free_pids` until next `tick`), clears debug
// `watched_pid` if equal, drops pending `provider_removal_list` entries, stops threads by removing the process,
// refcount-releases unique `Providers` slots into `providers_free_list`, frees owned `ObjectVariables` slots into
// `object_variables_free_list`, clears dynamic behaviors, prunes stale pass-2 condition links, and writes `-1` to
// the caller's handle. A crate's handle is `NotYet { NotPorted }` before any write.
fn force_unregister(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    if !c.has(0) {
        return Err(error("ForceUnregisterBehaviorConsumer: missing ConsumerHandle argument".to_string()));
    }
    let handle = c.arg(0)?.clone();
    // Preflight canonical BehaviorConsumerHandle struct type, scalar Int PID, and by-ref writability BEFORE touching
    // kernel state (#833 §4.4).
    let (pid, invalid) = check_and_replace_handle_pid(c, handle, INVALID_PID)?;
    c.check_out(0, &invalid)?;
    let k = kernel(c.vm)?;
    let mut cleanups: Vec<(SequenceCleanupCallback, i32, ObjRef, String)> = Vec::new();
    {
        let mut k = borrow(&k)?;
        match k.owners.get(&pid).copied().map(|o| (pid, o)) {
            Some((p, Owner::Kernel)) => {
                if let Some(removed) = k.processes.remove(&p) {
                    if k.watched_pid == p {
                        k.watched_pid = INVALID_PID;
                    }
                    k.provider_removal_list.retain(|&(q, _)| q != p);
                    // Collect sequence-owner cleanup notifications (#833 §4.3 step 2).
                    for b in &removed.providers {
                        if let Some(cb) = k.sequence_owner_cleanups.get(&b.definition) {
                            for seq_name in &b.sequence_names {
                                cleanups.push((Rc::clone(cb), p, b.definition, seq_name.clone()));
                            }
                        }
                    }
                    // Deduplicate provider indices on this consumer and release each once (#833 §4.3 step 3).
                    let mut unique_providers: Vec<usize> = Vec::new();
                    for b in &removed.providers {
                        if !unique_providers.contains(&b.provider_index) {
                            unique_providers.push(b.provider_index);
                        }
                    }
                    for idx in unique_providers {
                        release_provider_slot(&mut k, idx);
                    }
                    // Release owned object-variable slots into ObjectVariablesIndexFreeList (#833 §4.3 step 4).
                    for (slot, _) in removed.object_var_slots {
                        if let Some(entry) = k.object_variables.get_mut(slot)
                            && entry.take().is_some()
                        {
                            k.object_variables_free_list.push(slot);
                        }
                    }
                    // Prune pass-2 condition links belonging to this dead PID so next-tick PID reuse is clean.
                    for records in k.condition_links.values_mut() {
                        records.retain(|r| r.pid != p);
                    }
                    // `removed` drops here, stopping running threads and releasing dynamic_behaviors.
                }
                k.owners.insert(p, Owner::Released);
                k.process_death_list.push(p);
            }
            Some((p, Owner::Crate(name))) => {
                return Err(NotYet::not_ported(
                    format!("ForceUnregisterBehaviorConsumer on consumer PID {p}, which {name} owns (its teardown)"),
                    RECORD_PROVIDERS,
                )
                .into());
            }
            _ => {}
        }
    }
    c.set_out(0, invalid)?;
    for (cb, p, def, seq_name) in cleanups {
        if let Err(err) = cb(c.vm, p, def, &seq_name) {
            return Err(match err {
                VmError::NotYet(n) => n.after_partial_writes().into(),
                other => other,
            });
        }
    }
    Ok(Value::None)
}

/// A routed native's body (module documentation).
fn routed(native: &'static str) -> NativeFn {
    Rc::new(move |c: &mut NativeCall<'_>| {
        // Off: a None provider fires nothing, whoever owns the handle (NATIVE_MARCUS_USE_CHAIN.md). Reference leaves
        // it to the body the call reaches, as the C++ does (the mission bridge's body checks it first).
        if c.vm.parity == ParityMode::Off
            && native == EVENT_FROM_SCRIPT
            && provider_arg(c)?.is_none()
        {
            return Ok(Value::None);
        }
        let pid = handle_pid(c.vm, c.arg(0)?);
        dispatch(c, native, pid)
    })
}

/// Runs `native` for the handle `pid` (module documentation, "The consumer table").
fn dispatch(c: &mut NativeCall<'_>, native: &'static str, pid: Option<i32>) -> Result<Value, VmError> {
    let k = kernel(c.vm)?;
    let owner = match pid {
        Some(p) => borrow(&k)?.owners.get(&p).copied(),
        None => None,
    };
    match (owner, pid) {
        (Some(Owner::Crate(name)), _) => {
            let body = borrow(&k)?.routes.get(&(name, native)).cloned();
            match body {
                Some(body) => body(c),
                None => unbound(c),
            }
        }
        (Some(Owner::Kernel), Some(pid)) => kernel_rule(c, native, pid),
        _ => match c.vm.parity {
            ParityMode::Off => Ok(unowned(native)),
            ParityMode::Reference => {
                let bodies: Vec<NativeFn> = borrow(&k)?
                    .fallbacks
                    .get(native)
                    .map(|b| b.values().cloned().collect())
                    .unwrap_or_default();
                match bodies.as_slice() {
                    [] => unbound(c),
                    [body] => body(c),
                    _ => Err(NotYet::not_ported(
                        format!(
                            "{native} on a handle nobody owns, with two crates' Reference bodies (no C++ VM holds both)"
                        ),
                        RECORD,
                    )
                    .into()),
                }
            }
        },
    }
}

/// What a routed native answers for a handle no one owns: false, nothing else.
fn unowned(native: &str) -> Value {
    if native == IS_SEQUENCE_ENABLED {
        Value::Bool(false)
    } else {
        Value::None
    }
}

fn kernel_rule(c: &mut NativeCall<'_>, native: &'static str, pid: i32) -> Result<Value, VmError> {
    match native {
        IS_SEQUENCE_ENABLED => {
            let name = text(c.vm, c.arg(2)?);
            let Some(slot) = registered(c, pid)? else {
                return Ok(Value::Bool(false));
            };
            lend(c.vm, pid, slot, |_, p| Ok(Value::Bool(p.sequence_enabled(&name))))
        }
        EVENT_FROM_SCRIPT => {
            let name = text(c.vm, c.arg(2)?);
            let filter = if c.has(3) {
                integer(c.arg(3)?) as i32
            } else {
                -1
            };
            if c.has(4) {
                // Off (lane IMPL-ACTIVATE-EVENT-PARAMETERS): the array is the event's payload. Reference keeps its
                // refusal.
                if c.vm.parity != ParityMode::Off {
                    return Err(NotYet::not_read(
                        "ActivateBehaviorEventFromScript with Parameters (how they reach the event is not read)",
                        RECORD_USE_CHAIN,
                    )
                    .into());
                }
                // The provider's slot first: the array is decoded (which reads the enum through the store) only when
                // something would fire (review r1 of #555), so a call that fires nothing loads nothing.
                if let Some(slot) = registered(c, pid)? {
                    let elements = parameters(c.vm, c.arg(4)?.clone())?;
                    lend(c.vm, pid, slot, |vm, p| {
                        // The preflight reads only; the firing follows, with no new refusal of its own.
                        p.check_payload(&name, &elements).map_err(to_vm)?;
                        p.fire_event_with(vm, &name, &DetMap::new(), filter, Some(&elements))
                            .map_err(to_vm)
                    })?;
                }
                return Ok(Value::None);
            }
            if let Some(slot) = registered(c, pid)? {
                lend(c.vm, pid, slot, |vm, p| {
                    p.fire_event(vm, &name, &DetMap::new(), filter, &[])
                        .map_err(to_vm)
                })?;
            }
            Ok(Value::None)
        }
        BROADCAST_FROM_SCRIPT => {
            let name = text(c.vm, c.arg(1)?);
            broadcast_every_provider(c.vm, pid, &name)?;
            Ok(Value::None)
        }
        INITIALIZE_PROVIDER => initialize_provider(c, pid),
        CHANGE_SEQUENCE => change_sequence(c, pid),
        _ => Err(error(format!("{native} is not a routed kernel native"))),
    }
}

/// The kernel step `BroadcastBehaviorEventFromScript` and `WillowWeapon.OnCreate` share (NATIVE_WEAPON_ON_CREATE.md
/// section 4, step 3): `name` fired with filter -1 and no payload on every provider slot of process `pid`, in
/// registration order. Each provider runs in turn; nothing is checked across providers first.
fn broadcast_every_provider(vm: &mut Vm, pid: i32, name: &str) -> Result<(), VmError> {
    let count = {
        let k = kernel(vm)?;
        let k = borrow(&k)?;
        k.processes.get(&pid).map_or(0, |p| p.providers.len())
    };
    for slot in 0..count {
        lend(vm, pid, slot, |vm, p| p.fire_event(vm, name, &DetMap::new(), -1, &[]).map_err(to_vm))?;
    }
    Ok(())
}

/// `WillowWeapon.OnCreate(optional array Providers)` in Off (NATIVE_WEAPON_ON_CREATE.md section 4, lane
/// IMPL-WEAPON-ONCREATE). **UNVERIFIED in the running game.**
/// 1. a supplied `Providers` array: [`ON_CREATE_PROVIDERS`] (`NotRead`), before anything fires;
/// 2. the handle: the weapon's own `ConsumerHandle`, a plain read, as the pawn's handle getter reads it (not argument
///    0, so not through `routed`); missing, or not a handle struct with a `PID`, is `VmError::Script`;
/// 3. no kernel service: `kernel()`'s `NotYet { LayerAbsent }`, "the behavior kernel natives";
/// 4. the handle's owner, one rule each:
///    - `Kernel`: the shared step ([`broadcast_every_provider`]) with the event name `OnCreate`;
///    - `Crate`: that crate's route body for this native, else the stub policy's answer, as `dispatch` does;
///    - no owner, or `Released`: nothing;
/// 5. the firing inherits the broadcast's non-atomicity (UNVERIFIED): providers run one by one, so a refusal from a
///    later provider comes after an earlier one's writes, and is then marked "stopped after partial writes" (by
///    #518's counters), its kind and record kept.
///
/// The native writes nothing itself.
fn on_create(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let Some(me) = c.this else {
        return Err(error("WillowWeapon.OnCreate called without a weapon".to_string()));
    };
    if c.has(0) {
        return Err(NotYet::not_read(ON_CREATE_PROVIDERS, RECORD_ON_CREATE).into());
    }
    let class = c.vm.space.heap.get(me)?.class;
    let Some(p) = c.vm.space.prop(class, "ConsumerHandle") else {
        return Err(error(format!(
            "{} has no property ConsumerHandle",
            provider::class_path_of(c.vm, me).map_err(to_vm)?
        )));
    };
    let handle = c.vm.space.read(me, PropAddr::scalar(p))?.clone();
    let pid = match (&handle, handle_pid(c.vm, &handle)) {
        (Value::Struct(_), Some(pid)) => pid,
        _ => {
            return Err(error(format!(
                "WillowWeapon.OnCreate: ConsumerHandle holds {}, not a consumer handle with a PID",
                handle.kind_name()
            )));
        }
    };
    let k = kernel(c.vm)?;
    let owner = borrow(&k)?.owners.get(&pid).copied();
    match owner {
        Some(Owner::Kernel) => {
            let marks = |vm: &Vm| (vm.space.heap.committed_writes(), vm.rng.draws(), vm.defs.load_transitions(), vm.class_code_loads());
            let before = marks(c.vm);
            match broadcast_every_provider(c.vm, pid, "OnCreate") {
                Ok(()) => Ok(Value::None),
                Err(VmError::NotYet(n)) if marks(c.vm) != before => Err(n.after_partial_writes().into()),
                Err(e) => Err(e),
            }
        }
        Some(Owner::Crate(name)) => {
            let body = borrow(&k)?.routes.get(&(name, ON_CREATE)).cloned();
            match body {
                Some(body) => body(c),
                None => unbound(c),
            }
        }
        _ => Ok(Value::None),
    }
}

/// `ActivateBehaviorEventFromScript`'s `Parameters` as a payload (NATIVE_ACTIVATE_BEHAVIOR_EVENT_PARAMETERS.md section
/// 4, items 1 and 2), read only: an array whose elements are `BehaviorProviderDefinition.BehaviorVariableValue` structs
/// or None (an element no setter wrote: `BVAR_None`). `VariableType` is read by name from the loaded
/// `EBehaviorVariableType`. Anything else is `VmError::Script`, the port's own check (the game's array is always
/// typed). UNVERIFIED in the running game.
fn parameters(vm: &mut Vm, arg: Value) -> Result<Vec<PayloadElement>, VmError> {
    const STRUCT: &str = "GearboxFramework.BehaviorProviderDefinition.BehaviorVariableValue";
    let Some(items) = arg.elements() else {
        return Err(error(format!(
            "ActivateBehaviorEventFromScript: Parameters holds {}, not an array",
            arg.kind_name()
        )));
    };
    let wanted = vm.space.classes.struct_by_path(STRUCT);
    let mut out = Vec::with_capacity(items.len());
    let mut names: Option<Vec<String>> = None;
    for (i, item) in items.iter().enumerate() {
        let bad = |what: String| error(format!("ActivateBehaviorEventFromScript: Parameters[{i}] {what}"));
        let Some(st) = item.as_struct() else {
            if matches!(item, Value::None) {
                out.push(PayloadElement { var_type: "BVAR_None".to_string(), object: None });
                continue;
            }
            return Err(bad(format!("holds {}, not a BehaviorVariableValue", item.kind_name())));
        };
        if wanted != Some(st.ty) {
            return Err(bad("is not a BehaviorVariableValue".to_string()));
        }
        let field = |name: &str| -> Result<Value, VmError> {
            let id = vm.space.names.find(name).ok_or_else(|| bad(format!("has no {name}")))?;
            let layout = vm.space.classes.struct_layout(st.ty).ok_or_else(|| bad("has no layout".to_string()))?;
            let (entry, _) = layout.field(id).ok_or_else(|| bad(format!("has no {name}")))?;
            st.fields.get(entry as usize).cloned().ok_or_else(|| bad(format!("has no {name}")))
        };
        let index = match field("VariableType")? {
            Value::Byte(b) => usize::from(b),
            other => return Err(bad(format!("VariableType holds {}, not a byte", other.kind_name()))),
        };
        let object = match field("ObjectValue")? {
            Value::Object(o) => o,
            other => return Err(bad(format!("ObjectValue holds {}, not an object", other.kind_name()))),
        };
        if names.is_none() {
            names = Some(provider::enum_names(vm, provider::ENUM_PACKAGE, provider::VARIABLE_TYPE_ENUM).map_err(to_vm)?);
        }
        let var_type = names
            .as_ref()
            .and_then(|n| n.get(index))
            .cloned()
            .ok_or_else(|| bad(format!("VariableType {index} is outside EBehaviorVariableType")))?;
        out.push(PayloadElement { var_type, object });
    }
    Ok(out)
}

/// `RegisterBehaviorConsumer`'s refusal of a consumer the kernel already registered.
fn registered_twice() -> VmError {
    NotYet::not_read("RegisterBehaviorConsumer of a consumer the kernel already registered", RECORD_HANDLE).into()
}

// IntializeBehaviorProviderForConsumer(ConsumerHandle, ProviderDefinition), on a kernel process (section C).
/// A None definition does nothing, as the game's gate does (NATIVE_BEHAVIOR_KERNEL_PASS2.md section 5, lane
/// IMPL-BEHAVIOR-KERNEL-PASS2; it was a `NotRead` before). A refusal after a write is marked "stopped after partial
/// writes" by #518's counters, its kind kept.
fn initialize_provider(c: &mut NativeCall<'_>, pid: i32) -> Result<Value, VmError> {
    let Some(definition) = provider_arg(c)? else {
        return Ok(Value::None);
    };
    let marks = |vm: &Vm| (vm.space.heap.committed_writes(), vm.rng.draws(), vm.defs.load_transitions(), vm.class_code_loads());
    let before = marks(c.vm);
    match provider_into(c.vm, pid, definition) {
        Err(VmError::NotYet(n)) if marks(c.vm) != before => Err(n.after_partial_writes().into()),
        other => other,
    }
}

/// Whether `definition` is resident (not a store handle still unloaded or failed, its slots built).
fn definition_resident(vm: &Vm, definition: ObjRef) -> Result<bool, VmError> {
    let x = vm.space.heap.get(definition)?;
    let short = vm.space.classes.get_layout(x.class).is_some_and(|l| x.slots.len() < l.slot_count() as usize);
    Ok(!(vm.defs.is_unloaded(&vm.space, definition) || vm.defs.is_failed(&vm.space, definition) || short))
}

/// Whether resident `definition`'s `BehaviorSequences` is empty or undeclared (the game's gate, a plain read).
fn no_sequences(vm: &Vm, definition: ObjRef) -> Result<bool, VmError> {
    let class = vm.space.heap.get(definition)?.class;
    Ok(match vm.space.prop(class, "BehaviorSequences") {
        Some(p) => vm.space.read(definition, PropAddr::scalar(p))?.elements().is_none_or(|e| e.is_empty()),
        None => true,
    })
}

/// The kernel rule of `IntializeBehaviorProviderForConsumer` for the loaded or unloaded `definition` on process `pid`
/// (section C, NATIVE_BEHAVIOR_KERNEL_PASS2.md section 4, and #870 §4.2–§4.3):
/// - if `definition` is already registered on `pid`, consumes one matching pending deferred registration if present
///   and succeeds as an idempotent no-op (#870 §4.2);
/// - the game's gate (no sequences: nothing);
/// - pass 2's plan (`pass2::plan`, read only);
/// - decode, pass 1 (allocating deterministic replication bit indices `0..31` or `32` after
///   `BeginNondeterministicProviderRegistration`, #870 §4.3), and pass 2's commit once the provider is in its slot.
fn provider_into(vm: &mut Vm, pid: i32, definition: ObjRef) -> Result<Value, VmError> {
    let path = stock_path(vm, definition).map_err(to_vm)?;
    let k = kernel(vm)?;
    let (consumer, known) = {
        let mut k = borrow(&k)?;
        let Some(process) = k.processes.get_mut(&pid) else {
            return Ok(Value::None);
        };
        let known = process
            .providers
            .iter()
            .any(|b| b.definition == definition || (!path.is_empty() && b.path == path));
        if known {
            // Idempotent repeat registration (#870 §4.2): consume one matching deferred entry if present, else no-op.
            if let Some(pos) = process.deferred_registrations.iter().position(|&d| {
                d == definition
                    || (!path.is_empty() && stock_path(vm, d).ok().as_deref() == Some(path.as_str()))
            }) {
                process.deferred_registrations.remove(pos);
            }
            return Ok(Value::None);
        }
        (process.consumer, known)
    };
    let _ = known;
    let mut planned = None;
    if definition_resident(vm, definition)? {
        if no_sequences(vm, definition)? {
            return Ok(Value::None);
        }
        planned = Some(pass2::plan(vm, consumer, definition)?);
    }
    let mut p = Provider::new(vm, definition).map_err(to_vm)?;
    if p.data().sequences.is_empty() {
        return Ok(Value::None);
    }
    let planned = match planned {
        Some(planned) => planned,
        None => pass2::plan(vm, consumer, definition)?,
    };
    let sequence_names: Vec<String> = p.data().sequences.iter().map(|s| s.name.clone()).collect();
    let seq_conditions: Vec<Option<ObjRef>> = p.data().sequences.iter().map(|s| s.condition).collect();
    let seq_count = sequence_names.len();
    p.set_consumer(Some(consumer));
    // Pass 1 runs with the provider in its slot, lent out, so a behavior that reaches its own provider is refused
    // (module documentation) instead of finding it missing. Unwind-safe Pass1Guard ensures neither error nor panic
    // leaks the placeholder, replication bit cursor, or shared provider slot if an enable callback already unregistered
    // this consumer.
    let (binding_id, provider_index, saved_next_rep_bit) = {
        let mut held = borrow(&k)?;
        if !held.processes.contains_key(&pid) {
            return Ok(Value::None);
        }
        let bid = held.next_binding_id;
        held.next_binding_id = held.next_binding_id.wrapping_add(1);
        let idx = acquire_provider_slot(&mut held, &path, definition);
        let mut saved_bit = 0u8;
        if let Some(process) = held.processes.get_mut(&pid) {
            saved_bit = process.next_rep_bit;
            let mut seq_rep_bits = Vec::with_capacity(seq_count);
            for _ in 0..seq_count {
                if process.nondeterministic || process.next_rep_bit >= 32 {
                    seq_rep_bits.push(32);
                } else {
                    seq_rep_bits.push(process.next_rep_bit);
                    process.next_rep_bit = process.next_rep_bit.saturating_add(1).min(32);
                }
            }
            process.providers.push(ProviderBinding {
                binding_id: bid,
                path: path.clone(),
                definition,
                provider_index: idx,
                sequence_names,
                seq_enabled: vec![false; seq_count],
                seq_rep_bits,
                seq_conditions,
                pending_seq_updates: Vec::new(),
                provider: None,
            });
        }
        (bid, idx, saved_bit)
    };
    struct Pass1Guard {
        k: Rc<RefCell<Kernel>>,
        pid: i32,
        binding_id: u64,
        provider_index: usize,
        saved_next_rep_bit: u8,
        armed: bool,
    }
    impl Drop for Pass1Guard {
        fn drop(&mut self) {
            if !self.armed {
                return;
            }
            if let Ok(mut held) = self.k.try_borrow_mut() {
                let removed = held
                    .processes
                    .get_mut(&self.pid)
                    .and_then(|process| {
                        process
                            .providers
                            .iter()
                            .position(|b| b.binding_id == self.binding_id && b.provider.is_none())
                            .map(|pos| {
                                process.providers.remove(pos);
                                if pos == process.providers.len() {
                                    process.next_rep_bit = self.saved_next_rep_bit;
                                }
                            })
                    })
                    .is_some();
                if removed {
                    release_provider_slot(&mut held, self.provider_index);
                }
            }
        }
    }
    let mut guard = Pass1Guard {
        k: Rc::clone(&k),
        pid,
        binding_id,
        provider_index,
        saved_next_rep_bit,
        armed: true,
    };
    let result = p.register_consumer(vm).map_err(to_vm);
    if result.is_ok() {
        // Drain any re-entrant sequence enable/disable updates queued during pass 1 while `guard` remains armed so an
        // error during draining removes the `provider: None` placeholder instead of leaking it.
        loop {
            let pending = {
                let mut held = borrow(&k)?;
                held.processes
                    .get_mut(&pid)
                    .and_then(|proc| proc.providers.iter_mut().find(|b| b.binding_id == binding_id))
                    .map(|entry| std::mem::take(&mut entry.pending_seq_updates))
                    .unwrap_or_default()
            };
            if pending.is_empty() {
                break;
            }
            for (seq, desired) in pending {
                p.set_index_enabled(vm, seq, desired).map_err(to_vm)?;
            }
        }
        let enabled_snapshot = p.enabled.clone();
        let mut held = borrow(&k)?;
        if let Some(process) = held.processes.get_mut(&pid)
            && let Some(entry) = process
                .providers
                .iter_mut()
                .find(|b| b.binding_id == binding_id && b.provider.is_none())
        {
            entry.seq_enabled = enabled_snapshot;
            entry.provider = Some(p);
        }
        guard.armed = false;
    } else {
        // Dropping `guard` removes the placeholder and releases `provider_index` ONLY if `pid` still owns it.
        drop(guard);
    }
    result?;
    pawn_providers::update_replicated_snapshot(vm, pid).map_err(|e| match e {
        VmError::NotYet(n) => VmError::NotYet(n.after_partial_writes()),
        other => other,
    })?;
    // Pass 2, after all of pass 1 (NATIVE_BEHAVIOR_KERNEL_PASS2.md section 2.1), with the provider in its slot. Pass 1
    // has written by then (its enable bits, the provider's slot), though not every write moves #518's counters, so a
    // refusal from the commit is always marked "stopped after partial writes" (the hub's ruling on review of #775,
    // item 3), its kind kept.
    pass2::commit(vm, pid, &path, &planned).map_err(|e| match e {
        VmError::NotYet(n) => VmError::NotYet(n.after_partial_writes()),
        other => other,
    })?;
    Ok(Value::None)
}

/// Shared sequence enable/disable routine (#870 §2.2, §2.3, §2.5, §2.6, §4.3):
/// - runs `AlreadyEnabled` when enabling an already-enabled sequence;
/// - runs `BeforeEnable` / `BeforeDisable` on the sequence's top-level `CustomEnableCondition` (vetoing if true);
/// - updates the provider directly via `lend` when idle, or updates `binding.seq_enabled` and queues the transition in
///   `pending_seq_updates` when the provider is lent out / running (draining when `lend` restores the provider);
/// - mirrors the consumer's `ReplicatedBehaviorConsumerState` snapshot on non-client net modes.
pub(super) fn set_sequence_enabled_checked(
    vm: &mut Vm,
    pid: i32,
    slot: usize,
    seq: usize,
    desired: bool,
) -> Result<(), VmError> {
    let info = {
        let k = kernel(vm)?;
        let guard = borrow(&k)?;
        guard.processes.get(&pid).and_then(|proc| {
            let b = proc.providers.get(slot)?;
            let cur = *b.seq_enabled.get(seq)?;
            let cond = b.seq_conditions.get(seq).copied().flatten();
            Some((b.binding_id, b.path.clone(), cur, cond))
        })
    };
    let Some((binding_id, path, cur, top_cond)) = info else {
        return Ok(());
    };
    if cur == desired {
        if desired && let Some(cond) = top_cond {
            pass2::already_enabled(vm, pid, cond)?;
        }
        return Ok(());
    }
    if desired {
        if let Some(cond) = top_cond
            && pass2::before_enable(vm, pid, &path, seq, cond)?
        {
            return Ok(());
        }
    } else if let Some(cond) = top_cond
        && pass2::before_disable(vm, pid, &path, seq, cond)?
    {
        return Ok(());
    }
    // Re-locate slot by binding_id in case a hook mutated providers; apply immediately or queue if lent out (#870 §2.6).
    let live_slot = {
        let k = kernel(vm)?;
        let mut guard = borrow(&k)?;
        let Some(proc) = guard.processes.get_mut(&pid) else {
            return Ok(());
        };
        let Some((cur_slot, entry)) = proc
            .providers
            .iter_mut()
            .enumerate()
            .find(|(_, b)| b.binding_id == binding_id)
        else {
            return Ok(());
        };
        if entry.provider.is_none() {
            if let Some(flag) = entry.seq_enabled.get_mut(seq) {
                *flag = desired;
            }
            entry.pending_seq_updates.push((seq, desired));
            None
        } else {
            Some(cur_slot)
        }
    };
    if let Some(cur_slot) = live_slot {
        lend(vm, pid, cur_slot, |vm, p| p.set_index_enabled(vm, seq, desired).map_err(to_vm))?;
    }
    pawn_providers::update_replicated_snapshot(vm, pid).map_err(|e| match e {
        VmError::NotYet(n) => VmError::NotYet(n.after_partial_writes()),
        other => other,
    })?;
    Ok(())
}

// ChangeBehaviorSequenceActivationStatus(ConsumerHandle, Provider, SequenceName, Action), on a kernel process.
fn change_sequence(c: &mut NativeCall<'_>, pid: i32) -> Result<Value, VmError> {
    if provider_arg(c)?.is_none() {
        return Err(NotYet::not_read(
            "ChangeBehaviorSequenceActivationStatus with a None provider (the lookup is not read)",
            RECORD_SECTION_C,
        )
        .into());
    }
    let name = text(c.vm, c.arg(2)?);
    let action = action_name(c)?;
    let Some(slot) = registered(c, pid)? else {
        return Err(NotYet::not_read(
            "ChangeBehaviorSequenceActivationStatus for a provider the consumer has not registered",
            RECORD_SECTION_C,
        )
        .into());
    };
    let mode = match action.as_str() {
        "change_enable" => Some(true),
        "change_disable" => Some(false),
        "change_toggle" => None,
        other => {
            return Err(error(format!(
                "ChangeBehaviorSequenceActivationStatus: unknown action {other}"
            )));
        }
    };
    let targets: Vec<(u64, usize, bool)> = {
        let k = kernel(c.vm)?;
        let guard = borrow(&k)?;
        let Some(entry) = guard.processes.get(&pid).and_then(|p| p.providers.get(slot)) else {
            return Ok(Value::None);
        };
        entry
            .sequence_names
            .iter()
            .enumerate()
            .filter(|(_, s)| s.eq_ignore_ascii_case(&name))
            .map(|(seq, _)| {
                let desired = mode.unwrap_or_else(|| !entry.seq_enabled.get(seq).copied().unwrap_or(false));
                (entry.binding_id, seq, desired)
            })
            .collect()
    };
    let marks = |vm: &Vm| (vm.space.heap.committed_writes(), vm.rng.draws(), vm.defs.load_transitions(), vm.class_code_loads());
    let before = marks(c.vm);
    for (binding_id, seq, desired) in targets {
        let cur_slot = {
            let k = kernel(c.vm)?;
            let guard = borrow(&k)?;
            guard
                .processes
                .get(&pid)
                .and_then(|p| p.providers.iter().position(|b| b.binding_id == binding_id))
        };
        if let Some(cur_slot) = cur_slot
            && let Err(e) = set_sequence_enabled_checked(c.vm, pid, cur_slot, seq, desired)
        {
            return Err(match e {
                VmError::NotYet(n) if marks(c.vm) != before => n.after_partial_writes().into(),
                other => other,
            });
        }
    }
    Ok(Value::None)
}

/// The action argument's enum value name (lower case), named from the declaration's enum, never by position.
fn action_name(c: &NativeCall<'_>) -> Result<String, VmError> {
    let value = integer(c.arg(3)?);
    let names = c
        .vm
        .function(c.function)
        .and_then(|d| d.params.get(3))
        .and_then(|p| match &p.kind {
            PropKind::Byte { enum_: Some(e) } => c.vm.space.classes.enum_layout(*e),
            _ => None,
        })
        .map(|layout| layout.values().to_vec());
    let Some(names) = names else {
        return Err(NotYet::not_read(
            "the action of ChangeBehaviorSequenceActivationStatus: its declaration names no enum",
            RECORD_SECTION_C,
        )
        .into());
    };
    let name = usize::try_from(value).ok().and_then(|i| names.get(i)).copied();
    match name {
        Some(n) => Ok(c.vm.space.names.text(n).to_ascii_lowercase()),
        None => Err(error(format!(
            "ChangeBehaviorSequenceActivationStatus: action {value} is outside its enum"
        ))),
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------------------------------------------

fn kernel(vm: &Vm) -> Result<Rc<RefCell<Kernel>>, VmError> {
    vm.service::<Kernel>().ok_or_else(|| {
        NotYet::layer_absent(
            "the behavior kernel natives",
            "ow-behavior (kernel::natives::Pack)",
            RECORD,
        )
        .into()
    })
}

fn borrow(k: &Rc<RefCell<Kernel>>) -> Result<std::cell::RefMut<'_, Kernel>, VmError> {
    k.try_borrow_mut()
        .map_err(|_| VmError::ServiceBorrowed("ow_behavior::kernel::natives::Kernel"))
}

/// Read-only preflight check that the behavior [`Kernel`] service is installed and not currently borrowed
/// (matching [`collect`]'s entry checks so callers fail with `LayerAbsent` / `ServiceBorrowed` before writing).
pub(super) fn check_kernel(vm: &Vm) -> Result<(), VmError> {
    let k = kernel(vm)?;
    let _ = borrow(&k)?;
    Ok(())
}

/// `GearboxGlobals.GetBehaviorKernel` on the map route (lane IMPL-SLICE-MAP-WORLD, SLICE_MAPLOAD.md section 3, step 2).
pub const GET_BEHAVIOR_KERNEL: &str = "GearboxFramework.GearboxGlobals.GetBehaviorKernel";
/// The design that gives this native its owner.
pub const RECORD_MAP_ROUTE: &str = "docs/rust-port/SLICE_MAPLOAD.md (section 3, step 2)";

/// Binds `GearboxGlobals.GetBehaviorKernel` for the **map route**, Off only (SLICE_MAPLOAD.md section 3, step 2: this
/// crate is its one owner there). It answers the world's globals object's `TheBehaviorKernel` as stored. The kernel
/// object is not modelled, so that is None, as the mission bridge answers on its own route. With no world globals
/// object it is `NotYet { LayerAbsent }` naming that object, never None. It is not part of [`Pack`]: the mission
/// bridge's own route binds this key itself, and a second binding is refused (`duplicate native registration`), so
/// only the map route's set-up calls this. A package set that does not declare the native gets no binding.
pub fn register_kernel_getter(vm: &mut Vm) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Ok(());
    }
    let Ok(id) = vm.find_function(GET_BEHAVIOR_KERNEL) else {
        return Ok(());
    };
    let Some(key) = vm.function(id).and_then(|d| d.native_key.clone()) else {
        return Ok(());
    };
    vm.register_native(&key, Rc::new(kernel_getter))
}

fn kernel_getter(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let found = ow_attr::api::EvalCx::new(c.vm).world.globals();
    let globals = match found {
        Ok(o) => o,
        Err(e) => {
            return Err(match VmError::from(e) {
                VmError::NotYet(n) if matches!(n.missing, ow_core::Missing::LayerAbsent(_)) => NotYet::layer_absent(
                    "the world's globals object",
                    "the world set-up that makes it (WorldQuery::set_globals)",
                    RECORD_MAP_ROUTE,
                )
                .into(),
                other => other,
            });
        }
    };
    let class = c.vm.space.heap.get(globals)?.class;
    match c.vm.space.prop(class, "TheBehaviorKernel") {
        Some(p) => Ok(c.vm.space.read(globals, PropAddr::scalar(p))?.clone()),
        None => Ok(Value::Object(None)),
    }
}

/// Binds `f` to the native at `path` when the package set declares it native and this pack has not bound it yet.
pub(crate) fn bind(vm: &mut Vm, path: &str, f: NativeFn) -> Result<(), VmError> {
    let Ok(id) = vm.find_function(path) else {
        return Ok(());
    };
    // The VM's own package-qualified identity (case folded), so first-wins here and the VM agree (review r1 of #519,
    // item 3).
    let Some(key) = vm.dispatch_key(id) else {
        return Ok(());
    };
    let k = kernel(vm)?;
    if borrow(&k)?.bound.contains(&key) {
        return Ok(());
    }
    // Another pack's binding of the function is refused here: the kernel natives have one owner.
    vm.register_native_for(id, f)?;
    borrow(&k)?.bound.insert(key);
    Ok(())
}

fn claim_in(k: &mut Kernel, pid: i32, owner: Owner) -> Result<(), VmError> {
    if pid == INVALID_PID {
        return Err(VmError::Registration {
            key: format!("consumer PID {pid}"),
            reason: "the invalid consumer handle cannot be claimed",
        });
    }
    match k.owners.get(&pid) {
        Some(o) if *o == owner => Ok(()),
        Some(_) => Err(VmError::Registration {
            key: format!("consumer PID {pid}"),
            reason: "another owner holds this consumer handle",
        }),
        None => {
            k.owners.insert(pid, owner);
            Ok(())
        }
    }
}

pub(super) fn allocate_kernel_pid(k: &mut Kernel) -> Result<i32, VmError> {
    while let Some(pid) = k.free_pids.pop() {
        if !k.owners.contains_key(&pid) {
            return Ok(pid);
        }
    }
    let mut pid = k.next_pid.max(0);
    while k.owners.contains_key(&pid) {
        pid = pid.checked_add(1).ok_or(VmError::Registration {
            key: "consumer PID".to_string(),
            reason: "no free consumer handle",
        })?;
    }
    k.next_pid = pid.checked_add(1).unwrap_or(i32::MAX);
    Ok(pid)
}

pub(super) fn acquire_provider_slot(k: &mut Kernel, path: &str, definition: ObjRef) -> usize {
    for (idx, slot) in k.providers_table.iter_mut().enumerate() {
        if let Some(entry) = slot.as_mut()
            && entry.definition == definition
        {
            entry.ref_count = entry.ref_count.saturating_add(1);
            return idx;
        }
    }
    let entry = ProviderSlot {
        path: path.to_string(),
        definition,
        ref_count: 1,
    };
    match k.providers_free_list.pop() {
        Some(idx) => {
            k.providers_table[idx] = Some(entry);
            idx
        }
        None => {
            let idx = k.providers_table.len();
            k.providers_table.push(Some(entry));
            idx
        }
    }
}

fn release_provider_slot(k: &mut Kernel, index: usize) {
    let Some(slot) = k.providers_table.get_mut(index) else {
        return;
    };
    let should_free = match slot.as_mut() {
        Some(entry) => {
            entry.ref_count = entry.ref_count.saturating_sub(1);
            entry.ref_count == 0
        }
        None => false,
    };
    if should_free {
        *slot = None;
        k.providers_free_list.push(index);
    }
}

fn free_pid(k: &Kernel, from: i32) -> Result<i32, VmError> {
    let mut pid = from.max(0);
    while k.owners.contains_key(&pid) {
        pid = pid.checked_add(1).ok_or(VmError::Registration {
            key: "consumer PID".to_string(),
            reason: "no free consumer handle",
        })?;
    }
    Ok(pid)
}

/// The `PID` of a consumer handle struct, `None` for anything else.
fn handle_pid(vm: &Vm, handle: &Value) -> Option<i32> {
    match provider::field(&vm.space, handle, "PID")? {
        Value::Int(i) => Some(*i),
        Value::Byte(b) => Some(i32::from(*b)),
        _ => None,
    }
}

/// `handle`, a consumer handle struct, with its `PID` field set to `pid` (used by `pawn_providers`).
pub(super) fn with_pid(vm: &Vm, mut handle: Value, pid: i32) -> Result<Value, VmError> {
    let index = vm.space.names.find("PID").and_then(|id| {
        let ty = handle.as_struct()?.ty;
        vm.space.classes.struct_layout(ty)?.field(id).map(|(i, _)| i)
    });
    let slot = index
        .and_then(|i| usize::try_from(i).ok())
        .and_then(|i| handle.struct_mut()?.fields.get_mut(i));
    match slot {
        Some(slot) => *slot = Value::Int(pid),
        None => return Err(error("a consumer handle that is no struct with a PID".to_string())),
    }
    Ok(handle)
}

/// Validates that `handle` is the canonical `BehaviorConsumerHandle` struct declared as parameter 0 of `c.function`,
/// with a scalar `Int` `PID` field (`array_dim == 1`), and returns `(current_pid, handle_with_new_pid)`.
fn check_and_replace_handle_pid(
    c: &NativeCall<'_>,
    mut handle: Value,
    new_pid: i32,
) -> Result<(i32, Value), VmError> {
    let expected_ty = match c
        .vm
        .function(c.function)
        .and_then(|d| d.params.first())
        .map(|p| (&p.kind, p.array_dim))
    {
        Some((PropKind::Struct(ty), 1)) => *ty,
        _ => {
            return Err(error(
                "ForceUnregisterBehaviorConsumer declares no scalar BehaviorConsumerHandle struct parameter"
                    .to_string(),
            ));
        }
    };
    let Some(ty) = handle.as_struct().map(|s| s.ty) else {
        return Err(error(
            "ForceUnregisterBehaviorConsumer: argument 0 is not a BehaviorConsumerHandle struct".to_string(),
        ));
    };
    if ty != expected_ty {
        return Err(error(
            "ForceUnregisterBehaviorConsumer: argument 0 struct type does not match BehaviorConsumerHandle".to_string(),
        ));
    }
    let pid_name = c
        .vm
        .space
        .names
        .find("PID")
        .ok_or_else(|| error("BehaviorConsumerHandle declares no PID field".to_string()))?;
    let layout = c
        .vm
        .space
        .classes
        .struct_layout(ty)
        .ok_or_else(|| error("BehaviorConsumerHandle struct has no layout".to_string()))?;
    let (idx, decl) = layout
        .field(pid_name)
        .ok_or_else(|| error("BehaviorConsumerHandle declares no PID field".to_string()))?;
    if !matches!(decl.kind, PropKind::Int) || decl.array_dim != 1 {
        return Err(error(format!(
            "BehaviorConsumerHandle.PID must be a scalar Int (array_dim == 1), found {:?} dim {}",
            decl.kind, decl.array_dim
        )));
    }
    let slot_idx = usize::try_from(idx)
        .map_err(|_| error("BehaviorConsumerHandle.PID has an invalid slot index".to_string()))?;
    let fields = &mut handle
        .struct_mut()
        .ok_or_else(|| error("BehaviorConsumerHandle is not a struct".to_string()))?
        .fields;
    let slot = fields
        .get_mut(slot_idx)
        .ok_or_else(|| error("BehaviorConsumerHandle missing PID slot".to_string()))?;
    let current_pid = match slot {
        Value::Int(i) => *i,
        other => {
            return Err(error(format!(
                "BehaviorConsumerHandle.PID holds {}, expected Int",
                other.kind_name()
            )));
        }
    };
    *slot = Value::Int(new_pid);
    Ok((current_pid, handle))
}

/// The handle the native returns: its declared result type's default, with `PID` set.
fn handle_value(c: &NativeCall<'_>, pid: i32) -> Result<Value, VmError> {
    let kind = c
        .vm
        .function(c.function)
        .and_then(|d| d.result.as_ref())
        .map(|r| r.kind.clone())
        .ok_or_else(|| error("RegisterBehaviorConsumer declares no result".to_string()))?;
    let mut handle = c
        .vm
        .space
        .classes
        .default_value(&kind)
        .map_err(ow_object::heap::HeapError::from)?;
    let index = c.vm.space.names.find("PID").and_then(|id| {
        let ty = handle.as_struct()?.ty;
        c.vm.space.classes.struct_layout(ty)?.field(id).map(|(i, _)| i)
    });
    let slot = index
        .and_then(|i| usize::try_from(i).ok())
        .and_then(|i| handle.struct_mut()?.fields.get_mut(i));
    match slot {
        Some(slot) => *slot = Value::Int(pid),
        None => {
            return Err(error(
                "RegisterBehaviorConsumer's result is no struct with a PID".to_string(),
            ));
        }
    }
    Ok(handle)
}

/// The provider definition argument (index 1), loaded; `None` for a None object.
fn provider_arg(c: &mut NativeCall<'_>) -> Result<Option<ObjRef>, VmError> {
    if c.arg_count() < 2 {
        return Ok(None);
    }
    let o = match c.arg(1)? {
        Value::Object(o) => *o,
        _ => None,
    };
    if let Some(o) = o
        && c.vm.defs.is_unloaded(&c.vm.space, o)
    {
        let r = c.vm.defs.ensure_loaded(&mut c.vm.space, o);
        let log = c.vm.defs.take_log();
        c.vm.log.extend(log);
        r.map_err(VmError::Def)?;
    }
    Ok(o)
}

/// The slot of the provider argument among process `pid`'s providers, by stock path (as the C++ compares).
fn registered(c: &mut NativeCall<'_>, pid: i32) -> Result<Option<usize>, VmError> {
    let Some(definition) = provider_arg(c)? else {
        return Ok(None);
    };
    let path = stock_path(c.vm, definition).map_err(to_vm)?;
    let k = kernel(c.vm)?;
    let k = borrow(&k)?;
    Ok(k.processes.get(&pid).and_then(|p| {
        p.providers
            .iter()
            .position(|b| b.definition == definition)
            .or_else(|| p.providers.iter().position(|b| b.path == path))
    }))
}

/// Runs `f` on provider `slot` of process `pid`, taken out of its slot, and puts it back (dropped if the process
/// went away meanwhile).
fn lend<T>(
    vm: &mut Vm,
    pid: i32,
    slot: usize,
    f: impl FnOnce(&mut Vm, &mut Provider) -> Result<T, VmError>,
) -> Result<T, VmError> {
    let k = kernel(vm)?;
    let taken = borrow(&k)?
        .processes
        .get_mut(&pid)
        .and_then(|p| p.providers.get_mut(slot))
        .and_then(|b| b.provider.take().map(|p| (b.binding_id, p)));
    let Some((binding_id, p)) = taken else {
        return Err(NotYet::not_read(
            "a kernel native reaching a provider whose behavior is running (re-entrant use is not modelled)",
            RECORD,
        )
        .into());
    };
    struct Restore {
        k: Rc<RefCell<Kernel>>,
        pid: i32,
        binding_id: u64,
        provider: Option<Provider>,
    }
    impl Drop for Restore {
        fn drop(&mut self) {
            if let Some(p) = self.provider.take()
                && let Ok(mut guard) = self.k.try_borrow_mut()
                && let Some(entry) = guard
                    .processes
                    .get_mut(&self.pid)
                    .and_then(|q| q.providers.iter_mut().find(|b| b.binding_id == self.binding_id))
                && entry.provider.is_none()
            {
                entry.seq_enabled = p.enabled.clone();
                entry.provider = Some(p);
            }
        }
    }
    let mut restore = Restore {
        k: Rc::clone(&k),
        pid,
        binding_id,
        provider: Some(p),
    };
    let result = {
        let Some(provider_ref) = restore.provider.as_mut() else {
            return Err(error("lend: provider missing before invocation".to_string()));
        };
        f(vm, provider_ref)
    };
    if result.is_ok() {
        // Drain any re-entrant sequence enable/disable updates queued while the provider was lent out (#870 §2.6).
        loop {
            let pending = {
                let mut guard = borrow(&k)?;
                guard
                    .processes
                    .get_mut(&pid)
                    .and_then(|q| q.providers.iter_mut().find(|b| b.binding_id == binding_id))
                    .map(|entry| std::mem::take(&mut entry.pending_seq_updates))
                    .unwrap_or_default()
            };
            if pending.is_empty() {
                break;
            }
            let Some(provider_ref) = restore.provider.as_mut() else {
                break;
            };
            for (seq, desired) in pending {
                provider_ref.set_index_enabled(vm, seq, desired).map_err(to_vm)?;
            }
        }
    }
    drop(restore);
    result
}

/// The VM's unbound-native behaviour for this call (the stub policy, `Vm::stub`): what the call got before the pack.
fn unbound(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let decl = c.vm.function(c.function);
    let key = decl
        .and_then(|d| d.native_key.clone())
        .unwrap_or_default();
    let result = decl.and_then(|d| d.result.as_ref()).map(|r| r.kind.clone());
    if !c.vm.stub_policy.allows_stub(&key) {
        return Err(VmError::UnboundNative(key));
    }
    c.vm.log.push(format!("UNIMPLEMENTED {key}"));
    match result {
        Some(kind) => Ok(c
            .vm
            .space
            .classes
            .default_value(&kind)
            .map_err(ow_object::heap::HeapError::from)?),
        None => Ok(Value::None),
    }
}

/// The C++ `Value::integer()` of the arguments read here.
fn integer(v: &Value) -> i64 {
    match v {
        Value::Int(i) => i64::from(*i),
        Value::Byte(b) => i64::from(*b),
        Value::Bool(b) => i64::from(*b),
        Value::Float(f) => i64::from(ow_core::num::trunc_i64_wrap_i32(f64::from(*f))),
        _ => 0,
    }
}

/// A name or string argument's text (anything else: empty).
fn text(vm: &Vm, v: &Value) -> String {
    match v {
        Value::Name(n) => vm.space.names.text(*n).into_owned(),
        Value::Str(s) => s.to_string(),
        _ => String::new(),
    }
}

fn error(message: String) -> VmError {
    VmError::Script {
        function: "behavior kernel".to_string(),
        message,
    }
}

fn to_vm(e: BehaviorError) -> VmError {
    match e {
        BehaviorError::Vm(v) => v,
        other => error(other.to_string()),
    }
}
