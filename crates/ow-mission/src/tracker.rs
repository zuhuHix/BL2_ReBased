//! Owner: lane W6-MISSION. The mission tracker: one installed `MissionDefinition` run by its own behavior provider (the
//! port of `src/mission.cpp`, `vm::MissionSystem`). AI-assisted (Claude Code).
//!
//! **What is data and what is native.** `MissionTracker`'s functions and the mission behaviors that matter here
//! (`Behavior_AdvanceObjectiveSet`, `Behavior_MissionRemoteEvent`, `Behavior_UpdateMissionObjective`,
//! `Behavior_ChangeRemoteBehaviorSequenceState`) are native in this build; there is no script to run. What the game
//! stores is data: a `MissionDefinition` with objective sets and objectives, and a `BehaviorProviderDefinition` whose
//! sequences hold named events, behaviors and packed output links. [`MissionSystem`] is the native executor for that
//! data: the objective sets and objectives are read from the package, the provider runs on the behavior kernel of
//! `ow-behavior` (W5-BEHAVIOR), and this file supplies the tracker rules and the four mission behaviors.
//!
//! **The rules** follow docs/verification/NATIVE_MISSION_DISPATCH.md section B, read from native code, and the bridge
//! note NATIVE_MISSION_SCRIPT_BRIDGE.md for the script hooks. All of them are **UNVERIFIED in the running game**,
//! except the lent weapon's place in the status routine, which was observed (FIRE_MISSION_GOLDEN_TRACE.md, lane L2):
//! - B1, objective updates: queued and applied in order (one raised while another is applied waits its turn); refused
//!   unless the mission is Active and the objective is in the active set and below its count; a bit-mask objective
//!   (`bRememberItemsWithinObjective`) ORs the bit in and a zero bit is refused; every accepted update fires the
//!   objective's event with link id 3, and the update that reaches `ObjectiveCount` completes it, runs the set
//!   evaluation and only then fires id 2.
//! - B2, set evaluation: a complete set fires id 5 once, then `bCanCompleteMission` -> ReadyToTurnIn, else
//!   `bAutoEnableNextSet` -> `NextSet`; a `bCanCompleteMission` set whose remaining objectives are all optional makes
//!   the mission ReadyToTurnIn.
//! - B3, set activation: only the active set's `NextSet`, or the `InitialObjectiveSet` while no set is active; refused
//!   when ReadyToTurnIn or Complete; fires the set's event with id 4, then the B2 evaluation when the set can complete
//!   the mission.
//! - B4, status: Active only from NotStarted, ReadyToTurnIn only from Active, Complete only from ReadyToTurnIn; each
//!   change fires `Default` with id 6 + the `EMissionStatus` number; `RunMissionCustomEvent` fires id 0 unless
//!   Complete. Which runs first at acceptance, the status event or the initial set, was not settled: status first.
//! - B6, availability: every dependency complete, and the `ObjectiveDependency` objective Complete (or Active, for an
//!   Active dependency).
//! - B7, link ids: 2 objective completed, 3 objective progress, 4 set activated, 5 set completed, 6 + status, 12
//!   kickoff, 13 kickoff dialog only, 14 turn-in.
//!
//! **Not modelled, as in the C++:** `RequiredObjectivesComplete` and `Failed`, the level-load replay (B5), blocking
//! sets, `ObjectiveCleared`. Four more the C++ also does not model answer `NotYet` in `ParityMode::Off` where the data
//! shows them, decided before anything changes, and keep the C++ behaviour in `ParityMode::Reference` (architecture R3;
//! decision 2026-11-15-34): a collection or branching objective set (refused at construction), `bRepeatable` on a
//! Complete mission (`can_start`), and a plot-critical activation that finds a pending kickoff record. The lent
//! weapon's grant and removal follow the bridge note in Off mode (decision 2026-11-16-81: granted inside Active only
//! when the mission has a `GameStageRegion`, removed inside Complete when it has a `MissionWeapon`) and the C++ in
//! Reference.
//!
//! **The dialog** (lane W5-DIALOG, `crate::dialog`, decision 2026-11-15-32). As the C++ tracker owns its
//! `DialogSystem`, each [`MissionSystem`] owns one `Rc<RefCell<DialogSystem>>` over the mission's package
//! ([`MissionSystem::dialog`]): `dialog::handler` runs `GearboxFramework.Behavior_TriggerDialogEvent` on the mission's
//! own provider, the provider's time hook advances the dialog clock to the kernel's time (the frame's time without a
//! provider), the status routine sets the tracked mission's priority floor (`MissionDialogGroup`, `bPlotCritical`)
//! while Active or ReadyToTurnIn, and every line the dialog chooses is a `Dialog` effect (`a` tag, `b` group, `c` talker,
//! `detail` `act=..;ak=..;talker=echo|pawn;outcome=..;line=<id>`). The script bridge's dialog-component native uses
//! the same `Rc`, so the dialog state is not split in two (decision 2026-11-15-34, addendum).
//!
//! **Re-entrancy.** The C++ tracker is re-entrant: a behavior handler calls back into the tracker, which fires more
//! events on the same provider; a script hook calls natives that read or change the tracker. Here the state is behind
//! a `RefCell` borrowed only for short scopes (never across a provider call, a hook or a script call), and the
//! provider lives in a slot it is taken out of while it runs. A handler lends the running provider back to the slot
//! for as long as it calls out ([`lend`]), so whatever the handler reaches (the tracker, a hook, a native reached
//! from script) finds it there and nests its call on it, depth-first, as the C++ does. [`PROVIDER_BUSY`] is the
//! refusal for a call that finds the slot empty, which no path of this crate produces.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::{Rc, Weak};

use ow_behavior::kernel::{BehaviorId, Provider};
use ow_behavior::provider::{
    BehaviorError, class_path_of, enum_names, object_name, provider_path_leaf, stock_path,
};
use ow_behavior::registry::Handler;
use ow_core::{DetMap, DetSet, NotYet, PackageName, ParityMode};
use ow_defs::store::DefError;
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{ObjRef, PropAddr};
use ow_object::prefix::PropertyPrefix;
use ow_object::value::Value;
use ow_vm::api::Vm;
use ow_vm::error::VmError;

use crate::dialog::{self, DialogSystem, Line};

pub mod kill_credit;

#[cfg(test)]
mod tests;

/// The record of the tracker rules.
pub const RECORD: &str = "NATIVE_MISSION_DISPATCH.md section B";

/// The record of the bridge's rules the tracker applies (availability, the lent weapon).
pub const BRIDGE_RECORD: &str = "NATIVE_MISSION_SCRIPT_BRIDGE.md";

/// The `NotYet` text of a nested event the Rust tracker cannot reach (module documentation, "Re-entrancy").
pub const PROVIDER_BUSY: &str =
    "a mission provider call while the provider is running and not lent to its slot (the C++ nests it)";

/// Maximum objective updates drained synchronously per [`MissionSystem::update`] call (re-entrancy loop guard).
pub const MAX_OBJECTIVE_UPDATE_DRAIN: usize = 1024;

/// Explicit opt-in `ParityMode::Off` fallback permitting unknown `MissionObjectiveSetDefinition` subclasses to load
/// as standard objective sets with a telemetry log line (UNVERIFIED in game).
/// `ParityMode::Reference` refuses enablement with `VmError::Registration`.
#[derive(Debug, Clone, Copy, Default)]
pub struct UnknownObjectiveSetFallbackOff;

/// Enables [`UnknownObjectiveSetFallbackOff`] in `ParityMode::Off`. Refused in `ParityMode::Reference` (and on
/// duplicate enablement) with `VmError::Registration`.
pub fn enable_unknown_objective_set_fallback_off(vm: &mut Vm) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Err(VmError::Registration {
            key: "UnknownObjectiveSetFallbackOff".to_string(),
            reason: "unknown objective-set Off fallback is Off-only; Reference keeps its C++ behaviour",
        });
    }
    vm.add_service(UnknownObjectiveSetFallbackOff)?;
    vm.log.push(
        "harness input: unknown objective-set Off fallback enabled (treats unknown subclasses as standard sets; UNVERIFIED)"
            .to_string(),
    );
    Ok(())
}

/// The class every mission definition is (exactly, as the C++ compares it).
pub const MISSION_CLASS: &str = "WillowGame.MissionDefinition";

/// The primary objective-set class (`WillowGame.MissionObjectiveSetDefinition`).
pub const OBJECTIVE_SET_CLASS: &str = "WillowGame.MissionObjectiveSetDefinition";

/// Collection objective-set class (`WillowGame.MissionObjectiveSetCollectionDefinition`, up to 4 sub-sets in Off).
pub const COLLECTION_SET_CLASS: &str = "WillowGame.MissionObjectiveSetCollectionDefinition";

/// Branching objective-set class (`WillowGame.MissionObjectiveSetBranchingDefinition`, `BranchedObjectiveDefinitions` in Off).
pub const BRANCHING_SET_CLASS: &str = "WillowGame.MissionObjectiveSetBranchingDefinition";

/// Maximum synchronous nesting depth for objective-set / sub-set transitions (`activate_set` / `advance_sub_set`) so a
/// cyclic `NextSet` chain driven by callbacks cannot overflow the Rust call stack under the provider execution budget.
const MAX_SET_TRANSITION_DEPTH: usize = 64;

/// The errors are the behavior crate's: the VM, the store, a package read, or a C++ `RuntimeError` text.
pub type MissionError = BehaviorError;

/// Mission event link ids (B7, UNVERIFIED).
pub mod link {
    pub const CUSTOM: i32 = 0;
    pub const OBJECTIVE_COMPLETED: i32 = 2;
    pub const OBJECTIVE_PROGRESS: i32 = 3;
    pub const SET_ACTIVATED: i32 = 4;
    pub const SET_COMPLETED: i32 = 5;
    pub const COLLECTION_COMPLETED: i32 = 6;
    pub const STATUS_BASE: i32 = 6;
    pub const KICKOFF: i32 = 12;
    pub const KICKOFF_DIALOG_ONLY: i32 = 13;
    pub const TURN_IN: i32 = 14;
}

/// The tracker states (`int(status)` is [`Status::index`]; `Failed` is Off-only).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Status {
    NotStarted,
    Active,
    ReadyToTurnIn,
    Complete,
    Failed,
}

impl Status {
    /// The C++ enum value `int(status)` (0..=3, and 4 for Off `Failed`), what `--mission-run` prints and the save keeps.
    pub fn index(self) -> u8 {
        match self {
            Status::NotStarted => 0,
            Status::Active => 1,
            Status::ReadyToTurnIn => 2,
            Status::Complete => 3,
            Status::Failed => 4,
        }
    }

    /// The `EMissionStatus` number the script sees (NotStarted 0, Active 1, ReadyToTurnIn 3, Complete 4, Failed 5;
    /// RequiredObjectivesComplete 2 is not modelled).
    pub fn number(self) -> u8 {
        match self {
            Status::NotStarted => 0,
            Status::Active => 1,
            Status::ReadyToTurnIn => 3,
            Status::Complete => 4,
            Status::Failed => 5,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Status::NotStarted => "NotStarted",
            Status::Active => "Active",
            Status::ReadyToTurnIn => "ReadyToTurnIn",
            Status::Complete => "Complete",
            Status::Failed => "Failed",
        }
    }

    fn from_index(i: u8) -> Option<Status> {
        Some(match i {
            0 => Status::NotStarted,
            1 => Status::Active,
            2 => Status::ReadyToTurnIn,
            3 => Status::Complete,
            4 => Status::Failed,
            _ => return None,
        })
    }
}

/// What the host must do or show, in order (the C++ `Effect::Kind`). Nothing here has been executed by the tracker.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EffectKind {
    /// `a` = the event name.
    RemoteEvent,
    /// A line the mission's dialog chose (`Behavior_TriggerDialogEvent` or the director's `TriggerEvent`): `a` tag, `b`
    /// group, `c` talker, `detail` the C++ text.
    Dialog,
    /// `a` = provider path leaf, `b` = sequence, `c` = action (`CHANGE_Enable` / `Disable` / `Toggle`).
    SetSequence,
    /// `a` = the set's name.
    ObjectiveSetActive,
    /// `a` = the objective's name.
    ObjectiveComplete,
    /// `a` = the status name.
    StatusChanged,
    /// `a` = the XP attribute path of the reward.
    Reward,
    /// `a` = the `MissionWeaponBalanceDefinition` path.
    MissionWeaponGranted,
    MissionWeaponRemoved,
    /// `a` = the objective's name, `b` = its new count.
    ObjectiveUpdated,
    /// The tag raised on the director's dialog component by `PlayMissionTurnedInDialog` (`a` tag, `b` speaker, `c`
    /// the other object's class).
    TurnInDialog,
    /// The tag raised when the player's use of the director ends (same fields).
    DismissalDialog,
    /// The director's mission screen closed (`a` = the director's path).
    InterfaceClosed,
    /// The reward page waits for the player (`a` = the mission's path).
    RewardPage,
    /// The player confirmed it (`a` = the mission's path).
    RewardReceived,
}

impl EffectKind {
    /// The `--mission-run` JSON name.
    pub fn json_name(self) -> &'static str {
        match self {
            EffectKind::RemoteEvent => "remote_event",
            EffectKind::Dialog => "dialog",
            EffectKind::SetSequence => "set_sequence",
            EffectKind::ObjectiveSetActive => "objective_set_active",
            EffectKind::ObjectiveComplete => "objective_complete",
            EffectKind::StatusChanged => "status",
            EffectKind::Reward => "reward",
            EffectKind::MissionWeaponGranted => "mission_weapon_granted",
            EffectKind::MissionWeaponRemoved => "mission_weapon_removed",
            EffectKind::ObjectiveUpdated => "objective_updated",
            EffectKind::TurnInDialog => "turn_in_dialog",
            EffectKind::DismissalDialog => "dismissal_dialog",
            EffectKind::InterfaceClosed => "interface_closed",
            EffectKind::RewardPage => "reward_page",
            EffectKind::RewardReceived => "reward_received",
        }
    }
}

/// One effect: its kind, three texts, the tracker's time when it was raised, and a detail text (dialog only).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct Effect {
    pub kind: EffectKind,
    pub a: String,
    pub b: String,
    pub c: String,
    pub time: f64,
    pub detail: String,
}

/// The active set's objectives as the HUD's mission tracker lists them (HUD_PARITY.md, "Mission tracker",
/// UNVERIFIED): the objective's name, its `ProgressMessage`, whether it is complete and optional, and its
/// `ObjectiveCount`.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrackerLine {
    pub name: String,
    pub message: String,
    pub complete: bool,
    pub optional: bool,
    pub count: i32,
}

/// The tracker's observer notifications (NATIVE_BEHAVIOR_POPULATION.md section A, UNVERIFIED). `LevelLoad` is raised
/// by an observer's owner when it registers; `ObjectiveCleared` is not modelled.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Notification {
    LevelLoad,
    StatusChanged,
    ObjectiveSetChanged,
    ObjectiveUpdated,
    ObjectiveCleared,
    ObjectiveComplete,
}

/// Called with the new `EMissionStatus` number inside the status routine (after the state changed, before the
/// observers and the `Default` event). The script bridge runs `UpdateMissionStatus` here.
///
/// A hook's error unwinds the status routine at once: nothing after the hook runs (the script bridge's "stopped after
/// partial writes", review r2 of #439).
pub type StatusHook = Rc<dyn Fn(&mut Vm, u8) -> Result<(), MissionError>>;
/// Called when the tracker tick consumes the pending kickoff record, before the kickoff event.
pub type KickoffHook = Rc<dyn Fn(&mut Vm) -> Result<(), MissionError>>;
/// Called with each observer notification, after the tracker changed its own state.
pub type NotifyHook = Rc<dyn Fn(&mut Vm, Notification) -> Result<(), MissionError>>;
/// Called after an applied objective update (after the observers, before the objective's id-3 event) with the
/// objective's path and the bit.
pub type ObjectiveHook = Rc<dyn Fn(&mut Vm, &str, i32) -> Result<(), MissionError>>;

#[derive(Default, Clone)]
struct Hooks {
    status: Option<StatusHook>,
    kickoff: Option<KickoffHook>,
    notify: Option<NotifyHook>,
    objective: Option<ObjectiveHook>,
}

/// Pending kickoff record (`MissionTracker.PendingMissionKickoff`, UNVERIFIED).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PendingKickoff {
    pub mission: Option<ObjRef>,
    pub player: Option<ObjRef>,
    pub from_activation: bool,
}

/// Guards evaluated by [`MissionSystem::set_active_mission`] (`NATIVE_MISSION_KILL_CREDIT_AND_SECOND_WIND.md`
/// sections 2.4.2 and 4.1(2), and `NATIVE_MISSION_SCRIPT_BRIDGE.md`, "Kickoff after acceptance", UNVERIFIED).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ActiveMissionGuards {
    /// Whether the tracker has authority (`Role == ROLE_Authority`).
    pub is_authority: bool,
    /// Whether the tracker already has a tracked mission when `SetActiveMission` runs.
    pub has_tracked_mission: bool,
    /// Outcome of the non-plot-critical / non-activation player-level early-exit gate when a tracked mission already
    /// exists: `Some(true)` exits early, `Some(false)` passes, `None` refuses with `NotYet { NotRead }` if reached.
    pub player_level_early_exit: Option<bool>,
}

impl Default for ActiveMissionGuards {
    fn default() -> Self {
        Self {
            is_authority: true,
            has_tracked_mission: false,
            player_level_early_exit: None,
        }
    }
}

#[derive(Debug, Clone)]
struct ObjectiveSet {
    obj: ObjRef,
    path: String,
    name: String,
    next: String,
    cls: String,
    can_complete: bool,
    auto_next: bool,
    objectives: Vec<String>,
    objective_paths: Vec<String>,
    objective_refs: Vec<ObjRef>,
    branched_objectives: Vec<String>,
    branched_objective_paths: Vec<String>,
    branched_objective_refs: Vec<ObjRef>,
    sub_sets: Vec<String>,
    raw_sub_set_count: usize,
}

impl ObjectiveSet {
    fn all_objective_entries(&self) -> impl Iterator<Item = (&str, &str, ObjRef)> {
        self.objectives
            .iter()
            .zip(self.objective_paths.iter())
            .zip(self.objective_refs.iter())
            .map(|((n, p), &r)| (n.as_str(), p.as_str(), r))
            .chain(
                self.branched_objectives
                    .iter()
                    .zip(self.branched_objective_paths.iter())
                    .zip(self.branched_objective_refs.iter())
                    .map(|((n, p), &r)| (n.as_str(), p.as_str(), r)),
            )
    }
}

#[derive(Debug, Clone, Default)]
struct Objective {
    path: String,
    stat_id: String,
    message: String,
    count: i32,
    mask: bool,
    optional: bool,
}

/// The mission's data, read once.
#[derive(Debug, Clone, Default)]
struct Data {
    path: String,
    name: String,
    giver: String,
    turn_in: String,
    weapon: String,
    description: String,
    xp_attribute: String,
    summary: String,
    turn_in_description: String,
    plot_critical: bool,
    /// `MissionDefinition.bRepeatable`.
    repeatable: bool,
    /// `MissionDefinition.MissionDialogGroup`'s path ("" when none): the tracked mission's dialog floor.
    dialog_group: String,
    dependencies: Vec<String>,
    sets: Vec<ObjectiveSet>,
    /// By objective name, in key order (the C++ `std::map`).
    objectives: DetMap<String, Objective>,
    initial_set: String,
    weapon_objective: String,
    /// Whether the mission names a `GameStageRegion` (the lent weapon's grant condition, Off mode).
    stage_region: bool,
    dependency_objective: String,
    activate_initial_set: bool,
    dependency_active: bool,
}

impl Data {
    fn find_set(&self, path: &str) -> Option<&ObjectiveSet> {
        self.sets.iter().find(|s| s.path == path)
    }
}

/// The mission's run state.
#[derive(Debug, Clone, Default)]
struct State {
    status: Option<Status>,
    active_set: String,
    active_sub_sets: Vec<String>,
    progress: DetMap<String, i32>,
    completed_objectives: DetSet<String>,
    completed_sets: DetSet<String>,
    /// Collection sets whose id 6 (`COLLECTION_COMPLETED`) dispatch is currently on the call stack (RAII guard).
    in_flight_collection_completed: DetSet<String>,
    updates: VecDeque<(String, i32)>,
    draining: bool,
    kickoff_pending: bool,
    kickoff_from_activation: bool,
    kickoff_mission: Option<ObjRef>,
    kickoff_player: Option<ObjRef>,
    heard_kickoff: bool,
    blocked_missions: DetSet<String>,
    global_blocker: Option<String>,
    kill_stats: kill_credit::KillStatMultimap,
    effects: Vec<Effect>,
    now: f64,
    errors: Vec<String>,
}

struct Inner {
    data: Data,
    definition: ObjRef,
    parity: ParityMode,
    state: RefCell<State>,
    /// The provider, out of its slot while it runs.
    provider: RefCell<Option<Provider>>,
    has_provider: bool,
    /// The provider was lost by a failed lend ([`lend`]): every later call is refused.
    lost: Cell<bool>,
    /// Current synchronous nesting depth inside `activate_set` / `advance_sub_set` (restored by RAII guard).
    transition_depth: Cell<usize>,
    hooks: RefCell<Hooks>,
    /// The mission's dialog, shared with the script bridge's dialog-component native (module documentation).
    dialog: Rc<RefCell<DialogSystem>>,
}

struct TransitionDepthGuard<'a> {
    cell: &'a Cell<usize>,
}

impl Drop for TransitionDepthGuard<'_> {
    fn drop(&mut self) {
        self.cell.set(self.cell.get().saturating_sub(1));
    }
}

struct InFlightCollectionGuard<'a> {
    state: &'a RefCell<State>,
    set_path: String,
}

impl Drop for InFlightCollectionGuard<'_> {
    fn drop(&mut self) {
        self.state
            .borrow_mut()
            .in_flight_collection_completed
            .remove(&self.set_path);
    }
}

/// One mission and its provider (module documentation). Cheap to clone: every clone is the same mission.
#[derive(Clone)]
pub struct MissionSystem {
    inner: Rc<Inner>,
}

impl std::fmt::Debug for MissionSystem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MissionSystem")
            .field("path", &self.inner.data.path)
            .field("status", &self.status())
            .finish_non_exhaustive()
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Reading the data the C++ way
// ---------------------------------------------------------------------------------------------------------------

/// The value of property `name` of `o` (element 0), or `None` when its class declares no such property (the C++
/// `Runtime::property` returning null).
pub(crate) fn prop(space: &ObjectSpace, o: ObjRef, name: &str) -> Result<Option<Value>, MissionError> {
    let class = space.heap.get(o)?.class;
    match space.prop(class, name) {
        Some(p) => Ok(Some(space.read(o, PropAddr::scalar(p))?.clone())),
        None => Ok(None),
    }
}

/// Field `name` of a struct value, or `None` (the C++ `Value::field`). For a static-array field this is its first
/// entry; [`field_value`] gives the whole array.
pub(crate) fn field<'v>(space: &ObjectSpace, v: &'v Value, name: &str) -> Option<&'v Value> {
    let s = v.as_struct()?;
    let id = space.names.find(name)?;
    let (entry, _) = space.classes.struct_layout(s.ty)?.field(id)?;
    s.fields.get(entry as usize)
}

/// Field `name` of a struct value as the C++ field holds it: a static-array field (`array_dim` above 1) is its
/// entries as an array value, any other field its value.
pub(crate) fn field_value(space: &ObjectSpace, v: &Value, name: &str) -> Option<Value> {
    let s = v.as_struct()?;
    let id = space.names.find(name)?;
    let (entry, decl) = space.classes.struct_layout(s.ty)?.field(id)?;
    let first = entry as usize;
    match usize::try_from(decl.array_dim) {
        Ok(dim) if dim > 1 => Some(Value::array(s.fields.get(first..first.checked_add(dim)?)?.to_vec())),
        _ => s.fields.get(first).cloned(),
    }
}

/// The C++ `Value::integer()`: ints, bytes and bools as they are, floats truncated to 32 bits (N5), else 0.
pub(crate) fn integer(v: &Value) -> i64 {
    match v {
        Value::Int(i) => i64::from(*i),
        Value::Byte(b) => i64::from(*b),
        Value::Bool(b) => i64::from(*b),
        // The C++ casts the float to int64_t; trunc_i64_wrap_i32 is that cast kept to 32 bits, which every field read
        // here (counts, enum bytes, flags) fits.
        Value::Float(f) => i64::from(ow_core::num::trunc_i64_wrap_i32(f64::from(*f))),
        _ => 0,
    }
}

/// [`integer`] as the 32-bit int every value it reads already is (the C++ `int(v.integer())`).
pub(crate) fn integer32(v: &Value) -> i32 {
    match v {
        Value::Int(i) => *i,
        Value::Byte(b) => i32::from(*b),
        Value::Bool(b) => i32::from(*b),
        Value::Float(f) => ow_core::num::trunc_i64_wrap_i32(f64::from(*f)),
        _ => 0,
    }
}

/// The C++ `->s` of a string or name value (anything else: empty).
pub(crate) fn text(space: &ObjectSpace, v: Option<&Value>) -> String {
    match v {
        Some(Value::Name(n)) => space.names.text(*n).into_owned(),
        Some(Value::Str(s)) => s.to_string(),
        _ => String::new(),
    }
}

/// The stock path of an object value (the C++ `refPath`): `""` for None, a non-object value, or an object read from
/// no package.
pub(crate) fn ref_path(vm: &Vm, v: Option<&Value>) -> Result<String, MissionError> {
    match v {
        Some(Value::Object(Some(o))) => stock_path(vm, *o),
        _ => Ok(String::new()),
    }
}

/// The object an object value names, loaded when it is a definition of the store (the C++ `load`, which
/// instantiates an export): `None` for None, a non-object value or an object made at run time.
pub(crate) fn load_ref(vm: &mut Vm, v: Option<&Value>) -> Result<Option<ObjRef>, MissionError> {
    let Some(Value::Object(Some(o))) = v else {
        return Ok(None);
    };
    match vm.space.heap.get(*o)?.origin {
        Origin::Export { .. } | Origin::Resource { .. } => {
            let done = vm.defs.ensure_loaded(&mut vm.space, *o);
            let log = vm.defs.take_log();
            vm.log.extend(log);
            done.map_err(VmError::Def)?;
            Ok(Some(*o))
        }
        _ => Ok(None),
    }
}

/// A flag with its class default; `fallback` only when the class does not declare it.
fn flag(vm: &Vm, o: ObjRef, name: &str, fallback: bool) -> Result<bool, MissionError> {
    Ok(match prop(&vm.space, o, name)? {
        Some(v) => v.truth(&vm.space.names),
        None => fallback,
    })
}

fn text_prop(vm: &Vm, o: ObjRef, name: &str) -> Result<String, MissionError> {
    Ok(text(&vm.space, prop(&vm.space, o, name)?.as_ref()))
}

fn data_error(text: String) -> MissionError {
    BehaviorError::Data(text)
}

/// Export `path` of the store's copy of package `package`, loaded with the ordinary prefix (the C++
/// `instantiateExport(package, findExport(package, path), 4)`); `None` when the package has no such export.
pub fn find_object(vm: &mut Vm, package: &PackageName, path: &str) -> Result<Option<ObjRef>, MissionError> {
    let (_, store) = vm.defs.code_mut();
    let id = store.load(package).map_err(DefError::from)?;
    let Some(index) = store.get(id).find_export(path)?.filter(|&i| i > 0) else {
        return Ok(None);
    };
    let o = vm
        .defs
        .load_export(&mut vm.space, id, index, PropertyPrefix::Ordinary)?;
    let log = vm.defs.take_log();
    vm.log.extend(log);
    Ok(Some(o))
}

/// The number of set bits (a bit-mask objective's progress).
fn bits(mask: i32) -> i32 {
    // count_ones of a u32 is at most 32, which fits.
    mask.count_ones() as i32
}

/// `MissionObjectiveDefinition.TranslateObjectiveCount(Count)` (`NATIVE_MISSION_KILL_CREDIT_AND_SECOND_WIND.md`
/// section 2.5, UNVERIFIED): returns the popcount of the unsigned 32-bit value of `count` when
/// `bRememberItemsWithinObjective` is set, else `count` unchanged.
pub fn translate_objective_count(count: i32, remember_items: bool) -> i32 {
    if remember_items { bits(count) } else { count }
}

// ---------------------------------------------------------------------------------------------------------------
// Construction
// ---------------------------------------------------------------------------------------------------------------

impl MissionSystem {
    /// Reads mission `path` of package `package` (C++ `MissionSystem(runtime, package, path)`): its sets, objectives,
    /// dependencies, reward attribute and weapon, and starts its provider with the mission behaviors bound. Errors
    /// carry the C++ texts (`mission not found: <path>`, `not a MissionDefinition: <path>`, `unresolved objective set
    /// in <path>`, `unresolved objective in <set path>`).
    pub fn new(vm: &mut Vm, package: &PackageName, path: &str) -> Result<MissionSystem, MissionError> {
        let mission = find_object(vm, package, path)?
            .ok_or_else(|| data_error(format!("mission not found: {path}")))?;
        if class_path_of(vm, mission)? != MISSION_CLASS {
            return Err(data_error(format!("not a MissionDefinition: {path}")));
        }
        if vm.parity == ParityMode::Off {
            const WHAT: &str = "MissionSystem::new";
            for name in [
                "InitialObjectiveSet",
                "bActivateInitialObjectiveSet",
                "bPlotCritical",
                "bRepeatable",
                "Dependencies",
                "ObjectiveDependency",
                "ObjectiveSetDefs",
                "ObjectiveDefs",
                "MissionDialogGroup",
                "MissionWeapon",
                "GameStageRegion",
            ] {
                kill_credit::check_not_skipped(vm, mission, name, WHAT)?;
            }
        }
        let mut d = Data {
            path: path.to_string(),
            name: text_prop(vm, mission, "MissionName")?,
            description: text_prop(vm, mission, "MissionDescription")?,
            summary: text_prop(vm, mission, "MissionSummary")?,
            turn_in_description: text_prop(vm, mission, "TurnInDescription")?,
            giver: text_prop(vm, mission, "MissionGiver")?,
            turn_in: text_prop(vm, mission, "MissionTurnInLocation")?,
            ..Data::default()
        };
        let weapon = prop(&vm.space, mission, "MissionWeapon")?;
        d.weapon = ref_path(vm, weapon.as_ref())?;
        d.initial_set = ref_path(vm, prop(&vm.space, mission, "InitialObjectiveSet")?.as_ref())?;
        d.activate_initial_set = flag(vm, mission, "bActivateInitialObjectiveSet", true)?;
        d.plot_critical = flag(vm, mission, "bPlotCritical", false)?;
        d.repeatable = flag(vm, mission, "bRepeatable", false)?;
        d.dialog_group = ref_path(vm, prop(&vm.space, mission, "MissionDialogGroup")?.as_ref())?;
        // ObjectiveDependency { Objective, Status: EODS_Complete 0 / EODS_Active 1 } (B6).
        if let Some(dep) = prop(&vm.space, mission, "ObjectiveDependency")?
            && dep.as_struct().is_some()
        {
            d.dependency_objective = ref_path(vm, field(&vm.space, &dep, "Objective"))?;
            d.dependency_active = field(&vm.space, &dep, "Status").is_some_and(|s| integer(s) == 1);
        }
        // The lent mission weapon is tied to one objective by its definition.
        if let Some(definition) = load_ref(vm, weapon.as_ref())? {
            if vm.parity == ParityMode::Off {
                kill_credit::check_not_skipped(vm, definition, "MissionObjective", "MissionSystem::new")?;
            }
            d.weapon_objective = ref_path(vm, prop(&vm.space, definition, "MissionObjective")?.as_ref())?;
        }
        d.stage_region = matches!(prop(&vm.space, mission, "GameStageRegion")?, Some(Value::Object(Some(_))));
        if let Some(Value::Array(list)) = prop(&vm.space, mission, "Dependencies")? {
            for dep in list.iter() {
                d.dependencies.push(ref_path(vm, Some(dep))?);
            }
        }
        if let Some(reward) = prop(&vm.space, mission, "Reward")?
            && let Some(xp) = field(&vm.space, &reward, "ExperienceRewardPercentage")
            && let Some(attribute) = field(&vm.space, xp, "BaseValueAttribute")
        {
            d.xp_attribute = ref_path(vm, Some(attribute))?;
        }
        if let Some(Value::Array(list)) = prop(&vm.space, mission, "ObjectiveSetDefs")? {
            let mut visited = DetSet::new();
            for reference in list.iter() {
                let object = load_ref(vm, Some(reference))?
                    .ok_or_else(|| data_error(format!("unresolved objective set in {path}")))?;
                read_set(vm, &mut d, reference, object, &mut visited)?;
            }
        }
        // In Off mode, standard, collection (up to 4 sub-sets), and branching objective sets are modelled; any other
        // unknown objective-set subclass is refused before any state exists. Reference keeps the C++, which reports any
        // non-OBJECTIVE_SET_CLASS set when it is reached.
        if vm.parity == ParityMode::Off
            && let Some(set) = d
                .sets
                .iter()
                .find(|s| !matches!(s.cls.as_str(), OBJECTIVE_SET_CLASS | COLLECTION_SET_CLASS | BRANCHING_SET_CLASS))
        {
            if vm.service::<UnknownObjectiveSetFallbackOff>().is_some() {
                vm.log.push(format!(
                    "harness input: MissionSystem::load (Off fallback; UNVERIFIED): unknown objective set class {} ({}) treated as standard",
                    set.cls, set.name
                ));
            } else {
                return Err(NotYet::not_ported(
                    format!("an objective set of class {} ({})", set.cls, set.name),
                    RECORD,
                )
                .into());
            }
        }
        let provider = match prop(&vm.space, mission, "BehaviorProvider")? {
            Some(Value::Object(Some(o))) if is_package_object(&vm.space, o)? => Some(Provider::new(vm, o)?),
            _ => None,
        };
        // Action is an ITargetable.EChangeStatus (CHANGE_Toggle, CHANGE_Enable, CHANGE_Disable).
        let actions = if provider.is_some() {
            enum_names(vm, "Engine", "ITargetable.EChangeStatus")?
        } else {
            Vec::new()
        };
        let has_provider = provider.is_some();
        let package = match vm.space.heap.get(mission)?.origin {
            Origin::Export { package, .. } | Origin::Resource { package, .. } => Some(package),
            _ => None,
        };
        let system = MissionSystem {
            inner: Rc::new(Inner {
                data: d,
                definition: mission,
                parity: vm.parity,
                state: RefCell::new(State::default()),
                provider: RefCell::new(provider),
                has_provider,
                lost: Cell::new(false),
                transition_depth: Cell::new(0),
                hooks: RefCell::new(Hooks::default()),
                dialog: Rc::new(RefCell::new(DialogSystem::new(package))),
            }),
        };
        system.bind_dialog_sink();
        system.bind_behaviors(actions);
        Ok(system)
    }

    /// Every line the dialog chooses is a `Dialog` effect (the C++ `dialog_.onLine`).
    fn bind_dialog_sink(&self) {
        let w = Rc::downgrade(&self.inner);
        self.inner.dialog.borrow_mut().on_line = Some(Box::new(move |line: &Line, outcome: &str| {
            if let Some(inner) = w.upgrade() {
                MissionSystem { inner }.emit_dialog(line, outcome);
            }
        }));
    }

    /// The mission behaviors on the provider (C++ `provider.handle(...)`), the dialog behavior over the mission's own
    /// dialog, and the dialog clock on the kernel's time.
    fn bind_behaviors(&self, actions: Vec<String>) {
        let mut slot = self.inner.provider.borrow_mut();
        let Some(p) = slot.as_mut() else {
            return;
        };
        p.handle(dialog::BEHAVIOR_CLASS, dialog::handler(self.inner.dialog.clone()));
        {
            // The C++ `provider.onTime = dialog_.advanceTo(time)`. The hook cannot fail: a dialog already in use (a
            // time step inside a dialog call, which no path makes) is an error line, not a silent skip.
            let w = Rc::downgrade(&self.inner);
            p.on_time = Some(Rc::new(move |_vm: &mut Vm, time: f64| {
                let Some(inner) = w.upgrade() else {
                    return;
                };
                match inner.dialog.try_borrow_mut() {
                    Ok(mut d) => d.advance_to(time),
                    Err(_) => inner
                        .state
                        .borrow_mut()
                        .errors
                        .push("dialog: the dialog clock was stepped while the dialog system was in use".to_string()),
                };
            }));
        }
        let weak = Rc::downgrade(&self.inner);
        let me = move |w: &Weak<Inner>| {
            w.upgrade().map(|inner| MissionSystem { inner }).ok_or_else(|| {
                data_error("the mission tracker of this provider is gone".to_string())
            })
        };
        {
            let (w, me) = (weak.clone(), me);
            p.handle(
                "WillowGame.Behavior_AdvanceObjectiveSet",
                Handler::run(move |vm, p, id, _| {
                    let o = p.behavior(id).object;
                    let target = ref_path(vm, prop(&vm.space, o, "ObjectiveSetToAdvanceTo")?.as_ref())?;
                    let me = me(&w)?;
                    lend(&me.inner.provider, &me.inner.lost, p, || me.request_advance(vm, &target))?;
                    Ok(Vec::new())
                }),
            );
        }
        {
            let (w, me) = (weak.clone(), me);
            p.handle(
                "WillowGame.Behavior_MissionRemoteEvent",
                Handler::run(move |vm, p, id, _| {
                    let name = text_prop(vm, p.behavior(id).object, "EventName")?;
                    me(&w)?.emit(EffectKind::RemoteEvent, name, String::new(), String::new());
                    Ok(Vec::new())
                }),
            );
        }
        {
            let (w, me) = (weak.clone(), me);
            p.handle(
                "WillowGame.Behavior_UpdateMissionObjective",
                Handler::run(move |vm, p, id, _| {
                    let o = p.behavior(id).object;
                    let path = ref_path(vm, prop(&vm.space, o, "MissionObjective")?.as_ref())?;
                    let me = me(&w)?;
                    lend(&me.inner.provider, &me.inner.lost, p, || me.update_by_path(vm, &path, 0))?;
                    Ok(Vec::new())
                }),
            );
        }
        {
            let (w, me) = (weak, me);
            p.handle(
                "GearboxFramework.Behavior_ChangeRemoteBehaviorSequenceState",
                Handler::run(move |vm, p, id, _| {
                    change_remote(vm, p, id, &actions, &me(&w)?)?;
                    Ok(Vec::new())
                }),
            );
        }
    }
}

/// `Behavior_ChangeRemoteBehaviorSequenceState`: a `SetSequence` effect naming the provider path's leaf, the sequence
/// and the action (class default `CHANGE_Enable`; an index outside the enum gives `""`).
fn change_remote(
    vm: &mut Vm,
    p: &mut Provider,
    id: BehaviorId,
    actions: &[String],
    me: &MissionSystem,
) -> Result<(), MissionError> {
    let o = p.behavior(id).object;
    let path = prop(&vm.space, o, "ProviderDefinitionPathName")?;
    let components = path.as_ref().and_then(|v| field_value(&vm.space, v, "PathComponentNames"));
    let leaf = provider_path_leaf(&vm.space, components.as_ref());
    let sequence = text_prop(vm, o, "SequenceName")?;
    let index = prop(&vm.space, o, "Action")?.map_or(-1, |v| integer(&v));
    let action = usize::try_from(index)
        .ok()
        .and_then(|i| actions.get(i))
        .cloned()
        .unwrap_or_default();
    me.emit(EffectKind::SetSequence, leaf, sequence, action);
    Ok(())
}

/// Whether `o` was read from a package (the C++ `o->resourcePackage` test).
fn is_package_object(space: &ObjectSpace, o: ObjRef) -> Result<bool, MissionError> {
    Ok(matches!(
        space.heap.get(o)?.origin,
        Origin::Export { .. } | Origin::Resource { .. }
    ))
}

/// Reads one objective list (`ObjectiveDefinitions` or `BranchedObjectiveDefinitions`) into the destination vectors
/// and `d.objectives`. In `ParityMode::Off`, validates every consumed property via `is_skipped_or_inherited` and reads
/// `StatId`; in `ParityMode::Reference`, skips `StatId` so Reference never populates Off kill listeners.
fn read_objective_list(
    vm: &mut Vm,
    d: &mut Data,
    set_path: &str,
    list: &[Value],
    names_out: &mut Vec<String>,
    paths_out: &mut Vec<String>,
    refs_out: &mut Vec<ObjRef>,
) -> Result<(), MissionError> {
    for reference in list {
        let objective = load_ref(vm, Some(reference))?
            .ok_or_else(|| data_error(format!("unresolved objective in {set_path}")))?;
        if vm.parity == ParityMode::Off {
            const WHAT: &str = "MissionSystem::read_set";
            for name in [
                "ObjectiveName",
                "ObjectiveCount",
                "bRememberItemsWithinObjective",
                "bObjectiveIsOptional",
                "ProgressMessage",
                "StatId",
            ] {
                kill_credit::check_not_skipped(vm, objective, name, WHAT)?;
            }
        }
        let mut name = text_prop(vm, objective, "ObjectiveName")?;
        if name.is_empty() {
            name = object_name(vm, objective)?;
        }
        let path = ref_path(vm, Some(reference))?;
        names_out.push(name.clone());
        paths_out.push(path.clone());
        refs_out.push(objective);
        let count = match prop(&vm.space, objective, "ObjectiveCount")? {
            // The C++ `int(count->integer())`.
            Some(v) => integer32(&v),
            None => 1,
        };
        let stat_id = if vm.parity == ParityMode::Off {
            let stat_raw = kill_credit::optional_scalar_name(vm, objective, "StatId", "MissionTracker.KillStatMultimap")?
                .unwrap_or_default();
            if kill_credit::is_none_name(&stat_raw) { String::new() } else { stat_raw }
        } else {
            String::new()
        };
        let parsed = Objective {
            path,
            stat_id,
            message: text_prop(vm, objective, "ProgressMessage")?,
            count,
            mask: flag(vm, objective, "bRememberItemsWithinObjective", false)?,
            optional: flag(vm, objective, "bObjectiveIsOptional", false)?,
        };
        d.objectives.insert(name, parsed);
    }
    Ok(())
}

/// One objective set and its objectives (the C++ constructor's loop body; in Off mode, also reads collection sub-sets
/// up to `MAX_COLLECTION_SUB_SETS` and branching `BranchedObjectiveDefinitions`, validating consumed properties via
/// `is_skipped_or_inherited`).
fn read_set(
    vm: &mut Vm,
    d: &mut Data,
    reference: &Value,
    object: ObjRef,
    visited: &mut DetSet<ObjRef>,
) -> Result<(), MissionError> {
    if !visited.insert(object) {
        return Ok(());
    }
    let set_path = ref_path(vm, Some(reference))?;
    if d.find_set(&set_path).is_some() {
        return Ok(());
    }
    let cls = class_path_of(vm, object)?;
    if vm.parity == ParityMode::Off {
        const WHAT: &str = "MissionSystem::read_set";
        for name in [
            "ObjectiveSetName",
            "NextSet",
            "bCanCompleteMission",
            "bAutoEnableNextSet",
            "ObjectiveDefinitions",
        ] {
            kill_credit::check_not_skipped(vm, object, name, WHAT)?;
        }
        if cls == BRANCHING_SET_CLASS {
            kill_credit::check_not_skipped(vm, object, "BranchedObjectiveDefinitions", WHAT)?;
        }
        if cls == COLLECTION_SET_CLASS {
            kill_credit::check_not_skipped(vm, object, "ObjectiveSetDefinitions", WHAT)?;
        }
    }
    let mut set = ObjectiveSet {
        obj: object,
        path: set_path,
        name: text_prop(vm, object, "ObjectiveSetName")?,
        next: ref_path(vm, prop(&vm.space, object, "NextSet")?.as_ref())?,
        cls,
        can_complete: flag(vm, object, "bCanCompleteMission", true)?,
        auto_next: flag(vm, object, "bAutoEnableNextSet", false)?,
        objectives: Vec::new(),
        objective_paths: Vec::new(),
        objective_refs: Vec::new(),
        branched_objectives: Vec::new(),
        branched_objective_paths: Vec::new(),
        branched_objective_refs: Vec::new(),
        sub_sets: Vec::new(),
        raw_sub_set_count: 0,
    };
    if set.name.is_empty() {
        set.name = object_name(vm, object)?;
    }
    if let Some(Value::Array(list)) = prop(&vm.space, object, "ObjectiveDefinitions")? {
        read_objective_list(
            vm,
            d,
            &set.path,
            list.as_ref(),
            &mut set.objectives,
            &mut set.objective_paths,
            &mut set.objective_refs,
        )?;
    }
    if vm.parity == ParityMode::Off
        && set.cls == BRANCHING_SET_CLASS
        && let Some(Value::Array(list)) = prop(&vm.space, object, "BranchedObjectiveDefinitions")?
    {
        read_objective_list(
            vm,
            d,
            &set.path,
            list.as_ref(),
            &mut set.branched_objectives,
            &mut set.branched_objective_paths,
            &mut set.branched_objective_refs,
        )?;
    }
    let mut extra_sets: Vec<(Value, ObjRef)> = Vec::new();
    if vm.parity == ParityMode::Off
        && set.cls == COLLECTION_SET_CLASS
        && let Some(Value::Array(list)) = prop(&vm.space, object, "ObjectiveSetDefinitions")?
    {
        set.raw_sub_set_count = list.len();
        for sub_ref in list.iter().take(kill_credit::MAX_COLLECTION_SUB_SETS) {
            if matches!(sub_ref, Value::Object(None) | Value::None) {
                continue;
            }
            let sub_obj = load_ref(vm, Some(sub_ref))?
                .ok_or_else(|| data_error(format!("unresolved sub objective set in {}", set.path)))?;
            let sub_path = ref_path(vm, Some(sub_ref))?;
            if !sub_path.is_empty() {
                set.sub_sets.push(sub_path);
                extra_sets.push((sub_ref.clone(), sub_obj));
            }
        }
    }
    if vm.parity == ParityMode::Off
        && let Some(next_ref @ Value::Object(Some(_))) = prop(&vm.space, object, "NextSet")?
        && let Some(next_obj) = load_ref(vm, Some(&next_ref))?
    {
        extra_sets.push((next_ref, next_obj));
    }
    d.sets.push(set);
    for (sub_ref, sub_obj) in extra_sets {
        read_set(vm, d, &sub_ref, sub_obj, visited)?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------------------------
// Reading the state
// ---------------------------------------------------------------------------------------------------------------

impl MissionSystem {
    fn data(&self) -> &Data {
        &self.inner.data
    }

    /// The `MissionDefinition` object the script functions take as their `Mission` argument.
    pub fn definition(&self) -> ObjRef {
        self.inner.definition
    }

    pub fn status(&self) -> Status {
        self.inner.state.borrow().status.unwrap_or(Status::NotStarted)
    }

    /// Whether this tracker has an allocated mission record (false on a fresh tracker before `accept` / `load_state`).
    pub fn has_record(&self) -> bool {
        self.inner.state.borrow().status.is_some()
    }

    /// Whether this tracker currently tracks an active/ready mission or has a pending kickoff (`SetActiveMission`
    /// tracked-mission guard).
    pub fn has_tracked_mission(&self) -> bool {
        let s = self.inner.state.borrow();
        matches!(s.status, Some(Status::Active | Status::ReadyToTurnIn)) || s.kickoff_pending
    }

    /// Marks `mission_path` as blocked/unblocked in this tracker's `BlockedMissions` set (Off `IsMissionBlocked`,
    /// `NATIVE_MISSION_SCRIPT_BRIDGE.md`, UNVERIFIED).
    pub fn set_mission_blocked(&self, mission_path: &str, blocked: bool) {
        let mut s = self.inner.state.borrow_mut();
        if blocked {
            s.blocked_missions.insert(mission_path.to_string());
        } else {
            s.blocked_missions.remove(mission_path);
        }
    }

    /// Sets or clears the active global blocker mission path (Off `IsMissionBlocked`, UNVERIFIED).
    pub fn set_global_blocker(&self, mission_path: Option<String>) {
        self.inner.state.borrow_mut().global_blocker = mission_path;
    }

    /// Whether this mission is currently blocked (`IsMissionBlocked`: an active global blocker other than this mission,
    /// or this mission listed in `BlockedMissions`; `NATIVE_MISSION_SCRIPT_BRIDGE.md`, UNVERIFIED).
    pub fn is_mission_blocked(&self) -> bool {
        let s = self.inner.state.borrow();
        let me = self.path();
        if let Some(blocker) = &s.global_blocker
            && !blocker.is_empty()
            && blocker != me
        {
            return true;
        }
        s.blocked_missions.contains(me)
    }

    /// Active sub-objective set paths for collection sets (empty in Reference mode or for non-collection sets).
    pub fn active_sub_sets(&self) -> Vec<String> {
        self.inner.state.borrow().active_sub_sets.clone()
    }

    /// The `EMissionStatus` number the script sees.
    pub fn status_number(&self) -> u8 {
        self.status().number()
    }

    /// The active set's path (`""` when none).
    pub fn active_set(&self) -> String {
        self.inner.state.borrow().active_set.clone()
    }

    pub fn path(&self) -> &str {
        &self.data().path
    }
    pub fn name(&self) -> &str {
        &self.data().name
    }
    pub fn giver(&self) -> &str {
        &self.data().giver
    }
    pub fn turn_in(&self) -> &str {
        &self.data().turn_in
    }
    pub fn weapon_definition(&self) -> &str {
        &self.data().weapon
    }
    pub fn description(&self) -> &str {
        &self.data().description
    }
    /// `MissionSummary` as stored (`""` when absent).
    pub fn summary(&self) -> &str {
        &self.data().summary
    }
    /// `TurnInDescription` as stored (`""` when absent).
    pub fn turn_in_description(&self) -> &str {
        &self.data().turn_in_description
    }
    pub fn dependencies(&self) -> &[String] {
        &self.data().dependencies
    }
    /// `MissionDefinition.bPlotCritical` (story vs optional mission).
    pub fn plot_critical(&self) -> bool {
        self.data().plot_critical
    }
    pub fn has_provider(&self) -> bool {
        self.inner.has_provider
    }

    pub fn has_optional_objective(&self) -> bool {
        self.data().objectives.values().any(|o| o.optional)
    }

    /// The C++ grant condition: a `MissionWeapon` is set and the weapon's own mission objective is one of this
    /// mission's objectives. Off mode also needs the mission's `GameStageRegion` (the status routine; UNVERIFIED).
    pub fn lends_weapon(&self) -> bool {
        lends(self.data())
    }

    pub fn objective_complete(&self, name: &str) -> bool {
        self.inner.state.borrow().completed_objectives.contains(name)
    }

    /// The count (distinct bits for a bit-mask objective; UNVERIFIED: `TranslateObjectiveCount` of a mask is taken as
    /// its number of set bits).
    pub fn objective_progress(&self, name: &str) -> i32 {
        progress_of(self.data(), &self.inner.state.borrow(), name)
    }

    /// The record's stored progress of the objective at `path`, as the record keeps it: the count, or for a bit-mask
    /// objective the mask itself (NATIVE_MISSION_DISPATCH.md B1). 0 when it has no progress yet or `path` is not one of
    /// the mission's objectives (an objective of `ObjectiveDefs` in no set is never updated). `GetObjectivesProgress`
    /// copies these.
    pub fn stored_progress(&self, path: &str) -> i32 {
        let d = self.data();
        let Some(name) = d.objectives.iter().find(|(_, o)| o.path == path).map(|(n, _)| n) else {
            return 0;
        };
        self.inner.state.borrow().progress.get(name).copied().unwrap_or(0)
    }

    pub fn kickoff_pending(&self) -> bool {
        self.inner.state.borrow().kickoff_pending
    }

    /// Pending kickoff record (`MissionTracker.PendingMissionKickoff`, UNVERIFIED), or `None` when none is pending.
    pub fn pending_kickoff(&self) -> Option<PendingKickoff> {
        let s = self.inner.state.borrow();
        s.kickoff_pending.then_some(PendingKickoff {
            mission: s.kickoff_mission,
            player: s.kickoff_player,
            from_activation: s.kickoff_from_activation,
        })
    }

    /// Snapshot of currently registered `(StatId, Objective)` entries for `stat_id` (section 2.2, UNVERIFIED).
    pub fn kill_stat_snapshot(&self, stat_id: &str) -> Vec<kill_credit::KillStatEntry> {
        self.inner.state.borrow().kill_stats.snapshot(stat_id)
    }

    /// Active incomplete primary and sub-set objectives as `(path, ObjRef)` in deterministic order (`bIncludeCompleted =
    /// false`, used by Off `GetObjectivesProgress` reset pass; section 2.4.3, UNVERIFIED). Skips objectives already
    /// marked complete OR whose recorded progress already meets `ObjectiveCount` (so reentrant progress queries during
    /// `apply_update`'s callback window never preflight or reset a newly completed objective).
    pub(crate) fn active_incomplete_objective_refs(&self) -> Vec<(String, ObjRef)> {
        if self.status() != Status::Active {
            return Vec::new();
        }
        let d = self.data();
        let s = self.inner.state.borrow();
        let mut seen = DetSet::new();
        let mut out = Vec::new();
        let mut collect = |set_path: &str| {
            if let Some(set) = d.find_set(set_path) {
                for (name, path, obj) in set.all_objective_entries() {
                    let already_complete = s.completed_objectives.contains(name)
                        || d.objectives.get(name).is_some_and(|o| progress_of(d, &s, name) >= o.count);
                    if !already_complete && seen.insert(obj) {
                        out.push((path.to_string(), obj));
                    }
                }
            }
        };
        if !s.active_set.is_empty() {
            collect(&s.active_set);
        }
        for sub in &s.active_sub_sets {
            collect(sub);
        }
        out
    }

    /// Whether `obj` is listed in `MissionDefinition.ObjectiveDefs` (NATIVE_MISSION_DISPATCH.md B1, UNVERIFIED).
    /// Checked live in `ParityMode::Off`; `Reference` keeps the C++ behavior (true).
    fn objective_in_live_defs(&self, vm: &Vm, obj: ObjRef, what: &str) -> Result<bool, VmError> {
        if vm.parity != ParityMode::Off {
            return Ok(true);
        }
        let def = self.inner.definition;
        kill_credit::resident(vm, def, what, kill_credit::RECORD)?;
        let Some(defs) = kill_credit::optional_scalar_array(vm, def, "ObjectiveDefs", what)? else {
            return Ok(true);
        };
        for d in &defs {
            if !matches!(d, Value::Object(_)) {
                return Err(kill_credit::script_err(
                    what,
                    format!("ObjectiveDefs element holds {}, expected Object", d.kind_name()),
                ));
            }
        }
        Ok(defs.iter().any(|d| matches!(d, Value::Object(Some(o)) if *o == obj)))
    }

    /// Whether `obj` can be updated now (`CanUpdateObjective`: mission Active, objective in active primary/sub-set or
    /// active branching set AND in `MissionDefinition.ObjectiveDefs`, translated progress strictly below
    /// `ObjectiveCount`; B1 / section 2.2, UNVERIFIED). Returns its path if so.
    pub(crate) fn can_update_objective_object(&self, vm: &Vm, obj: ObjRef) -> Result<Option<String>, VmError> {
        if self.status() != Status::Active {
            return Ok(None);
        }
        let d = self.data();
        let s = self.inner.state.borrow();
        let active_name = |set_path: &str| -> Option<(&str, &str)> {
            let set = d.find_set(set_path)?;
            for (name, path, r) in set.all_objective_entries() {
                if r == obj {
                    return Some((name, path));
                }
            }
            None
        };
        let found = active_name(&s.active_set).or_else(|| s.active_sub_sets.iter().find_map(|sub| active_name(sub)));
        let Some((name, path)) = found else {
            return Ok(None);
        };
        let Some(objective) = d.objectives.get(name) else {
            return Ok(None);
        };
        if progress_of(d, &s, name) >= objective.count {
            return Ok(None);
        }
        let path = path.to_string();
        drop(s);
        if !self.objective_in_live_defs(vm, obj, "MissionTracker.NotifyPawnDied")? {
            return Ok(None);
        }
        Ok(Some(path))
    }

    /// Whether this set (by path) is the active primary set or one of the active collection sub-sets.
    pub fn set_active(&self, path: &str) -> bool {
        if path.is_empty() {
            return false;
        }
        let s = self.inner.state.borrow();
        s.active_set == path || s.active_sub_sets.iter().any(|sub| sub == path)
    }

    /// Every dependency is in `completed` and the `ObjectiveDependency`, if any, holds: `objective_states` maps
    /// objective paths of other missions to `"Complete"` / `"Active"` (B6, UNVERIFIED).
    pub fn available(&self, completed: &DetSet<String>, objective_states: &DetMap<String, String>) -> bool {
        let d = self.data();
        if d.dependencies.iter().any(|dep| !completed.contains(dep)) {
            return false;
        }
        if d.dependency_objective.is_empty() {
            return true;
        }
        match objective_states.get(&d.dependency_objective) {
            None => false,
            Some(s) => s == "Complete" || (d.dependency_active && s == "Active"),
        }
    }

    /// `CanStartMission` (NATIVE_MISSION_SCRIPT_BRIDGE.md; `NATIVE_MISSION_KILL_CREDIT_AND_SECOND_WIND.md` sections
    /// 2.4.1 and 4.1(1), UNVERIFIED): in `ParityMode::Off`, accepts `NotStarted`, `Failed`, or `Complete` when
    /// `bRepeatable` is true, with live validated dependencies met and `!IsMissionBlocked` (after a strict read-only,
    /// load-free preflight requiring `bRepeatable`, `Dependencies`, `ObjectiveDefs`, and `InitialObjectiveSet`).
    /// `Reference` keeps the C++ rule (`NotStarted` only, `Complete` returns false even when repeatable).
    pub fn can_start(&self, completed: &DetSet<String>, vm: &Vm) -> Result<bool, MissionError> {
        if vm.parity == ParityMode::Off {
            const WHAT: &str = "MissionTracker.CanStartMission";
            let def = self.inner.definition;
            kill_credit::resident(vm, def, WHAT, kill_credit::RECORD)?;
            let repeatable = kill_credit::optional_scalar_bool(vm, def, "bRepeatable", false, WHAT)?;
            let deps_vals = kill_credit::optional_scalar_array(vm, def, "Dependencies", WHAT)?.unwrap_or_default();
            if let Some(obj_defs) = kill_credit::optional_scalar_array(vm, def, "ObjectiveDefs", WHAT)? {
                for entry in &obj_defs {
                    if !matches!(entry, Value::Object(_)) {
                        return Err(kill_credit::script_err(
                            WHAT,
                            format!("ObjectiveDefs element holds {}, expected Object", entry.kind_name()),
                        )
                        .into());
                    }
                }
            }
            let _ = kill_credit::optional_scalar_object(vm, def, "InitialObjectiveSet", WHAT)?;
            let mut live_deps_met = true;
            for dep in &deps_vals {
                match dep {
                    Value::Object(_) => {
                        let dep_path = ref_path(vm, Some(dep))?;
                        if !completed.contains(&dep_path) {
                            live_deps_met = false;
                        }
                    }
                    other => {
                        return Err(kill_credit::script_err(
                            WHAT,
                            format!("Dependencies element holds {}, expected Object", other.kind_name()),
                        )
                        .into());
                    }
                }
            }
            if let Some((dep_struct, _)) = kill_credit::optional_scalar_prop(vm, def, "ObjectiveDependency", WHAT)?
                && dep_struct.as_struct().is_some()
            {
                let obj_dep = ref_path(vm, field(&vm.space, &dep_struct, "Objective"))?;
                if !obj_dep.is_empty() {
                    live_deps_met = false;
                }
            }
            let status = self.status();
            let status_ok = matches!(status, Status::NotStarted | Status::Failed)
                || (status == Status::Complete && repeatable);
            return Ok(status_ok && live_deps_met && !self.is_mission_blocked());
        }
        Ok(self.status() == Status::NotStarted && self.available(completed, &DetMap::new()))
    }

    /// `CanEndMission`: ReadyToTurnIn (RequiredObjectivesComplete is not modelled).
    pub fn can_end(&self) -> bool {
        self.status() == Status::ReadyToTurnIn
    }

    /// `GetCompletedBranch` (NATIVE_USE_INTERACTION.md, UNVERIFIED): 0 unless ReadyToTurnIn or Complete; then
    /// `NextSet` is followed from the initial set to the last set; for the objective-set class, 2 when any of its
    /// objectives is not complete, 1 when all are; 0 with no initial set or a last set of another class.
    pub fn completed_branch(&self) -> u8 {
        let status = self.status();
        if status != Status::ReadyToTurnIn && status != Status::Complete {
            return 0;
        }
        let d = self.data();
        let mut last = None;
        let mut seen = DetSet::new();
        let mut path = d.initial_set.clone();
        while !path.is_empty() && seen.insert(path.clone()) {
            let Some(set) = d.find_set(&path) else {
                break;
            };
            last = Some(set);
            path = set.next.clone();
        }
        let Some(last) = last.filter(|s| s.cls == OBJECTIVE_SET_CLASS) else {
            return 0;
        };
        let state = self.inner.state.borrow();
        if last.objectives.iter().any(|o| !state.completed_objectives.contains(o)) {
            2
        } else {
            1
        }
    }

    /// The tracker's own classification of an objective path of this mission (NATIVE_BEHAVIOR_POPULATION.md section
    /// B, UNVERIFIED): `"Complete"` when the mission is Active, ReadyToTurnIn or Complete and the progress equals the
    /// count; else `"Active"` when the mission is Active, the objective is in the active set and below its count;
    /// else `"NotStarted"`. `""` when the path is not one of the mission's objectives.
    pub fn objective_state(&self, path: &str) -> &'static str {
        let d = self.data();
        let state = self.inner.state.borrow();
        let (mut known, mut in_active, mut name) = (false, false, "");
        for set in &d.sets {
            let set_is_active = set.path == state.active_set
                || state.active_sub_sets.iter().any(|sub| sub == &set.path);
            for (n, p, _) in set.all_objective_entries() {
                if p != path {
                    continue;
                }
                known = true;
                name = n;
                if set_is_active {
                    in_active = true;
                }
            }
        }
        if !known {
            return "";
        }
        let Some(objective) = d.objectives.get(name) else {
            return "";
        };
        let progress = progress_of(d, &state, name);
        let status = state.status.unwrap_or(Status::NotStarted);
        if matches!(status, Status::Active | Status::ReadyToTurnIn | Status::Complete) && progress == objective.count {
            return "Complete";
        }
        if status == Status::Active && in_active && progress < objective.count {
            return "Active";
        }
        "NotStarted"
    }

    /// The active set's objectives as the HUD lists them (empty with no active set).
    pub fn tracker_lines(&self) -> Vec<TrackerLine> {
        let d = self.data();
        let state = self.inner.state.borrow();
        let mut out = Vec::new();
        let mut push_set = |set_path: &str| {
            let Some(set) = d.find_set(set_path) else {
                return;
            };
            for (name, _, _) in set.all_objective_entries() {
                let o = d.objectives.get(name);
                out.push(TrackerLine {
                    name: name.to_string(),
                    message: o.map(|o| o.message.clone()).unwrap_or_default(),
                    complete: state.completed_objectives.contains(name),
                    optional: o.is_some_and(|o| o.optional),
                    count: o.map_or(1, |o| o.count),
                });
            }
        };
        if !state.active_set.is_empty() {
            push_set(&state.active_set);
        }
        for sub in &state.active_sub_sets {
            push_set(sub);
        }
        out
    }

    /// The effects raised since the last drain, in order.
    pub fn drain(&self) -> Vec<Effect> {
        std::mem::take(&mut self.inner.state.borrow_mut().effects)
    }

    /// The error lines (the tracker's own and the provider's, each once, in order of first appearance).
    pub fn errors(&self) -> Vec<String> {
        self.inner.state.borrow().errors.clone()
    }

    /// Every `NotYet` the provider recorded for a behavior class it has no handler for, in order (the dialog
    /// behavior, module documentation).
    pub fn not_yet(&self) -> Vec<NotYet> {
        self.inner
            .provider
            .borrow()
            .as_ref()
            .map(|p| p.not_yet.clone())
            .unwrap_or_default()
    }

    // ---- hooks ----------------------------------------------------------------------------------------------------

    pub fn set_status_hook(&self, f: Option<StatusHook>) {
        self.inner.hooks.borrow_mut().status = f;
    }
    pub fn set_kickoff_hook(&self, f: Option<KickoffHook>) {
        self.inner.hooks.borrow_mut().kickoff = f;
    }
    pub fn set_notify_hook(&self, f: Option<NotifyHook>) {
        self.inner.hooks.borrow_mut().notify = f;
    }
    pub fn set_objective_hook(&self, f: Option<ObjectiveHook>) {
        self.inner.hooks.borrow_mut().objective = f;
    }

    /// A named Kismet variable of the mission's provider bound to a world object (`None` clears it); no effect without
    /// a provider. Refused while the provider is running.
    pub fn bind_kismet_variable(&self, name: &str, object: Option<ObjRef>) -> Result<(), MissionError> {
        self.usable()?;
        if !self.inner.has_provider {
            return Ok(());
        }
        let mut slot = self.inner.provider.borrow_mut();
        let p = slot.as_mut().ok_or_else(busy)?;
        p.bind_kismet_variable(name, object);
        Ok(())
    }

    /// The bridge reports these host-side effects so they sit in the effect order.
    pub fn note(&self, kind: EffectKind, a: &str, b: &str, c: &str) {
        self.emit(kind, a.to_string(), b.to_string(), c.to_string());
    }
}

fn lends(d: &Data) -> bool {
    !d.weapon.is_empty() && d.objectives.values().any(|o| o.path == d.weapon_objective)
}

fn progress_of(d: &Data, state: &State, name: &str) -> i32 {
    let Some(&value) = state.progress.get(name) else {
        return 0;
    };
    let mask = d.objectives.get(name).is_some_and(|o| o.mask);
    translate_objective_count(value, mask)
}

/// Whether `set` is complete per `NATIVE_MISSION_DISPATCH.md` B2 (UNVERIFIED): all primary `ObjectiveDefinitions`
/// complete, OR (for a `MissionObjectiveSetBranchingDefinition` with non-empty `BranchedObjectiveDefinitions`)
/// **every** entry in `BranchedObjectiveDefinitions` complete.
fn set_is_complete(s: &State, set: &ObjectiveSet) -> bool {
    let primary_all = if set.cls == BRANCHING_SET_CLASS
        && set.objectives.is_empty()
        && !set.branched_objectives.is_empty()
    {
        false
    } else {
        set.objectives.iter().all(|o| s.completed_objectives.contains(o))
    };
    let branch_all = set.cls == BRANCHING_SET_CLASS
        && !set.branched_objectives.is_empty()
        && set
            .branched_objectives
            .iter()
            .all(|o| s.completed_objectives.contains(o));
    primary_all || branch_all
}

fn register_parsed_set(d: &Data, s: &mut State, set_path: &str) {
    let Some(set) = d.find_set(set_path) else {
        return;
    };
    for (name, path, object) in set.all_objective_entries() {
        if let Some(obj) = d.objectives.get(name)
            && !obj.stat_id.is_empty()
        {
            s.kill_stats.insert(
                &obj.stat_id,
                kill_credit::KillStatEntry {
                    name: name.to_string(),
                    path: path.to_string(),
                    object,
                },
            );
        }
    }
}

fn unregister_parsed_set(d: &Data, s: &mut State, set_path: &str) {
    let Some(set) = d.find_set(set_path) else {
        return;
    };
    for (name, _, object) in set.all_objective_entries() {
        if let Some(obj) = d.objectives.get(name)
            && !obj.stat_id.is_empty()
        {
            s.kill_stats.remove(&obj.stat_id, object);
        }
    }
}

fn clear_active_sets_and_stats(d: &Data, s: &mut State) {
    if !s.active_set.is_empty() {
        let old = std::mem::take(&mut s.active_set);
        unregister_parsed_set(d, s, &old);
    }
    let old_subs = std::mem::take(&mut s.active_sub_sets);
    for sub in old_subs {
        unregister_parsed_set(d, s, &sub);
    }
}

/// The `NotYet` text of a call on a mission whose provider a failed [`lend`] lost.
pub const PROVIDER_LOST: &str =
    "a mission whose behavior provider was lost by a failed lend (every later call is refused)";

fn lost_error() -> MissionError {
    BehaviorError::Vm(VmError::NotYet(NotYet::not_ported(PROVIDER_LOST, RECORD)))
}

fn busy() -> MissionError {
    BehaviorError::Vm(VmError::NotYet(NotYet::not_ported(PROVIDER_BUSY, RECORD)))
}

/// Runs `f` with the running provider `p` lent back to its `slot` (module documentation, "Re-entrancy"): `p` is
/// swapped for a copy of its data while `f` runs, so the tracker, a hook or a native `f` reaches finds the provider in
/// its slot and nests its calls on it, as the C++ nests them; afterwards the provider (with what the nested calls did)
/// is swapped back into `p`. The kernel's call that lent `p` is suspended meanwhile, so it never sees the copy. Refused
/// when the slot is not empty (it holds the provider only while it is not running).
pub fn lend<T>(
    slot: &RefCell<Option<Provider>>,
    lost: &Cell<bool>,
    p: &mut Provider,
    f: impl FnOnce() -> Result<T, MissionError>,
) -> Result<T, MissionError> {
    if lost.get() {
        return Err(lost_error());
    }
    if slot.borrow().is_some() {
        return Err(busy());
    }
    let placeholder = Provider::from_data(p.data().clone());
    let running = std::mem::replace(p, placeholder);
    *slot.borrow_mut() = Some(running);
    let result = f();
    match slot.borrow_mut().take() {
        Some(back) => *p = back,
        // f took the provider and did not put it back. The slot's own code always puts it back, so this needs a caller
        // that takes it itself; the provider is gone, so its owner is marked lost and every later call is refused,
        // rather than letting the placeholder copy run.
        None => {
            lost.set(true);
            return Err(lost_error());
        }
    }
    result
}

// ---------------------------------------------------------------------------------------------------------------
// The rules
// ---------------------------------------------------------------------------------------------------------------

impl MissionSystem {
    fn emit(&self, kind: EffectKind, a: String, b: String, c: String) {
        let mut s = self.inner.state.borrow_mut();
        let time = s.now;
        s.effects.push(Effect {
            kind,
            a,
            b,
            c,
            time,
            detail: String::new(),
        });
    }

    fn hooks(&self) -> Hooks {
        self.inner.hooks.borrow().clone()
    }

    fn notify(&self, vm: &mut Vm, n: Notification) -> Result<(), MissionError> {
        if let Some(f) = self.hooks().notify {
            f(vm, n)?;
        }
        Ok(())
    }

    /// Fires `event` with `link_id` on the provider, wherever it is (module documentation, "Re-entrancy").
    fn fire(&self, vm: &mut Vm, event: &str, link_id: i32) -> Result<(), MissionError> {
        self.with_provider(vm, |p, vm| p.fire_event(vm, event, &DetMap::new(), link_id, &[]))
    }

    /// Runs `f` on the provider taken out of its slot, and puts it back whatever `f` returns. Nothing without a
    /// provider; [`PROVIDER_BUSY`] when it is out of its slot.
    fn with_provider(
        &self,
        vm: &mut Vm,
        f: impl FnOnce(&mut Provider, &mut Vm) -> Result<(), MissionError>,
    ) -> Result<(), MissionError> {
        self.usable()?;
        if !self.inner.has_provider {
            return Ok(());
        }
        let taken = self.inner.provider.borrow_mut().take();
        let Some(mut p) = taken else {
            return Err(busy());
        };
        let result = f(&mut p, vm);
        *self.inner.provider.borrow_mut() = Some(p);
        result
    }

    /// Refused once the provider was lost ([`lend`]).
    fn usable(&self) -> Result<(), MissionError> {
        if self.inner.lost.get() { Err(lost_error()) } else { Ok(()) }
    }

    /// Bounds synchronous set-transition recursion (`activate_set` / `advance_sub_set`) before mutating the next slot.
    fn enter_set_transition(&self, what: &str) -> Result<TransitionDepthGuard<'_>, MissionError> {
        let depth = self.inner.transition_depth.get();
        if depth >= MAX_SET_TRANSITION_DEPTH {
            return Err(data_error(format!(
                "objective set transition depth limit ({MAX_SET_TRANSITION_DEPTH}) exceeded while advancing {what}"
            )));
        }
        self.inner.transition_depth.set(depth + 1);
        Ok(TransitionDepthGuard {
            cell: &self.inner.transition_depth,
        })
    }

    /// The mission's dialog (module documentation): the one the dialog behavior of its provider runs on, which the
    /// script bridge's dialog-component native shares. Two rules for a holder of this `Rc` (review of PR #337):
    /// - do not replace `DialogSystem::on_line`: the tracker's sink lives there, and every chosen line becomes a
    ///   `Dialog` effect through it;
    /// - do not `dialog::register` it on the VM: the mission's provider runs it through its own handler, and a
    ///   registry handler would make every other provider of the VM talk through this mission's dialog.
    pub fn dialog(&self) -> Rc<RefCell<DialogSystem>> {
        self.inner.dialog.clone()
    }

    /// Runs `f` on the mission's dialog; refused when the dialog is already in use (a call from inside one of its own
    /// calls, which no path of this crate makes).
    pub fn with_dialog<T>(&self, f: impl FnOnce(&mut DialogSystem) -> T) -> Result<T, MissionError> {
        let mut d = self
            .inner
            .dialog
            .try_borrow_mut()
            .map_err(|_| data_error("dialog: the dialog system is already in use".to_string()))?;
        Ok(f(&mut d))
    }

    /// The dialog line as a `Dialog` effect (the C++ `onLine`).
    fn emit_dialog(&self, line: &Line, outcome: &str) {
        self.emit(EffectKind::Dialog, line.event_tag.clone(), line.group.clone(), line.talker.clone());
        let detail = format!(
            "act={};ak={};talker={};outcome={outcome};line={}",
            line.talk_act,
            line.ak_event,
            if line.echo { "echo" } else { "pawn" },
            line.id
        );
        if let Some(e) = self.inner.state.borrow_mut().effects.last_mut() {
            e.detail = detail;
        }
    }

    /// `updateTrackedMission`: while Active or ReadyToTurnIn the mission is the tracked one, its `MissionDialogGroup`
    /// the dialog's priority floor. Refused when the dialog is in use (no path does that).
    fn update_tracked_mission(&self) -> Result<(), MissionError> {
        let tracked = matches!(self.status(), Status::Active | Status::ReadyToTurnIn);
        let d = self.data();
        let group = if tracked { d.dialog_group.as_str() } else { "" };
        let mut dialog = self.inner.dialog.try_borrow_mut().map_err(|_| {
            data_error("dialog: the dialog system is already in use (the tracked mission)".to_string())
        })?;
        dialog.set_tracked_mission(group, d.plot_critical);
        Ok(())
    }

    /// Whether a failed lend lost the provider (every later call is then refused).
    pub fn is_lost(&self) -> bool {
        self.inner.lost.get()
    }

    /// The provider's error lines joined to the tracker's, each once (the C++ `collectProviderErrors`).
    fn collect(&self) {
        let lines = match self.inner.provider.borrow().as_ref() {
            Some(p) => p.errors.clone(),
            None => return,
        };
        let mut s = self.inner.state.borrow_mut();
        for line in lines {
            if !s.errors.contains(&line) {
                s.errors.push(line);
            }
        }
    }

    /// Off-only write-free, load-free preflight of consumed mission, set, and objective properties before accepting or
    /// Validates live mission activation state (`is_skipped_or_inherited`, residency, objective-set layout, and B4
    /// `ObjectiveDefs` / `InitialObjectiveSet` refusal rules; UNVERIFIED) strictly write-free before any tracker
    /// mutation. Returns `Ok(None)` when Off-mode B4 refuses activation (non-empty `ObjectiveDefs` with
    /// `InitialObjectiveSet = None`, or more than 20 objectives), else `Ok(Some((bActivateInitialObjectiveSet,
    /// initial_set_path)))`. `ParityMode::Reference` is unchanged.
    fn validate_sets_for_activation(&self, vm: &Vm) -> Result<Option<(bool, String)>, MissionError> {
        let d = self.data();
        if vm.parity != ParityMode::Off {
            return Ok(Some((d.activate_initial_set, d.initial_set.clone())));
        }
        const WHAT: &str = "MissionTracker.SetMissionStatus";
        let def = self.inner.definition;
        kill_credit::resident(vm, def, WHAT, kill_credit::RECORD)?;
        for name in [
            "InitialObjectiveSet",
            "bActivateInitialObjectiveSet",
            "bPlotCritical",
            "bRepeatable",
            "Dependencies",
            "ObjectiveDependency",
            "ObjectiveSetDefs",
            "ObjectiveDefs",
            "MissionDialogGroup",
            "MissionWeapon",
            "GameStageRegion",
        ] {
            kill_credit::check_not_skipped(vm, def, name, WHAT)?;
        }
        if let Some(weapon_def) = kill_credit::optional_scalar_object(vm, def, "MissionWeapon", WHAT)? {
            kill_credit::resident(vm, weapon_def, WHAT, kill_credit::RECORD)?;
            kill_credit::check_not_skipped(vm, weapon_def, "MissionObjective", WHAT)?;
        }
        let live_obj_defs = kill_credit::optional_scalar_array(vm, def, "ObjectiveDefs", WHAT)?;
        if let Some(ref obj_defs) = live_obj_defs {
            for entry in obj_defs {
                if !matches!(entry, Value::Object(_)) {
                    return Err(kill_credit::script_err(
                        WHAT,
                        format!("ObjectiveDefs element holds {}, expected Object", entry.kind_name()),
                    )
                    .into());
                }
            }
        }
        let live_activate_initial =
            kill_credit::optional_scalar_bool(vm, def, "bActivateInitialObjectiveSet", true, WHAT)?;
        let live_initial_obj = kill_credit::optional_scalar_object(vm, def, "InitialObjectiveSet", WHAT)?;
        // B4 (NATIVE_MISSION_DISPATCH.md:189-190, UNVERIFIED): refuse write-free before mutating tracker state when
        // ObjectiveDefs has > 20 entries, or when ObjectiveDefs is non-empty and InitialObjectiveSet is None.
        if let Some(ref obj_defs) = live_obj_defs
            && (obj_defs.len() > 20 || (!obj_defs.is_empty() && live_initial_obj.is_none()))
        {
            return Ok(None);
        }
        let live_initial_path = match live_initial_obj {
            None => String::new(),
            Some(init_obj) => {
                kill_credit::resident(vm, init_obj, WHAT, kill_credit::RECORD)?;
                for name in [
                    "ObjectiveSetName",
                    "NextSet",
                    "bCanCompleteMission",
                    "bAutoEnableNextSet",
                    "ObjectiveDefinitions",
                ] {
                    kill_credit::check_not_skipped(vm, init_obj, name, WHAT)?;
                }
                let init_cls = class_path_of(vm, init_obj)?;
                if init_cls == BRANCHING_SET_CLASS {
                    kill_credit::check_not_skipped(vm, init_obj, "BranchedObjectiveDefinitions", WHAT)?;
                }
                if init_cls == COLLECTION_SET_CLASS {
                    kill_credit::check_not_skipped(vm, init_obj, "ObjectiveSetDefinitions", WHAT)?;
                }
                if let Some(parsed) = d.sets.iter().find(|s| s.obj == init_obj) {
                    parsed.path.clone()
                } else if live_activate_initial {
                    return Err(NotYet::not_read(
                        format!("{WHAT}: live InitialObjectiveSet {} was not parsed in MissionDefinition", init_cls),
                        kill_credit::RECORD,
                    )
                    .into());
                } else {
                    String::new()
                }
            }
        };
        for set in &d.sets {
            kill_credit::resident(vm, set.obj, WHAT, kill_credit::RECORD)?;
            for name in [
                "ObjectiveSetName",
                "NextSet",
                "bCanCompleteMission",
                "bAutoEnableNextSet",
                "ObjectiveDefinitions",
            ] {
                kill_credit::check_not_skipped(vm, set.obj, name, WHAT)?;
            }
            if set.cls == BRANCHING_SET_CLASS {
                kill_credit::check_not_skipped(vm, set.obj, "BranchedObjectiveDefinitions", WHAT)?;
            }
            if set.cls == COLLECTION_SET_CLASS {
                kill_credit::check_not_skipped(vm, set.obj, "ObjectiveSetDefinitions", WHAT)?;
            }
            for (_, _, obj) in set.all_objective_entries() {
                kill_credit::resident(vm, obj, WHAT, kill_credit::RECORD)?;
                for name in [
                    "ObjectiveName",
                    "ObjectiveCount",
                    "bRememberItemsWithinObjective",
                    "bObjectiveIsOptional",
                    "ProgressMessage",
                    "StatId",
                ] {
                    kill_credit::check_not_skipped(vm, obj, name, WHAT)?;
                }
            }
        }
        Ok(Some((live_activate_initial, live_initial_path)))
    }

    /// B4 (UNVERIFIED): ReadyToTurnIn only from Active, Complete only from ReadyToTurnIn; in `ParityMode::Off`, Active
    /// also accepts `Failed` or `Complete` when `bRepeatable` is true (clearing active sets, stat listeners and
    /// progress before reactivating; `NATIVE_MISSION_KILL_CREDIT_AND_SECOND_WIND.md` section 2.4.1), and `Failed` is
    /// allowed from Active. Every accepted change fires `Default` with id 6 + the status number. Inside the branch, in
    /// order: the state, the script hook (`UpdateMissionStatus`), `SetActiveMission` pending kickoff record (Active,
    /// propagating `activating_player` and authority/record/player-level guards in Off, section 2.4.2), the status
    /// effect, the lent weapon (granted inside Active, removed inside Complete: observed in the real game,
    /// FIRE_MISSION_GOLDEN_TRACE.md lane L2), the observers, the event.
    fn set_status(
        &self,
        vm: &mut Vm,
        status: Status,
        activating_player: Option<ObjRef>,
        kickoff_guards: ActiveMissionGuards,
    ) -> Result<bool, MissionError> {
        // Off-only write-free, load-free preflight before any mutation (section 4.1(1)/(2)).
        let off_repeatable = if vm.parity == ParityMode::Off && status == Status::Active {
            const WHAT: &str = "MissionTracker.SetMissionStatus";
            let Some(_) = self.validate_sets_for_activation(vm)? else {
                return Ok(false);
            };
            let def = self.inner.definition;
            let rep = kill_credit::optional_scalar_bool(vm, def, "bRepeatable", false, WHAT)?;
            let plot = kill_credit::optional_scalar_bool(vm, def, "bPlotCritical", false, WHAT)?;
            if kickoff_guards.is_authority
                && kickoff_guards.has_tracked_mission
                && !plot
                && kickoff_guards.player_level_early_exit.is_none()
            {
                return Err(NotYet::not_read(
                    "MissionTracker.SetActiveMission: non-plot-critical / non-activation player-level early-exit gate",
                    BRIDGE_RECORD,
                )
                .into());
            }
            rep
        } else {
            self.inner.data.repeatable
        };
        {
            let mut s = self.inner.state.borrow_mut();
            let current = s.status.unwrap_or(Status::NotStarted);
            let repeatable_restart = vm.parity == ParityMode::Off
                && status == Status::Active
                && current == Status::Complete
                && off_repeatable;
            let failed_restart =
                vm.parity == ParityMode::Off && status == Status::Active && current == Status::Failed;
            let off_fail = vm.parity == ParityMode::Off && status == Status::Failed && current == Status::Active;
            let allowed = repeatable_restart
                || failed_restart
                || off_fail
                || matches!(
                    (status, current),
                    (Status::Active, Status::NotStarted)
                        | (Status::ReadyToTurnIn, Status::Active)
                        | (Status::Complete, Status::ReadyToTurnIn)
                );
            if !allowed {
                return Ok(false);
            }
            if repeatable_restart || failed_restart {
                clear_active_sets_and_stats(&self.inner.data, &mut s);
                s.progress.clear();
                s.completed_objectives.clear();
                s.completed_sets.clear();
            }
            s.status = Some(status);
            if matches!(status, Status::Complete | Status::Failed) {
                clear_active_sets_and_stats(&self.inner.data, &mut s);
                if status == Status::Failed {
                    s.progress.clear();
                    s.completed_objectives.clear();
                    s.completed_sets.clear();
                }
            }
        }
        self.update_tracked_mission()?;
        if let Some(f) = self.hooks().status {
            f(vm, status.number())?;
        }
        if status == Status::Active {
            if vm.parity == ParityMode::Off {
                let _ = self.set_active_mission(
                    vm,
                    Some(self.inner.definition),
                    true,
                    activating_player,
                    kickoff_guards,
                )?;
            } else {
                // Reference keeps the C++ rule (write only when none is pending).
                let mut s = self.inner.state.borrow_mut();
                if !s.heard_kickoff && !s.kickoff_pending {
                    s.kickoff_pending = true;
                    s.kickoff_from_activation = true;
                    s.kickoff_mission = Some(self.inner.definition);
                    s.kickoff_player = None;
                }
            }
        }
        self.emit(EffectKind::StatusChanged, status.name().to_string(), String::new(), String::new());
        // The lent weapon. Reference: the C++, granted and removed when `lends`. Off (decision 2026-11-16-81, the bridge
        // note's "Mission weapon granting" and "Complete"): granted inside Active only when `lends` and the mission
        // has a `GameStageRegion`; removed inside Complete when the mission has a `MissionWeapon`. UNVERIFIED.
        let (grant, remove) = {
            let d = self.data();
            match vm.parity {
                ParityMode::Reference => (lends(d), lends(d)),
                _ => (lends(d) && d.stage_region, !d.weapon.is_empty()),
            }
        };
        let weapon = self.data().weapon.clone();
        match status {
            Status::Active if grant => self.emit(EffectKind::MissionWeaponGranted, weapon, String::new(), String::new()),
            Status::Complete if remove => {
                self.emit(EffectKind::MissionWeaponRemoved, weapon, String::new(), String::new())
            }
            _ => {}
        }
        self.notify(vm, Notification::StatusChanged)?;
        self.fire(vm, "Default", link::STATUS_BASE + i32::from(status.number()))?;
        Ok(true)
    }

    /// `MissionTracker.SetActiveMission(Mission, bFromActivation, ActivatingPlayer)` pending-kickoff record rule in
    /// `ParityMode::Off` (`NATIVE_MISSION_KILL_CREDIT_AND_SECOND_WIND.md` sections 2.4.2 and 4.1(2), UNVERIFIED).
    ///
    /// Write-free, load-free preflight checks `mission` residency and scalar `bPlotCritical` (`Bool`, `array_dim == 1`).
    /// Enforces all guards before touching `PendingMissionKickoff`: authority (`guards.is_authority`), non-`None`
    /// `mission`, the non-plot-critical / non-activation player-level early-exit gate when a tracked mission already
    /// exists, an existing tracker record for `mission` (`mission == self.definition()` and `has_record()`), status
    /// neither `NotStarted` nor `Failed`, and `heard_kickoff == false`. Only when all guards hold: a `bPlotCritical`
    /// mission unconditionally overwrites `PendingMissionKickoff`, whereas a non-plot-critical mission only writes when
    /// the pending slot is empty. Returns `true` when `PendingMissionKickoff` was written. `Reference` is a no-op.
    pub fn set_active_mission(
        &self,
        vm: &Vm,
        mission: Option<ObjRef>,
        from_activation: bool,
        activating_player: Option<ObjRef>,
        guards: ActiveMissionGuards,
    ) -> Result<bool, MissionError> {
        if vm.parity != ParityMode::Off {
            return Ok(false);
        }
        let Some(mission_obj) = mission else {
            return Ok(false);
        };
        const WHAT: &str = "MissionTracker.SetActiveMission";
        kill_credit::resident(vm, mission_obj, WHAT, kill_credit::RECORD)?;
        let plot_critical = kill_credit::optional_scalar_bool(vm, mission_obj, "bPlotCritical", false, WHAT)?;
        if !guards.is_authority {
            return Ok(false);
        }
        if guards.has_tracked_mission && (!plot_critical || !from_activation) {
            match guards.player_level_early_exit {
                Some(true) => return Ok(false),
                Some(false) => {}
                None => {
                    return Err(NotYet::not_read(
                        "MissionTracker.SetActiveMission: non-plot-critical / non-activation player-level early-exit gate",
                        BRIDGE_RECORD,
                    )
                    .into());
                }
            }
        }
        if mission_obj != self.inner.definition {
            return Ok(false);
        }
        let mut s = self.inner.state.borrow_mut();
        let Some(status) = s.status else {
            return Ok(false);
        };
        if matches!(status, Status::NotStarted | Status::Failed) || s.heard_kickoff {
            return Ok(false);
        }
        if !plot_critical && s.kickoff_pending {
            return Ok(false);
        }
        s.kickoff_pending = true;
        s.kickoff_mission = Some(mission_obj);
        s.kickoff_player = activating_player;
        s.kickoff_from_activation = from_activation;
        Ok(true)
    }

    /// `MissionTracker.NotifyPawnDied` in `ParityMode::Off` (`NATIVE_MISSION_KILL_CREDIT_AND_SECOND_WIND.md` sections
    /// 2.2, 2.3 and 4.1(5), UNVERIFIED): runs in exact native pass order — (1) write-free entry preflight on
    /// `DefendMissions` and dead pawn's `MissionObjectiveToUpdateOnDeath`, applying the direct update first;
    /// (2) live snapshot of `CharacterClass.KilledStatID` listeners taken when this pass is reached (so set transitions
    /// from pass 1 register their listeners in time); (3) live snapshot of `Allegiance.AllegianceKilledStat` listeners
    /// taken when this pass is reached. Re-validates `KillRestrictions` after any intervening callback mutation and
    /// marks any post-mutation failure `after_partial_writes`. Returns the number of applied updates. `Reference` is a
    /// no-op.
    pub fn notify_pawn_died(
        &self,
        vm: &mut Vm,
        tracker_obj: ObjRef,
        event: &kill_credit::KillEvent,
    ) -> Result<usize, MissionError> {
        if vm.parity != ParityMode::Off {
            return Ok(0);
        }
        self.usable()?;
        let before = ow_world::pools::Counters::read(vm);
        let before_code_loads = vm.class_code_loads();
        let before_state = (self.save_state(), self.inner.state.borrow().effects.len());
        let mut count = 0usize;

        let mark_if_mutated = |vm: &Vm, count: usize, e: MissionError| -> MissionError {
            let state_moved =
                self.save_state() != before_state.0 || self.inner.state.borrow().effects.len() != before_state.1;
            let mutated =
                count > 0 || before.moved(vm) || vm.class_code_loads() != before_code_loads || state_moved;
            if !mutated {
                return e;
            }
            match e {
                BehaviorError::Vm(v) => BehaviorError::Vm(ow_world::pools::after_partial_writes(v)),
                other => other,
            }
        };

        // Pass 1 (entry preflight + dead pawn's MissionObjectiveToUpdateOnDeath).
        if let Some(direct_path) = kill_credit::preflight_pawn_died_entry(
            vm,
            tracker_obj,
            |obj| self.can_update_objective_object(vm, obj),
            event,
        )? {
            let step = self
                .update_objective_by_path(vm, &direct_path, 0)
                .map_err(|e| mark_if_mutated(vm, count, e))?;
            if step {
                count += 1;
            }
        }

        // Helper for stat-keyed passes (3A: KilledStatID, 3B: AllegianceKilledStat):
        // snapshots the live multimap when the pass is reached, preflights all entries before mutating inside the pass
        // while RETAINING every listener in snapshot order, and re-evaluates each listener's restrictions when its turn
        // arrives after any earlier callback ran (catching both failing->passing and passing->failing transitions).
        let run_stat_pass = |vm: &mut Vm, stat_id: &str, count: &mut usize| -> Result<(), MissionError> {
            let snapshot = self.inner.state.borrow().kill_stats.snapshot(stat_id);
            if snapshot.is_empty() {
                return Ok(());
            }
            let mut entries = Vec::with_capacity(snapshot.len());
            for entry in snapshot {
                let passed = kill_credit::passes_kill_restrictions(vm, entry.object, event)
                    .map_err(|e| mark_if_mutated(vm, *count, e.into()))?;
                entries.push((entry, passed));
            }
            let mut pass_ran_callback = false;
            for (entry, initial_passed) in entries {
                let passed = if pass_ran_callback {
                    kill_credit::passes_kill_restrictions(vm, entry.object, event)
                        .map_err(|e| mark_if_mutated(vm, *count, e.into()))?
                } else {
                    initial_passed
                };
                if !passed {
                    continue;
                }
                let step = self
                    .update_objective_by_path(vm, &entry.path, 0)
                    .map_err(|e| mark_if_mutated(vm, *count, e))?;
                pass_ran_callback = true;
                if step {
                    *count += 1;
                }
            }
            Ok(())
        };

        // Pass 2 (3A): CharacterClass.KilledStatID (live snapshot after Pass 1).
        if let Some(stat_id) = kill_credit::killed_stat_id_for_pawn(vm, event.killed_pawn)
            .map_err(|e| mark_if_mutated(vm, count, e.into()))?
        {
            run_stat_pass(vm, &stat_id, &mut count)?;
        }

        // Pass 3 (3B): Allegiance.AllegianceKilledStat (live snapshot after Pass 2).
        if let Some(stat_id) = kill_credit::allegiance_stat_id_for_pawn(vm, event.killed_pawn)
            .map_err(|e| mark_if_mutated(vm, count, e.into()))?
        {
            run_stat_pass(vm, &stat_id, &mut count)?;
        }

        Ok(count)
    }

    /// B3 (UNVERIFIED): only the active set's `NextSet`, an active collection sub-set's `NextSet` (in Off), or the
    /// initial set while no set is active; anything else is ignored silently.
    fn request_advance(&self, vm: &mut Vm, target: &str) -> Result<(), MissionError> {
        if target.is_empty() {
            return Ok(());
        }
        let active = self.active_set();
        let d = self.data();
        let next_of_active = d.find_set(&active).is_some_and(|s| s.next == target);
        if next_of_active || (active.is_empty() && target == d.initial_set) {
            self.activate_set(vm, target)?;
        } else if vm.parity == ParityMode::Off {
            let matching_sub = {
                let s = self.inner.state.borrow();
                s.active_sub_sets
                    .iter()
                    .find(|sub_path| d.find_set(sub_path).is_some_and(|sub| sub.next == target))
                    .cloned()
            };
            if let Some(sub_path) = matching_sub {
                let _ = self.advance_sub_set(vm, &sub_path)?;
            }
        }
        Ok(())
    }

    /// B3 (UNVERIFIED): refused when ReadyToTurnIn, Complete, or Failed; the set's event with id 4; then the B2
    /// evaluation when the set can complete the mission and is still active. In Off mode, collection sets register up
    /// to 4 sub-sets into `active_sub_sets` and branching sets register both `ObjectiveDefinitions` and
    /// `BranchedObjectiveDefinitions`.
    fn activate_set(&self, vm: &mut Vm, path: &str) -> Result<bool, MissionError> {
        if matches!(self.status(), Status::ReadyToTurnIn | Status::Complete | Status::Failed) {
            return Ok(false);
        }
        let d = self.data();
        let Some(set) = d.find_set(path) else {
            self.inner
                .state
                .borrow_mut()
                .errors
                .push(format!("advance to unknown objective set {path}"));
            return Ok(false);
        };
        let supported = if vm.parity == ParityMode::Off {
            matches!(set.cls.as_str(), OBJECTIVE_SET_CLASS | COLLECTION_SET_CLASS | BRANCHING_SET_CLASS)
        } else {
            set.cls == OBJECTIVE_SET_CLASS
        };
        if !supported {
            self.inner
                .state
                .borrow_mut()
                .errors
                .push(format!("unsupported objective set class {} ({})", set.cls, set.name));
            return Ok(false);
        }
        let _depth_guard = self.enter_set_transition(path)?;
        let activated_subs: Vec<String> = {
            let mut s = self.inner.state.borrow_mut();
            let mut subs_out = Vec::new();
            if vm.parity == ParityMode::Off {
                clear_active_sets_and_stats(d, &mut s);
                s.active_set = path.to_string();
                if set.cls == COLLECTION_SET_CLASS {
                    // B3 (NATIVE_MISSION_DISPATCH.md:179): at most 4 sub-sets become active and get id 4; more than 4
                    // stores the set and activates no sub-sets.
                    if set.raw_sub_set_count <= kill_credit::MAX_COLLECTION_SUB_SETS {
                        for sub in &set.sub_sets {
                            s.active_sub_sets.push(sub.clone());
                            register_parsed_set(d, &mut s, sub);
                            if let Some(sub_set) = d.find_set(sub) {
                                subs_out.push(sub_set.name.clone());
                            }
                        }
                    }
                }
                register_parsed_set(d, &mut s, path);
            } else {
                s.active_set = path.to_string();
            }
            subs_out
        };
        for sub_name in activated_subs {
            if vm.parity == ParityMode::Off
                && (matches!(self.status(), Status::ReadyToTurnIn | Status::Complete | Status::Failed)
                    || self.active_set() != path)
            {
                return Ok(true);
            }
            self.fire(vm, &sub_name, link::SET_ACTIVATED)?;
        }
        if vm.parity == ParityMode::Off
            && (matches!(self.status(), Status::ReadyToTurnIn | Status::Complete | Status::Failed)
                || self.active_set() != path)
        {
            return Ok(true);
        }
        self.emit(EffectKind::ObjectiveSetActive, set.name.clone(), String::new(), String::new());
        self.notify(vm, Notification::ObjectiveSetChanged)?;
        self.fire(vm, &set.name, link::SET_ACTIVATED)?;
        if set.can_complete && self.active_set() == path {
            self.evaluate_set(vm, None)?;
        }
        Ok(true)
    }

    /// Advances an active collection sub-set to its `NextSet` in `ParityMode::Off`, unregistering the old sub-set's
    /// kill-stat listeners and registering `NextSet` (or removing the slot when `NextSet` is empty; section 2.2,
    /// UNVERIFIED). Returns `true` if `sub_set_path` was active.
    pub fn advance_sub_set(&self, vm: &mut Vm, sub_set_path: &str) -> Result<bool, MissionError> {
        if vm.parity != ParityMode::Off {
            return Ok(false);
        }
        self.usable()?;
        if matches!(self.status(), Status::ReadyToTurnIn | Status::Complete | Status::Failed) {
            return Ok(false);
        }
        let d = self.data();
        let pos = {
            let s = self.inner.state.borrow();
            let Some(pos) = s.active_sub_sets.iter().position(|p| p == sub_set_path) else {
                return Ok(false);
            };
            pos
        };
        let _depth_guard = self.enter_set_transition(sub_set_path)?;
        let next_path = {
            let mut s = self.inner.state.borrow_mut();
            if s.active_sub_sets.get(pos).is_none_or(|p| p != sub_set_path) {
                return Ok(false);
            }
            unregister_parsed_set(d, &mut s, sub_set_path);
            let next = d.find_set(sub_set_path).map(|set| set.next.clone()).unwrap_or_default();
            if !next.is_empty() && d.find_set(&next).is_some() {
                s.active_sub_sets[pos] = next.clone();
                register_parsed_set(d, &mut s, &next);
                Some(next)
            } else {
                s.active_sub_sets.remove(pos);
                None
            }
        };
        if let Some(next_path) = next_path
            && let Some(next_set) = d.find_set(&next_path)
        {
            self.emit(EffectKind::ObjectiveSetActive, next_set.name.clone(), String::new(), String::new());
            self.notify(vm, Notification::ObjectiveSetChanged)?;
            self.fire(vm, &next_set.name, link::SET_ACTIVATED)?;
        }
        Ok(true)
    }

    /// B2 (NATIVE_MISSION_DISPATCH.md:149-169, UNVERIFIED):
    /// - Standard set: complete when all `ObjectiveDefinitions` are complete; only optional objectives left in a
    ///   `bCanCompleteMission` set transitions to `ReadyToTurnIn`.
    /// - Branching set (`MissionObjectiveSetBranchingDefinition`): complete when all `ObjectiveDefinitions` are
    ///   complete OR when **every** objective in `BranchedObjectiveDefinitions` is complete (separate completion path).
    /// - Collection set (`MissionObjectiveSetCollectionDefinition`): a completed sub-set containing the just-finished
    ///   objective fires id 5; if `bAutoEnableNextSet` + `NextSet`, advances that sub-set (restarting evaluation if
    ///   `NextSet.bCanCompleteMission`). The collection completes when every active sub-set is complete **and** has
    ///   `bCanCompleteMission`, firing the collection's own event with **id 6** (`link::COLLECTION_COMPLETED`), then
    ///   `bCanCompleteMission` -> `ReadyToTurnIn` else `bAutoEnableNextSet` -> `NextSet`.
    fn evaluate_set(&self, vm: &mut Vm, just_completed: Option<&str>) -> Result<(), MissionError> {
        let d = self.data();
        let active = self.active_set();
        let Some(set) = d.find_set(&active) else {
            return Ok(());
        };
        if vm.parity == ParityMode::Off && set.cls == COLLECTION_SET_CLASS {
            let collection_is_complete = |s: &State| -> bool {
                !s.active_sub_sets.is_empty()
                    && s.active_sub_sets.iter().all(|sp| {
                        d.find_set(sp)
                            .is_some_and(|sub| sub.can_complete && set_is_complete(s, sub))
                    })
            };
            let mut finished_obj = just_completed;
            for _ in 0..64 {
                if self.status() != Status::Active || self.active_set() != active {
                    return Ok(());
                }
                let subs = self.inner.state.borrow().active_sub_sets.clone();
                let mut restarted = false;
                for sub_path in &subs {
                    if self.status() != Status::Active || self.active_set() != active {
                        return Ok(());
                    }
                    if !self.inner.state.borrow().active_sub_sets.contains(sub_path) {
                        continue;
                    }
                    let Some(sub) = d.find_set(sub_path) else {
                        continue;
                    };
                    let sub_complete = {
                        let s = self.inner.state.borrow();
                        set_is_complete(&s, sub)
                    };
                    if !sub_complete {
                        continue;
                    }
                    let contains_finished = finished_obj
                        .is_none_or(|n| sub.all_objective_entries().any(|(on, _, _)| on == n));
                    if contains_finished && self.inner.state.borrow_mut().completed_sets.insert(sub.path.clone()) {
                        self.fire(vm, &sub.name, link::SET_COMPLETED)?;
                        // Refresh status, active set, and active sub-sets after id 5 callback so we never act on stale
                        // state if the callback transitioned the mission or mutated the active set/sub-set list.
                        if self.status() != Status::Active || self.active_set() != active {
                            return Ok(());
                        }
                        if self.inner.state.borrow().active_sub_sets != subs {
                            finished_obj = None;
                            restarted = true;
                            break;
                        }
                    }
                    if sub.auto_next && !sub.next.is_empty() {
                        let next_can_complete = d.find_set(&sub.next).is_some_and(|n| n.can_complete);
                        let _ = self.advance_sub_set(vm, sub_path)?;
                        if self.status() != Status::Active || self.active_set() != active {
                            return Ok(());
                        }
                        if next_can_complete {
                            finished_obj = None;
                            restarted = true;
                            break;
                        }
                    }
                }
                if restarted {
                    continue;
                }
                // Refresh status and active set after sub-set callbacks before evaluating collection completion.
                if self.status() != Status::Active {
                    return Ok(());
                }
                let current_active = self.active_set();
                if current_active != active {
                    return Ok(());
                }
                let Some(current_set) = d.find_set(&current_active) else {
                    return Ok(());
                };
                let pre_id6_subs = self.inner.state.borrow().active_sub_sets.clone();
                if !collection_is_complete(&self.inner.state.borrow()) {
                    return Ok(());
                }
                if self
                    .inner
                    .state
                    .borrow()
                    .in_flight_collection_completed
                    .contains(&current_set.path)
                {
                    // An outer `evaluate_set` is still dispatching id 6 (`COLLECTION_COMPLETED`) for this collection;
                    // defer the collection transition until that dispatch returns and rechecks live state.
                    return Ok(());
                }
                if self.inner.state.borrow_mut().completed_sets.insert(current_set.path.clone()) {
                    {
                        self.inner
                            .state
                            .borrow_mut()
                            .in_flight_collection_completed
                            .insert(current_set.path.clone());
                        let _in_flight = InFlightCollectionGuard {
                            state: &self.inner.state,
                            set_path: current_set.path.clone(),
                        };
                        self.fire(vm, &current_set.name, link::COLLECTION_COMPLETED)?;
                    }
                    // Refresh status, active set, and live active_sub_sets after id 6 callback so advancing a
                    // completed sub-set to an unfinished successor does not wrongly transition the collection.
                    if self.status() != Status::Active || self.active_set() != current_active {
                        return Ok(());
                    }
                    if self.inner.state.borrow().active_sub_sets != pre_id6_subs {
                        finished_obj = None;
                        continue;
                    }
                    if !collection_is_complete(&self.inner.state.borrow()) {
                        return Ok(());
                    }
                }
                let Some(post_set) = d.find_set(&current_active) else {
                    return Ok(());
                };
                if post_set.can_complete {
                    self.set_status(vm, Status::ReadyToTurnIn, None, ActiveMissionGuards::default())?;
                } else if post_set.auto_next && !post_set.next.is_empty() {
                    self.activate_set(vm, &post_set.next)?;
                }
                return Ok(());
            }
            return Ok(());
        }
        let (all, required) = {
            let s = self.inner.state.borrow();
            let all = set_is_complete(&s, set);
            let mut required = !set.objectives.is_empty() && set.can_complete;
            if required {
                for objective in &set.objectives {
                    if s.completed_objectives.contains(objective) {
                        continue;
                    }
                    let optional = d.objectives.get(objective).is_some_and(|o| o.optional);
                    if !optional {
                        required = false;
                        break;
                    }
                }
            }
            (all, required)
        };
        if all {
            if !self.inner.state.borrow_mut().completed_sets.insert(set.path.clone()) {
                return Ok(());
            }
            self.fire(vm, &set.name, link::SET_COMPLETED)?;
            if vm.parity == ParityMode::Off {
                if self.status() != Status::Active || self.active_set() != active {
                    return Ok(());
                }
            }
            if set.can_complete {
                self.set_status(vm, Status::ReadyToTurnIn, None, ActiveMissionGuards::default())?;
            } else if set.auto_next && !set.next.is_empty() {
                self.activate_set(vm, &set.next)?;
            }
        } else if required && self.status() == Status::Active {
            self.set_status(vm, Status::ReadyToTurnIn, None, ActiveMissionGuards::default())?;
        }
        Ok(())
    }

    /// `ActivateMission` (B4, UNVERIFIED): NotStarted (or Failed / repeatable Complete in Off) -> Active (`Default` id
    /// 7), then the initial set only when `bActivateInitialObjectiveSet`. Acceptance also writes the pending kickoff
    /// record via `set_active_mission`, which the next [`MissionSystem::tick`] consumes. False when
    /// [`MissionSystem::can_start`] does not hold.
    pub fn accept(&self, vm: &mut Vm, completed: &DetSet<String>) -> Result<bool, MissionError> {
        self.accept_with_player(vm, completed, None, ActiveMissionGuards::default())
    }

    /// `ActivateMission(Mission, ActivatingPlayer)` propagating `activating_player` and `ActiveMissionGuards` into the
    /// pending kickoff record (`SetActiveMission`, section 2.4.2 / 4.1(2), UNVERIFIED).
    pub fn accept_with_player(
        &self,
        vm: &mut Vm,
        completed: &DetSet<String>,
        activating_player: Option<ObjRef>,
        kickoff_guards: ActiveMissionGuards,
    ) -> Result<bool, MissionError> {
        self.usable()?;
        if !self.can_start(completed, vm)? {
            return Ok(false);
        }
        let Some((activate_initial, initial_set)) = self.validate_sets_for_activation(vm)? else {
            return Ok(false);
        };
        if !self.set_status(vm, Status::Active, activating_player, kickoff_guards)? {
            return Ok(false);
        }
        if activate_initial && self.active_set().is_empty() && !initial_set.is_empty() {
            self.activate_set(vm, &initial_set)?;
        }
        self.collect();
        Ok(true)
    }

    /// Off-only `Active -> Failed` transition (clears active sets, stat listeners, and progress so the mission can
    /// restart via `CanStartMission` / `ActivateMission`; section 2.2 / 2.4.1, UNVERIFIED). Reference returns `false`.
    pub fn fail_mission(&self, vm: &mut Vm) -> Result<bool, MissionError> {
        self.usable()?;
        if vm.parity != ParityMode::Off {
            return Ok(false);
        }
        let ok = self.set_status(vm, Status::Failed, None, ActiveMissionGuards::default())?;
        self.collect();
        Ok(ok)
    }

    /// `PlayKickoff` / `PlayKickoffDialogOnly`: `Default` with id 12 / 13, played at once (consuming the pending
    /// record). False unless Active.
    pub fn kickoff(&self, vm: &mut Vm, dialog_only: bool) -> Result<bool, MissionError> {
        self.usable()?;
        if self.status() != Status::Active {
            return Ok(false);
        }
        let id = if dialog_only { link::KICKOFF_DIALOG_ONLY } else { link::KICKOFF };
        self.fire(vm, "Default", id)?;
        {
            let mut s = self.inner.state.borrow_mut();
            s.heard_kickoff = true;
            s.kickoff_pending = false;
            s.kickoff_mission = None;
            s.kickoff_player = None;
        }
        self.collect();
        Ok(true)
    }

    /// `PlayTurnIn` with a mission: `Default` with id 14 and nothing else (bridge note).
    pub fn play_turn_in(&self, vm: &mut Vm) -> Result<(), MissionError> {
        self.usable()?;
        self.fire(vm, "Default", link::TURN_IN)?;
        self.collect();
        Ok(())
    }

    /// `MissionTracker.UpdateObjective` by objective name: one queued update (+1, or the bit ORed in for a bit-mask
    /// objective). Returns whether the first queued update (this one, unless one is already being applied) was
    /// applied.
    pub fn update_objective(&self, vm: &mut Vm, name: &str, bit: i32) -> Result<bool, MissionError> {
        self.update(vm, name, bit)
    }

    /// What `Behavior_UpdateMissionObjective` names: the objective by path. A path of no objective of this mission is
    /// an error line and false.
    pub fn update_objective_by_path(&self, vm: &mut Vm, path: &str, bit: i32) -> Result<bool, MissionError> {
        self.update_by_path(vm, path, bit)
    }

    fn update_by_path(&self, vm: &mut Vm, path: &str, bit: i32) -> Result<bool, MissionError> {
        let found = self
            .data()
            .objectives
            .iter()
            .find(|(_, o)| o.path == path)
            .map(|(name, _)| name.clone());
        match found {
            Some(name) => self.update(vm, &name, bit),
            None => {
                self.inner
                    .state
                    .borrow_mut()
                    .errors
                    .push(format!("objective is not part of this mission: {path}"));
                Ok(false)
            }
        }
    }

    /// B1 (UNVERIFIED): updates are queued; one raised while another is applied waits its turn instead of nesting. A
    /// failure empties the queue.
    fn update(&self, vm: &mut Vm, name: &str, bit: i32) -> Result<bool, MissionError> {
        self.usable()?;
        {
            let mut s = self.inner.state.borrow_mut();
            s.updates.push_back((name.to_string(), bit));
            if s.draining {
                return Ok(true);
            }
            s.draining = true;
        }
        let mut first: Option<bool> = None;
        let mut drained = 0usize;
        loop {
            let next = self.inner.state.borrow_mut().updates.pop_front();
            let Some((name, value)) = next else {
                break;
            };
            drained += 1;
            if drained > MAX_OBJECTIVE_UPDATE_DRAIN {
                let mut s = self.inner.state.borrow_mut();
                s.draining = false;
                s.updates.clear();
                return Err(BehaviorError::Vm(VmError::Script {
                    function: "MissionTracker.UpdateObjective".to_string(),
                    message: format!("objective update drain exceeded {MAX_OBJECTIVE_UPDATE_DRAIN} iterations"),
                }));
            }
            match self.apply_update(vm, &name, value) {
                Ok(applied) => {
                    first.get_or_insert(applied);
                }
                Err(e) => {
                    let mut s = self.inner.state.borrow_mut();
                    s.draining = false;
                    s.updates.clear();
                    return Err(e);
                }
            }
        }
        self.inner.state.borrow_mut().draining = false;
        self.collect();
        Ok(first.unwrap_or(false))
    }

    /// B1 (UNVERIFIED): id 3 on every accepted update; complete when the count equals `ObjectiveCount`; then the set
    /// evaluation, and only then id 2.
    fn apply_update(&self, vm: &mut Vm, name: &str, bit: i32) -> Result<bool, MissionError> {
        if self.status() != Status::Active {
            return Ok(false);
        }
        let d = self.data();
        let active_obj_ref = {
            let s = self.inner.state.borrow();
            let find_in = |set_path: &str| {
                d.find_set(set_path)
                    .and_then(|set| set.all_objective_entries().find(|(n, _, _)| *n == name).map(|(_, _, r)| r))
            };
            find_in(&s.active_set).or_else(|| s.active_sub_sets.iter().find_map(|sub| find_in(sub)))
        };
        let Some(active_obj_ref) = active_obj_ref else {
            return Ok(false);
        };
        if !self.objective_in_live_defs(vm, active_obj_ref, "MissionTracker.UpdateObjective")? {
            return Ok(false);
        }
        let Some(objective) = d.objectives.get(name) else {
            return Ok(false);
        };
        let count = {
            let mut s = self.inner.state.borrow_mut();
            if progress_of(d, &s, name) >= objective.count {
                return Ok(false);
            }
            // The zero-bit refusal comes before the progress entry is made, as in the C++ (`mission.cpp`), so a refused
            // update leaves no `progress=` line in the save text.
            if objective.mask && bit == 0 {
                return Ok(false);
            }
            let entry = s.progress.entry(name.to_string()).or_insert(0);
            if objective.mask {
                *entry |= bit;
            } else {
                // Below the count, which is an i32: the increment cannot pass i32::MAX.
                *entry += 1;
            }
            progress_of(d, &s, name)
        };
        self.emit(EffectKind::ObjectiveUpdated, name.to_string(), count.to_string(), String::new());
        self.notify(vm, Notification::ObjectiveUpdated)?;
        if let Some(f) = self.hooks().objective {
            f(vm, &objective.path, bit)?;
        }
        self.fire(vm, name, link::OBJECTIVE_PROGRESS)?;
        if count != objective.count {
            return Ok(true);
        }
        self.inner.state.borrow_mut().completed_objectives.insert(name.to_string());
        self.emit(EffectKind::ObjectiveComplete, name.to_string(), String::new(), String::new());
        self.notify(vm, Notification::ObjectiveComplete)?;
        self.evaluate_set(vm, Some(name))?;
        self.fire(vm, name, link::OBJECTIVE_COMPLETED)?;
        Ok(true)
    }

    /// `RunMissionCustomEvent`: id 0, unless the mission is Complete (B4, UNVERIFIED).
    pub fn custom_event(&self, vm: &mut Vm, name: &str) -> Result<bool, MissionError> {
        self.usable()?;
        if self.status() == Status::Complete {
            return Ok(false);
        }
        self.fire(vm, name, link::CUSTOM)?;
        self.collect();
        Ok(true)
    }

    /// Turn-in: ReadyToTurnIn -> Complete and a `Reward` effect naming the XP attribute.
    pub fn turn_in_mission(&self, vm: &mut Vm) -> Result<bool, MissionError> {
        self.usable()?;
        if !self.set_status(vm, Status::Complete, None, ActiveMissionGuards::default())? {
            return Ok(false);
        }
        let xp = self.data().xp_attribute.clone();
        self.emit(EffectKind::Reward, xp, String::new(), String::new());
        self.collect();
        Ok(true)
    }

    /// The tracker tick: the pending kickoff record is consumed (the kickoff hook runs, then `PlayKickoff` (id 12) when
    /// the record came from an activation, else `PlayKickoffDialogOnly` (13); the kickoff is heard and the record
    /// cleared; bridge note, UNVERIFIED; the "Loader" level wait, the tracked-mission switch and the dialog request
    /// are not modelled), then the provider's delayed links run.
    pub fn tick(&self, vm: &mut Vm, seconds: f64) -> Result<(), MissionError> {
        self.usable()?;
        let pending = {
            let mut s = self.inner.state.borrow_mut();
            s.now += seconds;
            s.kickoff_pending.then_some(s.kickoff_from_activation)
        };
        if let Some(from_activation) = pending {
            if let Some(f) = self.hooks().kickoff {
                f(vm)?;
            }
            let id = if from_activation { link::KICKOFF } else { link::KICKOFF_DIALOG_ONLY };
            self.fire(vm, "Default", id)?;
            let mut s = self.inner.state.borrow_mut();
            s.heard_kickoff = true;
            s.kickoff_pending = false;
            s.kickoff_mission = None;
            s.kickoff_player = None;
        }
        // The dialog clock follows the kernel's time (its time hook), or the frame's without a provider (the C++).
        if self.inner.has_provider {
            self.with_provider(vm, |p, vm| p.tick(vm, seconds))?;
        } else {
            self.inner
                .dialog
                .try_borrow_mut()
                .map_err(|_| data_error("dialog: the dialog system is already in use (the tick)".to_string()))?
                .tick(seconds);
        }
        self.collect();
        Ok(())
    }

    // ---- persistence ------------------------------------------------------------------------------------------------

    /// This mission's state as text (the caller owns the file and the completed set).
    pub fn save_state(&self) -> String {
        let s = self.inner.state.borrow();
        let mut out = format!(
            "status={}\nactive={}\n",
            s.status.unwrap_or(Status::NotStarted).index(),
            s.active_set
        );
        for o in &s.completed_objectives {
            out.push_str(&format!("objective={o}\n"));
        }
        for (o, value) in &s.progress {
            if !s.completed_objectives.contains(o) {
                out.push_str(&format!("progress={o}:{value}\n"));
            }
        }
        for set in &s.completed_sets {
            out.push_str(&format!("set={set}\n"));
        }
        for sub in &s.active_sub_sets {
            out.push_str(&format!("subset={sub}\n"));
        }
        out
    }

    /// Restores a [`MissionSystem::save_state`] text; false (and nothing changed) when it does not parse, names no
    /// status, or names an active set this mission does not have. A completed objective's progress is its count (a
    /// bit-mask objective's full mask; one whose count is outside 0..=30 refuses the text, where the C++ shift is
    /// undefined). The kickoff counts as heard once started (an assumption, UNVERIFIED). Off-only kill listeners are
    /// registered only when `self.inner.parity == ParityMode::Off`.
    pub fn load_state(&self, text: &str) -> bool {
        if self.is_lost() {
            return false;
        }
        let mut status = None;
        let mut active = String::new();
        let mut sub_sets: Vec<String> = Vec::new();
        let (mut objectives, mut sets) = (DetSet::new(), DetSet::new());
        let mut progress = DetMap::new();
        for line in getlines(text) {
            let Some((key, value)) = line.split_once('=') else {
                return false;
            };
            match key {
                "status" => {
                    let b = value.as_bytes();
                    let max_status = if self.inner.parity == ParityMode::Off { b'4' } else { b'3' };
                    if b.len() != 1 || !(b'0'..=max_status).contains(&b[0]) {
                        return false;
                    }
                    status = Status::from_index(b[0] - b'0');
                }
                "active" => active = value.to_string(),
                "subset" if self.inner.parity == ParityMode::Off => sub_sets.push(value.to_string()),
                "objective" => {
                    objectives.insert(value.to_string());
                }
                "set" => {
                    sets.insert(value.to_string());
                }
                "progress" => {
                    let Some(colon) = value.rfind(':') else {
                        return false;
                    };
                    let Some(n) = cxx_stoi(&value[colon + 1..]) else {
                        return false;
                    };
                    progress.insert(value[..colon].to_string(), n);
                }
                _ => return false,
            }
        }
        let Some(status) = status else {
            return false;
        };
        let d = self.data();
        if !active.is_empty() && d.find_set(&active).is_none() {
            return false;
        }
        if sub_sets.iter().any(|sub| d.find_set(sub).is_none()) {
            return false;
        }
        for o in &objectives {
            let full = match d.objectives.get(o) {
                None => 1,
                Some(x) if x.mask => match u32::try_from(x.count).ok().filter(|&c| c <= 30) {
                    Some(c) => (1i32 << c) - 1,
                    None => return false,
                },
                Some(x) => x.count,
            };
            progress.insert(o.clone(), full);
        }
        let mut s = self.inner.state.borrow_mut();
        s.status = Some(status);
        s.active_set = active.clone();
        s.active_sub_sets = if self.inner.parity == ParityMode::Off {
            sub_sets
        } else {
            Vec::new()
        };
        s.kill_stats.clear();
        if self.inner.parity == ParityMode::Off && status == Status::Active && !active.is_empty() {
            register_parsed_set(d, &mut s, &active);
            let subs = s.active_sub_sets.clone();
            for sub in &subs {
                register_parsed_set(d, &mut s, sub);
            }
        }
        s.completed_objectives = objectives;
        s.completed_sets = sets;
        s.progress = progress;
        s.kickoff_pending = false;
        s.kickoff_mission = None;
        s.kickoff_player = None;
        s.heard_kickoff = status != Status::NotStarted;
        drop(s);
        // The C++ updateTrackedMission; a dialog in use (no path) leaves the floor as it was.
        let _ = self.update_tracked_mission();
        true
    }
}

/// The lines `std::getline(stream, line)` reads: split at `\n`, without the empty piece after a final `\n`.
fn getlines(text: &str) -> Vec<&str> {
    let mut lines: Vec<&str> = text.split('\n').collect();
    if lines.last() == Some(&"") {
        lines.pop();
    }
    lines
}

/// `std::stoi` of the C++ `loadState`: leading C white space, an optional sign, at least one digit (trailing text
/// ignored); `None` where it throws (no digits, out of range).
fn cxx_stoi(text: &str) -> Option<i32> {
    let b = text.as_bytes();
    let mut at = 0;
    while at < b.len() && matches!(b[at], b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r') {
        at += 1;
    }
    let start = at;
    if at < b.len() && (b[at] == b'+' || b[at] == b'-') {
        at += 1;
    }
    let digits = at;
    while at < b.len() && b[at].is_ascii_digit() {
        at += 1;
    }
    if at == digits {
        return None;
    }
    text[start..at].parse::<i32>().ok()
}
