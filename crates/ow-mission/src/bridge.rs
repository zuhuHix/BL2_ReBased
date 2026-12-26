//! Owner: lane W6-MISSION. The mission-script bridge: the script half of accepting and turning in a mission, and the
//! controller's mission records (the port of `src/mission_script.cpp`, `vm::MissionScript`). AI-assisted (Claude
//! Code).
//!
//! In this build the controller functions `AcceptMission`, `ServerCompleteMission`, `UpdateMissionStatus` and
//! `ServerGrantMissionRewards` are script; they call a few natives on the `MissionTracker`. [`MissionScript`] builds
//! the small object graph that script reads (a local controller with authority, the world's `WorldInfo` whose `GRI`
//! is a `WillowGameReplicationInfo` whose `MissionTracker` is a VM tracker object, the installed `MissionDefinition`)
//! and binds those natives onto the [`MissionSystem`], which stays the single owner of the mission's state. The
//! installed script runs unchanged (architecture R2). The rules are NATIVE_MISSION_SCRIPT_BRIDGE.md,
//! NATIVE_PROGRESSION.md sections 2 and 3, NATIVE_CONTROLLER_HELPERS.md, NATIVE_OBJECTIVE_TRIGGERS.md,
//! NATIVE_USE_INTERACTION.md, NATIVE_MARCUS_USE_CHAIN.md and NATIVE_BEHAVIOR_CONTEXT.md, read from native code: all
//! **UNVERIFIED in the running game**, except where a line says it was observed.
//!
//! **What runs where.** The bridge needs the world's natives (`ow-world`, lanes W5-WORLD and W5-POOLS): the level's
//! `WorldInfo` (`BehaviorBase.GetWorldInfo`), `EvaluateInitializationData` (the one evaluator of `ow-attr`), the pool
//! natives and `RecalculateAttributeInitializedState` (the level-up rebase, decision 2026-11-15-29). Those are not
//! bound here again (the VM refuses a second binding): the bridge places its `WorldInfo` as the world's and lets the
//! world's natives answer. The experience curve and the mission reward are `ow-balance`'s (decision 2026-11-15-18).
//!
//! **Natives bound here**, each scoped to the bridge's own objects like the C++ (a call on another object is the
//! unbound behaviour: under the VM's stub policy, `VmError::UnboundNative` for a gameplay command; in
//! `ParityMode::Reference` the C++ `UNIMPLEMENTED <key> (outside the mission bridge binding)` line and the zero result):
//! - the tracker: `ActivateMission`, `CompleteMission`, `PlayTurnIn`, `GetMissionStatus`, `CanStartMission`,
//!   `CanEndMission`, `GetCompletedBranch`, `IsDataValid`, `ValidateData`, `IsMissionObjectiveActive`,
//!   `IsMissionObjectiveComplete`, `IsObjectiveSetActive`, `UpdateObjective`, `RegisterMissionObserver`, and outside
//!   `ParityMode::Reference` `GetObjectivesProgress` (NATIVE_SLICE_OFF_STOPS.md; the C++ stubs it, decision
//!   2026-11-19-05) and the record queries `GetActivePrimaryObjectiveSet`, `GetAllMissions` and
//!   `AllExpansionSideMissionsComplete` (NATIVE_MISSION_OBJECTIVES.md, decision 2026-11-19-10: the first in the
//!   bridge's one-record terms; the other two walk the tracker's list built at set-up, `crate::mission_list`, and
//!   answer its refusal or `LayerAbsent` while it is not built; the expansion check is `crate::side_missions`);
//! - the controller: `NativeGetMissionIndex`, `GetCurrentPlaythrough`, `ExpEarn`, `GetMaxExpLevel`,
//!   `GetExpPointsRequiredForLevel`, `GetHUDMovie` (None), `UpdateLcdMissionStatus` and `PlayUIAkEvent`
//!   (presentation: no-ops), `PlayerController.IsPrimaryPlayer`;
//! - the mission: `GetExperienceReward`, `GetGameStage`, `GetCurrencyRewardType`, `GetCurrencyReward`,
//!   `ShouldGrantAlternateReward`, `GetItemRewardsForPlayer` (empty rewards only);
//! - the globals: `GetWillowGlobals`, `GetGearboxGlobals`, `GetGearboxEngineGlobals` (Off only), `GetBehaviorKernel`,
//!   `GetGlobalsDefinition`;
//!   `WorldInfo.IsMenuLevel`, `Actor.IsPlayerOwned`; the pawn's `GetAWillowPawn` and `SetGameStage`;
//! - with the director placed, his use chain (`ResolveBehaviorProviderDefinitionReference`, `GetBehaviorContext`,
//!   the `ClientGFxPlayMovie` override) and the mission screen's stand-in. The behavior kernel's natives
//!   (`ActivateBehaviorOutputLink`, `IsBehaviorSequenceEnabled`, `ActivateBehaviorEventFromScript`,
//!   `GetBehaviorConsumerHandle`) are the kernel pack's (`ow_behavior::kernel::natives`): the bridge claims the
//!   director's handle there and gives its bodies for it, and in Reference also for a handle nobody owns.
//!
//! **The map route** ([`MissionScript::adopt`], lane IMPL-SLICE-MAP-WORLD, SLICE_MAPLOAD.md section 3, steps 1 and
//! 8; Off only). On a world the map load built, the bridge makes none of the graph's objects: it takes the map's
//! `WorldInfo`, its `GRI` and the GRI's `MissionTracker`, the world's first local player controller and its PRI, and
//! the world's globals object. Every one of them is read before the first write, and a missing one is a `NotYet`. It
//! binds none of the five globals natives (`GetWillowGlobals`, `GetGearboxGlobals`, `GetGearboxEngineGlobals`,
//! `GetGlobalsDefinition`, `GetBehaviorKernel`): on that route each has one owner (`ow_inventory::globals::register`,
//! `ow_behavior::kernel::natives::register_kernel_getter`), which must have bound it first. It then does what the C++
//! bridge did and the script does not: the playthrough record (a labelled harness input, Q6), the natives, the
//! mission data validation reply and the tracker's hooks. The player's pawn is the controller's possessed `Pawn`,
//! never made from class defaults, and a controller without one is a typed refusal.
//!
//! **Script runs** ([`MissionScript`] keeps the C++ `run`): the outermost run collects what the VM logged while it ran
//! (`UNIMPLEMENTED ...` lines become the stub list, other new lines the notes), and a script that fails is recorded
//! (`mission script: <error>`), never propagated, so the native state the caller already changed stays as it is. A
//! failure that is a `NotYet` is also kept in [`MissionScript::not_yet`]. `--mission-run` is a gameplay command, so its
//! VM refuses an unbound native (`StubPolicy::Refuse`): a native the C++ logs as a stub is an error line here. The
//! bridge's own C++ stubs (the "not implemented" paths of the reward natives, `GetBehaviorContext`'s instance-data
//! path, `RunBehaviors` outside the level-up) keep the C++ stub line only in `ParityMode::Reference` and answer
//! `NotYet` in Off mode (architecture R3; the table of decision 2026-11-15-34).
//!
//! **Not ported, by design or for another lane:**
//! - The pawn health and hit chain (`CombatSystem`, src/combat*.cpp): lane W6-COMBAT. The bridge exposes the
//!   controller and the player's VM pawn ([`MissionScript::player_controller`], [`MissionScript::player_pawn`]).
//! - The level-up's health pool (swap 7b). The C++ builds one pool by hand (a stand-in for the game's class-defaults
//!   routine) and seeds it through its evaluator; the record's way is `CreatePool` (W5-POOLS), which Off mode refuses
//!   on the installed data until `ResetIdleTimer` is read. So no pool is built and no `MaxHealth` / `Health` gains are
//!   reported; [`MissionScript::set_player_health`] is `NotYet`. `--mission-run` prints no health, so its output does
//!   not show this.
//! - `BehaviorBase.RunBehaviors` inside the level-up, the C++ stand-in that applies the OnLevelUp skills' effects by
//!   their data (swaps 7b, 9, 10): `NotYet { NotPorted }` in Reference (skills are lane W6-SKILLS). Outside the
//!   level-up it is the C++ log line and nothing. Off does not use this binding: since decision 2026-11-19-54 the
//!   behavior kernel pack runs the game's loop (`ow_behavior::kernel::run`, NATIVE_RUN_BEHAVIORS.md).
//! - `GetExperienceReward` for a mission with optional objectives: the C++ logs "not implemented" and leaves their
//!   terms out (kept in Reference mode); in Off mode it is `NotYet { NotPorted }` (`ow_balance::xp::mission_xp` takes
//!   the terms; the bridge does not collect the completed objectives' percentages yet).
//!
//! **The dialog** is the mission's (`MissionSystem::dialog`, lane W5-DIALOG): the director's
//! `GearboxDialogComponent.TriggerEvent` runs the tag on that same `Rc<RefCell<DialogSystem>>` the tracker's dialog
//! behavior runs on, so one dialog state serves both, as the C++ bridge calls `mission_.dialog()` (decision
//! 2026-11-15-34, addendum). `WillowDialogGlobalsDefinition.Get` returns the dialog globals object.
//!
//! **The director is a copy of his archetype**, as in the C++: `GD_Marcus.Character.Pawn_Marcus`, his
//! `MissionDirectives` table, his `AIClass` and his `DialogComponent` are each a new object made from their export on
//! every call, with the C++ prefix (4 bytes; 8 for the component), by `DefStore::instance` (the C++
//! `Runtime::instantiateExport`, `src/mission_script.cpp` `placeMarcus` and `loadRef`). The references decoded inside
//! them are the definition store's objects for their paths, which load when read, as any definition's references do
//! (lane FIX-DIRECTOR-STORE, decision 2026-11-16-48; before it they were decoded outside the store, as stand-ins that
//! could not be read). The director's provider (not an actor) is the store's definition.
//!
//! Every other reference of the director (his `BodyClass` among them) is therefore the store's **shared** definition
//! for its path, not a copy: a write through one would change what every later `DefStore::find` of that path returns
//! (the C++ writes to a stand-in of its own). Nothing here writes to them, and the slice only reads them; code that
//! needs to write to one makes its own object first (`DefStore::instance`; decision 2026-11-16-48, open items).

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::{Rc, Weak};

use ow_attr::api::EvalCx;
use ow_attr::eval::init_data;
use ow_balance::curve::{
    ExpCurveBaseCache, experience_required, experience_required_for_globals_cached,
    experience_required_from_init_cached,
};
use ow_balance::types::{
    AwesomeLevel, BalanceError, BalanceSnapshot, ExpLevel, GameStage, LevelCapUpgrades, OpLevel, PlayerCount,
    Playthrough,
};
use ow_balance::xp::{MissionXp, mission_xp};
use ow_behavior::kernel::Provider;
use ow_behavior::kernel::natives;
use ow_behavior::provider::{BehaviorError, enum_names, stock_path};
use ow_behavior::registry::Handler;
use ow_core::{DetMap, DetSet, NotYet, PackageName, ParityMode};
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{FuncId, ObjRef, PropAddr, PropId};
use ow_object::layout::PropKind;
use ow_object::prefix::PropertyPrefix;
use ow_object::value::Value;
use ow_package::PackageId;
use ow_vm::api::{CallResult, NativeCall, NativeFn, Vm};
use ow_vm::error::VmError;
use ow_world::world::{BalanceState, World, WorldError};

use crate::dialog::DialogSystem;
use crate::tracker::kill_credit::{self, KillEvent};
use crate::tracker::{
    self, EffectKind, MissionError, MissionSystem, Notification, field, field_value, integer, integer32, lend, load_ref, prop,
    text,
};

/// The record of the bridge.
pub const RECORD: &str = "NATIVE_MISSION_SCRIPT_BRIDGE.md";

/// The record of the tracker's record queries (decision 2026-11-19-10).
pub const RECORD_OBJECTIVES: &str = "NATIVE_MISSION_OBJECTIVES.md";

/// The record of the mission kill-credit, `ow-mission` `NotRead` closures, and reward telemetry stand-in.
pub const RECORD_KILL_CREDIT: &str = kill_credit::RECORD;

/// Explicit opt-in headless Off telemetry stand-in for `WillowLeviathanService` item-spawned telemetry
/// (`RecordItemSpawnedEventForPlayer`, source 3 = mission reward; Hub ruling 2 in decision `2026-12-04-29`,
/// `ParityMode::Off` only, `UNVERIFIED` in game).
#[derive(Debug, Clone, Copy, Default)]
pub struct ItemSpawnedTelemetryNoOp;

/// Harness log line emitted when [`enable_item_spawned_telemetry_no_op`] enables the stand-in.
pub const ITEM_SPAWNED_TELEMETRY_INPUT: &str = "harness input: the world turns on the mission item-reward Leviathan \
     telemetry call's no-op stand-in (Hub ruling 2 of 2026-12-04-29; UNVERIFIED)";

/// Harness log line emitted per skipped `WillowLeviathanService.RecordItemSpawnedEventForPlayer` mission-reward call.
pub const ITEM_SPAWNED_TELEMETRY_LINE: &str = "harness input: WillowLeviathanService.RecordItemSpawnedEventForPlayer \
     (source=3, mission reward): no telemetry service in the port (no-op; Hub ruling 2 of 2026-12-04-29; UNVERIFIED)";

/// `NotYet { NotPorted }` text when mission item-spawned telemetry is reached without [`ItemSpawnedTelemetryNoOp`].
pub const ITEM_SPAWNED_TELEMETRY_REFUSAL: &str =
    "WillowLeviathanService.RecordItemSpawnedEventForPlayer (source 3, mission reward): the telemetry record";

/// Mission-reward source byte passed to `WillowLeviathanService.RecordItemSpawnedEventForPlayer` (section 2.5,
/// UNVERIFIED).
pub const MISSION_REWARD_TELEMETRY_SOURCE: u8 = 3;

/// Maximum number of recent telemetry source bytes kept in the bounded `Off` sink ring buffer (UNVERIFIED).
pub const MAX_ITEM_SPAWNED_TELEMETRY_EVENTS: usize = 64;

/// Maximum number of per-call telemetry log lines emitted to `vm.log` before emitting a single cap notice (UNVERIFIED).
pub const MAX_ITEM_SPAWNED_TELEMETRY_LOG_LINES: usize = 64;

/// Single notice emitted once when `vm.log` reaches [`MAX_ITEM_SPAWNED_TELEMETRY_LOG_LINES`] (UNVERIFIED).
pub const ITEM_SPAWNED_TELEMETRY_CAP_LINE: &str = "harness input: \
     WillowLeviathanService.RecordItemSpawnedEventForPlayer: per-call log cap reached (further events counted in \
     bounded telemetry sink; Hub ruling 2 of 2026-12-04-29; UNVERIFIED)";

/// Read-only snapshot of the bounded `ParityMode::Off` item-spawned telemetry sink (UNVERIFIED).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ItemSpawnedTelemetrySnapshot {
    pub total_recorded: u64,
    pub dropped_oldest: u64,
    pub recent_sources: Vec<u8>,
    pub per_source_counts: Vec<(u8, u64)>,
    pub log_capped: bool,
}

#[derive(Debug, Default)]
struct ItemSpawnedTelemetryLog {
    total_recorded: u64,
    dropped_oldest: u64,
    recent_sources: VecDeque<u8>,
    per_source_counts: DetMap<u8, u64>,
    log_lines_emitted: usize,
    log_capped: bool,
}

/// Enables [`ItemSpawnedTelemetryNoOp`] in `ParityMode::Off`, logging [`ITEM_SPAWNED_TELEMETRY_INPUT`].
/// Refused in `ParityMode::Reference` (and on duplicate enablement) with `VmError::Registration`.
pub fn enable_item_spawned_telemetry_no_op(vm: &mut Vm) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Err(VmError::Registration {
            key: "ItemSpawnedTelemetryNoOp".to_string(),
            reason: "the mission item-reward Leviathan telemetry no-op is an Off harness setting; Reference binds nothing",
        });
    }
    vm.add_service(ItemSpawnedTelemetryNoOp)?;
    if vm.service::<ItemSpawnedTelemetryLog>().is_none() {
        vm.add_service(ItemSpawnedTelemetryLog::default())?;
    }
    vm.log.push(ITEM_SPAWNED_TELEMETRY_INPUT.to_string());
    Ok(())
}

/// Returns a read-only snapshot of the bounded `ParityMode::Off` item-spawned telemetry sink (`Ok(None)` when not
/// enabled). Refused in `ParityMode::Reference` with `VmError::Registration`.
pub fn item_spawned_telemetry_snapshot(vm: &Vm) -> Result<Option<ItemSpawnedTelemetrySnapshot>, VmError> {
    if vm.parity != ParityMode::Off {
        return Err(VmError::Registration {
            key: "ItemSpawnedTelemetryNoOp".to_string(),
            reason: "item_spawned_telemetry_snapshot is Off-only; Reference binds nothing",
        });
    }
    let Some(sink) = vm.service::<ItemSpawnedTelemetryLog>() else {
        return Ok(None);
    };
    let state = sink.try_borrow().map_err(|_| VmError::ServiceBorrowed("ItemSpawnedTelemetryLog"))?;
    let mut per_source_counts: Vec<(u8, u64)> = state.per_source_counts.iter().map(|(&k, &v)| (k, v)).collect();
    per_source_counts.sort_by_key(|&(k, _)| k);
    Ok(Some(ItemSpawnedTelemetrySnapshot {
        total_recorded: state.total_recorded,
        dropped_oldest: state.dropped_oldest,
        recent_sources: state.recent_sources.iter().copied().collect(),
        per_source_counts,
        log_capped: state.log_capped,
    }))
}

/// Handles the post-generation `WillowLeviathanService.RecordItemSpawnedEventForPlayer` telemetry call (source 3 for
/// mission rewards; Hub ruling 2 in `2026-12-04-29`, `UNVERIFIED` in game):
/// - In `ParityMode::Off`, records into the bounded sink (ring size [`MAX_ITEM_SPAWNED_TELEMETRY_EVENTS`]) and logs
///   [`ITEM_SPAWNED_TELEMETRY_LINE`] (or includes `source` when non-3) up to [`MAX_ITEM_SPAWNED_TELEMETRY_LOG_LINES`]
///   when [`ItemSpawnedTelemetryNoOp`] is enabled, else refuses with typed `NotYet { NotPorted }`.
/// - In `ParityMode::Reference`, returns `VmError::Registration` (Reference never invokes the Off stand-in).
pub fn record_item_spawned_telemetry(vm: &mut Vm, source: u8) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Err(VmError::Registration {
            key: "ItemSpawnedTelemetryNoOp".to_string(),
            reason: "record_item_spawned_telemetry is Off-only; Reference keeps its C++ stub unchanged",
        });
    }
    if vm.service::<ItemSpawnedTelemetryNoOp>().is_some() {
        let mut emit_line = true;
        let mut emit_cap_notice = false;
        if let Some(sink) = vm.service::<ItemSpawnedTelemetryLog>()
            && let Ok(mut state) = sink.try_borrow_mut()
        {
            state.total_recorded = state.total_recorded.saturating_add(1);
            let entry = state.per_source_counts.entry(source).or_insert(0);
            *entry = entry.saturating_add(1);
            if state.recent_sources.len() >= MAX_ITEM_SPAWNED_TELEMETRY_EVENTS {
                state.recent_sources.pop_front();
                state.dropped_oldest = state.dropped_oldest.saturating_add(1);
            }
            state.recent_sources.push_back(source);
            if state.log_lines_emitted < MAX_ITEM_SPAWNED_TELEMETRY_LOG_LINES {
                state.log_lines_emitted = state.log_lines_emitted.saturating_add(1);
            } else {
                emit_line = false;
                if !state.log_capped {
                    state.log_capped = true;
                    emit_cap_notice = true;
                }
            }
        }
        if emit_line {
            if source == MISSION_REWARD_TELEMETRY_SOURCE {
                vm.log.push(ITEM_SPAWNED_TELEMETRY_LINE.to_string());
            } else {
                vm.log.push(format!(
                    "harness input: WillowLeviathanService.RecordItemSpawnedEventForPlayer (source={source}): \
                     no telemetry service in the port (no-op; Hub ruling 2 of 2026-12-04-29; UNVERIFIED)"
                ));
            }
        } else if emit_cap_notice {
            vm.log.push(ITEM_SPAWNED_TELEMETRY_CAP_LINE.to_string());
        }
        return Ok(());
    }
    if source == MISSION_REWARD_TELEMETRY_SOURCE {
        Err(NotYet::not_ported(ITEM_SPAWNED_TELEMETRY_REFUSAL, RECORD_KILL_CREDIT).into())
    } else {
        Err(NotYet::not_ported(
            format!(
                "WillowLeviathanService.RecordItemSpawnedEventForPlayer (source {source}): the telemetry record"
            ),
            RECORD_KILL_CREDIT,
        )
        .into())
    }
}

/// Explicit opt-in headless `ParityMode::Off` bounded balance-refresh mode (UNVERIFIED in game; `ParityMode::Off`
/// only). When enabled, `RefreshBalanceDataFromMissionCompletion` uses [`crate::balance_refresh::plan_bounded_off`]
/// and records deterministic fallback telemetry in a bounded ring instead of halting Chapter 1–4 mission handoffs on
/// unset/unresident globals or unresident/decode-skipped balance definitions. `ParityMode::Reference` refuses it with
/// `VmError::Registration`.
#[derive(Debug, Clone, Copy, Default)]
pub struct BoundedBalanceRefreshOff;

/// Harness log line emitted when [`enable_bounded_balance_refresh_off`] enables bounded Off balance refresh.
pub const BOUNDED_BALANCE_REFRESH_INPUT: &str = "harness input: bounded Off balance refresh fallback enabled \
     (skips unloaded/decode-skipped balance definitions with bounded telemetry; UNVERIFIED)";

/// Maximum number of recent fallback issue lines retained in the bounded Off balance-refresh sink (UNVERIFIED).
pub const MAX_BALANCE_REFRESH_TELEMETRY_EVENTS: usize = 64;

/// Maximum number of fallback log lines emitted to `vm.log` before emitting a single cap notice (UNVERIFIED).
pub const MAX_BALANCE_REFRESH_TELEMETRY_LOG_LINES: usize = 64;

/// Single notice emitted once when balance-refresh fallback logging hits [`MAX_BALANCE_REFRESH_TELEMETRY_LOG_LINES`].
pub const BOUNDED_BALANCE_REFRESH_CAP_LINE: &str = "harness input: RefreshBalanceDataFromMissionCompletion \
     (Off fallback; UNVERIFIED): per-call log cap reached (further events counted in bounded sink)";

/// Maximum number of registered observers retained in `ParityMode::Off` (UNVERIFIED).
pub const MAX_MISSION_OBSERVERS: usize = 64;
/// Maximum number of `ExpEarn` telemetry records retained in `ParityMode::Off` (UNVERIFIED).
pub const MAX_EXP_EARNED_RECORDS: usize = 64;
/// Maximum number of pending `Gain` records retained in `ParityMode::Off` (UNVERIFIED).
pub const MAX_GAIN_RECORDS: usize = 64;
/// Maximum number of script errors retained in `ParityMode::Off` (UNVERIFIED).
pub const MAX_BRIDGE_ERRORS: usize = 64;
/// Maximum number of `NotYet` records retained in `ParityMode::Off` (UNVERIFIED).
pub const MAX_BRIDGE_NOT_YET: usize = 64;
/// Maximum number of script note lines retained in `ParityMode::Off` (UNVERIFIED).
pub const MAX_BRIDGE_NOTES: usize = 128;

/// Single notice emitted once when `MissionTracker.RegisterMissionObserver` reaches [`MAX_MISSION_OBSERVERS`] in Off.
pub const MISSION_OBSERVERS_CAP_LINE: &str = "harness input: MissionTracker.RegisterMissionObserver \
     (Off bounded queue; UNVERIFIED): observer cap reached; further observers dropped";

/// Read-only snapshot of the bounded `ParityMode::Off` balance-refresh fallback telemetry sink (UNVERIFIED).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BalanceRefreshTelemetrySnapshot {
    pub total_calls: u64,
    pub total_fallbacks: u64,
    pub unloaded_skipped: u64,
    pub decode_skipped: u64,
    pub dropped_oldest: u64,
    pub recent_issues: Vec<String>,
    pub log_capped: bool,
}

#[derive(Debug, Default)]
struct BalanceRefreshTelemetryLog {
    total_calls: u64,
    total_fallbacks: u64,
    unloaded_skipped: u64,
    decode_skipped: u64,
    dropped_oldest: u64,
    recent_issues: VecDeque<String>,
    log_lines_emitted: usize,
    log_capped: bool,
}

/// Enables [`BoundedBalanceRefreshOff`] in `ParityMode::Off`, logging [`BOUNDED_BALANCE_REFRESH_INPUT`].
/// Refused in `ParityMode::Reference` (and on duplicate enablement) with `VmError::Registration`.
pub fn enable_bounded_balance_refresh_off(vm: &mut Vm) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Err(VmError::Registration {
            key: "BoundedBalanceRefreshOff".to_string(),
            reason: "bounded Off balance-refresh fallback is Off-only; Reference keeps its C++ stub",
        });
    }
    vm.add_service(BoundedBalanceRefreshOff)?;
    if vm.service::<BalanceRefreshTelemetryLog>().is_none() {
        vm.add_service(BalanceRefreshTelemetryLog::default())?;
    }
    vm.log.push(BOUNDED_BALANCE_REFRESH_INPUT.to_string());
    Ok(())
}

/// Returns a read-only snapshot of the bounded `ParityMode::Off` balance-refresh telemetry sink (`Ok(None)` when not
/// enabled). Refused in `ParityMode::Reference` with `VmError::Registration`.
pub fn balance_refresh_telemetry_snapshot(vm: &Vm) -> Result<Option<BalanceRefreshTelemetrySnapshot>, VmError> {
    if vm.parity != ParityMode::Off {
        return Err(VmError::Registration {
            key: "BoundedBalanceRefreshOff".to_string(),
            reason: "balance_refresh_telemetry_snapshot is Off-only; Reference binds nothing",
        });
    }
    let Some(sink) = vm.service::<BalanceRefreshTelemetryLog>() else {
        return Ok(None);
    };
    let state = sink.try_borrow().map_err(|_| VmError::ServiceBorrowed("BalanceRefreshTelemetryLog"))?;
    Ok(Some(BalanceRefreshTelemetrySnapshot {
        total_calls: state.total_calls,
        total_fallbacks: state.total_fallbacks,
        unloaded_skipped: state.unloaded_skipped,
        decode_skipped: state.decode_skipped,
        dropped_oldest: state.dropped_oldest,
        recent_issues: state.recent_issues.iter().cloned().collect(),
        log_capped: state.log_capped,
    }))
}

fn record_balance_refresh_telemetry(
    vm: &mut Vm,
    unloaded_delta: u64,
    decode_delta: u64,
    fallback_line: Option<String>,
) {
    if vm.parity != ParityMode::Off {
        return;
    }
    let mut emit_line = fallback_line.is_some();
    let mut emit_cap_notice = false;
    if let Some(sink) = vm.service::<BalanceRefreshTelemetryLog>()
        && let Ok(mut state) = sink.try_borrow_mut()
    {
        state.total_calls = state.total_calls.saturating_add(1);
        state.unloaded_skipped = state.unloaded_skipped.saturating_add(unloaded_delta);
        state.decode_skipped = state.decode_skipped.saturating_add(decode_delta);
        if let Some(ref line) = fallback_line {
            state.total_fallbacks = state.total_fallbacks.saturating_add(1);
            if state.recent_issues.len() >= MAX_BALANCE_REFRESH_TELEMETRY_EVENTS {
                state.recent_issues.pop_front();
                state.dropped_oldest = state.dropped_oldest.saturating_add(1);
            }
            state.recent_issues.push_back(line.clone());
            if state.log_lines_emitted < MAX_BALANCE_REFRESH_TELEMETRY_LOG_LINES {
                state.log_lines_emitted = state.log_lines_emitted.saturating_add(1);
            } else {
                emit_line = false;
                if !state.log_capped {
                    state.log_capped = true;
                    emit_cap_notice = true;
                }
            }
        }
    }
    if emit_line && let Some(line) = fallback_line {
        vm.log.push(line);
    } else if emit_cap_notice {
        vm.log.push(BOUNDED_BALANCE_REFRESH_CAP_LINE.to_string());
    }
}

/// Read-only snapshot of a [`MissionScript`]'s bounded `ParityMode::Off` telemetry queues (UNVERIFIED).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BridgeTelemetrySnapshot {
    pub bounded: bool,
    pub objective_updates: i32,
    pub observers_count: usize,
    pub observers_dropped: u64,
    pub exp_earned_len: usize,
    pub exp_earned_dropped: u64,
    pub gains_len: usize,
    pub gains_dropped: u64,
    pub errors_len: usize,
    pub errors_dropped: u64,
    pub not_yet_len: usize,
    pub not_yet_dropped: u64,
    pub notes_len: usize,
    pub notes_dropped: u64,
}

/// Maximum number of recent fallback events retained per Wave 28 opt-in `ParityMode::Off` bridge sink (UNVERIFIED).
pub const MAX_BRIDGE_OFF_FALLBACK_EVENTS: usize = 64;
/// Maximum number of fallback log lines emitted to `vm.log` per Wave 28 opt-in bridge sink before capping (UNVERIFIED).
pub const MAX_BRIDGE_OFF_FALLBACK_LOG_LINES: usize = 64;

/// Read-only snapshot of a Wave 28 opt-in `ParityMode::Off` fallback telemetry sink (UNVERIFIED).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OffFallbackTelemetrySnapshot {
    pub total_events: u64,
    pub dropped_oldest: u64,
    pub recent_reasons: Vec<String>,
    pub log_capped: bool,
}

#[derive(Debug, Default)]
struct OffFallbackTelemetryState {
    total_events: u64,
    dropped_oldest: u64,
    recent_reasons: VecDeque<String>,
    log_lines_emitted: usize,
    log_capped: bool,
}

/// Explicit opt-in `ParityMode::Off` fallback omitting unported optional-objective reward terms and undecoded
/// `MissionCreditRewardFormula` credit multipliers during First-Hour turn-ins (UNVERIFIED in game).
/// `ParityMode::Reference` refuses enablement with `VmError::Registration`.
#[derive(Debug, Clone, Copy, Default)]
pub struct OptionalRewardsFallbackOff;
#[derive(Debug, Default)]
struct OptionalRewardsTelemetryLog(OffFallbackTelemetryState);

/// Explicit opt-in `ParityMode::Off` fallback returning `None` for named `GetBehaviorContext` instance-data lookups
/// and treating `BehaviorBase.RunBehaviors` as a bounded no-op (UNVERIFIED in game).
/// `ParityMode::Reference` refuses enablement with `VmError::Registration`.
#[derive(Debug, Clone, Copy, Default)]
pub struct BehaviorFallbackOff;
#[derive(Debug, Default)]
struct BehaviorFallbackTelemetryLog(OffFallbackTelemetryState);

/// Explicit opt-in `ParityMode::Off` fallback making repeated `build_mission_list` idempotent and returning `false`
/// on unbuilt/unloaded `AllExpansionSideMissionsComplete` queries (UNVERIFIED in game).
/// `ParityMode::Reference` refuses enablement with `VmError::Registration`.
#[derive(Debug, Clone, Copy, Default)]
pub struct MissionListFallbackOff;
#[derive(Debug, Default)]
struct MissionListFallbackTelemetryLog(OffFallbackTelemetryState);

/// Enables [`OptionalRewardsFallbackOff`] in `ParityMode::Off`. Refused in `ParityMode::Reference` (and on duplicate
/// enablement) with `VmError::Registration`.
pub fn enable_optional_rewards_fallback_off(vm: &mut Vm) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Err(VmError::Registration {
            key: "OptionalRewardsFallbackOff".to_string(),
            reason: "optional-rewards Off fallback is Off-only; Reference keeps its C++ stub",
        });
    }
    vm.add_service(OptionalRewardsFallbackOff)?;
    if vm.service::<OptionalRewardsTelemetryLog>().is_none() {
        vm.add_service(OptionalRewardsTelemetryLog::default())?;
    }
    vm.log.push(
        "harness input: optional-rewards Off fallback enabled (omits unported optional/formula reward terms; UNVERIFIED)"
            .to_string(),
    );
    Ok(())
}

/// Enables [`BehaviorFallbackOff`] in `ParityMode::Off`. Refused in `ParityMode::Reference` (and on duplicate
/// enablement) with `VmError::Registration`.
pub fn enable_behavior_fallback_off(vm: &mut Vm) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Err(VmError::Registration {
            key: "BehaviorFallbackOff".to_string(),
            reason: "behavior Off fallback is Off-only; Reference keeps its C++ stub",
        });
    }
    vm.add_service(BehaviorFallbackOff)?;
    if vm.service::<BehaviorFallbackTelemetryLog>().is_none() {
        vm.add_service(BehaviorFallbackTelemetryLog::default())?;
    }
    vm.log.push(
        "harness input: behavior Off fallback enabled (named GetBehaviorContext -> None, RunBehaviors -> no-op; UNVERIFIED)"
            .to_string(),
    );
    Ok(())
}

/// Enables [`MissionListFallbackOff`] in `ParityMode::Off`. Refused in `ParityMode::Reference` (and on duplicate
/// enablement) with `VmError::Registration`.
pub fn enable_mission_list_fallback_off(vm: &mut Vm) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Err(VmError::Registration {
            key: "MissionListFallbackOff".to_string(),
            reason: "mission-list Off fallback is Off-only; Reference binds nothing",
        });
    }
    vm.add_service(MissionListFallbackOff)?;
    if vm.service::<MissionListFallbackTelemetryLog>().is_none() {
        vm.add_service(MissionListFallbackTelemetryLog::default())?;
    }
    vm.log.push(
        "harness input: mission-list Off fallback enabled (idempotent rebuild, conservative side-mission checks; UNVERIFIED)"
            .to_string(),
    );
    Ok(())
}

fn snapshot_off_fallback_state(state: &OffFallbackTelemetryState) -> OffFallbackTelemetrySnapshot {
    OffFallbackTelemetrySnapshot {
        total_events: state.total_events,
        dropped_oldest: state.dropped_oldest,
        recent_reasons: state.recent_reasons.iter().cloned().collect(),
        log_capped: state.log_capped,
    }
}

fn record_off_fallback<L: 'static>(
    vm: &mut Vm,
    prefix: &str,
    reason: String,
    get_state: impl FnOnce(&mut L) -> &mut OffFallbackTelemetryState,
) {
    if vm.parity != ParityMode::Off {
        return;
    }
    let mut emit_line = true;
    let mut emit_cap_notice = false;
    if let Some(sink) = vm.service::<L>()
        && let Ok(mut wrapper) = sink.try_borrow_mut()
    {
        let state = get_state(&mut wrapper);
        state.total_events = state.total_events.saturating_add(1);
        if state.recent_reasons.len() >= MAX_BRIDGE_OFF_FALLBACK_EVENTS {
            state.recent_reasons.pop_front();
            state.dropped_oldest = state.dropped_oldest.saturating_add(1);
        }
        state.recent_reasons.push_back(reason.clone());
        if state.log_lines_emitted < MAX_BRIDGE_OFF_FALLBACK_LOG_LINES {
            state.log_lines_emitted = state.log_lines_emitted.saturating_add(1);
        } else {
            emit_line = false;
            if !state.log_capped {
                state.log_capped = true;
                emit_cap_notice = true;
            }
        }
    }
    if emit_line {
        vm.log.push(format!("{prefix}: {reason}"));
    } else if emit_cap_notice {
        vm.log.push(format!("{prefix}: per-call log cap reached (further events counted in bounded sink)"));
    }
}

/// Returns a read-only snapshot of [`OptionalRewardsFallbackOff`] telemetry (`Ok(None)` when disabled).
pub fn optional_rewards_telemetry_snapshot(vm: &Vm) -> Result<Option<OffFallbackTelemetrySnapshot>, VmError> {
    if vm.parity != ParityMode::Off {
        return Err(VmError::Registration {
            key: "OptionalRewardsFallbackOff".to_string(),
            reason: "optional_rewards_telemetry_snapshot is Off-only; Reference binds nothing",
        });
    }
    let Some(sink) = vm.service::<OptionalRewardsTelemetryLog>() else {
        return Ok(None);
    };
    let state = sink.try_borrow().map_err(|_| VmError::ServiceBorrowed("OptionalRewardsTelemetryLog"))?;
    Ok(Some(snapshot_off_fallback_state(&state.0)))
}

/// Returns a read-only snapshot of [`BehaviorFallbackOff`] telemetry (`Ok(None)` when disabled).
pub fn behavior_fallback_telemetry_snapshot(vm: &Vm) -> Result<Option<OffFallbackTelemetrySnapshot>, VmError> {
    if vm.parity != ParityMode::Off {
        return Err(VmError::Registration {
            key: "BehaviorFallbackOff".to_string(),
            reason: "behavior_fallback_telemetry_snapshot is Off-only; Reference binds nothing",
        });
    }
    let Some(sink) = vm.service::<BehaviorFallbackTelemetryLog>() else {
        return Ok(None);
    };
    let state = sink.try_borrow().map_err(|_| VmError::ServiceBorrowed("BehaviorFallbackTelemetryLog"))?;
    Ok(Some(snapshot_off_fallback_state(&state.0)))
}

/// Returns a read-only snapshot of [`MissionListFallbackOff`] telemetry (`Ok(None)` when disabled).
pub fn mission_list_fallback_telemetry_snapshot(vm: &Vm) -> Result<Option<OffFallbackTelemetrySnapshot>, VmError> {
    if vm.parity != ParityMode::Off {
        return Err(VmError::Registration {
            key: "MissionListFallbackOff".to_string(),
            reason: "mission_list_fallback_telemetry_snapshot is Off-only; Reference binds nothing",
        });
    }
    let Some(sink) = vm.service::<MissionListFallbackTelemetryLog>() else {
        return Ok(None);
    };
    let state = sink.try_borrow().map_err(|_| VmError::ServiceBorrowed("MissionListFallbackTelemetryLog"))?;
    Ok(Some(snapshot_off_fallback_state(&state.0)))
}

fn push_capped<T>(buf: &mut VecDeque<T>, dropped: &mut u64, bounded: bool, cap: usize, item: T) {
    if bounded && buf.len() >= cap {
        buf.pop_front();
        *dropped = dropped.saturating_add(1);
    }
    buf.push_back(item);
}

impl BState {
    fn push_exp_earned(&mut self, item: ExpEarn) {
        push_capped(&mut self.exp_earned, &mut self.exp_earned_dropped, self.bounded_telemetry, MAX_EXP_EARNED_RECORDS, item);
    }
    fn push_gain(&mut self, item: Gain) {
        push_capped(&mut self.gains, &mut self.gains_dropped, self.bounded_telemetry, MAX_GAIN_RECORDS, item);
    }
    fn push_error(&mut self, item: String) {
        push_capped(&mut self.errors, &mut self.errors_dropped, self.bounded_telemetry, MAX_BRIDGE_ERRORS, item);
    }
    fn push_not_yet(&mut self, item: NotYet) {
        push_capped(&mut self.not_yet, &mut self.not_yet_dropped, self.bounded_telemetry, MAX_BRIDGE_NOT_YET, item);
    }
    fn push_note(&mut self, item: String) {
        push_capped(&mut self.notes, &mut self.notes_dropped, self.bounded_telemetry, MAX_BRIDGE_NOTES, item);
    }
}

/// Playthrough-adjusted max-level cap for `MissionDefinition.GetItemRewardsForPlayer`
/// (`NATIVE_MISSION_KILL_CREDIT_AND_SECOND_WIND.md` section 2.5, UNVERIFIED):
/// returns 50 (`BASE_LEVEL_CAP`) on playthroughs 0 and 1 (or any non-UVHM playthrough); on playthrough 2 (UVHM),
/// returns `max_exp_level(upgrades)` plus `op` (clamped to `[0, OpLevel::MAX]`) when `max_exp_level` equals the full
/// base-plus-DLC cap.
pub fn item_reward_max_level_cap_for(playthrough: i32, upgrades: LevelCapUpgrades, op: OpLevel) -> i32 {
    if playthrough != i32::from(Playthrough::UVHM.index()) {
        return ow_balance::cap::BASE_LEVEL_CAP;
    }
    let max_level = ow_balance::cap::max_exp_level(upgrades).get();
    let full_cap = ow_balance::cap::max_exp_level(LevelCapUpgrades::ALL).get();
    if max_level == full_cap {
        max_level.saturating_add(i32::from(op.get().min(OpLevel::MAX)))
    } else {
        max_level
    }
}

/// The director's stock pawn archetype and his AI-definition provider.
pub const MARCUS_PAWN: &str = "GD_Marcus.Character.Pawn_Marcus";
pub const MARCUS_PROVIDER: &str = "GD_Marcus.Character.AIDef_Marcus.AIBehaviorProviderDefinition_0";
/// The experience curve definition, found by its stock path in the mission's package (as the C++).
pub const CURVE_PATH: &str = "GD_Balance_Experience.Formulas.Init_ExperienceRequiredForLevel";
/// The configured globals data object (UNVERIFIED: its name comes from the notes' prose).
pub const GLOBALS_PATH: &str = "GD_Globals.General.Globals";
/// The player's class (the host's Maya), found by its stock path in the mission's package.
pub const PLAYER_CLASS_PATH: &str = "GD_Siren.Character.CharClass_Siren";
/// The dialog globals the director's on-use script reads.
pub const DIALOG_GLOBALS_PATH: &str = "GD_Globals.Dialog.DialogGlobals";

/// The level cap without DLC (NATIVE_PROGRESSION.md section 3).
pub const MAX_LEVEL: i32 = 50;

/// Where the bridge asks the kernel pack's consumer table for the director's handle: the lowest free `PID` from here
/// (UNVERIFIED: the game's allocator base). The C++ gives him this one; -1 is invalid.
const MARCUS_PID: i32 = 0;

/// This crate's name as the owner of the director's consumer handle (`ow_behavior::kernel::natives`).
pub const CONSUMER_OWNER: &str = "ow-mission";

/// A level-up loop guard (the C++ 200).
const LEVEL_UP_GUARD: usize = 200;

/// The `NextSet` walk of `ShouldGrantAlternateReward` (the note has no loop guard; the C++ stops after 64).
const NEXT_SET_GUARD: usize = 64;

const STUB_PREFIX: &str = "UNIMPLEMENTED ";

/// The layer the mission's reward items need.
const LOOT_LAYER: &str = "ow-combat loot (lane W6-LOOT)";

/// One `ExpEarn` call as the script made it: amount, source, and the type (-1: the optional argument was omitted).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExpEarn {
    pub amount: i32,
    pub source: i32,
    pub exp_type: i32,
}

/// What the script's level-up path produced, in order, for the host (the C++ `Gain`; health gains are not produced
/// here, module documentation).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Gain {
    /// What `ExpEarn` added to the pool.
    Experience(i32),
    /// The level the pool update raised the player to.
    Level(i32),
    /// The unspent skill points that level-up awarded (`GeneralSkillPoints` after minus before, sent even when 0).
    SkillPoints(i32),
}

/// The use key's press on the director (the C++ `MarcusUse`).
#[non_exhaustive]
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MarcusUse {
    pub interface_opened: bool,
    pub movie: String,
    pub director: String,
    /// Every script behavior of the run: `name(sequence) -> selected output ids`.
    pub cascade: Vec<String>,
    /// The on-use dialog's tag (empty: the director's `TriggerEvent` was not called, or it was called with no tag).
    pub on_use_tag: String,
    pub on_use_speaker: String,
    pub on_use_target: String,
    pub on_use_group_count: usize,
    pub on_use_first_group: String,
    pub on_use_last_group: String,
}

/// The mission screen's lists (mission paths, the script's own order).
#[non_exhaustive]
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MissionLists {
    pub eligible: Vec<String>,
    pub in_progress: Vec<String>,
    pub redeemable: Vec<String>,
}

/// The objects the bridge builds once.
#[derive(Debug, Clone, Copy)]
struct Objects {
    tracker: ObjRef,
    replication: ObjRef,
    world_info: ObjRef,
    controller: ObjRef,
    globals: ObjRef,
    pri: ObjRef,
    authority: u8,
}

#[derive(Debug, Default)]
struct BState {
    /// True in `ParityMode::Off`: enables strict ring/queue caps on telemetry buffers (Reference stays unchanged).
    bounded_telemetry: bool,
    /// Whether the tracker's `MissionList` was built at set-up (Off; `crate::mission_list`).
    list_built: bool,
    /// Whether the set-up build ran, whatever its outcome: every later build request is refused (review r1 of #496).
    list_ran: bool,
    /// The set-up build's `NotYet`, answered unchanged by the first list read (`crate::mission_list`).
    list_refusal: Option<NotYet>,
    completed: DetSet<String>,
    stubs: DetMap<String, usize>,
    notes: VecDeque<String>,
    notes_dropped: u64,
    errors: VecDeque<String>,
    errors_dropped: u64,
    not_yet: VecDeque<NotYet>,
    not_yet_dropped: u64,
    /// A script run that failed after a behavior walk had written state (`ow_behavior::kernel::run::PARTIAL_WRITES`):
    /// the run stops there and this VM runs no more script (review r1 of #439, item 2b).
    partial: Option<MissionError>,
    exp_earned: VecDeque<ExpEarn>,
    exp_earned_dropped: u64,
    gains: VecDeque<Gain>,
    gains_dropped: u64,
    pool: f32,
    region_stage: i32,
    locked_stage: i32,
    depth: u32,
    objective_updates: i32,
    observers: Vec<ObjRef>,
    observers_dropped: u64,
    observers_capped: bool,
    player_pawn: Option<ObjRef>,
    marcus_pawn: Option<ObjRef>,
    director: Option<ObjRef>,
    dialog_component: Option<ObjRef>,
    dialog_globals: Option<ObjRef>,
    globals_definition: Option<Option<ObjRef>>,
    exp_curve_cache: ExpCurveBaseCache,
    player_class: Option<Option<ObjRef>>,
    curve: Option<ObjRef>,
    in_level_up: bool,
    pawn_game_stage: i64,
    use_: MarcusUse,
    screen_open: bool,
    ui_manager: Option<ObjRef>,
    screen_movie: Option<ObjRef>,
    closing: bool,
    turning_in: bool,
    reward_mission: String,
    waypoint: Option<ObjRef>,
}

struct Bridge {
    mission: MissionSystem,
    package: PackageName,
    o: Objects,
    /// Built by [`MissionScript::adopt`] on a map world: the objects are the world's, and the player's pawn is the
    /// controller's possessed `Pawn`.
    adopted: bool,
    /// The map world's actors (the map route only): where a placed actor of the map is found.
    actors: Option<Weak<RefCell<ow_world::actors::Actors>>>,
    state: RefCell<BState>,
    /// The director's AI-definition provider, out of its slot while it runs (`crate::tracker::lend`).
    marcus: RefCell<Option<Provider>>,
    has_marcus: Cell<bool>,
    /// The director's consumer handle `PID`, allocated when his use chain is bound.
    marcus_pid: Cell<Option<i32>>,
    /// The director's provider was lost by a failed lend: every later call on it is refused.
    marcus_lost: Cell<bool>,
}

/// The bridge (module documentation). Cheap to clone: every clone is the same bridge.
#[derive(Clone)]
pub struct MissionScript {
    inner: Rc<Bridge>,
}

impl std::fmt::Debug for MissionScript {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MissionScript")
            .field("mission", &self.inner.mission)
            .finish_non_exhaustive()
    }
}

/// Who touches the waypoint.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Toucher {
    Player,
    Marcus,
}

// ---------------------------------------------------------------------------------------------------------------
// Small helpers
// ---------------------------------------------------------------------------------------------------------------

fn data(text: String) -> MissionError {
    BehaviorError::Data(text)
}

/// A world for the bridge: `vm` with the world's services and natives (`ow_world::World::new`). The balance inputs
/// are placeholders the bridge does not read (it keeps its own region stage and playthrough; the region stages of
/// decision 2026-11-15-18 are the host's): normal mode, one player, level 1, stage 1.
pub fn world(vm: Vm) -> Result<World, MissionError> {
    let snapshot = BalanceSnapshot::new(
        Playthrough::NORMAL,
        OpLevel::NONE,
        PlayerCount::SINGLE,
        ExpLevel::new(1),
        GameStage(1),
        AwesomeLevel::new(0),
        LevelCapUpgrades::NONE,
    )
    .map_err(balance)?;
    World::new(vm, BalanceState::new(snapshot), &[]).map_err(world_error)
}

fn world_error(e: WorldError) -> MissionError {
    match e {
        WorldError::Vm(v) => BehaviorError::Vm(v),
        other => data(other.to_string()),
    }
}

fn balance(e: BalanceError) -> MissionError {
    match e {
        BalanceError::NotYet(n) => BehaviorError::Vm(VmError::NotYet(n)),
        other => data(error_text(&other)),
    }
}

/// An error's text with its causes (the C++ `what()` of a rethrown exception).
pub(crate) fn error_text(error: &dyn std::error::Error) -> String {
    let mut text = error.to_string();
    let mut cause = error.source();
    while let Some(c) = cause {
        text.push_str(": ");
        text.push_str(&c.to_string());
        cause = c.source();
    }
    text
}

/// A bridge error inside a native: the VM's own error, or a script error naming the native.
fn to_vm(e: MissionError, function: &str) -> VmError {
    match e {
        BehaviorError::Vm(v) => v,
        other => VmError::Script {
            function: function.to_string(),
            message: error_text(&other),
        },
    }
}

/// Sets the object or interface property `name` of `o` to `target`, as the property's declared kind holds it (the
/// installed movie class declares some of these as interfaces; seam of lane W6-FIRE, decision 2026-11-16-38).
fn set_reference(space: &mut ObjectSpace, o: ObjRef, name: &str, target: ObjRef) -> Result<(), MissionError> {
    let p = required_prop(space, o, name)?;
    let interface = matches!(space.classes.decl(p).map(|d| &d.kind), Some(PropKind::Interface { .. }));
    let v = if interface { Value::Interface(Some(target)) } else { Value::Object(Some(target)) };
    space.write(o, PropAddr::scalar(p), v)?;
    Ok(())
}

/// The class's short name (the C++ `cls->name`).
fn class_name(space: &ObjectSpace, o: ObjRef) -> Result<String, MissionError> {
    let class = space.heap.get(o)?.class;
    Ok(space
        .classes
        .get_layout(class)
        .map(|l| l.path().name().to_string())
        .unwrap_or_default())
}

/// The property `name` of `o`, or the C++ `required` text.
fn required_prop(space: &ObjectSpace, o: ObjRef, name: &str) -> Result<PropId, MissionError> {
    let class = space.heap.get(o)?.class;
    match space.prop(class, name) {
        Some(p) => Ok(p),
        None => Err(data(format!(
            "mission script bridge: {} has no property {name}",
            class_name(space, o)?
        ))),
    }
}

fn get(space: &ObjectSpace, o: ObjRef, name: &str) -> Result<Value, MissionError> {
    let p = required_prop(space, o, name)?;
    Ok(space.read(o, PropAddr::scalar(p))?.clone())
}

fn set(space: &mut ObjectSpace, o: ObjRef, name: &str, v: Value) -> Result<(), MissionError> {
    let p = required_prop(space, o, name)?;
    space.write(o, PropAddr::scalar(p), v)?;
    Ok(())
}

/// `v` with field `name` set to `x` (a struct value), or `None` when `v` is not a struct with that field.
fn with_field(space: &ObjectSpace, v: &Value, name: &str, x: Value) -> Option<Value> {
    let s = v.as_struct()?;
    let id = space.names.find(name)?;
    let (entry, _) = space.classes.struct_layout(s.ty)?.field(id)?;
    let mut out = v.clone();
    let slot = out.struct_mut()?.fields.get_mut(entry as usize)?;
    *slot = x;
    Some(out)
}

/// The class at `path`; a path no package holds is the C++ text (`class not found: <path>`), which the screen's note
/// prints.
fn find_class(vm: &mut Vm, path: &str) -> Result<ow_object::ids::ClassId, MissionError> {
    vm.find_class(path).map_err(|e| {
        let wanted = format!("class not found: {path}");
        if error_text(&e).ends_with(&wanted) {
            data(wanted)
        } else {
            BehaviorError::Vm(e)
        }
    })
}

/// The player's pawn class (decision 2026-11-16-54: the bridge's player from class defaults, no map spawn).
pub const PLAYER_PAWN_CLASS: &str = "WillowGame.WillowPlayerPawn";

/// The refusal for a player class whose pawn archetype is not in memory (NATIVE_MAYA_PAWN_SPAWN_SOURCE.md section 6 B).
pub const ARCHETYPE_NOT_LOADED: &str = "the player pawn's archetype is not loaded (a load is a write)";
/// The record of the archetype spawn.
pub const RECORD_PAWN_SOURCE: &str = "docs/verification/NATIVE_MAYA_PAWN_SPAWN_SOURCE.md";

/// Off (lane IMPL-MAYA-PAWN-FROM-ARCHETYPE, NATIVE_MAYA_PAWN_SPAWN_SOURCE.md section 6 B, decision 2026-11-26-23): the
/// preflight of the archetype spawn, write-free and load-free. With no `PlayerClass` on `controller` (the field
/// undeclared, None, or not an object): `None`, and the bridge keeps the class-default pawn. Otherwise the class
/// definition is resident, its `PawnArchetypePath` is a string, and the pawn data manager's lookup
/// (`FindAlreadyLoadedObject`, which loads nothing) finds a `WillowPlayerPawn` there. A class not resident, an
/// archetype not in memory or of another class is `NotYet { NotRead }` ([`ARCHETYPE_NOT_LOADED`]); a malformed
/// declaration is a script error. UNVERIFIED in the running game (the game's `SpawnDefaultPawnFor`).
fn player_archetype(vm: &mut Vm, controller: ObjRef) -> Result<Option<ObjRef>, MissionError> {
    let not_loaded =
        || -> MissionError { VmError::NotYet(NotYet::not_read(ARCHETYPE_NOT_LOADED, RECORD_PAWN_SOURCE)).into() };
    let class = vm.space.heap.get(controller).map_err(VmError::from)?.class;
    let Some(p) = vm.space.prop(class, "PlayerClass") else {
        return Ok(None);
    };
    let Value::Object(Some(definition)) = vm.space.read(controller, PropAddr::scalar(p)).map_err(VmError::from)?.clone()
    else {
        return Ok(None);
    };
    if vm.defs.is_unloaded(&vm.space, definition) || vm.defs.is_failed(&vm.space, definition) {
        return Err(not_loaded());
    }
    let path_prop = required_prop(&vm.space, definition, "PawnArchetypePath")?;
    if vm.defs.is_skipped_or_inherited(&vm.space, definition, path_prop) {
        return Err(VmError::NotYet(NotYet::not_read(
            "WillowPlayerController.PlayerClass.PawnArchetypePath was skipped during decode",
            RECORD_PAWN_SOURCE,
        ))
        .into());
    }
    let path = match vm.space.read(definition, PropAddr::scalar(path_prop)).map_err(VmError::from)?.clone() {
        Value::Str(s) => s.to_string(),
        other => {
            return Err(data(format!(
                "mission script bridge: PawnArchetypePath holds {}, not a string",
                other.kind_name()
            )));
        }
    };
    if path.trim().is_empty() {
        return Err(not_loaded());
    }
    let found = match ow_world::world::pawn_data::find_already_loaded(vm, controller, &path) {
        Ok(found) => found,
        Err(VmError::NotYet(_)) => return Err(not_loaded()),
        Err(e) => return Err(e.into()),
    };
    let Some(archetype) = found else {
        return Err(not_loaded());
    };
    let pawn_class = vm.find_class(PLAYER_PAWN_CLASS)?;
    let a = vm.space.heap.get(archetype).map_err(VmError::from)?;
    let slotless = vm.space.classes.get_layout(a.class).is_some_and(|l| a.slots.len() < l.slot_count() as usize);
    if vm.defs.is_unloaded(&vm.space, archetype)
        || vm.defs.is_failed(&vm.space, archetype)
        || slotless
        || !vm.space.classes.is_child_of(a.class, pawn_class)
    {
        return Err(not_loaded());
    }
    Ok(Some(archetype))
}

/// Off (NATIVE_MAYA_PAWN_SPAWN_SOURCE.md section 6 B, step 2): the player pawn spawned through the world's spawn with
/// `archetype` as its `ActorTemplate` (the spawn's own instancing plan and component update included), at the world's
/// `WorldInfo` (the origin, as the class-default pawn) and with no collision placement asked. Play has not begun, so no
/// begin-play event runs. The spawn marks a refusal after its writes ("stopped after partial writes"). A spawn that
/// makes nothing is a script error. `pawn_for` sets `Controller` afterwards, as for the class-default pawn.
///
/// **A refusal after the actor is in the level list ends the run** (review of #766, item 3). The spawn leaves the
/// actor in place, as it does for every spawned actor. The bridge does not cache it (the spawn answers an error, not
/// the actor), so a later call would spawn a second pawn. A partial-writes `NotYet` is terminal in the harness: the
/// slice gate and the combat run stop at it and make no later call.
fn spawn_player_pawn(vm: &mut Vm, archetype: ObjRef, controller: ObjRef) -> Result<ObjRef, MissionError> {
    let class = vm.space.heap.get(archetype).map_err(VmError::from)?.class;
    let actors = ow_world::actors::actors_of(vm)?;
    let spawner = actors.try_borrow().ok().and_then(|a| a.world_info()).unwrap_or(controller);
    let req = ow_world::actors::SpawnRequest::new(Some(class))
        .with_template(Some(archetype))
        .with_no_collision_fail(true);
    let pawn = ow_world::actors::spawn(vm, spawner, &req)?.ok_or_else(|| {
        data("mission script bridge: the world's spawn made no pawn from the player's archetype".to_string())
    })?;
    // The heap's archetype field (decision 2026-11-26-14): the template the pawn was made from. Not a heap write.
    vm.space.heap.get_mut(pawn).map_err(VmError::from)?.archetype = Some(archetype);
    Ok(pawn)
}

/// Off (lane LINK1-RBPHYSICS-UNLOADED-COMPONENT, decision 2026-11-26-16; extended to `place_marcus`'s `WillowMind`
/// for PR #861 / Runner R `JOB 183`, decision 2026-12-04-39): builds an actor of `class_path` from its class defaults
/// with its own copy of each component the class default owns, as the world's spawn gives every actor
/// (`ow_world::actors::plan_components` / `apply_plan`, decision 2026-11-19-44; the target dummy's placement does the
/// same). Without it the actor's component slots (such as `WillowPlayerPawn.Components` or `WillowMind.AIComponent`)
/// shared the class default's own sub-objects, store handles nothing loads.
/// The plan, and its loads of those sub-objects, run before the actor is made; each copy whose class declares `Owner`
/// gets the actor there, as the dummy's copies do. A refusal after a write (a plan load, the actor) is marked "stopped
/// after partial writes" by #518's counters. UNVERIFIED in the running game (public UE3 component instancing).
///
/// **The spawn's component attach** (lane BRIDGE-PAWN-ATTACH, the hub's ruling on #757, decision 2026-11-26-17): the
/// actor then takes the step every spawned actor takes (`ow_world::actors::component_attach`, NATIVE_SPAWN_COMPONENT_
/// ATTACH.md). Its preflight ([`plan`](ow_world::actors::component_attach::plan)) runs on the class default with the
/// instancing plan, before the actor is made; its writes ([`apply`](ow_world::actors::component_attach::apply)) run on
/// the copies after the `Owner` writes above, so the attach record's entries, published last, are current (an `Owner`
/// write after publication would make one stale). The copies in `Components` thus land in the attach record under
/// the actor. UNVERIFIED in the running game.
fn actor_with_components(vm: &mut Vm, class_path: &str) -> Result<ObjRef, MissionError> {
    let before = ow_world::pools::Counters::read(vm);
    let made = (|| -> Result<ObjRef, VmError> {
        let class = vm.find_class(class_path)?;
        let default = vm.defs.class_default(&mut vm.space, class_path);
        vm.log.extend(vm.defs.take_log());
        let default = default.map_err(VmError::Def)?;
        let plan = ow_world::actors::plan_components(vm, default)?;
        let attach = ow_world::actors::component_attach::plan(vm, default, &plan)?;
        let actor = ow_vm::interp::instantiate_from_defaults(vm, class)?;
        // A failure while making the copies or writing their `Owner` frees the actor (and the copies `apply_plan`
        // returned), as the spawn frees its actor (review of #757, LOW 2); `apply_plan` frees the copies it made
        // before it fails. The actor is not cached, so a later call makes it again.
        let pairs = match ow_world::actors::apply_plan(vm, &plan, actor) {
            Ok(pairs) => pairs,
            Err(e) => {
                let _ = vm.space.free(actor);
                return Err(e);
            }
        };
        let owners = (|| -> Result<(), VmError> {
            for &(_, copy) in &pairs {
                let c = vm.space.heap.get(copy)?.class;
                if let Some(owner) = vm.space.prop(c, "Owner") {
                    vm.space.write(copy, PropAddr::scalar(owner), Value::Object(Some(actor)))?;
                }
            }
            Ok(())
        })();
        if let Err(e) = owners {
            for &(_, copy) in &pairs {
                let _ = vm.space.free(copy);
            }
            let _ = vm.space.free(actor);
            return Err(e);
        }
        // A failure of the attach writes frees the actor and its copies too, as the failure paths above do (review of
        // #760, LOW 1): the actor is not cached yet, so leaving it would orphan it. Attach-record entries already
        // published for it are dropped with it. Unlike the spawn, which leaves its actor once it is in the level list,
        // nothing here has registered the actor.
        if let Err(e) = ow_world::actors::component_attach::apply(vm, actor, &attach, &pairs) {
            if let Some(layer) = vm.service::<ow_world::actors::SceneLayer>()
                && let Ok(mut layer) = layer.try_borrow_mut()
            {
                layer.forget(actor);
            }
            for &(_, copy) in &pairs {
                let _ = vm.space.free(copy);
            }
            let _ = vm.space.free(actor);
            return Err(e);
        }
        Ok(actor)
    })();
    Ok(made.map_err(|e| ow_world::pools::after_counted_writes(vm, before, e))?)
}

/// A new object of `class_path` starting from its class default object's values, as the C++ `Runtime::instantiate`
/// copies `defaults->props` (lane W6-COMBAT-RUN2, decision 2026-11-16-54: the controller's damage modifiers, the
/// pawn's and the replication info's defaults were zero before).
fn new_object(vm: &mut Vm, class_path: &str) -> Result<ObjRef, MissionError> {
    let c = vm.find_class(class_path)?;
    Ok(ow_vm::interp::instantiate_from_defaults(vm, c)?)
}

/// A new object made from export `index` of `package` on every call, its references the definition store's objects
/// (the C++ `Runtime::instantiateExport`; `DefStore::instance`). The store's log lines go to the VM's log.
pub(crate) fn instantiate_export(
    vm: &mut Vm,
    package: PackageId,
    index: i32,
    prefix: PropertyPrefix,
) -> Result<ObjRef, MissionError> {
    let made = vm.defs.instance(&mut vm.space, package, index, prefix);
    vm.log.extend(vm.defs.take_log());
    Ok(made?)
}

/// The export an object value names (the C++ `resourcePackage` / `resourceIndex`): a definition store object, loaded
/// or not, or a stand-in; `None` for None, a non-object value, or an object read from no package.
fn export_of(vm: &Vm, v: &Value) -> Result<Option<(PackageId, i32)>, MissionError> {
    let Value::Object(Some(o)) = v else {
        return Ok(None);
    };
    Ok(match vm.space.heap.get(*o)?.origin {
        Origin::Export { package, index } | Origin::Resource { package, index } => Some((package, index)),
        _ => None,
    })
}

/// Whether `o`'s class is `ancestor` or derives from it.
fn is_child_of(space: &ObjectSpace, o: ObjRef, ancestor: ow_object::ids::ClassId) -> Result<bool, MissionError> {
    let mut cursor = Some(space.heap.get(o)?.class);
    let mut steps = 0;
    while let Some(c) = cursor {
        if c == ancestor {
            return Ok(true);
        }
        steps += 1;
        if steps > 256 {
            break;
        }
        cursor = space.classes.get_layout(c).and_then(|l| l.super_class());
    }
    Ok(false)
}

/// `self.<name>(args)` found as the object's class and state see it (the C++ `callByName`).
fn call_by_name(vm: &mut Vm, o: ObjRef, name: &str, args: Vec<Value>) -> Result<CallResult, MissionError> {
    let (class, state) = {
        let x = vm.space.heap.get(o)?;
        (x.class, x.state)
    };
    let f = vm
        .find_method(class, name, state)?
        .ok_or_else(|| data(format!("no function {name} on {}", class_name(&vm.space, o).unwrap_or_default())))?;
    Ok(vm.call(f, Some(o), args)?)
}

/// A result known to come after a write (review r1 and r2 of #480), Off only: a `NotYet` is marked "stopped after
/// partial writes" once, kind and record kept; any other result, and every result under Reference, is unchanged.
fn mark_after_write(vm: &Vm, r: Result<(), MissionError>) -> Result<(), MissionError> {
    match r {
        Err(BehaviorError::Vm(VmError::NotYet(n))) if vm.parity == ParityMode::Off => {
            let mark = ow_behavior::kernel::run::PARTIAL_WRITES;
            let what = if n.what.starts_with(mark) { n.what.to_string() } else { format!("{mark}: {}", n.what) };
            Err(VmError::NotYet(NotYet::new(what, n.missing, n.record)).into())
        }
        other => other,
    }
}

/// Whether `e` is a stop after partial writes (`ow_behavior::kernel::run::PARTIAL_WRITES`), by its variant (review r1
/// of #464, item 5): a `NotYet` or a script error whose own text **starts** with the mark, as the behavior walk and the
/// online game settings refresh make them. Any other error is not terminal, whatever its text quotes.
pub fn is_partial_stop(e: &MissionError) -> bool {
    match e {
        BehaviorError::Vm(VmError::NotYet(n)) => ow_core::notyet::is_partial_writes(&n.what),
        BehaviorError::Vm(VmError::Script { message, .. }) => ow_core::notyet::is_partial_writes(message),
        _ => false,
    }
}

/// The native function at `path`, or the C++ refusal for a script function.
fn native_at(vm: &mut Vm, path: &str) -> Result<ow_object::ids::FuncId, MissionError> {
    let f = vm.find_function(path)?;
    if vm.function(f).is_some_and(|d| d.is_native()) {
        Ok(f)
    } else {
        Err(data(format!("mission script bridge: expected a native: {path}")))
    }
}

/// Binds `f` to the native at `path`, for `path`'s package (`Vm::register_native_for`); a binding already there is
/// refused (`duplicate native registration`).
fn bind(vm: &mut Vm, path: &str, f: NativeFn) -> Result<(), MissionError> {
    let id = native_at(vm, path)?;
    vm.register_native_for(id, f)?;
    Ok(())
}

/// A native the real packages have and a synthetic package set may lack: no binding when it is not declared.
fn bind_optional(vm: &mut Vm, path: &str, f: NativeFn) -> Result<(), MissionError> {
    match native_at(vm, path) {
        Ok(id) => {
            vm.register_native_for(id, f)?;
            Ok(())
        }
        Err(_) => Ok(()),
    }
}

/// Strictly binds an optional native (`find_function_if_any` skips only confirmed absence; real lookup errors and
/// duplicate registrations fail instead of silently shadowing an existing binding).
fn bind_declared_strict(vm: &mut Vm, path: &str, f: NativeFn) -> Result<(), MissionError> {
    let Some(id) = vm.find_function_if_any(path)? else {
        return Ok(());
    };
    if !vm.function(id).is_some_and(|d| d.is_native()) {
        return Ok(());
    }
    vm.register_native_for(id, f)?;
    Ok(())
}

fn key_of(vm: &Vm, f: FuncId) -> String {
    vm.function(f).map(|d| d.display_key().to_string()).unwrap_or_default()
}

/// A native of the bound class called on another object: the unbound behaviour. In `ParityMode::Reference`, or when
/// the VM's stub policy allows the key, the C++ stub (a log line and the zero result); otherwise the policy's refusal
/// (`VmError::UnboundNative`), as for any unbound native of a gameplay command.
fn outside_binding(c: &mut NativeCall<'_>) -> Result<Value, MissionError> {
    let key = key_of(c.vm, c.function);
    if c.vm.parity != ParityMode::Reference && !c.vm.stub_policy.allows_stub(&key) {
        return Err(BehaviorError::Vm(VmError::UnboundNative(key)));
    }
    c.vm
        .log
        .push(format!("{STUB_PREFIX}{key} (outside the mission bridge binding)"));
    Ok(zero_result(c))
}

fn zero_result(c: &NativeCall<'_>) -> Value {
    match c.vm.function(c.function).and_then(|d| d.result.as_ref()) {
        Some(r) => c.vm.space.classes.zero_value(&r.kind),
        None => Value::None,
    }
}

fn arg_object(c: &NativeCall<'_>, i: usize) -> Result<Option<ObjRef>, VmError> {
    Ok(match c.arg(i)? {
        Value::Object(o) | Value::Interface(o) => *o,
        _ => None,
    })
}

fn arg_int(c: &NativeCall<'_>, i: usize) -> Result<i32, VmError> {
    Ok(integer32(c.arg(i)?))
}

fn arg_truth(c: &NativeCall<'_>, i: usize) -> Result<bool, VmError> {
    let v = c.arg(i)?.clone();
    Ok(v.truth(&c.vm.space.names))
}

/// The stock path of an object argument (`""`: None or an object read from no package).
fn path_of(vm: &Vm, v: &Value) -> Result<String, MissionError> {
    match v {
        Value::Object(Some(o)) => stock_path(vm, *o),
        _ => Ok(String::new()),
    }
}

fn number(v: &Value) -> f64 {
    match v {
        Value::Float(f) => f64::from(*f),
        other => integer(other) as f64,
    }
}

/// For the tests only: a refusal injected right after adopt's first write (review r1 of #556, item 2), to show that a
/// `NotYet` raised there carries the mark.
#[cfg(test)]
pub(crate) mod adopt_fault {
    thread_local! {
        static ON: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }
    pub(crate) fn set(on: bool) {
        ON.with(|c| c.set(on));
    }
    pub(crate) fn after_first_write() -> bool {
        ON.with(std::cell::Cell::get)
    }
}

/// The design record of the map route ([`MissionScript::adopt`]).
pub const RECORD_MAP_ROUTE: &str = "docs/rust-port/SLICE_MAPLOAD.md (section 3, steps 1, 2 and 8)";

/// The map route's refusals of the globals definition (review r1 of #556, item 1).
pub const GLOBALS_UNSET: &str = "the adopted globals' TheGlobalsDefinition on the map world (unset)";
pub const GLOBALS_UNLOADED: &str =
    "the adopted globals' TheGlobalsDefinition on the map world (a definition handle the store has not loaded)";

/// `"the director <path> on the map world ..."` (review r1 of #556, item 4).
pub fn director_on_map(path: &str) -> String {
    format!("the director {path} on the map world (the map's own Marcus is not identified; the bridge makes none)")
}

/// `"the waypoint <path> on the map world ..."` (review r1 of #556, item 4).
pub fn waypoint_on_map(path: &str) -> String {
    format!("the waypoint {path} on the map world (the map load did not place it)")
}

/// The five globals natives, which the bridge binds on its own route and leaves to their owners on the map route.
pub const GLOBALS_NATIVES: [&str; 5] = [
    "WillowGame.WillowGlobals.GetWillowGlobals",
    "GearboxFramework.GearboxGlobals.GetGearboxGlobals",
    "Engine.GearboxEngineGlobals.GetGearboxEngineGlobals",
    "GearboxFramework.GearboxGlobals.GetBehaviorKernel",
    "WillowGame.WillowGlobals.GetGlobalsDefinition",
];

/// The package the mission is read from.
fn mission_package(vm: &Vm, mission: &MissionSystem) -> Result<PackageName, MissionError> {
    match vm.space.heap.get(mission.definition())?.origin {
        Origin::Export { package, .. } | Origin::Resource { package, .. } => {
            let name = vm.defs.packages().get(package).name.clone();
            PackageName::parse(&name).map_err(|e| data(format!("{name}: {e}")))
        }
        _ => Err(data("mission script bridge: the mission is not read from a package".to_string())),
    }
}

/// One playthrough record from the struct's defaults, an empty mission list (read only: the caller writes it).
fn playthrough_record(vm: &Vm, controller: ObjRef) -> Result<Value, MissionError> {
    let p = required_prop(&vm.space, controller, "MissionPlaythroughs")?;
    let element = match vm.space.classes.decl(p).map(|d| &d.kind) {
        Some(PropKind::Array(inner)) => match inner.as_ref() {
            PropKind::Struct(s) => *s,
            _ => return Err(data("mission script bridge: MissionPlaythroughs is not an array of structs".to_string())),
        },
        _ => return Err(data("mission script bridge: MissionPlaythroughs is not an array".to_string())),
    };
    vm.space
        .classes
        .struct_defaults(element)
        .map_err(|e| BehaviorError::Vm(VmError::from(ow_object::heap::HeapError::Layout(e))))
}

// ---------------------------------------------------------------------------------------------------------------
// Construction
// ---------------------------------------------------------------------------------------------------------------

type Body = fn(&MissionScript, &mut NativeCall<'_>) -> Result<Value, MissionError>;

impl MissionScript {
    /// Builds the graph on `world` for `mission`, binds the natives, delivers the mission data validation reply
    /// (the installed `ClientValidateMissionData` runs on the controller: a shortcut for the trigger, which was not
    /// read; the effect is the game's) and installs the tracker's hooks.
    ///
    /// **One bridge per fresh world.** `new` refuses a world that already has actors (it places its own `WorldInfo`
    /// as the level's first actor). It is not transactional: after an error the objects it made stay in the world's
    /// VM, its `WorldInfo` may already be placed and some natives may be bound, so **the world cannot be used after a
    /// failed `new`** (drop it and build another). The CLI builds the bridge once and fails as a whole; a host or the
    /// slice (W6-FIRE) must do the same.
    pub fn new(world: &mut World, mission: &MissionSystem) -> Result<MissionScript, MissionError> {
        let actors = world.actors();
        if !actors
            .try_borrow()
            .map_err(|_| BehaviorError::Vm(VmError::ServiceBorrowed("Actors")))?
            .list()
            .is_empty()
        {
            return Err(data("mission script bridge: the world already has actors (one bridge per fresh world)".to_string()));
        }
        let world_query = world.query();
        let vm = &mut world.vm;
        let package = mission_package(vm, mission)?;
        let tracker = new_object(vm, "WillowGame.MissionTracker")?;
        // The tracker's list build, once at set-up, before any script runs (Off only; NATIVE_MISSION_LIST_BUILD.md and
        // the hub's rulings, lane IMPL-MISSIONLIST-BUILD). Reference builds nothing, as the C++.
        let mut list_built = false;
        let mut list_ran = false;
        let mut list_refusal = None;
        if vm.parity == ParityMode::Off {
            // A `NotYet` of the build is recorded, kind and record kept, and answered by the first list read; any
            // other error fails the set-up (`crate::mission_list`, "A set-up refusal").
            match crate::mission_list::build(vm, tracker, &mut list_ran) {
                Ok(()) => list_built = true,
                Err(VmError::NotYet(n)) => list_refusal = Some(n),
                Err(e) => return Err(e.into()),
            }
            // A tracker without a declared list builds nothing (`crate::mission_list`, "A world without a list").
            let class = vm.space.heap.get(tracker)?.class;
            list_built = list_built && vm.space.prop(class, "MissionList").is_some();
        }
        let replication = new_object(vm, "WillowGame.WillowGameReplicationInfo")?;
        set(&mut vm.space, replication, "MissionTracker", Value::Object(Some(tracker)))?;
        let world_info = new_object(vm, "Engine.WorldInfo")?;
        set(&mut vm.space, world_info, "GRI", Value::Object(Some(replication)))?;
        // The level's WorldInfo, which the world's GetWorldInfo natives answer with.
        actors
            .try_borrow_mut()
            .map_err(|_| BehaviorError::Vm(VmError::ServiceBorrowed("Actors")))?
            .place_world_info(world_info)?;
        let controller = new_object(vm, "WillowGame.WillowPlayerController")?;
        set(&mut vm.space, controller, "WorldInfo", Value::Object(Some(world_info)))?;
        // Approved Off-only harness join (hub ruling 2026-12-04, decision 2026-12-04-01;
        // NATIVE_CONTROLLER_LIST_AND_SKILL_EVENT.md section 4.2): links the bridge's player controller into
        // WorldInfo.ControllerList right after its WorldInfo is set and before any Possess-like wiring.
        ow_world::actors::harness_join_controller(vm, controller)?;
        // The one local player (`Actor.LocalPlayerControllers`, decision 2026-11-16-81).
        actors
            .try_borrow_mut()
            .map_err(|_| BehaviorError::Vm(VmError::ServiceBorrowed("Actors")))?
            .add_local_player(controller)?;
        // The one globals instance every GetWillowGlobals / GetGearboxGlobals call returns (NATIVE_CONTROLLER_HELPERS.md).
        let globals = new_object(vm, "WillowGame.WillowGlobals")?;
        // ... which is the world's globals object too (what the evaluator's no-context resolver answers with).
        world_query
            .try_borrow_mut()
            .map_err(|_| BehaviorError::Vm(VmError::ServiceBorrowed("WorldQuery")))?
            .set_globals(globals);
        let pri = new_object(vm, "WillowGame.WillowPlayerReplicationInfo")?;
        set(&mut vm.space, controller, "PlayerReplicationInfo", Value::Object(Some(pri)))?;
        // The game's replication info lists the one player (kill experience walks the list); a synthetic package set
        // without these properties keeps no list.
        let pri_class = vm.space.heap.get(pri)?.class;
        let rep_class = vm.space.heap.get(replication)?.class;
        if vm.space.prop(pri_class, "Owner").is_some() && vm.space.prop(rep_class, "PRIArray").is_some() {
            set(&mut vm.space, pri, "Owner", Value::Object(Some(controller)))?;
            let mut list = match get(&vm.space, replication, "PRIArray")? {
                Value::Array(a) => a.as_ref().clone(),
                _ => Vec::new(),
            };
            list.push(Value::Object(Some(pri)));
            set(&mut vm.space, replication, "PRIArray", Value::array(list))?;
        }
        // A local controller with authority (single player); the role is looked up by its enum name, not assumed.
        let roles = enum_names(vm, "Engine", "Actor.ENetRole")?;
        let authority = roles
            .iter()
            .position(|r| r == "ROLE_Authority")
            .ok_or_else(|| data("mission script bridge: ENetRole has no ROLE_Authority".to_string()))?;
        let authority = u8::try_from(authority)
            .map_err(|_| data("mission script bridge: ROLE_Authority is past the byte range".to_string()))?;
        set(&mut vm.space, controller, "Role", Value::Byte(authority))?;
        // The world runs as the authority too (behavior scripts test the world's role).
        set(&mut vm.space, world_info, "Role", Value::Byte(authority))?;
        if vm.space.prop(vm.space.heap.get(tracker)?.class, "Role").is_some() {
            set(&mut vm.space, tracker, "Role", Value::Byte(authority))?;
        }
        // One playthrough with an empty mission list (the script indexes MissionPlaythroughs[GetCurrentPlaythrough()]).
        let playthrough = playthrough_record(vm, controller)?;
        set(&mut vm.space, controller, "MissionPlaythroughs", Value::array(vec![playthrough]))?;
        let script = MissionScript {
            inner: Rc::new(Bridge {
                mission: mission.clone(),
                package,
                o: Objects {
                    tracker,
                    replication,
                    world_info,
                    controller,
                    globals,
                    pri,
                    authority,
                },
                adopted: false,
                actors: None,
                state: RefCell::new(BState {
                    bounded_telemetry: vm.parity == ParityMode::Off,
                    list_built,
                    list_ran,
                    list_refusal,
                    ..BState::default()
                }),
                marcus: RefCell::new(None),
                has_marcus: Cell::new(false),
                marcus_pid: Cell::new(None),
                marcus_lost: Cell::new(false),
            }),
        };
        script.bind_natives(vm)?;
        let c = controller;
        script.run(vm, |vm| call_by_name(vm, c, "ClientValidateMissionData", Vec::new()).map(|_| ()))?;
        script.install_hooks();
        Ok(script)
    }

    /// The bridge on a world the map load built (module documentation, "The map route"). Off only; under
    /// `ParityMode::Reference` it is `NotYet { NotPorted }` (the C++ has no map load).
    ///
    /// **Before any write**, each a `NotYet`: no `WorldInfo` placed; no `WorldInfo.GRI` (the game info's
    /// `PreBeginPlay` spawns it); no `GRI.MissionTracker` (`WillowGameInfo`'s override spawns it); no local player
    /// controller (the map load's local-player spawn); no `PlayerReplicationInfo` on it; no world globals object; any
    /// of the four globals natives not bound yet by its owner. A class without a property the bridge reads is a data
    /// error. Then, as [`MissionScript::new`] after its objects: the playthrough record, the natives, the validation
    /// reply, the hooks. Like `new`, it is not transactional after its first write. A `NotYet` it returns is marked
    /// "stopped after partial writes" exactly when one of #518's counters moved since its entry (a lazy load counts).
    pub fn adopt(world: &mut World, mission: &MissionSystem) -> Result<MissionScript, MissionError> {
        let mark = ow_world::world::mapload::game_info::WriteMark::now(&world.vm);
        MissionScript::adopt_unmarked(world, mission).map_err(|e| match e {
            BehaviorError::Vm(v) => BehaviorError::Vm(mark.mark(&world.vm, v)),
            other => other,
        })
    }

    fn adopt_unmarked(world: &mut World, mission: &MissionSystem) -> Result<MissionScript, MissionError> {
        if world.vm.parity != ParityMode::Off {
            return Err(VmError::NotYet(NotYet::not_ported(
                "the mission bridge on a map world under ParityMode::Reference (the C++ has no map load)",
                RECORD_MAP_ROUTE,
            ))
            .into());
        }
        let actors = world.actors();
        let (world_info, controller) = {
            let a = actors.try_borrow().map_err(|_| BehaviorError::Vm(VmError::ServiceBorrowed("Actors")))?;
            (a.world_info(), a.local_players().first().copied())
        };
        let globals = world
            .query()
            .try_borrow()
            .map_err(|_| BehaviorError::Vm(VmError::ServiceBorrowed("WorldQuery")))?
            .globals();
        let vm = &mut world.vm;
        let not_read = |what: &str| -> MissionError { VmError::NotYet(NotYet::not_read(what.to_string(), RECORD_MAP_ROUTE)).into() };
        let ensure_resident = |vm: &Vm, o: ObjRef, what: &str| -> Result<(), MissionError> {
            let obj = vm.space.heap.get(o).map_err(VmError::from)?;
            let slotless = matches!(obj.origin, Origin::Resource { .. } | Origin::Export { .. })
                && obj.slots.is_empty()
                && vm.space.classes.get_layout(obj.class).is_some_and(|l| l.slot_count() > 0);
            if vm.defs.is_unloaded(&vm.space, o) || vm.defs.is_failed(&vm.space, o) || slotless {
                return Err(not_read(&format!("{what} on the map world is not resident")));
            }
            Ok(())
        };
        let world_info = world_info.ok_or_else(|| not_read("the map world's WorldInfo (the map load places it first)"))?;
        ensure_resident(vm, world_info, "WorldInfo")?;
        let object = |vm: &Vm, o: ObjRef, name: &str| -> Result<Option<ObjRef>, MissionError> {
            match get(&vm.space, o, name)? {
                Value::Object(x) => Ok(x),
                other => Err(data(format!("mission script bridge: {name} holds {}, not an object", other.kind_name()))),
            }
        };
        let replication = object(vm, world_info, "GRI")?.ok_or_else(|| {
            not_read("WorldInfo.GRI on the map world (the game info's PreBeginPlay spawns it; it waits on GotoState('Auto'))")
        })?;
        ensure_resident(vm, replication, "WorldInfo.GRI")?;
        let tracker = object(vm, replication, "MissionTracker")?.ok_or_else(|| {
            not_read("GRI.MissionTracker on the map world (WillowGameInfo's PreBeginPlay override spawns it)")
        })?;
        ensure_resident(vm, tracker, "GRI.MissionTracker")?;
        let controller = controller
            .ok_or_else(|| not_read("a local player controller on the map world (the map load's local-player spawn)"))?;
        ensure_resident(vm, controller, "the local player controller")?;
        let pri = object(vm, controller, "PlayerReplicationInfo")?
            .ok_or_else(|| not_read("the local player controller's PlayerReplicationInfo on the map world"))?;
        ensure_resident(vm, pri, "the local player controller's PlayerReplicationInfo")?;
        let globals = globals.ok_or_else(|| -> MissionError {
            VmError::NotYet(NotYet::layer_absent(
                "the world's globals object",
                "the map route's globals set-up (WorldQuery::set_globals)",
                RECORD_MAP_ROUTE,
            ))
            .into()
        })?;
        ensure_resident(vm, globals, "the world's globals object")?;
        for path in GLOBALS_NATIVES {
            if let Ok(f) = native_at(vm, path)
                && !vm.is_bound_unaudited(f)
            {
                return Err(VmError::NotYet(NotYet::layer_absent(
                    format!("{path} on the map route"),
                    "its one owner's binding, before the bridge adopts (SLICE_MAPLOAD.md section 3, step 2)",
                    RECORD_MAP_ROUTE,
                ))
                .into());
            }
        }
        let roles = enum_names(vm, "Engine", "Actor.ENetRole")?;
        let authority = roles
            .iter()
            .position(|r| r == "ROLE_Authority")
            .ok_or_else(|| data("mission script bridge: ENetRole has no ROLE_Authority".to_string()))?;
        let authority = u8::try_from(authority)
            .map_err(|_| data("mission script bridge: ROLE_Authority is past the byte range".to_string()))?;
        let existing_len = get(&vm.space, controller, "MissionPlaythroughs")?
            .elements()
            .map_or(0, <[Value]>::len);
        let playthrough = if existing_len == 0 { Some(playthrough_record(vm, controller)?) } else { None };
        let package = mission_package(vm, mission)?;
        // The first write (or preserve existing non-empty MissionPlaythroughs on map worlds; UNVERIFIED).
        if let Some(playthrough) = playthrough {
            vm.log.push(
                "harness input: the mission bridge's playthrough record on the map world (one empty playthrough, no save \
                 loaded; SLICE_MAPLOAD.md Q6, UNVERIFIED)"
                    .to_string(),
            );
            set(&mut vm.space, controller, "MissionPlaythroughs", Value::array(vec![playthrough]))?;
        } else {
            vm.log.push(format!(
                "harness input: the adopted controller already carries {existing_len} MissionPlaythroughs record(s); \
                 keeping them unchanged (SLICE_MAPLOAD.md Q6, UNVERIFIED)"
            ));
        }
        #[cfg(test)]
        if adopt_fault::after_first_write() {
            return Err(VmError::NotYet(NotYet::not_read("a test refusal after adopt's first write", RECORD_MAP_ROUTE)).into());
        }
        let script = MissionScript {
            inner: Rc::new(Bridge {
                mission: mission.clone(),
                package,
                o: Objects { tracker, replication, world_info, controller, globals, pri, authority },
                adopted: true,
                actors: Some(Rc::downgrade(&actors)),
                state: RefCell::new(BState {
                    bounded_telemetry: vm.parity == ParityMode::Off,
                    ..BState::default()
                }),
                marcus: RefCell::new(None),
                has_marcus: Cell::new(false),
                marcus_pid: Cell::new(None),
                marcus_lost: Cell::new(false),
            }),
        };
        script.bind_natives(vm)?;
        let c = controller;
        script.run(vm, |vm| call_by_name(vm, c, "ClientValidateMissionData", Vec::new()).map(|_| ()))?;
        script.install_hooks();
        Ok(script)
    }

    fn weak(&self) -> Weak<Bridge> {
        Rc::downgrade(&self.inner)
    }

    /// A native over `body` that finds this bridge at call time.
    fn native(&self, path: &'static str, body: Body) -> NativeFn {
        let w = self.weak();
        Rc::new(move |c: &mut NativeCall<'_>| {
            let inner = w
                .upgrade()
                .ok_or_else(|| VmError::Script {
                    function: path.to_string(),
                    message: "the mission script bridge is gone".to_string(),
                })?;
            body(&MissionScript { inner }, c).map_err(|e| to_vm(e, path))
        })
    }

    fn bind_natives(&self, vm: &mut Vm) -> Result<(), MissionError> {
        // The behavior kernel pack first, before any script runs, in Off (review r1 of #439, item 1): its Off natives
        // (`RunBehaviors` among them) are bound whether or not the director's provider is ever placed. Reference keeps
        // the C++ timing, the pack registered with the director's provider (review r2, item 5).
        if vm.parity == ParityMode::Off {
            ow_vm::api::NativePack::register(&natives::Pack, vm)?;
            // The answers the kernel's pass 2 asks (lane IMPL-BEHAVIOR-KERNEL-PASS2, the hub's ruling 1): the one
            // verdict over this bridge's mission (`crate::conditions`).
            crate::conditions::install(vm, &self.inner.mission)?;
        }
        const BOUND: [(&str, Body); 31] = [
            ("WillowGame.MissionTracker.ActivateMission", MissionScript::n_activate),
            ("WillowGame.MissionTracker.CompleteMission", MissionScript::n_complete),
            ("WillowGame.MissionTracker.PlayTurnIn", MissionScript::n_play_turn_in),
            ("WillowGame.MissionTracker.GetMissionStatus", MissionScript::n_status),
            ("WillowGame.MissionTracker.CanStartMission", MissionScript::n_can_start),
            ("WillowGame.MissionTracker.CanEndMission", MissionScript::n_can_end),
            ("WillowGame.MissionTracker.GetCompletedBranch", MissionScript::n_branch),
            ("WillowGame.WillowPlayerController.NativeGetMissionIndex", MissionScript::n_mission_index),
            ("WillowGame.WillowPlayerController.GetCurrentPlaythrough", MissionScript::n_playthrough),
            ("Engine.PlayerController.IsPrimaryPlayer", MissionScript::n_primary),
            ("WillowGame.WillowPlayerController.UpdateLcdMissionStatus", MissionScript::n_controller_noop),
            ("Engine.WorldInfo.IsMenuLevel", MissionScript::n_menu_level),
            ("WillowGame.WillowGlobals.GetWillowGlobals", MissionScript::n_globals),
            ("GearboxFramework.GearboxGlobals.GetGearboxGlobals", MissionScript::n_globals),
            ("GearboxFramework.GearboxGlobals.GetBehaviorKernel", MissionScript::n_kernel),
            ("WillowGame.WillowGlobals.GetGlobalsDefinition", MissionScript::n_globals_definition),
            ("WillowGame.MissionTracker.IsDataValid", MissionScript::n_data_valid),
            ("WillowGame.MissionTracker.ValidateData", MissionScript::n_validate),
            ("WillowGame.WillowPlayerController.ExpEarn", MissionScript::n_exp_earn),
            ("WillowGame.WillowPlayerController.GetMaxExpLevel", MissionScript::n_max_level),
            ("WillowGame.WillowPlayerController.GetExpPointsRequiredForLevel", MissionScript::n_required),
            ("WillowGame.MissionDefinition.GetExperienceReward", MissionScript::n_xp_reward),
            ("WillowGame.MissionDefinition.GetGameStage", MissionScript::n_game_stage),
            ("WillowGame.MissionDefinition.GetCurrencyRewardType", MissionScript::n_currency_type),
            ("WillowGame.MissionDefinition.GetCurrencyReward", MissionScript::n_currency),
            ("WillowGame.MissionDefinition.ShouldGrantAlternateReward", MissionScript::n_alternate),
            ("WillowGame.MissionDefinition.GetItemRewardsForPlayer", MissionScript::n_item_rewards),
            ("WillowGame.MissionTracker.IsMissionObjectiveActive", MissionScript::n_objective_active),
            ("WillowGame.MissionTracker.IsMissionObjectiveComplete", MissionScript::n_objective_complete),
            ("WillowGame.MissionTracker.IsObjectiveSetActive", MissionScript::n_set_active),
            ("WillowGame.MissionTracker.UpdateObjective", MissionScript::n_update_objective),
        ];
        const XP_NATIVES: [&str; 3] = [
            "WillowGame.WillowPlayerController.ExpEarn",
            "WillowGame.WillowPlayerController.GetMaxExpLevel",
            "WillowGame.WillowPlayerController.GetExpPointsRequiredForLevel",
        ];
        let combat_owns_xp = vm.parity == ParityMode::Off && ow_combat::xp::is_progression_registered(vm);
        for (path, body) in BOUND {
            // On the map route each globals native has its own owner (module documentation, "The map route").
            if self.inner.adopted && GLOBALS_NATIVES.contains(&path) {
                continue;
            }
            // Off single owner (decision 2026-12-04-30, review r1 of #852 MED-2): when `ow_combat::hit::Pack` is
            // registered on this VM, `ow_combat::xp` owns all five progression natives so `ExpEarn`, `GetExpPoints`,
            // and `ApplyExpPointsToExpLevel` share the single `ExperienceResourcePool`. Reference stays unchanged.
            if combat_owns_xp && XP_NATIVES.contains(&path) {
                continue;
            }
            bind(vm, path, self.native(path, body))?;
        }
        if combat_owns_xp {
            let w = self.weak();
            let controller = self.inner.o.controller;
            ow_combat::xp::set_exp_earn_observer(
                vm,
                Rc::new(move |who, amount, source, exp_type, gained, pool_value| {
                    if who != controller {
                        return;
                    }
                    if let Some(inner) = w.upgrade() {
                        let mut s = inner.state.borrow_mut();
                        s.push_exp_earned(ExpEarn {
                            amount,
                            source: i32::from(source),
                            exp_type: exp_type.map_or(-1, i32::from),
                        });
                        if gained > 0 {
                            s.push_gain(Gain::Experience(gained));
                        }
                        s.pool = pool_value;
                    }
                }),
            )?;
        }
        // Single shared binding owner for `GetHUDMovie` and `PlayUIAkEvent` (`ow_combat::l13_injured_tail`, PR #881
        // r1 finding 3): composes cleanly in either registration order with zero shadows, and keeps Reference and
        // standalone mission behavior unchanged.
        ow_combat::l13_injured_tail::route_controller_helpers(
            vm,
            self.native("WillowGame.WillowPlayerController.GetHUDMovie", MissionScript::n_hud_movie),
            self.native("WillowGame.WillowPlayerController.PlayUIAkEvent", MissionScript::n_controller_noop),
        )?;
        const OPTIONAL: [(&str, Body); 2] = [
            ("WillowGame.WillowPawn.GetAWillowPawn", MissionScript::n_a_willow_pawn),
            ("WillowGame.WillowPawn.SetGameStage", MissionScript::n_set_game_stage),
        ];
        for (path, body) in OPTIONAL {
            bind_optional(vm, path, self.native(path, body))?;
        }
        // RunBehaviors: Reference keeps the C++ stand-in's binding (R3). Off runs the game's loop, which the behavior
        // kernel pack binds (`ow_behavior::kernel::run`, NATIVE_RUN_BEHAVIORS.md; decision 2026-11-19-54).
        if vm.parity == ParityMode::Reference {
            let path = "Engine.BehaviorBase.RunBehaviors";
            bind_optional(vm, path, self.native(path, MissionScript::n_run_behaviors))?;
        }
        // Off only: the C++ stubs it, and Reference keeps that stub (R3; decision 2026-11-19-05).
        // The same for the record queries of NATIVE_MISSION_OBJECTIVES.md (decision 2026-11-19-10).
        if vm.parity != ParityMode::Reference {
            const OFF_ONLY: [(&str, Body); 5] = [
                ("WillowGame.MissionTracker.GetObjectivesProgress", MissionScript::n_objectives_progress),
                ("WillowGame.MissionTracker.GetActivePrimaryObjectiveSet", MissionScript::n_active_primary_set),
                ("WillowGame.MissionTracker.GetAllMissions", MissionScript::n_all_missions),
                ("WillowGame.MissionTracker.AllExpansionSideMissionsComplete", MissionScript::n_expansion_side_complete),
                (
                    "WillowGame.WillowPlayerController.RefreshBalanceDataFromMissionCompletion",
                    MissionScript::n_refresh_balance,
                ),
            ];
            for (path, body) in OFF_ONLY {
                bind_optional(vm, path, self.native(path, body))?;
            }
            crate::dialog::register_trigger_group_event(vm)?;
            // Engine.GearboxEngineGlobals.GetGearboxEngineGlobals (NATIVE_ACTOR_DESTROY_ENGINE_NOTIFICATION.md,
            // NATIVE_WILLOW_GLOBALS.md; UNVERIFIED): same world globals singleton in Off only; Reference unchanged,
            // and adopted map-route worlds leave it to `ow_inventory::globals::register` (zero shadows).
            if !self.inner.adopted {
                let path = "Engine.GearboxEngineGlobals.GetGearboxEngineGlobals";
                bind_optional(vm, path, self.native(path, MissionScript::n_globals))?;
            }
            // Off-only normal death path wiring (`NATIVE_MISSION_KILL_CREDIT_AND_SECOND_WIND.md` sections 2.2/2.3,
            // UNVERIFIED): routes `MissionTracker.NotifyPawnDied` through `ow_combat::death::route_notify_pawn_died`
            // (single shared owner, zero shadows in either pack order; Reference stays on the combat placeholder).
            if vm.parity == ParityMode::Off {
                self.bind_notify_pawn_died(vm)?;
            }
        }
        bind(
            vm,
            "WillowGame.MissionTracker.RegisterMissionObserver",
            self.native("WillowGame.MissionTracker.RegisterMissionObserver", MissionScript::n_register_observer),
        )?;
        bind(
            vm,
            "Engine.Actor.IsPlayerOwned",
            self.native("Engine.Actor.IsPlayerOwned", MissionScript::n_player_owned),
        )?;
        Ok(())
    }

    fn install_hooks(&self) {
        let w = self.weak();
        self.inner.mission.set_status_hook(Some(Rc::new(move |vm: &mut Vm, status: u8| {
            match w.upgrade() {
                Some(inner) => MissionScript { inner }.update_mission_status(vm, status),
                None => Ok(()),
            }
        })));
        let w = self.weak();
        self.inner
            .mission
            .set_objective_hook(Some(Rc::new(move |vm: &mut Vm, path: &str, bit: i32| {
                match w.upgrade() {
                    Some(inner) => MissionScript { inner }.objective_updated(vm, path, bit),
                    None => Ok(()),
                }
            })));
        let w = self.weak();
        self.inner.mission.set_kickoff_hook(Some(Rc::new(move |vm: &mut Vm| {
            match w.upgrade() {
                Some(inner) => {
                    let s = MissionScript { inner };
                    let c = s.inner.o.controller;
                    s.run(vm, |vm| call_by_name(vm, c, "IsMissionMoviePlaying", Vec::new()).map(|_| ()))
                }
                None => Ok(()),
            }
        })));
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Running script
// ---------------------------------------------------------------------------------------------------------------

impl MissionScript {
    /// The outermost script run collects what the VM logged while it ran; a script that fails is recorded, never
    /// propagated (module documentation), except a failure after a behavior walk wrote state ("stopped after partial
    /// writes", `ow_behavior::kernel::run::PARTIAL_WRITES`; review r2 of #439). That one is terminal: it is recorded
    /// once and returned, so the hook or native that ran this script fails with it and everything above unwinds at
    /// once, and a later run on that VM fails the same way without running.
    fn run(&self, vm: &mut Vm, script: impl FnOnce(&mut Vm) -> Result<(), MissionError>) -> Result<(), MissionError> {
        if let Some(stop) = self.inner.state.borrow().partial.clone() {
            return Err(stop);
        }
        let before = vm.log.len();
        {
            let mut s = self.inner.state.borrow_mut();
            s.depth = s.depth.saturating_add(1);
        }
        let result = script(vm);
        let mut s = self.inner.state.borrow_mut();
        s.depth = s.depth.saturating_sub(1);
        if let Err(e) = result {
            let text = error_text(&e);
            // A stop recorded by an inner run unwinds through here: it is recorded once.
            if s.partial.is_none() {
                if let Some(n) = e.not_yet() {
                    s.push_not_yet(n.clone());
                }
                s.push_error(format!("mission script: {text}"));
                // The typed error itself is kept and returned (its variant and kind), not rebuilt from its text.
                if is_partial_stop(&e) {
                    s.partial = Some(e);
                }
            }
        }
        if s.depth == 0 {
            for line in vm.log.iter().skip(before) {
                if let Some(stub) = line.strip_prefix(STUB_PREFIX) {
                    let count = s.stubs.entry(stub.to_string()).or_insert(0);
                    *count = count.saturating_add(1);
                } else if !s.notes.contains(line) {
                    s.push_note(line.clone());
                }
            }
        }
        match s.partial.clone() {
            Some(stop) => Err(stop),
            None => Ok(()),
        }
    }

    /// A path the C++ leaves out with a "not implemented" stub line (architecture R3): in `ParityMode::Reference` that
    /// line, and the caller goes on as the C++ does; otherwise `unread`, the honest refusal.
    fn not_implemented(vm: &mut Vm, what: &str, unread: NotYet) -> Result<(), MissionError> {
        if vm.parity == ParityMode::Reference {
            vm.log.push(format!("{STUB_PREFIX}{what} (not implemented)"));
            return Ok(());
        }
        Err(unread.into())
    }

    fn completed(&self) -> DetSet<String> {
        self.inner.state.borrow().completed.clone()
    }

    fn director(&self) -> Option<ObjRef> {
        self.inner.state.borrow().director
    }

    /// The mission object, or a reference to the same export (a director table names missions by reference).
    fn is_mission(&self, vm: &Vm, v: &Value) -> Result<bool, MissionError> {
        let Value::Object(Some(o)) = v else {
            return Ok(false);
        };
        if *o == self.inner.mission.definition() {
            return Ok(true);
        }
        Ok(stock_path(vm, *o)? == self.inner.mission.path())
    }

    /// The status routine's script hook: the Active branch locks the mission game stage (the region's) before the
    /// hook runs; then `UpdateMissionStatus` on the one local controller and the tracker's status-changed delegates.
    fn update_mission_status(&self, vm: &mut Vm, status: u8) -> Result<(), MissionError> {
        if status == 1 {
            let mut s = self.inner.state.borrow_mut();
            s.locked_stage = s.region_stage;
        }
        let (c, t, def) = (self.inner.o.controller, self.inner.o.tracker, self.inner.mission.definition());
        self.run(vm, |vm| {
            let r = call_by_name(vm, c, "UpdateMissionStatus", vec![Value::Object(Some(def)), Value::Byte(status)])
                .and_then(|_| call_by_name(vm, t, "TriggerMissionStatusChangedDelegates", Vec::new()))
                .map(|_| ());
            // The hook runs only after the status routine wrote the status (review r2 of #480, H1): a `NotYet` from it
            // is after a write, so it is marked here, before this run records it, and the run stops on it.
            mark_after_write(vm, r)
        })
    }

    /// After an applied objective update (NATIVE_OBJECTIVE_TRIGGERS.md): the controller hears
    /// `UpdateMissionObjective(objective, bit)` and the tracker its objectives-changed delegates.
    fn objective_updated(&self, vm: &mut Vm, path: &str, bit: i32) -> Result<(), MissionError> {
        {
            let mut s = self.inner.state.borrow_mut();
            s.objective_updates = s.objective_updates.saturating_add(1);
        }
        let (c, t, def) = (self.inner.o.controller, self.inner.o.tracker, self.inner.mission.definition());
        let package = self.inner.package.clone();
        self.run(vm, |vm| {
            // The objective as the script sees it: the same object the mission data's own references load to.
            let objective = tracker::find_object(vm, &package, path)?;
            call_by_name(vm, c, "UpdateMissionObjective", vec![Value::Object(objective), Value::Int(bit)])?;
            call_by_name(vm, t, "TriggerMissionObjectivesChangedDelegates", vec![Value::Object(Some(def))])?;
            Ok(())
        })
    }

    /// `AcceptMission(Mission, MissionDirector)` on the controller; `completed` is what `MissionDependenciesMet`
    /// sees. True when the mission's status changed through it.
    pub fn accept(&self, vm: &mut Vm, completed: &DetSet<String>) -> Result<bool, MissionError> {
        self.inner.state.borrow_mut().completed = completed.clone();
        let before = self.inner.mission.status();
        let (c, def, director) = (self.inner.o.controller, self.inner.mission.definition(), self.director());
        self.run(vm, |vm| {
            let r = call_by_name(vm, c, "AcceptMission", vec![Value::Object(Some(def)), Value::Object(director)]);
            self.after_status_write(vm, before, r.map(|_| ()))
        })?;
        Ok(self.inner.mission.status() != before)
    }

    /// `ServerCompleteMission(Mission, MissionDirector)`. True when the mission became Complete through it.
    pub fn turn_in(&self, vm: &mut Vm) -> Result<bool, MissionError> {
        self.inner.state.borrow_mut().turning_in = true;
        let before = self.inner.mission.status();
        let (c, def, director) = (self.inner.o.controller, self.inner.mission.definition(), self.director());
        let ran = self.run(vm, |vm| {
            let r = call_by_name(vm, c, "ServerCompleteMission", vec![Value::Object(Some(def)), Value::Object(director)]);
            self.after_status_write(vm, before, r.map(|_| ()))
        });
        self.inner.state.borrow_mut().turning_in = false;
        ran?;
        Ok(self.inner.mission.status() == tracker::Status::Complete)
    }

    /// The accept's and the turn-in's write boundary (review r1 of #480, item 2), Off only: a `NotYet` that leaves the
    /// controller's script after the mission's status changed from `before` came after a known write, so it is marked
    /// "stopped after partial writes" (once; kind and record kept) and the run stops on it. Any other result, and every
    /// result under Reference, is unchanged.
    fn after_status_write(&self, vm: &Vm, before: tracker::Status, r: Result<(), MissionError>) -> Result<(), MissionError> {
        if self.inner.mission.status() != before { mark_after_write(vm, r) } else { r }
    }

    /// After `MissionSystem::load_state`: the controller's own record follows the restored status, as the level-load
    /// replay would leave it.
    pub fn sync_restored(&self, vm: &mut Vm) -> Result<(), MissionError> {
        let Some((index, mut playthrough)) = self.playthrough_record(vm)? else {
            return Ok(());
        };
        let mut list = Vec::new();
        if self.inner.mission.status() != tracker::Status::NotStarted {
            let ty = vm
                .space
                .classes
                .struct_by_path("WillowGame.IMission.MissionStatusPlayerData")
                .ok_or_else(|| data("struct not found: WillowGame.IMission.MissionStatusPlayerData".to_string()))?;
            let record = vm
                .space
                .classes
                .struct_defaults(ty)
                .map_err(|e| BehaviorError::Vm(VmError::from(ow_object::heap::HeapError::Layout(e))))?;
            let record = with_field(&vm.space, &record, "MissionDef", Value::Object(Some(self.inner.mission.definition())))
                .and_then(|r| with_field(&vm.space, &r, "Status", Value::Byte(self.inner.mission.status_number())))
                .ok_or_else(|| data("mission script bridge: MissionStatusPlayerData lacks MissionDef or Status".to_string()))?;
            list.push(record);
        }
        playthrough = with_field(&vm.space, &playthrough, "MissionList", Value::array(list))
            .ok_or_else(|| data("mission script bridge: MissionPlaythroughData has no MissionList".to_string()))?;
        let all = get(&vm.space, self.inner.o.controller, "MissionPlaythroughs")?;
        let mut items = all.elements().map(<[Value]>::to_vec).unwrap_or_default();
        if let Some(slot) = items.get_mut(index) {
            *slot = playthrough;
        }
        set(&mut vm.space, self.inner.o.controller, "MissionPlaythroughs", Value::array(items))
    }

    fn current_playthrough(&self, vm: &Vm) -> Result<i32, MissionError> {
        Ok(prop(&vm.space, self.inner.o.replication, "CurrentPlaythrough")?.map_or(0, |v| integer32(&v)))
    }

    /// The current playthrough's `MissionPlaythroughData` and its index, `None` when the index is out of range.
    fn playthrough_record(&self, vm: &Vm) -> Result<Option<(usize, Value)>, MissionError> {
        let Some(all) = prop(&vm.space, self.inner.o.controller, "MissionPlaythroughs")? else {
            return Ok(None);
        };
        let index = self.current_playthrough(vm)?;
        let Ok(i) = usize::try_from(index) else {
            return Ok(None);
        };
        Ok(all.elements().and_then(|e| e.get(i)).map(|v| (i, v.clone())))
    }

    /// The current playthrough's `MissionList` records.
    fn mission_list(&self, vm: &Vm) -> Result<Vec<Value>, MissionError> {
        let Some((_, record)) = self.playthrough_record(vm)? else {
            return Ok(Vec::new());
        };
        Ok(field(&vm.space, &record, "MissionList")
            .and_then(|l| l.elements())
            .map(<[Value]>::to_vec)
            .unwrap_or_default())
    }

    /// The controller's record of the mission (`MissionPlaythroughs[current].MissionList[..].Status`), -1 when it has
    /// none.
    pub fn controller_status(&self, vm: &Vm) -> Result<i32, MissionError> {
        for record in self.mission_list(vm)? {
            let def = field(&vm.space, &record, "MissionDef");
            let status = field(&vm.space, &record, "Status");
            if let (Some(Value::Object(Some(d))), Some(s)) = (def, status)
                && *d == self.inner.mission.definition()
            {
                return Ok(integer32(s));
            }
        }
        Ok(-1)
    }

    pub fn controller_needs_rewards(&self, vm: &Vm) -> Result<bool, MissionError> {
        for record in self.mission_list(vm)? {
            let def = field(&vm.space, &record, "MissionDef");
            let needs = field(&vm.space, &record, "bNeedsRewards");
            if let (Some(Value::Object(Some(d))), Some(n)) = (def, needs)
                && *d == self.inner.mission.definition()
            {
                return Ok(n.truth(&vm.space.names));
            }
        }
        Ok(false)
    }

    // ---- inputs the host owns ----------------------------------------------------------------------------------

    /// The region's game stage (what `WillowRegionDefinition.GetRegionGameStage` answers now); the Active status locks
    /// it into the mission.
    pub fn set_region_game_stage(&self, stage: i32) {
        self.inner.state.borrow_mut().region_stage = stage;
    }

    /// The player's experience level and pool value, read before the pool is updated.
    pub fn set_player_experience(&self, vm: &mut Vm, level: i32, experience: i64) -> Result<(), MissionError> {
        let next = level
            .checked_add(1)
            .ok_or_else(|| data(format!("mission script bridge: level {level} has no next level")))?;
        let required = self.required(vm, next)?;
        let pri = self.inner.o.pri;
        set(&mut vm.space, pri, "ExpLevel", Value::Int(level))?;
        set(&mut vm.space, pri, "ExpPointsNextLevelAt", Value::Int(script_int(required)?))?;
        // The C++ float(int64_t): rounds to the nearest float, as `as` does for an integer.
        let pool_val = experience as f32;
        if vm.parity == ParityMode::Off
            && ow_combat::xp::is_progression_registered(vm)
            && let Some(pool) = ow_combat::xp::resolve_exp_pool_off(vm, self.inner.o.controller)?
        {
            set(&mut vm.space, pool, "CurrentValue", Value::Float(pool_val))?;
        }
        self.inner.state.borrow_mut().pool = pool_val;
        Ok(())
    }

    /// The player's current health (the swap 7b pool): not built here (module documentation).
    pub fn set_player_health(&self, current: f32) -> Result<(), MissionError> {
        let _ = current;
        Err(NotYet::not_ported(
            "the level-up's health pool of the mission bridge (the C++ hand-built pool; CreatePool is the record's way)",
            RECORD,
        )
        .into())
    }

    /// `ApplyExpPointsToExpLevel(false)`, run from the pool's per-frame update: while the pool has reached the next
    /// level's requirement and the level is below the cap, the script `ExpLevelUp(bCheated = false)` runs.
    /// In Off when `ow_combat::xp` owns progression and `WPC.ExpPool` resolves to a resident `ExperienceResourcePool`,
    /// delegates directly to `ow_combat::xp::apply_exp_points_to_exp_level_off` (single experience state; decision
    /// 2026-12-04-30, review r1 of #852 MED-2).
    pub fn update_experience_pool(&self, vm: &mut Vm) -> Result<(), MissionError> {
        if vm.parity == ParityMode::Off && ow_combat::xp::is_progression_registered(vm) {
            let Some(pool) = ow_combat::xp::resolve_exp_pool_off(vm, self.inner.o.controller)? else {
                return Ok(());
            };
            let pri = self.inner.o.pri;
            let before = self.player_level(vm)?;
            let points_before = integer32(&get(&vm.space, pri, "GeneralSkillPoints")?);
            ow_combat::xp::apply_exp_points_to_exp_level_off(vm, pool, false)?;
            if let Value::Float(cur) = get(&vm.space, pool, "CurrentValue")? {
                self.inner.state.borrow_mut().pool = cur;
            }
            let after = self.player_level(vm)?;
            if after != before {
                let points = integer32(&get(&vm.space, pri, "GeneralSkillPoints")?);
                let mut s = self.inner.state.borrow_mut();
                s.push_gain(Gain::Level(after));
                s.push_gain(Gain::SkillPoints(points.wrapping_sub(points_before)));
            }
            return Ok(());
        }
        self.run_level_ups(vm, false)
    }

    /// One `ExpLevelUp(bCheated = true)`: the not-natural level-up.
    pub fn cheat_level_up(&self, vm: &mut Vm) -> Result<(), MissionError> {
        self.run_level_ups(vm, true)
    }

    pub fn player_level(&self, vm: &Vm) -> Result<i32, MissionError> {
        Ok(integer32(&get(&vm.space, self.inner.o.pri, "ExpLevel")?))
    }

    pub fn experience_pool(&self) -> f32 {
        self.inner.state.borrow().pool
    }

    pub fn exp_earned(&self) -> Vec<ExpEarn> {
        self.inner.state.borrow().exp_earned.iter().cloned().collect()
    }

    pub fn take_gains(&self) -> Vec<Gain> {
        self.inner.state.borrow_mut().gains.drain(..).collect()
    }

    pub fn errors(&self) -> Vec<String> {
        self.inner.state.borrow().errors.iter().cloned().collect()
    }

    /// The `NotYet` of each script run that stopped on one, in order.
    pub fn not_yet(&self) -> Vec<NotYet> {
        self.inner.state.borrow().not_yet.iter().cloned().collect()
    }

    /// The failure that stopped a script run after a behavior walk had written state, if one did (review r1 of #439,
    /// item 2b). The caller stops its run at that step and does not reuse the VM.
    pub fn partial_stop(&self) -> Option<String> {
        self.inner.state.borrow().partial.as_ref().map(|e| error_text(e))
    }

    /// Natives without an implementation that the script reached, `Class.Name(types) xN`, in key order.
    pub fn stubs(&self) -> Vec<String> {
        self.inner
            .state
            .borrow()
            .stubs
            .iter()
            .map(|(name, n)| format!("{name} x{n}"))
            .collect()
    }

    pub fn notes(&self) -> Vec<String> {
        self.inner.state.borrow().notes.iter().cloned().collect()
    }

    pub fn objective_updates(&self) -> i32 {
        self.inner.state.borrow().objective_updates
    }

    /// Returns a read-only snapshot of this bridge's bounded `ParityMode::Off` telemetry queues (UNVERIFIED).
    pub fn telemetry_snapshot(&self) -> BridgeTelemetrySnapshot {
        let s = self.inner.state.borrow();
        BridgeTelemetrySnapshot {
            bounded: s.bounded_telemetry,
            objective_updates: s.objective_updates,
            observers_count: s.observers.len(),
            observers_dropped: s.observers_dropped,
            exp_earned_len: s.exp_earned.len(),
            exp_earned_dropped: s.exp_earned_dropped,
            gains_len: s.gains.len(),
            gains_dropped: s.gains_dropped,
            errors_len: s.errors.len(),
            errors_dropped: s.errors_dropped,
            not_yet_len: s.not_yet.len(),
            not_yet_dropped: s.not_yet_dropped,
            notes_len: s.notes.len(),
            notes_dropped: s.notes_dropped,
        }
    }

    /// The VM controller (the player, the context source of the evaluator and the owner of the experience pool).
    pub fn player_controller(&self) -> ObjRef {
        self.inner.o.controller
    }

    /// The player's VM pawn (made on first use).
    pub fn player_pawn(&self, vm: &mut Vm) -> Result<ObjRef, MissionError> {
        self.pawn_for(vm, Toucher::Player)
    }

    /// The mission game stage: the one locked when it became Active, else the region's (0 without one).
    pub fn current_game_stage(&self) -> i32 {
        let s = self.inner.state.borrow();
        if s.locked_stage != 0 { s.locked_stage } else { s.region_stage }
    }

    fn pawn_for(&self, vm: &mut Vm, who: Toucher) -> Result<ObjRef, MissionError> {
        let existing = {
            let s = self.inner.state.borrow();
            match who {
                Toucher::Player => s.player_pawn,
                Toucher::Marcus => s.marcus_pawn,
            }
        };
        if let Some(p) = existing {
            return Ok(p);
        }
        // The map route: the controller's possessed pawn, read on every call; none is made.
        if self.inner.adopted && who == Toucher::Player {
            return match get(&vm.space, self.inner.o.controller, "Pawn")? {
                Value::Object(Some(p)) => Ok(p),
                Value::Object(None) => Err(VmError::NotYet(NotYet::not_read(
                    "the local player controller's possessed Pawn on the map world (the game info's RestartPlayer \
                     makes it)",
                    RECORD_MAP_ROUTE,
                ))
                .into()),
                other => Err(data(format!("mission script bridge: Pawn holds {}, not an object", other.kind_name()))),
            };
        }
        let pawn = match who {
            Toucher::Player => {
                let p = if vm.parity != ParityMode::Off {
                    new_object(vm, PLAYER_PAWN_CLASS)?
                } else if let Some(archetype) = player_archetype(vm, self.inner.o.controller)? {
                    spawn_player_pawn(vm, archetype, self.inner.o.controller)?
                } else {
                    actor_with_components(vm, PLAYER_PAWN_CLASS)?
                };
                // The player's pawn is controlled by the player's controller; Marcus has no player controller.
                set(&mut vm.space, p, "Controller", Value::Object(Some(self.inner.o.controller)))?;
                p
            }
            Toucher::Marcus => new_object(vm, "WillowGame.WillowAIPawn")?,
        };
        let mut s = self.inner.state.borrow_mut();
        match who {
            Toucher::Player => s.player_pawn = Some(pawn),
            Toucher::Marcus => s.marcus_pawn = Some(pawn),
        }
        Ok(pawn)
    }

    /// An export of the mission's package by stock path, loaded once and cached in `slot`.
    fn mission_object(&self, vm: &mut Vm, path: &str) -> Result<Option<ObjRef>, MissionError> {
        tracker::find_object(vm, &self.inner.package, path)
    }

    fn globals_definition(&self, vm: &mut Vm) -> Result<Option<ObjRef>, MissionError> {
        if !self.inner.adopted
            && let Some(cached) = self.inner.state.borrow().globals_definition
        {
            return Ok(cached);
        }
        // The map route: the adopted globals' own TheGlobalsDefinition, not a fresh store lookup (review r1 of #556,
        // item 1). Unset, or a handle the store has not loaded, is a typed refusal; nothing is loaded here.
        if self.inner.adopted {
            let found = match get(&vm.space, self.inner.o.globals, "TheGlobalsDefinition")? {
                Value::Object(Some(d)) => d,
                Value::Object(None) => {
                    return Err(VmError::NotYet(NotYet::not_read(GLOBALS_UNSET, RECORD_MAP_ROUTE)).into());
                }
                other => {
                    return Err(data(format!(
                        "mission script bridge: TheGlobalsDefinition holds {}, not an object",
                        other.kind_name()
                    )));
                }
            };
            if vm.defs.is_unloaded(&vm.space, found) || vm.defs.is_failed(&vm.space, found) {
                return Err(VmError::NotYet(NotYet::not_read(GLOBALS_UNLOADED, RECORD_MAP_ROUTE)).into());
            }
            // Read on every call, never cached (review r1 of #571, item 2): the adopted globals may change the field.
            return Ok(Some(found));
        }
        let found = self.mission_object(vm, GLOBALS_PATH)?;
        self.inner.state.borrow_mut().globals_definition = Some(found);
        Ok(found)
    }

    fn player_class(&self, vm: &mut Vm) -> Result<Option<ObjRef>, MissionError> {
        if let Some(cached) = self.inner.state.borrow().player_class {
            return Ok(cached);
        }
        let found = self.mission_object(vm, PLAYER_CLASS_PATH)?;
        self.inner.state.borrow_mut().player_class = Some(found);
        Ok(found)
    }

    /// `GlobalsDefinition.PlayerInteractionDistance` (NATIVE_USE_INTERACTION.md, UNVERIFIED): 0 when the data has no
    /// globals definition or the property is absent.
    pub fn player_interaction_distance(&self, vm: &mut Vm) -> Result<f32, MissionError> {
        let Some(g) = self.globals_definition(vm)? else {
            return Ok(0.0);
        };
        Ok(match prop(&vm.space, g, "PlayerInteractionDistance")? {
            Some(Value::Float(f)) => f,
            // The C++ static_cast<float>(number()): an integer value converted to the nearest float.
            Some(other) => integer(&other) as f32,
            None => 0.0,
        })
    }

    // ---- experience ----------------------------------------------------------------------------------------------

    fn curve(&self, vm: &mut Vm) -> Result<ObjRef, MissionError> {
        if let Some(c) = self.inner.state.borrow().curve {
            return Ok(c);
        }
        let c = self.mission_object(vm, CURVE_PATH)?.ok_or_else(|| {
            data("mission script bridge: the experience curve definition is not in the mission package".to_string())
        })?;
        self.inner.state.borrow_mut().curve = Some(c);
        Ok(c)
    }

    /// `R(level)` of the installed curve (`ow_balance::curve`, verified live for levels 1..59).
    ///
    /// In `ParityMode::Off` (`NATIVE_GAMEPLAY_BALANCE_SKILLS_AND_VM_GAPS.md` §2.2, UNVERIFIED in game), evaluates
    /// `GlobalsDefinition.ExpPointsRequiredForLevel` against `WorldInfo` when `GlobalsDefinition` declares that
    /// property (falling back to the fixed `CURVE_PATH` definition when a minimal synthetic fixture omits it) and
    /// reuses the warm level-1 baseline cache across calls. `ParityMode::Reference` keeps the pre-gaps fixed-curve
    /// path unchanged.
    fn required(&self, vm: &mut Vm, level: i32) -> Result<i64, MissionError> {
        let sys = vm.attrs.clone();
        if vm.parity != ParityMode::Off {
            let curve = self.curve(vm)?;
            return experience_required(&sys, &mut EvalCx::new(vm), curve, ExpLevel::new(level)).map_err(balance);
        }
        let world_info = Some(self.inner.o.world_info);
        let globals_with_curve = match self.globals_definition(vm)? {
            Some(g) if prop(&vm.space, g, "ExpPointsRequiredForLevel")?.is_some() => Some(g),
            _ => None,
        };
        let mut cache = std::mem::take(&mut self.inner.state.borrow_mut().exp_curve_cache);
        let result = if let Some(g) = globals_with_curve {
            experience_required_for_globals_cached(&sys, &mut EvalCx::new(vm), g, world_info, ExpLevel::new(level), &mut cache)
        } else {
            let curve = self.curve(vm)?;
            let data = ow_attr::api::InitData {
                initialization_definition: Some(curve),
                ..ow_attr::api::InitData::constant(0.0)
            };
            experience_required_from_init_cached(&sys, &mut EvalCx::new(vm), &data, None, world_info, ExpLevel::new(level), &mut cache)
        };
        self.inner.state.borrow_mut().exp_curve_cache = cache;
        result.map_err(balance)
    }

    /// `ExpEarn` (bridge note): `Exp x the type's scale x ExpAllPointsScale` added to the pool, never below 0, never
    /// above the experience the maximum level needs, and only when it raises the pool. The scales are attributes of
    /// the pool whose base values were not decoded: taken as 1 (UNVERIFIED). It does not level up (the pool update
    /// does). The call is also recorded.
    fn exp_earn(&self, vm: &mut Vm, amount: i32, source: i32, exp_type: i32) -> Result<(), MissionError> {
        self.inner.state.borrow_mut().push_exp_earned(ExpEarn {
            amount,
            source,
            exp_type,
        });
        // int64 -> float, the nearest float, as the C++ float(int64_t).
        let cap = self.required(vm, MAX_LEVEL)? as f32;
        if vm.parity == ParityMode::Off && (!cap.is_finite() || cap <= 0.0) {
            return Ok(());
        }
        let mut s = self.inner.state.borrow_mut();
        if vm.parity == ParityMode::Off && !s.pool.is_finite() {
            s.pool = 0.0;
        }
        if s.pool >= cap {
            return Ok(());
        }
        let scale = 1.0f32;
        // The record's bounds (never below 0, never above the cap), the C++ std::clamp.
        let raw = s.pool + amount as f32 * scale;
        let next = if vm.parity == ParityMode::Off && !raw.is_finite() {
            if raw.is_sign_negative() || raw.is_nan() { s.pool } else { cap }
        } else {
            raw.clamp(0.0, cap)
        };
        if next > s.pool {
            let gained = ow_core::num::trunc_i32(next - s.pool);
            s.push_gain(Gain::Experience(gained));
            s.pool = next;
        }
        Ok(())
    }

    /// `MissionDefinition.GetExperienceReward` (NATIVE_PROGRESSION.md section 2; 395 at stage 8 confirmed once in
    /// game): `ow_balance::xp::mission_xp` at the mission game stage, for the current playthrough and the player's
    /// level, the percentage of `Reward` (or `AlternativeReward`) evaluated with the controller as the source.
    fn experience_reward(&self, vm: &mut Vm, alternate: bool) -> Result<i32, MissionError> {
        if self.inner.mission.has_optional_objective() {
            if vm.parity == ParityMode::Off && vm.service::<OptionalRewardsFallbackOff>().is_some() {
                record_off_fallback::<OptionalRewardsTelemetryLog>(
                    vm,
                    "harness input: GetExperienceReward (Off fallback; UNVERIFIED)",
                    format!("mission={} optional objectives omitted", self.inner.mission.path()),
                    |l| &mut l.0,
                );
            } else {
                Self::not_implemented(
                    vm,
                    "MissionDefinition.GetExperienceReward: optional objective experience",
                    NotYet::not_ported(
                        "GetExperienceReward of a mission with optional objectives (the completed optional objectives' \
                         OptionalExperienceRewardPercentage terms)",
                        RECORD,
                    ),
                )?;
            }
        }
        let reward = self.reward_data(vm, alternate)?;
        let pct = field(&vm.space, &reward, "ExperienceRewardPercentage")
            .ok_or_else(|| data("mission script bridge: the reward has no ExperienceRewardPercentage".to_string()))?;
        let pct = init_data(&vm.space, pct).map_err(|e| BehaviorError::Vm(VmError::from(e)))?;
        let playthrough = Playthrough::from_index(self.current_playthrough(vm)?).map_err(balance)?;
        let level = self.player_level(vm)?;
        let curve = self.curve(vm)?;
        let x = MissionXp::new(
            GameStage(self.current_game_stage()),
            pct,
            Some(self.inner.o.controller),
            playthrough,
            ExpLevel::new(level),
        );
        let sys = vm.attrs.clone();
        mission_xp(&sys, &mut EvalCx::new(vm), curve, &x).map_err(balance)
    }

    /// `Reward` or `AlternativeReward` of the mission (a `MissionRewardData` struct).
    fn reward_data(&self, vm: &Vm, alternate: bool) -> Result<Value, MissionError> {
        let name = if alternate { "AlternativeReward" } else { "Reward" };
        match prop(&vm.space, self.inner.mission.definition(), name)? {
            Some(v) if v.as_struct().is_some() => Ok(v),
            _ => Err(data("mission script bridge: the mission has no reward data".to_string())),
        }
    }

    /// One evaluation with no context source (the C++ empty `AttributeContext`).
    fn evaluate(&self, vm: &mut Vm, v: &Value) -> Result<f32, MissionError> {
        let d = init_data(&vm.space, v).map_err(|e| BehaviorError::Vm(VmError::from(e)))?;
        let sys = vm.attrs.clone();
        sys.evaluate_init(&d, None, None, &mut EvalCx::new(vm))
            .map_err(|e| BehaviorError::Vm(VmError::from(e)))
    }

    /// The level-up loop (`cheated`: one `ExpLevelUp(true)` whatever the pool holds). The controller's `Pawn` and
    /// `PlayerClass` are given for the level-up only (OnExpLevelChange's pawn branch needs both), so the other scripts
    /// see the controller as before.
    fn run_level_ups(&self, vm: &mut Vm, cheated: bool) -> Result<(), MissionError> {
        let (c, pri) = (self.inner.o.controller, self.inner.o.pri);
        let before = self.player_level(vm)?;
        let points_before = integer32(&get(&vm.space, pri, "GeneralSkillPoints")?);
        let saved_pawn = prop(&vm.space, c, "Pawn")?;
        let saved_class = prop(&vm.space, c, "PlayerClass")?;
        let class = if saved_class.is_some() { self.player_class(vm)? } else { None };
        if saved_pawn.is_some() {
            let pawn = self.pawn_for(vm, Toucher::Player)?;
            set(&mut vm.space, c, "Pawn", Value::Object(Some(pawn)))?;
        }
        if let (true, Some(cls)) = (saved_class.is_some(), class) {
            set(&mut vm.space, c, "PlayerClass", Value::Object(Some(cls)))?;
        }
        self.inner.state.borrow_mut().in_level_up = true;
        for _ in 0..LEVEL_UP_GUARD {
            let next = number(&get(&vm.space, pri, "ExpPointsNextLevelAt")?);
            let level = self.player_level(vm)?;
            let pool = f64::from(self.inner.state.borrow().pool);
            // The C++ condition as written: its negation is not `next <= 0.0 || ..` for a NaN requirement.
            #[allow(clippy::nonminimal_bool)]
            let stop = !cheated && !(next > 0.0 && pool >= next && MAX_LEVEL > level);
            if stop {
                break;
            }
            self.run(vm, |vm| call_by_name(vm, c, "ExpLevelUp", vec![Value::Bool(cheated)]).map(|_| ()))?;
            if self.player_level(vm)? == level {
                self.inner
                    .state
                    .borrow_mut()
                    .push_note("ExpLevelUp did not raise ExpLevel".to_string());
                break;
            }
            if cheated {
                break;
            }
        }
        self.inner.state.borrow_mut().in_level_up = false;
        if let Some(v) = saved_pawn {
            set(&mut vm.space, c, "Pawn", v)?;
        }
        if let Some(v) = saved_class {
            set(&mut vm.space, c, "PlayerClass", v)?;
        }
        let after = self.player_level(vm)?;
        if after == before {
            return Ok(());
        }
        let points = integer32(&get(&vm.space, pri, "GeneralSkillPoints")?);
        let mut s = self.inner.state.borrow_mut();
        s.push_gain(Gain::Level(after));
        s.push_gain(Gain::SkillPoints(points.wrapping_sub(points_before)));
        Ok(())
    }
}

/// A 64-bit count as a script int; one that does not fit is refused (the C++ `makeInt` would wrap it).
fn script_int(v: i64) -> Result<i32, MissionError> {
    i32::try_from(v).map_err(|_| data(format!("mission script bridge: {v} does not fit a script int")))
}

// ---------------------------------------------------------------------------------------------------------------
// The natives
// ---------------------------------------------------------------------------------------------------------------

impl MissionScript {
    fn on(&self, c: &NativeCall<'_>, o: ObjRef) -> bool {
        c.this == Some(o)
    }

    // ActivateMission / CompleteMission (bridge note): thin front ends of the status routine. The native refuses
    // silently (no record, wrong status, dependencies not met) and ignores the role in Reference; in Off, propagates
    // optional `ActivatingPlayer` (arg 1) and tracker authority into `SetActiveMission`'s pending kickoff record.
    fn n_activate(&self, c: &mut NativeCall<'_>) -> Result<Value, MissionError> {
        if !self.on(c, self.inner.o.tracker) {
            return outside_binding(c);
        }
        if self.is_mission(c.vm, &c.arg(0)?.clone())? {
            let completed = self.completed();
            if c.vm.parity == ParityMode::Off {
                const WHAT: &str = "MissionTracker.ActivateMission";
                let activating_player = if c.has(1) {
                    match c.arg(1)? {
                        Value::Object(o) | Value::Interface(o) => *o,
                        Value::None => None,
                        other => {
                            return Err(kill_credit::script_err(
                                WHAT,
                                format!("ActivatingPlayer holds {}, expected Object or None", other.kind_name()),
                            )
                            .into());
                        }
                    }
                } else {
                    None
                };
                kill_credit::resident(c.vm, self.inner.o.tracker, WHAT, RECORD_KILL_CREDIT)?;
                let is_authority =
                    kill_credit::scalar_byte(c.vm, self.inner.o.tracker, "Role", WHAT)? == self.inner.o.authority;
                let vm_tracked =
                    kill_credit::optional_scalar_object(c.vm, self.inner.o.tracker, "ActiveMission", WHAT)?.is_some();
                let has_tracked_mission = vm_tracked || self.inner.mission.has_tracked_mission();
                let guards = tracker::ActiveMissionGuards {
                    is_authority,
                    has_tracked_mission,
                    player_level_early_exit: None,
                };
                self.inner
                    .mission
                    .accept_with_player(c.vm, &completed, activating_player, guards)?;
            } else {
                self.inner.mission.accept(c.vm, &completed)?;
            }
        }
        Ok(Value::None)
    }

    fn n_complete(&self, c: &mut NativeCall<'_>) -> Result<Value, MissionError> {
        if !self.on(c, self.inner.o.tracker) {
            return outside_binding(c);
        }
        if self.is_mission(c.vm, &c.arg(0)?.clone())? {
            self.inner.mission.turn_in_mission(c.vm)?;
        }
        Ok(Value::None)
    }

    // PlayTurnIn with a mission fires "Default" with link id 14 and does nothing else.
    fn n_play_turn_in(&self, c: &mut NativeCall<'_>) -> Result<Value, MissionError> {
        if !self.on(c, self.inner.o.tracker) {
            return outside_binding(c);
        }
        if self.is_mission(c.vm, &c.arg(0)?.clone())? {
            self.inner.mission.play_turn_in(c.vm)?;
        }
        Ok(Value::None)
    }

    fn n_status(&self, c: &mut NativeCall<'_>) -> Result<Value, MissionError> {
        if !self.on(c, self.inner.o.tracker) {
            return outside_binding(c);
        }
        // No record: NotStarted.
        let mine = self.is_mission(c.vm, &c.arg(0)?.clone())?;
        Ok(Value::Byte(if mine { self.inner.mission.status_number() } else { 0 }))
    }

    /// Playthrough-adjusted max-level cap for `MissionDefinition.GetItemRewardsForPlayer`
    /// (`NATIVE_MISSION_KILL_CREDIT_AND_SECOND_WIND.md` section 2.5, UNVERIFIED): returns 50 on playthroughs 0 and 1;
    /// on playthrough 2 (UVHM), reads `BalanceState` if present (else 50).
    pub fn item_reward_max_level_cap(&self, vm: &Vm) -> Result<i32, MissionError> {
        let playthrough = if vm.parity == ParityMode::Off {
            const WHAT: &str = "MissionDefinition.GetItemRewardsForPlayer";
            kill_credit::resident(vm, self.inner.o.replication, WHAT, RECORD_KILL_CREDIT)?;
            match kill_credit::optional_scalar_prop(vm, self.inner.o.replication, "CurrentPlaythrough", WHAT)? {
                Some((Value::Int(i), ow_object::layout::PropKind::Int)) => i,
                Some((Value::Byte(b), ow_object::layout::PropKind::Byte { .. })) => i32::from(b),
                Some(_) => {
                    return Err(kill_credit::script_err(
                        WHAT,
                        "CurrentPlaythrough is not a scalar Int or Byte",
                    )
                    .into());
                }
                None => 0,
            }
        } else {
            self.current_playthrough(vm)?
        };
        if playthrough != i32::from(Playthrough::UVHM.index()) {
            return Ok(ow_balance::cap::BASE_LEVEL_CAP);
        }
        let (upgrades, op) = match vm.service::<BalanceState>() {
            Some(state) => {
                let guard = state
                    .try_borrow()
                    .map_err(|_| BehaviorError::Vm(VmError::ServiceBorrowed("BalanceState")))?;
                (guard.snapshot.level_cap_packs, guard.snapshot.op)
            }
            None => (LevelCapUpgrades::NONE, OpLevel::NONE),
        };
        Ok(item_reward_max_level_cap_for(playthrough, upgrades, op))
    }

    /// Runs `MissionTracker.NotifyPawnDied` on the bridge's tracker in `ParityMode::Off`
    /// (`NATIVE_MISSION_KILL_CREDIT_AND_SECOND_WIND.md` sections 2.2 and 2.3, UNVERIFIED).
    pub fn notify_pawn_died(&self, vm: &mut Vm, event: &KillEvent) -> Result<usize, MissionError> {
        self.inner.mission.notify_pawn_died(vm, self.inner.o.tracker, event)
    }

    /// Binds `WillowGame.MissionTracker.NotifyPawnDied` in `ParityMode::Off` via `ow_combat::death::route_notify_pawn_died`
    /// (single shared binding owner across `ow-combat` and `ow-mission`, zero shadows in either registration order;
    /// `Reference` binds nothing). Skips only confirmed absence and refuses duplicate mission-handler registrations
    /// strictly with `VmError::Registration`. Called automatically by `MissionScript::bind_natives` in `ParityMode::Off`.
    pub fn bind_notify_pawn_died(&self, vm: &mut Vm) -> Result<(), MissionError> {
        if vm.parity != ParityMode::Off {
            return Ok(());
        }
        const PATH: &str = "WillowGame.MissionTracker.NotifyPawnDied";
        ow_combat::death::route_notify_pawn_died(vm, self.native(PATH, MissionScript::n_notify_pawn_died))?;
        Ok(())
    }

    /// Explicitly binds `WillowGame.WillowLeviathanService.RecordItemSpawnedEventForPlayer` in `ParityMode::Off` only
    /// (`Reference` binds nothing; Hub ruling 2 of `2026-12-04-29`, UNVERIFIED). Skips only confirmed absence and
    /// refuses duplicate registrations strictly (zero silent shadows).
    pub fn bind_record_item_spawned_telemetry(&self, vm: &mut Vm) -> Result<(), MissionError> {
        if vm.parity != ParityMode::Off {
            return Ok(());
        }
        const PATH: &str = "WillowGame.WillowLeviathanService.RecordItemSpawnedEventForPlayer";
        bind_declared_strict(vm, PATH, self.native(PATH, MissionScript::n_record_item_spawned_telemetry))
    }

    // The availability queries (bridge note, "Availability queries"; `NATIVE_MISSION_KILL_CREDIT_AND_SECOND_WIND.md`
    // section 2.4.1, UNVERIFIED): a mission without a record (any other mission of the director's table) is NotStarted
    // and is not offered here (the tracker holds one mission). In Off, a Complete mission with `bRepeatable` is
    // accepted after a strict read-only, load-free preflight; Reference keeps the C++ false.
    fn n_can_start(&self, c: &mut NativeCall<'_>) -> Result<Value, MissionError> {
        if !self.on(c, self.inner.o.tracker) {
            return outside_binding(c);
        }
        if c.vm.parity == ParityMode::Off {
            const WHAT: &str = "MissionTracker.CanStartMission";
            kill_credit::resident(c.vm, self.inner.o.tracker, WHAT, RECORD_KILL_CREDIT)?;
            let arg0 = c.arg(0)?.clone();
            if matches!(arg0, Value::Object(None) | Value::None) {
                return Ok(Value::Bool(false));
            }
            if !matches!(arg0, Value::Object(Some(_))) {
                return Err(kill_credit::script_err(
                    WHAT,
                    format!("Mission holds {}, expected Object or None", arg0.kind_name()),
                )
                .into());
            }
            let mine = self.is_mission(c.vm, &arg0)?;
            if !mine {
                return Ok(Value::Bool(false));
            }
            let def = self.inner.mission.definition();
            // Check tracker-side blocking properties if declared on `MissionTracker` (`IsMissionBlocked`,
            // NATIVE_MISSION_SCRIPT_BRIDGE.md / NATIVE_MISSION_KILL_CREDIT_AND_SECOND_WIND.md §2.4.1, UNVERIFIED).
            if let Some(blocker) = kill_credit::optional_scalar_object(c.vm, self.inner.o.tracker, "GlobalBlockerMission", WHAT)?
                && blocker != def
            {
                return Ok(Value::Bool(false));
            }
            if let Some(blocked_list) = kill_credit::optional_scalar_array(c.vm, self.inner.o.tracker, "BlockedMissions", WHAT)? {
                for entry in &blocked_list {
                    let is_this = match entry {
                        Value::Object(Some(o)) => *o == def,
                        Value::Object(None) | Value::None => false,
                        v @ Value::Struct(_) => {
                            let target = field(&c.vm.space, v, "Mission")
                                .or_else(|| field(&c.vm.space, v, "MissionDef"))
                                .or_else(|| field(&c.vm.space, v, "BlockedMission"));
                            matches!(target, Some(Value::Object(Some(o))) if *o == def)
                        }
                        other => {
                            return Err(kill_credit::script_err(
                                WHAT,
                                format!("BlockedMissions element holds {}, expected Object or Struct", other.kind_name()),
                            )
                            .into());
                        }
                    };
                    if is_this {
                        return Ok(Value::Bool(false));
                    }
                }
            }
            return Ok(Value::Bool(self.inner.mission.can_start(&self.completed(), c.vm)?));
        }
        let mine = self.is_mission(c.vm, &c.arg(0)?.clone())?;
        let start = mine && self.inner.mission.can_start(&self.completed(), c.vm)?;
        Ok(Value::Bool(start))
    }

    fn n_can_end(&self, c: &mut NativeCall<'_>) -> Result<Value, MissionError> {
        if !self.on(c, self.inner.o.tracker) {
            return outside_binding(c);
        }
        let mine = self.is_mission(c.vm, &c.arg(0)?.clone())?;
        Ok(Value::Bool(mine && self.inner.mission.can_end()))
    }

    fn n_branch(&self, c: &mut NativeCall<'_>) -> Result<Value, MissionError> {
        if !self.on(c, self.inner.o.tracker) {
            return outside_binding(c);
        }
        let mine = self.is_mission(c.vm, &c.arg(0)?.clone())?;
        Ok(Value::Byte(if mine { self.inner.mission.completed_branch() } else { 0 }))
    }

    // The controller's own list lookup (NATIVE_CONTROLLER_HELPERS.md): the index of the first record of the current
    // playthrough's list whose MissionDef is that object; -1 when the playthrough index is out of range or none is.
    fn n_mission_index(&self, c: &mut NativeCall<'_>) -> Result<Value, MissionError> {
        if !self.on(c, self.inner.o.controller) {
            return outside_binding(c);
        }
        let wanted = arg_object(c, 0)?;
        for (i, record) in self.mission_list(c.vm)?.iter().enumerate() {
            if let Some(Value::Object(d)) = field(&c.vm.space, record, "MissionDef")
                && *d == wanted
            {
                return Ok(Value::Int(script_int(i as i64)?));
            }
        }
        Ok(Value::Int(-1))
    }

    // GetCurrentPlaythrough. Off (lane IMPL-PLAYTHROUGH-VIRTUAL, NATIVE_PLAYTHROUGH_QUERY.md section 4): the world rule,
    // `ow_world::world::mission_numbers::current_playthrough`, on any controller (it reads the world's WorldInfo.GRI,
    // not the bridge's own object, and nothing of the controller but its exact class). Reference: unchanged, the
    // bridge's replication object (0 when absent), on the bridge's controller only.
    fn n_playthrough(&self, c: &mut NativeCall<'_>) -> Result<Value, MissionError> {
        if c.vm.parity == ParityMode::Off {
            let me = c.this.ok_or_else(|| data("GetCurrentPlaythrough called with no controller".to_string()))?;
            return Ok(Value::Int(ow_world::world::mission_numbers::current_playthrough(c.vm, me)?));
        }
        if !self.on(c, self.inner.o.controller) {
            return outside_binding(c);
        }
        Ok(Value::Int(self.current_playthrough(c.vm)?))
    }

    // IsPrimaryPlayer: true for the sole local controller of a standalone game.
    fn n_primary(&self, c: &mut NativeCall<'_>) -> Result<Value, MissionError> {
        if !self.on(c, self.inner.o.controller) {
            return outside_binding(c);
        }
        Ok(Value::Bool(true))
    }

    // GetHUDMovie: None without a WillowHUD (the VM graph has none, so the script skips its HUD branches).
    fn n_hud_movie(&self, c: &mut NativeCall<'_>) -> Result<Value, MissionError> {
        if !self.on(c, self.inner.o.controller) {
            return outside_binding(c);
        }
        Ok(Value::Object(None))
    }

    // Presentation only (hardware LCD text, UI sound): documented no-ops.
    fn n_controller_noop(&self, c: &mut NativeCall<'_>) -> Result<Value, MissionError> {
        if !self.on(c, self.inner.o.controller) {
            return outside_binding(c);
        }
        Ok(Value::None)
    }

    // IsMenuLevel (no-argument form): the world's bIsMenuLevel bit, false when absent.
    fn n_menu_level(&self, c: &mut NativeCall<'_>) -> Result<Value, MissionError> {
        let menu = prop(&c.vm.space, self.inner.o.world_info, "bIsMenuLevel")?;
        Ok(Value::Bool(menu.is_some_and(|v| v.truth(&c.vm.space.names))))
    }

    fn n_globals(&self, _c: &mut NativeCall<'_>) -> Result<Value, MissionError> {
        Ok(Value::Object(Some(self.inner.o.globals)))
    }

    // GetBehaviorKernel reads the globals' TheBehaviorKernel field (the kernel object itself is not modelled: None).
    fn n_kernel(&self, c: &mut NativeCall<'_>) -> Result<Value, MissionError> {
        Ok(prop(&c.vm.space, self.inner.o.globals, "TheBehaviorKernel")?.unwrap_or(Value::Object(None)))
    }

    fn n_globals_definition(&self, c: &mut NativeCall<'_>) -> Result<Value, MissionError> {
        Ok(Value::Object(self.globals_definition(c.vm)?))
    }

    // IsDataValid reports the tracker's bDataValidated flag; ValidateData, the only writer, sets it.
    fn n_data_valid(&self, c: &mut NativeCall<'_>) -> Result<Value, MissionError> {
        if !self.on(c, self.inner.o.tracker) {
            return outside_binding(c);
        }
        let v = get(&c.vm.space, self.inner.o.tracker, "bDataValidated")?;
        Ok(Value::Bool(v.truth(&c.vm.space.names)))
    }

    fn n_validate(&self, c: &mut NativeCall<'_>) -> Result<Value, MissionError> {
        if !self.on(c, self.inner.o.tracker) {
            return outside_binding(c);
        }
        set(&mut c.vm.space, self.inner.o.tracker, "bDataValidated", Value::Bool(true))?;
        Ok(Value::None)
    }

    fn n_exp_earn(&self, c: &mut NativeCall<'_>) -> Result<Value, MissionError> {
        if !self.on(c, self.inner.o.controller) {
            return outside_binding(c);
        }
        let amount = arg_int(c, 0)?;
        let source = arg_int(c, 1)?;
        let exp_type = if c.has(2) { arg_int(c, 2)? } else { -1 };
        self.exp_earn(c.vm, amount, source, exp_type)?;
        Ok(Value::None)
    }

    fn n_max_level(&self, c: &mut NativeCall<'_>) -> Result<Value, MissionError> {
        if !self.on(c, self.inner.o.controller) {
            return outside_binding(c);
        }
        Ok(Value::Int(MAX_LEVEL))
    }

    fn n_required(&self, c: &mut NativeCall<'_>) -> Result<Value, MissionError> {
        if !self.on(c, self.inner.o.controller) {
            return outside_binding(c);
        }
        let level = arg_int(c, 0)?;
        Ok(Value::Int(script_int(self.required(c.vm, level)?)?))
    }

    fn this_is_mission(&self, c: &NativeCall<'_>) -> Result<bool, MissionError> {
        self.is_mission(c.vm, &Value::Object(c.this))
    }

    fn n_xp_reward(&self, c: &mut NativeCall<'_>) -> Result<Value, MissionError> {
        if !self.this_is_mission(c)? {
            return outside_binding(c);
        }
        let alternate = arg_truth(c, 1)?;
        Ok(Value::Int(self.experience_reward(c.vm, alternate)?))
    }

    fn n_game_stage(&self, c: &mut NativeCall<'_>) -> Result<Value, MissionError> {
        if !self.this_is_mission(c)? {
            return outside_binding(c);
        }
        Ok(Value::Int(self.current_game_stage()))
    }

    fn n_currency_type(&self, c: &mut NativeCall<'_>) -> Result<Value, MissionError> {
        if !self.this_is_mission(c)? {
            return outside_binding(c);
        }
        let reward = self.reward_data(c.vm, arg_truth(c, 0)?)?;
        let t = field(&c.vm.space, &reward, "CurrencyRewardType").map_or(0, integer);
        Ok(Value::Byte(u8::try_from(t).unwrap_or(0)))
    }

    // Credits: GlobalsDefinition.MissionCreditRewardFormula x CreditRewardMultiplier, truncated. The formula's attribute
    // values were not decoded in the note, so only a multiplier of exactly 0 (the Fire mission) is answered; any other
    // is logged as not implemented, as are optional objectives' currency rewards. Other currencies:
    // OtherCurrencyReward, truncated.
    fn n_currency(&self, c: &mut NativeCall<'_>) -> Result<Value, MissionError> {
        if !self.this_is_mission(c)? {
            return outside_binding(c);
        }
        let alt = arg_truth(c, 1)?;
        let reward = if c.vm.parity == ParityMode::Off {
            const WHAT: &str = "MissionDefinition.GetCurrencyReward";
            let def = self.inner.mission.definition();
            kill_credit::resident(c.vm, def, WHAT, RECORD_KILL_CREDIT)?;
            let name = if alt { "AlternativeReward" } else { "Reward" };
            kill_credit::scalar_struct(c.vm, def, name, WHAT)?
        } else {
            self.reward_data(c.vm, alt)?
        };
        let currency = field(&c.vm.space, &reward, "CurrencyRewardType").map_or(0, integer);
        if self.inner.mission.has_optional_objective() {
            if c.vm.parity == ParityMode::Off && c.vm.service::<OptionalRewardsFallbackOff>().is_some() {
                record_off_fallback::<OptionalRewardsTelemetryLog>(
                    c.vm,
                    "harness input: GetCurrencyReward (Off fallback; UNVERIFIED)",
                    format!("mission={} optional objectives omitted", self.inner.mission.path()),
                    |l| &mut l.0,
                );
            } else {
                Self::not_implemented(
                    c.vm,
                    "MissionDefinition.GetCurrencyReward: optional objective currency rewards",
                    NotYet::not_ported("GetCurrencyReward: the optional objectives' currency rewards", RECORD),
                )?;
            }
        }
        let need = |name: &str| {
            field(&c.vm.space, &reward, name)
                .cloned()
                .ok_or_else(|| data(format!("mission script bridge: the reward has no {name}")))
        };
        let before = ow_world::pools::Counters::read(c.vm);
        let before_code_loads = c.vm.class_code_loads();
        let mark_partial = |vm: &Vm, e: MissionError| -> MissionError {
            if vm.parity != ParityMode::Off {
                return e;
            }
            let moved = before.moved(vm) || vm.class_code_loads() != before_code_loads;
            if !moved {
                return e;
            }
            match e {
                BehaviorError::Vm(v) => BehaviorError::Vm(ow_world::pools::after_partial_writes(v)),
                other => other,
            }
        };
        if currency != 0 {
            let other = need("OtherCurrencyReward")?;
            let x = self.evaluate(c.vm, &other).map_err(|e| mark_partial(c.vm, e))?;
            if c.vm.parity == ParityMode::Off {
                kill_credit::check_finite_f32(x, "MissionDefinition.GetCurrencyReward")
                    .map_err(|e| mark_partial(c.vm, e.into()))?;
                let trunc = f64::from(x).trunc();
                if !(f64::from(i32::MIN)..=f64::from(i32::MAX)).contains(&trunc) {
                    return Err(mark_partial(
                        c.vm,
                        kill_credit::script_err(
                            "MissionDefinition.GetCurrencyReward",
                            format!("currency reward {x} is outside i32 range"),
                        )
                        .into(),
                    ));
                }
                return Ok(Value::Int(trunc as i32));
            }
            // The C++ int64_t(std::trunc(x)) made an int.
            return Ok(Value::Int(ow_core::num::trunc_i64_wrap_i32(f64::from(x))));
        }
        let multiplier = need("CreditRewardMultiplier")?;
        let mult = self.evaluate(c.vm, &multiplier).map_err(|e| mark_partial(c.vm, e))?;
        if c.vm.parity == ParityMode::Off {
            kill_credit::check_finite_f32(mult, "MissionDefinition.GetCurrencyReward")
                .map_err(|e| mark_partial(c.vm, e.into()))?;
        }
        if mult != 0.0 {
            if c.vm.parity == ParityMode::Off && c.vm.service::<OptionalRewardsFallbackOff>().is_some() {
                record_off_fallback::<OptionalRewardsTelemetryLog>(
                    c.vm,
                    "harness input: GetCurrencyReward (Off fallback; UNVERIFIED)",
                    format!("mission={} credit formula undecoded (mult={mult}); returned 0", self.inner.mission.path()),
                    |l| &mut l.0,
                );
                return Ok(Value::Int(0));
            }
            Self::not_implemented(
                c.vm,
                "MissionDefinition.GetCurrencyReward: credits need MissionCreditRewardFormula attribute values",
                NotYet::not_read(
                    "GetCurrencyReward's credits: GlobalsDefinition.MissionCreditRewardFormula x CreditRewardMultiplier \
                     (the formula's attribute values are not decoded in the record)",
                    RECORD,
                ),
            )
            .map_err(|e| mark_partial(c.vm, e))?;
        }
        Ok(Value::Int(0))
    }

    // `MissionDefinition.ShouldGrantAlternateReward(ObjectivesProgress)`:
    // - Off (`NATIVE_MISSION_KILL_CREDIT_AND_SECOND_WIND.md` sections 2.5 and 4.1(4), UNVERIFIED): strictly read-only
    //   and load-free; walks `InitialObjectiveSet` through `NextSet` to the final set (refusing unloaded sets with
    //   `NotRead` and cyclic `NextSet` chains with `VmError::Script`), validates `ObjectivesProgress` is an array of
    //   ints, and compares `ObjectivesProgress[index]` against `TranslateObjectiveCount(ObjectiveCount)` (returning
    //   `false` on missing `ObjectiveDefs` entry or index past the progress array end).
    // - Reference: unchanged C++ behavior.
    fn n_alternate(&self, c: &mut NativeCall<'_>) -> Result<Value, MissionError> {
        if !self.this_is_mission(c)? {
            return outside_binding(c);
        }
        let def = self.inner.mission.definition();
        if c.vm.parity != ParityMode::Reference {
            const WHAT: &str = "MissionDefinition.ShouldGrantAlternateReward";
            kill_credit::resident(c.vm, def, WHAT, RECORD_KILL_CREDIT)?;
            let progress_vals = match c.arg(0)? {
                Value::Array(items) => {
                    let mut out = Vec::with_capacity(items.len());
                    for item in items.iter() {
                        match item {
                            Value::Int(n) => out.push(*n),
                            other => {
                                return Err(kill_credit::script_err(
                                    WHAT,
                                    format!("ObjectivesProgress element holds {}, expected Int", other.kind_name()),
                                )
                                .into());
                            }
                        }
                    }
                    out
                }
                other => {
                    return Err(kill_credit::script_err(
                        WHAT,
                        format!("ObjectivesProgress holds {}, expected Array of Int", other.kind_name()),
                    )
                    .into());
                }
            };
            let Some(final_set) = kill_credit::final_objective_set_readonly(c.vm, def, WHAT)? else {
                return Ok(Value::Bool(false));
            };
            let defs = kill_credit::scalar_array(c.vm, def, "ObjectiveDefs", WHAT)?;
            for d in &defs {
                if !matches!(d, Value::Object(_)) {
                    return Err(kill_credit::script_err(
                        WHAT,
                        format!("ObjectiveDefs element holds {}, expected Object", d.kind_name()),
                    )
                    .into());
                }
            }
            let members = kill_credit::scalar_array(c.vm, final_set, "ObjectiveDefinitions", WHAT)?;
            // Walk final-set members in order (read-only, load-free): check ObjectiveDefs membership and
            // ObjectivesProgress bounds before dereferencing each member, short-circuiting true per section 2.5 so an
            // unloaded later member never masks an earlier true and an absent member returns false rather than NotRead.
            for member in &members {
                let obj = match member {
                    Value::Object(Some(obj)) => *obj,
                    Value::Object(None) => return Ok(Value::Bool(false)),
                    other => {
                        return Err(kill_credit::script_err(
                            WHAT,
                            format!("ObjectiveDefinitions element holds {}, expected Object", other.kind_name()),
                        )
                        .into());
                    }
                };
                let Some(index) = defs.iter().position(|d| matches!(d, Value::Object(Some(o)) if *o == obj)) else {
                    return Ok(Value::Bool(false));
                };
                let Some(&done) = progress_vals.get(index) else {
                    return Ok(Value::Bool(false));
                };
                kill_credit::resident(c.vm, obj, WHAT, RECORD_KILL_CREDIT)?;
                let count = kill_credit::scalar_int_or_signed_byte(c.vm, obj, "ObjectiveCount", WHAT)?;
                let remember = kill_credit::scalar_bool(c.vm, obj, "bRememberItemsWithinObjective", WHAT)?;
                let required = tracker::translate_objective_count(count, remember);
                if done < required {
                    return Ok(Value::Bool(true));
                }
            }
            return Ok(Value::Bool(false));
        }
        let initial = prop(&c.vm.space, def, "InitialObjectiveSet")?;
        let defs = prop(&c.vm.space, def, "ObjectiveDefs")?;
        let (Some(initial @ Value::Object(Some(_))), Some(defs)) = (initial, defs) else {
            return Ok(Value::Bool(false));
        };
        let mut set_obj = self.load_ref(c.vm, &initial)?;
        for _ in 0..NEXT_SET_GUARD {
            match prop(&c.vm.space, set_obj, "NextSet")? {
                Some(next @ Value::Object(Some(_))) => set_obj = self.load_ref(c.vm, &next)?,
                _ => break,
            }
        }
        let members = prop(&c.vm.space, set_obj, "ObjectiveDefinitions")?;
        let members: Vec<Value> = members
            .as_ref()
            .and_then(|m| m.elements())
            .map(<[Value]>::to_vec)
            .unwrap_or_default();
        let progress: Vec<Value> = c.arg(0)?.elements().map(<[Value]>::to_vec).unwrap_or_default();
        let defs: Vec<Value> = defs.elements().map(<[Value]>::to_vec).unwrap_or_default();
        for member in members {
            let target = match &member {
                Value::Object(o) => *o,
                _ => None,
            };
            let Some(index) = defs.iter().position(|d| matches!(d, Value::Object(o) if *o == target)) else {
                // Not one of the mission's objectives.
                return Ok(Value::Bool(false));
            };
            let Some(done) = progress.get(index) else {
                continue;
            };
            let objective = self.load_ref(c.vm, &member)?;
            let wanted = prop(&c.vm.space, objective, "ObjectiveCount")?.map_or(1, |v| integer(&v));
            let mask = prop(&c.vm.space, objective, "bRememberItemsWithinObjective")?
                .is_some_and(|v| v.truth(&c.vm.space.names));
            let full = if mask {
                let bits = u32::try_from(wanted)
                    .ok()
                    .filter(|&b| b < 63)
                    .ok_or_else(|| data(format!("mission script bridge: an objective count of {wanted} as a bit mask")))?;
                (1i64 << bits) - 1
            } else {
                wanted
            };
            if integer(done) < full {
                return Ok(Value::Bool(true));
            }
        }
        Ok(Value::Bool(false))
    }

    // Reward items (`NATIVE_MISSION_KILL_CREDIT_AND_SECOND_WIND.md` section 2.5, Hub ruling 2 in `2026-12-04-29`,
    // UNVERIFIED): empty case (the Fire mission) validates the playthrough max-level cap (50 on playthroughs 0/1) in
    // Off and returns cleanly; non-empty `RewardItems` / `RewardItemPools` still need balance generation and pool rolls
    // (`LOOT_LAYER`). Reference keeps the C++ stub unchanged.
    fn n_item_rewards(&self, c: &mut NativeCall<'_>) -> Result<Value, MissionError> {
        if !self.this_is_mission(c)? {
            return outside_binding(c);
        }
        if c.vm.parity != ParityMode::Reference {
            const WHAT: &str = "MissionDefinition.GetItemRewardsForPlayer";
            let def = self.inner.mission.definition();
            kill_credit::resident(c.vm, def, WHAT, RECORD_KILL_CREDIT)?;
            match c.arg(0)? {
                Value::Object(_) | Value::None => {}
                other => {
                    return Err(kill_credit::script_err(
                        WHAT,
                        format!("WillowPC holds {}, expected Object or None", other.kind_name()),
                    )
                    .into());
                }
            }
            let alternate = match c.arg(1)? {
                v @ Value::Struct(_) => kill_credit::struct_bool(c.vm, v, "bGrantAltReward", WHAT)?,
                Value::Object(None) | Value::None => false,
                other => {
                    return Err(kill_credit::script_err(
                        WHAT,
                        format!("MissionReward holds {}, expected Struct or None", other.kind_name()),
                    )
                    .into());
                }
            };
            let reward_prop = if alternate { "AlternativeReward" } else { "Reward" };
            let reward = kill_credit::scalar_struct(c.vm, def, reward_prop, WHAT)?;
            let (items, items_kind) = kill_credit::struct_scalar_field(c.vm, &reward, "RewardItems", WHAT)?;
            if !matches!(items_kind, ow_object::layout::PropKind::Array(_)) {
                return Err(kill_credit::script_err(WHAT, "RewardItems is not an Array").into());
            }
            let (pools, pools_kind) = kill_credit::struct_scalar_field(c.vm, &reward, "RewardItemPools", WHAT)?;
            if !matches!(pools_kind, ow_object::layout::PropKind::Array(_)) {
                return Err(kill_credit::script_err(WHAT, "RewardItemPools is not an Array").into());
            }
            let _max_level_cap = self.item_reward_max_level_cap(c.vm)?;
            let has_items = items.elements().is_some_and(|e| !e.is_empty());
            let has_pools = pools.elements().is_some_and(|e| !e.is_empty());
            if has_items || has_pools {
                return Err(NotYet::layer_absent(
                    "GetItemRewardsForPlayer's reward items (balance generation and pool rolls)",
                    LOOT_LAYER,
                    RECORD,
                )
                .into());
            }
            return Ok(Value::None);
        }
        let alternate = field(&c.vm.space, c.arg(1)?, "bGrantAltReward").is_some_and(|v| v.truth(&c.vm.space.names));
        let reward = self.reward_data(c.vm, alternate)?;
        let any = |name: &str| {
            field(&c.vm.space, &reward, name)
                .and_then(|v| v.elements())
                .is_some_and(|e| !e.is_empty())
        };
        if any("RewardItems") || any("RewardItemPools") {
            Self::not_implemented(
                c.vm,
                "MissionDefinition.GetItemRewardsForPlayer: item rewards need balance generation and pool rolls (NATIVE_LOOT.md)",
                NotYet::layer_absent(
                    "GetItemRewardsForPlayer's reward items (balance generation and pool rolls)",
                    LOOT_LAYER,
                    RECORD,
                ),
            )?;
        }
        Ok(Value::None)
    }

    // Off-only `WillowLeviathanService.RecordItemSpawnedEventForPlayer(ForPlayer, Location, Inv, optional
    // SourceResponsible, optional SourceDefinition)` telemetry stand-in (Hub ruling 2 in `2026-12-04-29`, UNVERIFIED):
    // validates argument types and object residency, then logs and no-ops when `ItemSpawnedTelemetryNoOp` is enabled,
    // else refuses `NotPorted`.
    fn n_record_item_spawned_telemetry(&self, c: &mut NativeCall<'_>) -> Result<Value, MissionError> {
        const WHAT: &str = "WillowLeviathanService.RecordItemSpawnedEventForPlayer";
        match c.arg(0)? {
            Value::Object(_) | Value::None => {}
            other => {
                return Err(
                    kill_credit::script_err(WHAT, format!("ForPlayer holds {}, expected Object or None", other.kind_name()))
                        .into(),
                );
            }
        }
        let source = match c.arg(1)? {
            Value::Byte(b) => *b,
            Value::Int(i) => u8::try_from(*i).map_err(|_| {
                kill_credit::script_err(WHAT, format!("Location ({i}) out of byte range"))
            })?,
            other => {
                return Err(
                    kill_credit::script_err(WHAT, format!("Location holds {}, expected Byte", other.kind_name())).into(),
                );
            }
        };
        if c.has(2) {
            match c.arg(2)? {
                Value::Object(_) | Value::None => {}
                other => {
                    return Err(
                        kill_credit::script_err(WHAT, format!("Inv holds {}, expected Object or None", other.kind_name()))
                            .into(),
                    );
                }
            }
        }
        for (idx, param) in [(3usize, "SourceResponsible"), (4usize, "SourceDefinition")] {
            if c.has(idx) {
                match c.arg(idx)? {
                    Value::Name(_) | Value::None => {}
                    other => {
                        return Err(kill_credit::script_err(
                            WHAT,
                            format!("{param} holds {}, expected Name or None", other.kind_name()),
                        )
                        .into());
                    }
                }
            }
        }
        record_item_spawned_telemetry(c.vm, source)?;
        Ok(Value::None)
    }

    // Off-only `MissionTracker.NotifyPawnDied(KilledPawn, InstigatedBy, DamageTypeClass, DamageTypeDefinition,
    // DamageCauser, bKilledByCritical, optional HitInfo)` (`NATIVE_MISSION_KILL_CREDIT_AND_SECOND_WIND.md` sections
    // 2.2, 2.3 and 4.1(5), UNVERIFIED).
    fn n_notify_pawn_died(&self, c: &mut NativeCall<'_>) -> Result<Value, MissionError> {
        const WHAT: &str = "MissionTracker.NotifyPawnDied";
        if !self.on(c, self.inner.o.tracker) {
            return outside_binding(c);
        }
        kill_credit::resident(c.vm, self.inner.o.tracker, WHAT, RECORD_KILL_CREDIT)?;
        let killed_pawn = match c.arg(0)? {
            Value::Object(Some(p)) => *p,
            Value::Object(None) | Value::None => return Ok(Value::None),
            other => {
                return Err(kill_credit::script_err(
                    WHAT,
                    format!("KilledPawn holds {}, expected Object or None", other.kind_name()),
                )
                .into());
            }
        };
        let instigated_by = match c.arg(1)? {
            Value::Object(o) | Value::Interface(o) => *o,
            Value::None => None,
            other => {
                return Err(kill_credit::script_err(
                    WHAT,
                    format!("InstigatedBy holds {}, expected Object or None", other.kind_name()),
                )
                .into());
            }
        };
        let damage_type_class = match c.arg(2)? {
            v @ (Value::Class(_) | Value::Object(None) | Value::None) => v.clone(),
            other => {
                return Err(kill_credit::script_err(
                    WHAT,
                    format!("DamageTypeClass holds {}, expected Class or None", other.kind_name()),
                )
                .into());
            }
        };
        let damage_type_def = match c.arg(3)? {
            Value::Object(o) => *o,
            Value::None => None,
            other => {
                return Err(kill_credit::script_err(
                    WHAT,
                    format!("DamageTypeDefinition holds {}, expected Object or None", other.kind_name()),
                )
                .into());
            }
        };
        let damage_causer = match c.arg(4)? {
            Value::Object(o) | Value::Interface(o) => *o,
            Value::None => None,
            other => {
                return Err(kill_credit::script_err(
                    WHAT,
                    format!("DamageCauser holds {}, expected Object/Interface or None", other.kind_name()),
                )
                .into());
            }
        };
        let killed_by_critical = match c.arg(5)? {
            Value::Bool(b) => *b,
            other => {
                return Err(kill_credit::script_err(
                    WHAT,
                    format!("bKilledByCritical holds {}, expected Bool", other.kind_name()),
                )
                .into());
            }
        };
        let hit_info = if c.has(6) {
            match c.arg(6)? {
                v @ (Value::Struct(_) | Value::None) => Some(v.clone()),
                other => {
                    return Err(kill_credit::script_err(
                        WHAT,
                        format!("HitInfo holds {}, expected Struct or None", other.kind_name()),
                    )
                    .into());
                }
            }
        } else {
            None
        };
        let event = KillEvent {
            killed_pawn,
            instigated_by,
            damage_type_class,
            damage_type_def,
            damage_causer,
            killed_by_critical,
            hit_info,
        };
        self.notify_pawn_died(c.vm, &event)?;
        Ok(Value::None)
    }

    // Objective progress through the tracker (NATIVE_OBJECTIVE_TRIGGERS.md, UNVERIFIED): IsMissionObjectiveActive is
    // "can this objective be updated now", the tracker's Active classification; UpdateObjective only queues.
    fn n_objective_active(&self, c: &mut NativeCall<'_>) -> Result<Value, MissionError> {
        if !self.on(c, self.inner.o.tracker) {
            return outside_binding(c);
        }
        let path = path_of(c.vm, c.arg(0)?)?;
        Ok(Value::Bool(self.inner.mission.objective_state(&path) == "Active"))
    }

    fn n_objective_complete(&self, c: &mut NativeCall<'_>) -> Result<Value, MissionError> {
        if !self.on(c, self.inner.o.tracker) {
            return outside_binding(c);
        }
        let path = path_of(c.vm, c.arg(0)?)?;
        Ok(Value::Bool(self.inner.mission.objective_state(&path) == "Complete"))
    }

    fn n_set_active(&self, c: &mut NativeCall<'_>) -> Result<Value, MissionError> {
        if !self.on(c, self.inner.o.tracker) {
            return outside_binding(c);
        }
        let path = path_of(c.vm, c.arg(0)?)?;
        Ok(Value::Bool(self.inner.mission.set_active(&path)))
    }

    fn n_update_objective(&self, c: &mut NativeCall<'_>) -> Result<Value, MissionError> {
        if !self.on(c, self.inner.o.tracker) {
            return outside_binding(c);
        }
        let path = path_of(c.vm, c.arg(0)?)?;
        if !path.is_empty() {
            let bit = if c.has(1) { arg_int(c, 1)? } else { 0 };
            self.inner.mission.update_objective_by_path(c.vm, &path, bit)?;
        }
        Ok(Value::None)
    }

    // GetObjectivesProgress(Mission, out Progress, bResetIncompleteAllOrNothingObjectives), Off mode only
    // (`NATIVE_MISSION_KILL_CREDIT_AND_SECOND_WIND.md` sections 2.4.3, 2.5 and 4.1(3), UNVERIFIED; Reference keeps
    // the C++ stub unbound). Strictly read-only and load-free before writing the out array (checked via `check_out`):
    // with the reset flag true, walks active objectives, checks `bAllOrNothing`, calls `IsMissionObjectiveComplete`
    // (using `TranslateObjectiveCount` popcount when `bRememberItemsWithinObjective` is set), and zeroes each
    // incomplete active `bAllOrNothing` slot in the output array.
    fn n_objectives_progress(&self, c: &mut NativeCall<'_>) -> Result<Value, MissionError> {
        const WHAT: &str = "MissionTracker.GetObjectivesProgress";
        if !self.on(c, self.inner.o.tracker) {
            return outside_binding(c);
        }
        kill_credit::resident(c.vm, self.inner.o.tracker, WHAT, RECORD_KILL_CREDIT)?;
        let arg0 = c.arg(0)?.clone();
        if matches!(arg0, Value::Object(None) | Value::None) {
            return Ok(Value::None);
        }
        if !matches!(arg0, Value::Object(Some(_))) {
            return Err(kill_credit::script_err(
                WHAT,
                format!("Mission holds {}, expected Object or None", arg0.kind_name()),
            )
            .into());
        }
        if !self.is_mission(c.vm, &arg0)? || !self.inner.mission.has_record() {
            return Ok(Value::None);
        }
        let reset_flag = if c.has(2) {
            match c.arg(2)? {
                Value::Bool(b) => *b,
                other => {
                    return Err(kill_credit::script_err(
                        WHAT,
                        format!("bResetIncompleteAllOrNothingObjectives holds {}, expected Bool", other.kind_name()),
                    )
                    .into());
                }
            }
        } else {
            false
        };
        let def = self.inner.mission.definition();
        kill_credit::resident(c.vm, def, WHAT, RECORD_KILL_CREDIT)?;
        let defs = kill_credit::scalar_array(c.vm, def, "ObjectiveDefs", WHAT)?;
        let mut progress = Vec::with_capacity(defs.len());
        let mut def_paths = Vec::with_capacity(defs.len());
        for d in &defs {
            if !matches!(d, Value::Object(_)) {
                return Err(kill_credit::script_err(
                    WHAT,
                    format!("ObjectiveDefs element holds {}, expected Object", d.kind_name()),
                )
                .into());
            }
            let p = path_of(c.vm, d)?;
            let value = self.inner.mission.stored_progress(&p);
            progress.push(Value::Int(value));
            def_paths.push(p);
        }
        if reset_flag {
            let status = self.inner.mission.status();
            let active_refs = self.inner.mission.active_incomplete_objective_refs();
            // Strict write-free, load-free preflight over every active objective before any output write.
            let mut to_zero: Vec<usize> = Vec::new();
            for (obj_path, obj_ref) in active_refs {
                kill_credit::resident(c.vm, obj_ref, WHAT, RECORD_KILL_CREDIT)?;
                let all_or_nothing = kill_credit::scalar_bool(c.vm, obj_ref, "bAllOrNothing", WHAT)?;
                let remember = kill_credit::scalar_bool(c.vm, obj_ref, "bRememberItemsWithinObjective", WHAT)?;
                let count = kill_credit::scalar_int_or_signed_byte(c.vm, obj_ref, "ObjectiveCount", WHAT)?;
                if all_or_nothing {
                    let raw = self.inner.mission.stored_progress(&obj_path);
                    let translated = tracker::translate_objective_count(raw, remember);
                    let complete = matches!(
                        status,
                        tracker::Status::Active | tracker::Status::ReadyToTurnIn | tracker::Status::Complete
                    ) && translated == count;
                    if !complete
                        && let Some(index) = defs.iter().enumerate().position(|(i, d)| {
                            matches!(d, Value::Object(Some(o)) if *o == obj_ref)
                                || (!obj_path.is_empty() && def_paths[i] == obj_path)
                        })
                    {
                        to_zero.push(index);
                    }
                }
            }
            for index in to_zero {
                if let Some(slot) = progress.get_mut(index) {
                    *slot = Value::Int(0);
                }
            }
        }
        let out = Value::Array(Rc::new(progress));
        c.check_out(1, &out)?;
        c.set_out(1, out)?;
        Ok(Value::None)
    }

    // GetActivePrimaryObjectiveSet(Mission), Off mode only (NATIVE_MISSION_OBJECTIVES.md, UNVERIFIED; the C++ stubs it).
    // The record's ActiveObjectiveSet, SubObjectiveSets not consulted. The bridge holds one record, its own mission's
    // (the note's "in the bridge's terms"): any other mission has no record and answers None, and so does this one
    // while no set is active. The active set is the tracker's path; the object is the mission's `ObjectiveSetDefs`
    // entry of that path (the tracker read its sets from that list).
    fn n_active_primary_set(&self, c: &mut NativeCall<'_>) -> Result<Value, MissionError> {
        if !self.on(c, self.inner.o.tracker) {
            return outside_binding(c);
        }
        if !self.is_mission(c.vm, &c.arg(0)?.clone())? {
            return Ok(Value::Object(None));
        }
        let active = self.inner.mission.active_set();
        if active.is_empty() {
            return Ok(Value::Object(None));
        }
        let defs = prop(&c.vm.space, self.inner.mission.definition(), "ObjectiveSetDefs")?;
        let defs: Vec<Value> = defs.as_ref().and_then(|d| d.elements()).map(<[Value]>::to_vec).unwrap_or_default();
        for d in &defs {
            if path_of(c.vm, d)? == active {
                return Ok(Value::Object(Some(self.load_ref(c.vm, d)?)));
            }
        }
        Err(data(format!("mission script bridge: the active objective set {active} is not in ObjectiveSetDefs")))
    }

    // GetAllMissions(out Missions), Off mode only (NATIVE_MISSION_OBJECTIVES.md): every record's MissionDef, in the
    // list's order, appended to the caller's array. The list is the one built at set-up (`crate::mission_list`; its
    // order is the hub's first-insertion stand-in for the name-table order, UNVERIFIED). A world whose list was not
    // built answers the NotYet it answered before.
    fn n_all_missions(&self, c: &mut NativeCall<'_>) -> Result<Value, MissionError> {
        if !self.on(c, self.inner.o.tracker) {
            return outside_binding(c);
        }
        if let Some(n) = self.inner.state.borrow().list_refusal.clone() {
            return Err(n.into());
        }
        if !self.inner.state.borrow().list_built {
            return Err(NotYet::layer_absent(
                "MissionTracker.GetAllMissions (every record of the tracker's MissionList)",
                "the tracker's full mission list (not built in this world)",
                RECORD_OBJECTIVES,
            )
            .into());
        }
        let mut out = match c.arg(0)? {
            Value::Array(a) => a.as_ref().clone(),
            _ => Vec::new(),
        };
        out.extend(crate::mission_list::missions(c.vm, self.inner.o.tracker)?);
        c.set_out(0, Value::array(out))?;
        Ok(Value::None)
    }

    /// A build request after set-up: `NotYet { NotRead }` (hub ruling 1), since the set-up build ran in every Off
    /// world, whatever its outcome (review r1 of #496). Off only: under Reference there is no list, and the request
    /// does nothing.
    pub fn build_mission_list(&self, vm: &mut Vm) -> Result<(), MissionError> {
        if vm.parity != ParityMode::Off {
            return Ok(());
        }
        let mut ran = self.inner.state.borrow().list_ran;
        if vm.service::<MissionListFallbackOff>().is_some() {
            match crate::mission_list::build_bounded_off(vm, self.inner.o.tracker, &mut ran)? {
                crate::mission_list::BuildOutcome::Built => {}
                crate::mission_list::BuildOutcome::SkippedAlreadyBuilt => {
                    record_off_fallback::<MissionListFallbackTelemetryLog>(
                        vm,
                        "harness input: build_mission_list (Off fallback; UNVERIFIED)",
                        "already built; skipped duplicate build".to_string(),
                        |l| &mut l.0,
                    );
                }
                crate::mission_list::BuildOutcome::BuiltWithTieBreak(count) => {
                    record_off_fallback::<MissionListFallbackTelemetryLog>(
                        vm,
                        "harness input: build_mission_list (Off fallback; UNVERIFIED)",
                        format!("deterministic tie-break applied (ties={count})"),
                        |l| &mut l.0,
                    );
                }
            }
            self.inner.state.borrow_mut().list_ran = ran;
            return Ok(());
        }
        crate::mission_list::build(vm, self.inner.o.tracker, &mut ran)?;
        self.inner.state.borrow_mut().list_ran = ran;
        Ok(())
    }

    // AllExpansionSideMissionsComplete(Controller, Expansion), Off mode only (lane IMPL-ALL-EXPANSION-SIDE-MISSIONS,
    // NATIVE_ALL_EXPANSION_SIDE_MISSIONS_COMPLETE.md section 5; `crate::side_missions`). Write-free. The index is the
    // bridge's current playthrough. The list follows `GetAllMissions` (the hub's ruling on #550's review): the set-up
    // build's refusal replayed, then LayerAbsent while no list was built; a built list is walked in its stand-in order.
    fn n_expansion_side_complete(&self, c: &mut NativeCall<'_>) -> Result<Value, MissionError> {
        use crate::side_missions::{self as side, Step};
        if !self.on(c, self.inner.o.tracker) {
            return outside_binding(c);
        }
        let controller = c.arg(0)?.clone();
        let expansion = if c.has(1) { c.arg(1)?.clone() } else { Value::Object(None) };
        let playthrough = self.current_playthrough(c.vm)?;
        let step = side::prepare(c.vm, &controller, &expansion, |_| Ok(playthrough))?;
        let walk = match step {
            Step::Answer(b) => return Ok(Value::Bool(b)),
            Step::Walk(w) => w,
        };
        let fallback_off = c.vm.parity == ParityMode::Off && c.vm.service::<MissionListFallbackOff>().is_some();
        if let Some(n) = self.inner.state.borrow().list_refusal.clone() {
            if fallback_off {
                record_off_fallback::<MissionListFallbackTelemetryLog>(
                    c.vm,
                    "harness input: AllExpansionSideMissionsComplete (Off fallback; UNVERIFIED)",
                    format!("list refusal bypassed (returned false): {}", n.what),
                    |l| &mut l.0,
                );
                return Ok(Value::Bool(false));
            }
            return Err(n.into());
        }
        if !self.inner.state.borrow().list_built {
            if fallback_off {
                record_off_fallback::<MissionListFallbackTelemetryLog>(
                    c.vm,
                    "harness input: AllExpansionSideMissionsComplete (Off fallback; UNVERIFIED)",
                    "mission list not built (returned false)".to_string(),
                    |l| &mut l.0,
                );
                return Ok(Value::Bool(false));
            }
            return Err(NotYet::layer_absent(side::LIST, side::LIST_LAYER, side::RECORD).into());
        }
        let missions = crate::mission_list::missions(c.vm, self.inner.o.tracker)?;
        if fallback_off {
            let bounded = side::walk_bounded_off(c.vm, &walk, &missions)?;
            if let Some(line) = bounded.summary_line() {
                record_off_fallback::<MissionListFallbackTelemetryLog>(
                    c.vm,
                    "harness input: AllExpansionSideMissionsComplete (Off fallback; UNVERIFIED)",
                    line,
                    |l| &mut l.0,
                );
            }
            return Ok(Value::Bool(bounded.all_complete));
        }
        Ok(Value::Bool(side::walk(c.vm, &walk, &missions)?))
    }

    // RefreshBalanceDataFromMissionCompletion(Mission), Off only (lane IMPL-REFRESH-BALANCE-DATA,
    // `crate::balance_refresh`): the plan reads only; the one write is `RegionGameStages`, after every check. The globals
    // definition is the bridge's own `GetGlobalsDefinition` answer, taken only once the bridge has looked it up: the
    // lookup loads, and the native loads nothing, so before it is `NotYet { LayerAbsent }` (the harness preload,
    // [`MissionScript::preload_balance_definitions`], looks it up first).
    fn n_refresh_balance(&self, c: &mut NativeCall<'_>) -> Result<Value, MissionError> {
        use crate::balance_refresh as balance;
        if !self.on(c, self.inner.o.controller) {
            return outside_binding(c);
        }
        let mission = if c.has(0) { c.arg(0)?.clone() } else { Value::Object(None) };
        let bounded_off = c.vm.parity == ParityMode::Off && c.vm.service::<BoundedBalanceRefreshOff>().is_some();
        let definition = if self.inner.adopted {
            // Adopted map worlds read `globals.TheGlobalsDefinition` live and load-free on every call (never cached
            // in `self.inner.state.globals_definition`).
            match self.globals_definition(c.vm) {
                Ok(def) => def,
                Err(BehaviorError::Vm(VmError::NotYet(ny))) if bounded_off => {
                    let line = format!(
                        "{} mission={} matched=false unloaded=1 skipped=0 truncated=false reason={}",
                        balance::FALLBACK_TELEMETRY_PREFIX,
                        self.inner.mission.path(),
                        ny.what
                    );
                    record_balance_refresh_telemetry(c.vm, 1, 0, Some(line));
                    return Ok(Value::Bool(false));
                }
                Err(e) => return Err(e),
            }
        } else {
            let Some(definition) = self.inner.state.borrow().globals_definition else {
                if bounded_off {
                    let line = format!(
                        "{} mission={} matched=false unloaded=1 skipped=0 truncated=false reason=globals_definition_not_looked_up",
                        balance::FALLBACK_TELEMETRY_PREFIX,
                        self.inner.mission.path()
                    );
                    record_balance_refresh_telemetry(c.vm, 1, 0, Some(line));
                    return Ok(Value::Bool(false));
                }
                return Err(NotYet::layer_absent(
                    "RefreshBalanceDataFromMissionCompletion: the globals definition",
                    "the bridge's globals definition lookup (not made in this world yet; the lookup loads)",
                    balance::RECORD,
                )
                .into());
            };
            definition
        };
        let playthrough = self.current_playthrough(c.vm)?;
        let out = if bounded_off {
            let bounded = balance::plan_bounded_off(c.vm, self.inner.o.controller, &mission, definition, playthrough)?;
            let unloaded_delta = u64::try_from(bounded.unloaded_balances.len()).unwrap_or(0);
            let decode_delta = u64::try_from(bounded.skipped_balances.len()).unwrap_or(0);
            let fallback_line = bounded.summary_line(self.inner.mission.path());
            record_balance_refresh_telemetry(c.vm, unloaded_delta, decode_delta, fallback_line);
            bounded.outcome
        } else {
            balance::plan(c.vm, self.inner.o.controller, &mission, definition, playthrough)?
        };
        if let Some(stages) = out.stages {
            set(&mut c.vm.space, self.inner.o.controller, "RegionGameStages", stages)?;
        }
        Ok(Value::Bool(out.matched))
    }

    /// The harness preload for `RefreshBalanceDataFromMissionCompletion` (lane IMPL-REFRESH-BALANCE-DATA, the hub's
    /// ruling on #559's residency question), Off only, at set-up before any step runs: the bridge's globals definition
    /// looked up (a load), then every `GameBalanceDefinition` its `RegionBalanceData` names loaded. Returns their paths
    /// for the harness log (deduplicated in first-seen order). A harness input, UNVERIFIED: the game has them
    /// resident. The expansions' tables are not preloaded (the slice's mission has none).
    pub fn preload_balance_definitions(&self, vm: &mut Vm) -> Result<Vec<String>, MissionError> {
        if vm.parity != ParityMode::Off {
            return Ok(Vec::new());
        }
        let bounded_off = vm.service::<BoundedBalanceRefreshOff>().is_some();
        let Some(definition) = (match self.globals_definition(vm) {
            Ok(def) => def,
            Err(BehaviorError::Vm(VmError::NotYet(ny))) if bounded_off => {
                let line = format!(
                    "{} mission={} preload=skipped unloaded=1 skipped=0 truncated=false reason={}",
                    crate::balance_refresh::FALLBACK_TELEMETRY_PREFIX,
                    self.inner.mission.path(),
                    ny.what
                );
                record_balance_refresh_telemetry(vm, 1, 0, Some(line));
                return Ok(Vec::new());
            }
            Err(e) => return Err(e),
        }) else {
            return Ok(Vec::new());
        };
        let mut out = Vec::new();
        let mut seen: DetSet<ObjRef> = DetSet::new();
        let Some(table) = prop(&vm.space, definition, "RegionBalanceData")? else {
            return Ok(out);
        };
        for entry in table.elements().map(<[Value]>::to_vec).unwrap_or_default() {
            let Some(list) = field(&vm.space, &entry, "BalanceDefinitions") else {
                continue;
            };
            for b in list.elements().map(<[Value]>::to_vec).unwrap_or_default() {
                if let Value::Object(Some(o)) = b {
                    if !seen.insert(o) {
                        continue;
                    }
                    if vm.defs.is_failed(&vm.space, o) {
                        let path = ow_vm::path_name::path_name(vm, o).unwrap_or_else(|_| format!("{o:?}"));
                        if bounded_off {
                            let line = format!(
                                "{} mission={} preload=failed_balance unloaded=1 skipped=0 truncated=false path={path}",
                                crate::balance_refresh::FALLBACK_TELEMETRY_PREFIX,
                                self.inner.mission.path()
                            );
                            record_balance_refresh_telemetry(vm, 1, 0, Some(line));
                            continue;
                        }
                        return Err(NotYet::not_read(
                            crate::balance_refresh::unloaded_balance(&path),
                            crate::balance_refresh::RECORD,
                        )
                        .into());
                    }
                    if vm.defs.is_unloaded(&vm.space, o) {
                        let loaded = vm.defs.ensure_loaded(&mut vm.space, o);
                        vm.log.extend(vm.defs.take_log());
                        if let Err(e) = loaded {
                            if bounded_off {
                                let path = ow_vm::path_name::path_name(vm, o).unwrap_or_else(|_| format!("{o:?}"));
                                let line = format!(
                                    "{} mission={} preload=load_error unloaded=1 skipped=0 truncated=false path={path} reason={e}",
                                    crate::balance_refresh::FALLBACK_TELEMETRY_PREFIX,
                                    self.inner.mission.path()
                                );
                                record_balance_refresh_telemetry(vm, 1, 0, Some(line));
                                continue;
                            }
                            return Err(BehaviorError::Vm(VmError::from(e)));
                        }
                    }
                    out.push(ow_vm::path_name::path_name(vm, o).unwrap_or_default());
                }
            }
        }
        Ok(out)
    }

    // RegisterMissionObserver: the observer is told "level load" at once and then every notification the tracker
    // raises (MissionScript::notify).
    fn n_register_observer(&self, c: &mut NativeCall<'_>) -> Result<Value, MissionError> {
        if !self.on(c, self.inner.o.tracker) {
            return outside_binding(c);
        }
        if let Some(o) = arg_object(c, 0)? {
            let mut emit_cap_notice = false;
            let should_register = {
                let mut s = self.inner.state.borrow_mut();
                if s.bounded_telemetry {
                    if s.observers.contains(&o) {
                        false
                    } else if s.observers.len() >= MAX_MISSION_OBSERVERS {
                        s.observers_dropped = s.observers_dropped.saturating_add(1);
                        if !s.observers_capped {
                            s.observers_capped = true;
                            emit_cap_notice = true;
                        }
                        false
                    } else {
                        s.observers.push(o);
                        true
                    }
                } else {
                    s.observers.push(o);
                    true
                }
            };
            if emit_cap_notice {
                c.vm.log.push(MISSION_OBSERVERS_CAP_LINE.to_string());
            }
            if should_register {
                let args = vec![
                    Value::Object(Some(self.inner.o.tracker)),
                    Value::Object(Some(self.inner.mission.definition())),
                ];
                call_by_name(c.vm, o, "MissionReactionLevelLoad", args)?;
            }
        }
        Ok(Value::None)
    }

    // IsPlayerOwned: the owner chain's root, its controller (a pawn's Controller, a controller itself), and whether that
    // controller is the player's.
    fn n_player_owned(&self, c: &mut NativeCall<'_>) -> Result<Value, MissionError> {
        let mut root = c.this;
        for _ in 0..16 {
            let Some(r) = root else { break };
            match prop(&c.vm.space, r, "Owner")? {
                Some(Value::Object(Some(owner))) => root = Some(owner),
                _ => break,
            }
        }
        let controller = self.inner.o.controller;
        let owner = match root {
            Some(r) if r != controller => match prop(&c.vm.space, r, "Controller")? {
                Some(Value::Object(o)) => o,
                _ => None,
            },
            other => other,
        };
        Ok(Value::Bool(owner == Some(controller)))
    }

    // The pawn branch of OnExpLevelChange: the interface getter answers the pawn itself, the game stage is recorded only
    // (UNVERIFIED stand-ins, as the C++).
    fn n_a_willow_pawn(&self, c: &mut NativeCall<'_>) -> Result<Value, MissionError> {
        Ok(Value::Object(c.this))
    }

    fn n_set_game_stage(&self, c: &mut NativeCall<'_>) -> Result<Value, MissionError> {
        let stage = integer(c.arg(0)?);
        // The map route: the player's pawn is the controller's possessed Pawn, read now (review r1 of #556, item 3).
        let adopted_pawn = if self.inner.adopted {
            match get(&c.vm.space, self.inner.o.controller, "Pawn")? {
                Value::Object(p) => p,
                other => return Err(data(format!("mission script bridge: Pawn holds {}, not an object", other.kind_name()))),
            }
        } else {
            None
        };
        let mut s = self.inner.state.borrow_mut();
        let player = if self.inner.adopted { adopted_pawn } else { s.player_pawn };
        if c.this.is_some() && c.this == player {
            s.pawn_game_stage = stage;
        }
        Ok(Value::None)
    }

    fn n_run_behaviors(&self, c: &mut NativeCall<'_>) -> Result<Value, MissionError> {
        let in_level_up = self.inner.state.borrow().in_level_up;
        if c.vm.parity == ParityMode::Off && c.vm.service::<BehaviorFallbackOff>().is_some() {
            record_off_fallback::<BehaviorFallbackTelemetryLog>(
                c.vm,
                "harness input: BehaviorBase.RunBehaviors (Off fallback; UNVERIFIED)",
                if in_level_up {
                    "level-up RunBehaviors skipped (no-op)".to_string()
                } else {
                    "outside level-up RunBehaviors skipped (no-op)".to_string()
                },
                |l| &mut l.0,
            );
            return Ok(Value::None);
        }
        if !in_level_up {
            // The C++ runs RunBehaviors only inside its level-up stand-in and logs a stub elsewhere (R3: Reference only).
            if c.vm.parity != ParityMode::Reference {
                return Err(NotYet::not_ported(
                    "BehaviorBase.RunBehaviors outside the level-up (the behavior collections it runs)",
                    RECORD,
                )
                .into());
            }
            let key = key_of(c.vm, c.function);
            c.vm
                .log
                .push(format!("{STUB_PREFIX}{key} (outside the level-up stand-in)"));
            return Ok(Value::None);
        }
        Err(NotYet::not_ported(
            "BehaviorBase.RunBehaviors during the level-up (the C++ stand-in that applies the OnLevelUp skills' \
             effects by their data; skills are lane W6-SKILLS)",
            RECORD,
        )
        .into())
    }

    fn load_ref(&self, vm: &mut Vm, v: &Value) -> Result<ObjRef, MissionError> {
        load_ref(vm, Some(v))?.ok_or_else(|| data("mission script bridge: unresolved reference".to_string()))
    }
}

// ---------------------------------------------------------------------------------------------------------------
// The director: his table, his use chain and the mission screen
// ---------------------------------------------------------------------------------------------------------------

/// The script behavior classes of the director's chain: each runs its own `ApplyBehaviorToContext` on the VM.
const SCRIPT_BEHAVIORS: [&str; 5] = [
    "GearboxFramework.Behavior_IsSequenceEnabled",
    "WillowGame.Behavior_RemoteCustomEvent",
    "WillowGame.Behavior_PlayAIMissionContextDialog",
    "WillowGame.Behavior_HasMissions",
    "WillowGame.Behavior_ShowMissionInterface",
];

/// World operations of his spawn-time sequences that nothing here runs: listed at the boundary.
const BOUNDARY_BEHAVIORS: [&str; 4] = [
    "GearboxFramework.Behavior_AIHold",
    "WillowGame.Behavior_SetPawnThrottleData",
    "WillowGame.Behavior_ChangeUsability",
    "WillowGame.Behavior_SetUsableIcon",
];

impl MissionScript {
    /// The director (NATIVE_USE_INTERACTION.md, UNVERIFIED): the stock archetype `path` of `package` (a
    /// `WillowAIPawn` whose `MissionDirectivesDefinition` table is the data's), with authority in the VM world. His
    /// list scripts build the screen's lists over that table and the tracker's availability queries; `AcceptMission`
    /// and `ServerCompleteMission` then get him as their director. With his AI-definition provider at
    /// [`MARCUS_PROVIDER`], his use chain is bound and the provider registered on his consumer. False when the package
    /// has no such pawn.
    pub fn place_marcus(&self, vm: &mut Vm, package: &PackageName, path: &str) -> Result<bool, MissionError> {
        // The map route makes no director (review r1 of #556, item 4): the map's own Marcus is placed or spawned by its
        // population, which the port does not identify yet. A typed refusal, before any write.
        if self.inner.adopted {
            return Err(VmError::NotYet(NotYet::not_read(director_on_map(path), RECORD_MAP_ROUTE)).into());
        }
        let (_, store) = vm.defs.code_mut();
        let id = store.load(package).map_err(ow_defs::store::DefError::from)?;
        let Some(index) = store.get(id).find_export(path)?.filter(|&i| i > 0) else {
            return Ok(false);
        };
        let before = ow_world::pools::Counters::read(vm);
        // mission_script.cpp:487, `instantiateExport(package, index, 4)`.
        let director = instantiate_export(vm, id, index, PropertyPrefix::Ordinary)?;
        self.inner.state.borrow_mut().director = Some(director);
        set(&mut vm.space, director, "Role", Value::Byte(self.inner.o.authority))?;
        set(&mut vm.space, director, "WorldInfo", Value::Object(Some(self.inner.o.world_info)))?;
        // The directive table is archetype data: a reference to a MissionDirectivesDefinition export, made into its
        // own object (mission_script.cpp:491-492, `loadRef`: `instantiateExport` at 4 of the reference's export).
        let directives = get(&vm.space, director, "MissionDirectives")?;
        if let Some((package, index)) = export_of(vm, &directives)? {
            let o = instantiate_export(vm, package, index, PropertyPrefix::Ordinary)?;
            set(&mut vm.space, director, "MissionDirectives", Value::Object(Some(o)))?;
        }
        // The constructor leaves the ConsumerHandle at -1 (invalid); the consumer registration assigns it once (below).
        self.set_pid(vm, director, -1)?;
        // What PlayOnUseDialog's guard needs: a mind whose AIClass is the archetype's AI class, and his dialog
        // component, both made from the archetype's references (the mind is the bare WillowMind object;
        // mission_script.cpp:498-511: only an export reference, `resourceIndex > 0`, is made, at 4 and at 8).
        if let Some(ai_class) = prop(&vm.space, director, "AIClass")?
            && let Some((package, index)) = export_of(vm, &ai_class)?.filter(|&(_, i)| i > 0)
        {
            let loaded = instantiate_export(vm, package, index, PropertyPrefix::Ordinary)?;
            set(&mut vm.space, director, "AIClass", Value::Object(Some(loaded)))?;
            let director_class = vm.space.heap.get(director)?.class;
            if vm.space.prop(director_class, "MyWillowMind").is_some() {
                // In Off, instance the class default's own components (`WillowAIComponent0`, etc.) and attach them,
                // as the bridge's player pawn and spawned actors do (decisions 2026-11-26-16, 2026-11-26-17,
                // 2026-12-04-39): otherwise `mind.AIComponent` shares the unloaded `Default__WillowMind` sub-object
                // handle and load-free `AIComponent.ActivateEvent` refuses it during `use`. Reference keeps the
                // bare `new_object` stand-in unchanged.
                let mind = if vm.parity == ParityMode::Off {
                    actor_with_components(vm, "WillowGame.WillowMind").map_err(|e| match e {
                        BehaviorError::Vm(v) => BehaviorError::Vm(ow_world::pools::after_counted_writes(vm, before, v)),
                        other => other,
                    })?
                } else {
                    new_object(vm, "WillowGame.WillowMind")?
                };
                set(&mut vm.space, mind, "AIClass", Value::Object(Some(loaded)))?;
                set(&mut vm.space, director, "MyWillowMind", Value::Object(Some(mind)))?;
            }
        }
        if let Some(component) = prop(&vm.space, director, "DialogComponent")?
            && let Some((package, index)) = export_of(vm, &component)?.filter(|&(_, i)| i > 0)
        {
            let loaded = instantiate_export(vm, package, index, PropertyPrefix::Component)?;
            self.inner.state.borrow_mut().dialog_component = Some(loaded);
            set(&mut vm.space, director, "DialogComponent", Value::Object(Some(loaded)))?;
        }
        // The same pawn is the waypoint's Marcus toucher.
        self.inner.state.borrow_mut().marcus_pawn = Some(director);
        let Some(definition) = tracker::find_object(vm, package, MARCUS_PROVIDER)? else {
            return Ok(true);
        };
        self.bind_use(vm)?;
        self.bind_screen(vm, director);
        let mut provider = Provider::new(vm, definition)?;
        for class in SCRIPT_BEHAVIORS {
            let w = self.weak();
            provider.handle(
                class,
                Handler::run(move |vm, p, id, _event| {
                    let inner = w
                        .upgrade()
                        .ok_or_else(|| data("the mission script bridge is gone".to_string()))?;
                    MissionScript { inner }.script_behavior(vm, p, id)
                }),
            );
        }
        for class in BOUNDARY_BEHAVIORS {
            provider.report_at_boundary(class, None, Vec::new());
        }
        // InitializeBehaviorProviders: while the handle is -1 the pawn registers as a consumer and keeps the answer.
        if self.pid(vm, director)? == Some(-1)
            && let Some(pid) = self.inner.marcus_pid.get()
        {
            self.set_pid(vm, director, pid)?;
        }
        *self.inner.marcus.borrow_mut() = Some(provider);
        self.inner.has_marcus.set(true);
        self.run(vm, |vm| self.with_marcus(vm, |p, vm| p.register_consumer(vm)))?;
        let mut slot = self.inner.marcus.borrow_mut();
        if let Some(p) = slot.as_mut() {
            let mut s = self.inner.state.borrow_mut();
            for line in &p.boundary {
                s.push_note(format!("Marcus provider, reached at registration but not run: {line}"));
            }
            for error in p.errors.drain(..) {
                s.push_error(format!("Marcus provider: {error}"));
            }
        }
        Ok(true)
    }

    pub fn has_marcus(&self) -> bool {
        self.inner.state.borrow().director.is_some()
    }

    fn pid(&self, vm: &Vm, pawn: ObjRef) -> Result<Option<i32>, MissionError> {
        Ok(prop(&vm.space, pawn, "ConsumerHandle")?
            .and_then(|h| field(&vm.space, &h, "PID").map(integer32)))
    }

    fn set_pid(&self, vm: &mut Vm, pawn: ObjRef, pid: i32) -> Result<(), MissionError> {
        if let Some(handle) = prop(&vm.space, pawn, "ConsumerHandle")?
            && let Some(v) = with_field(&vm.space, &handle, "PID", Value::Int(pid))
        {
            set(&mut vm.space, pawn, "ConsumerHandle", v)?;
        }
        Ok(())
    }

    /// Runs `f` on the director's provider taken out of its slot (nothing without one).
    fn with_marcus(
        &self,
        vm: &mut Vm,
        f: impl FnOnce(&mut Provider, &mut Vm) -> Result<(), MissionError>,
    ) -> Result<(), MissionError> {
        if !self.inner.has_marcus.get() {
            return Ok(());
        }
        self.marcus_usable()?;
        let taken = self.inner.marcus.borrow_mut().take();
        let Some(mut p) = taken else {
            return Err(NotYet::not_ported(tracker::PROVIDER_BUSY, RECORD).into());
        };
        let result = f(&mut p, vm);
        *self.inner.marcus.borrow_mut() = Some(p);
        result
    }

    /// One script behavior of the director's chain: its `ApplyBehaviorToContext` runs once per context object the
    /// kernel resolves for it, with the provider lent back to its slot (the natives it calls read and fire on it).
    /// An empty context list: the behavior does not run for this pass (no line, no output); the provider still takes
    /// its default link when the behavior supports one (NATIVE_BEHAVIOR_CONTEXT.md, UNVERIFIED).
    fn script_behavior(
        &self,
        vm: &mut Vm,
        p: &mut Provider,
        id: ow_behavior::kernel::BehaviorId,
    ) -> Result<Vec<i32>, MissionError> {
        let behavior = p.behavior(id).clone();
        let director = self
            .director()
            .ok_or_else(|| data("mission script bridge: the director's chain ran without a director".to_string()))?;
        let contexts = p.contexts_for(vm, id, director)?;
        let (class, state) = {
            let x = vm.space.heap.get(behavior.object)?;
            (x.class, x.state)
        };
        let apply = vm.find_method(class, "ApplyBehaviorToContext", state)?;
        // The output links go to the behavior kernel pack's shared collector.
        let (ran, ids) = natives::collect(vm, |vm| {
            lend(&self.inner.marcus, &self.inner.marcus_lost, p, || {
                for &context in &contexts {
                    let Some(f) = apply else {
                        self.inner
                            .state
                            .borrow_mut()
                            .push_error(format!("no ApplyBehaviorToContext on {}", behavior.class));
                        break;
                    };
                    let params = vm.function(f).map(|d| d.params.clone()).unwrap_or_default();
                    let args = params
                        .iter()
                        .map(|param| {
                            let name = vm.space.names.text(param.name);
                            if name.eq_ignore_ascii_case("ContextObject") {
                                Value::Object(Some(context))
                            } else if name.eq_ignore_ascii_case("SelfObject") {
                                Value::Object(Some(director))
                            } else {
                                vm.space.classes.zero_value(&param.kind)
                            }
                        })
                        .collect::<Vec<_>>();
                    let object = behavior.object;
                    self.run(vm, |vm| vm.call(f, Some(object), args).map(|_| ()).map_err(BehaviorError::Vm))?;
                }
                Ok(())
            })
        })?;
        ran?;
        if contexts.is_empty() {
            return Ok(ids);
        }
        let sequence = text(&vm.space, prop(&vm.space, behavior.object, "SequenceName")?.as_ref());
        let mut line = behavior.name.clone();
        if !sequence.is_empty() {
            line.push_str(&format!("({sequence})"));
        }
        line.push_str(" ->");
        for i in &ids {
            line.push_str(&format!(" {i}"));
        }
        self.inner.state.borrow_mut().use_.cascade.push(line);
        Ok(ids)
    }

    /// Refused once a failed lend lost the director's provider: every reader and caller of it (module documentation of
    /// `crate::tracker`, "Re-entrancy").
    fn marcus_usable(&self) -> Result<(), MissionError> {
        if self.inner.marcus_lost.get() {
            return Err(NotYet::not_ported(tracker::PROVIDER_LOST, RECORD).into());
        }
        Ok(())
    }

    /// The consumer's registered provider for a handle and a provider object (NATIVE_MARCUS_USE_CHAIN.md result rule).
    /// Refused when the director's provider was lost.
    fn registered(&self, vm: &Vm, handle: &Value, provider: &Value) -> Result<bool, MissionError> {
        self.marcus_usable()?;
        let Value::Object(Some(o)) = provider else {
            return Ok(false);
        };
        let slot = self.inner.marcus.borrow();
        let Some(p) = slot.as_ref() else {
            return Ok(false);
        };
        if !p.registered() {
            return Ok(false);
        }
        let pid = field(&vm.space, handle, "PID").map(integer32);
        if pid.is_none() || pid != self.inner.marcus_pid.get() {
            return Ok(false);
        }
        Ok(stock_path(vm, *o)? == p.path())
    }

    /// The stock use chain's natives (NATIVE_MARCUS_USE_CHAIN.md, NATIVE_MISSION_DISPATCH.md A2,
    /// NATIVE_CONTROLLER_HELPERS.md; all UNVERIFIED), bound when the director is placed. The behavior kernel's
    /// natives are the kernel pack's (`ow_behavior::kernel::natives`: `ActivateBehaviorOutputLink`,
    /// `WillowPawn.GetBehaviorConsumerHandle`). The director's handle is allocated there (the lowest free `PID` from
    /// [`MARCUS_PID`], so a consumer the kernel registered first keeps its own), and the bodies below run for his
    /// handle. They are also the Reference bodies for a handle nobody owns, as the C++ bridge binds these natives.
    fn bind_use(&self, vm: &mut Vm) -> Result<(), MissionError> {
        let pid = natives::allocate(vm, CONSUMER_OWNER, MARCUS_PID)?;
        self.inner.marcus_pid.set(Some(pid));
        const ROUTED: [(&str, Body); 3] = [
            (natives::IS_SEQUENCE_ENABLED, MissionScript::n_sequence_enabled),
            (natives::EVENT_FROM_SCRIPT, MissionScript::n_event_from_script),
            (natives::CONSUMER_HANDLE, MissionScript::n_consumer_handle),
        ];
        for (path, body) in ROUTED {
            let f = self.native(path, body);
            natives::route(vm, CONSUMER_OWNER, path, f.clone())?;
            natives::fallback(vm, CONSUMER_OWNER, path, f)?;
        }
        bind(
            vm,
            "GearboxFramework.BehaviorHelpers.ResolveBehaviorProviderDefinitionReference",
            self.native(
                "GearboxFramework.BehaviorHelpers.ResolveBehaviorProviderDefinitionReference",
                MissionScript::n_resolve_provider,
            ),
        )?;
        // `GetBehaviorContext` in Off requires ow-behavior's shared kernel resolver (`require_get_behavior_context`:
        // idempotent with Off combat setup and zero shadows when kernel-bound, while refusing a foreign prebinding
        // with a registration error); `ParityMode::Reference` keeps its legacy direct `MissionScript::n_behavior_context`
        // binding untouched.
        if vm.parity == ParityMode::Off {
            ow_behavior::kernel::require_get_behavior_context(vm)?;
        } else {
            let get_ctx_path = "Engine.BehaviorBase.GetBehaviorContext";
            bind(vm, get_ctx_path, self.native(get_ctx_path, MissionScript::n_behavior_context))?;
        }
        if self.inner.state.borrow().dialog_component.is_some() {
            // `Get` has one owner, ow-combat's (review r1 of #822, item 8): the bridge routes its body there, so a
            // combat world registered first keeps working and this body answers.
            let path = "WillowGame.WillowDialogGlobalsDefinition.Get";
            ow_combat::links34_tail::route_dialog_globals(vm, self.native(path, MissionScript::n_dialog_globals))?;
            // `TriggerEvent` has one owner, ow-combat's (review r1 of #862, item 1): the bridge routes the director's
            // component there so combat and mission compose in either registration order with zero shadows, while
            // non-director components in Off run the combat gate and Reference stays unchanged.
            let path = "GearboxFramework.GearboxDialogComponent.TriggerEvent";
            let w = self.weak();
            ow_combat::dialog_templates::route_component_trigger_event(
                vm,
                Rc::new(move |receiver| {
                    w.upgrade()
                        .is_some_and(|inner| inner.state.borrow().dialog_component == Some(receiver))
                }),
                self.native(path, MissionScript::n_trigger_event),
            )?;
        }
        // The client RPC that opens a movie is presentation: not run, reported (the host answers it).
        let path = "WillowGame.WillowPlayerController.ClientGFxPlayMovie";
        vm.override_script(path, self.native(path, MissionScript::n_play_movie))?;
        Ok(())
    }

    // IsBehaviorSequenceEnabled(ConsumerHandle, ProviderDefinition, SequenceName): true only when the consumer has
    // that provider registered, the provider has the sequence and its enabled bit is set; state is only read.
    fn n_sequence_enabled(&self, c: &mut NativeCall<'_>) -> Result<Value, MissionError> {
        let (handle, provider) = (c.arg(0)?.clone(), c.arg(1)?.clone());
        if !self.registered(c.vm, &handle, &provider)? {
            return Ok(Value::Bool(false));
        }
        let name = text(&c.vm.space, Some(c.arg(2)?));
        let slot = self.inner.marcus.borrow();
        Ok(Value::Bool(slot.as_ref().is_some_and(|p| p.sequence_enabled(&name))))
    }

    // ActivateBehaviorEventFromScript(ConsumerHandle, ProviderDefinition, EventName, optional EventOutputToActivate,
    // optional Parameters): a None provider fires nothing; an omitted filter is -1 (every link); otherwise the event
    // is fired on that provider's enabled sequences.
    fn n_event_from_script(&self, c: &mut NativeCall<'_>) -> Result<Value, MissionError> {
        let provider = c.arg(1)?.clone();
        if !matches!(provider, Value::Object(Some(_))) {
            return Ok(Value::None);
        }
        let filter = if c.has(3) { arg_int(c, 3)? } else { -1 };
        let handle = c.arg(0)?.clone();
        let name = text(&c.vm.space, Some(c.arg(2)?));
        if self.registered(c.vm, &handle, &provider)? {
            self.with_marcus(c.vm, |p, vm| p.fire_event(vm, &name, &DetMap::new(), filter, &[]))?;
        }
        Ok(Value::None)
    }

    // ResolveBehaviorProviderDefinitionReference(SourceBehavior, ProviderReference, PathName): a non-empty path wins
    // (its set name slots joined into one object path; only the director's provider is found, and the subobject
    // separator is written as a dot), else the reference, else the Outer of the source behavior when it is a provider
    // definition, else None. The reference branch is read only coarsely (the object itself is returned).
    fn n_resolve_provider(&self, c: &mut NativeCall<'_>) -> Result<Value, MissionError> {
        let mut full = String::new();
        if let Some(slots) = field_value(&c.vm.space, c.arg(2)?, "PathComponentNames") {
            let names: Vec<Value> = match slots.elements() {
                Some(e) => e.to_vec(),
                None => vec![slots.clone()],
            };
            for slot in names {
                let t = text(&c.vm.space, Some(&slot));
                if !t.is_empty() && t != "None" {
                    if !full.is_empty() {
                        full.push('.');
                    }
                    full.push_str(&t);
                }
            }
        }
        if !full.is_empty() {
            self.marcus_usable()?;
            let slot = self.inner.marcus.borrow();
            let found = slot
                .as_ref()
                .filter(|p| full == p.path())
                .map(|p| p.definition());
            return Ok(Value::Object(found));
        }
        if let Value::Object(Some(o)) = c.arg(1)? {
            return Ok(Value::Object(Some(*o)));
        }
        if let Some(source) = arg_object(c, 0)?
            && let Some(outer) = c.vm.space.heap.get(source)?.outer
        {
            let base = c.vm.find_class("GearboxFramework.BehaviorProviderDefinition")?;
            if is_child_of(&c.vm.space, outer, base)? {
                return Ok(Value::Object(Some(outer)));
            }
        }
        Ok(Value::Object(None))
    }

    // GetBehaviorContext (NATIVE_BEHAVIOR_CONTEXT.md, UNVERIFIED): a pure resolver over its arguments. The selector
    // picks the base object: 0 SelfObject, 1 MyInstigatorObject, 2 OtherEventParticipantObject, 4 the struct's own
    // ContextObject; 3 (EventData) and anything else give None. A non-empty InstancedDataContextName asks the
    // object's instance data (not implemented: listed with the stubs).
    fn n_behavior_context(&self, c: &mut NativeCall<'_>) -> Result<Value, MissionError> {
        let d = c.arg(0)?.clone();
        let selector = field(&c.vm.space, &d, "BehaviorContext").map_or(0, integer);
        let name = text(&c.vm.space, field(&c.vm.space, &d, "InstancedDataContextName"));
        let base = match selector {
            0 => arg_object(c, 1)?,
            1 => arg_object(c, 2)?,
            2 => arg_object(c, 3)?,
            4 => match field(&c.vm.space, &d, "ContextObject") {
                Some(Value::Object(o)) => *o,
                _ => None,
            },
            _ => None,
        };
        let named = !name.is_empty() && name != "None";
        if base.is_some() && named {
            if c.vm.parity == ParityMode::Off && c.vm.service::<BehaviorFallbackOff>().is_some() {
                record_off_fallback::<BehaviorFallbackTelemetryLog>(
                    c.vm,
                    "harness input: GetBehaviorContext (Off fallback; UNVERIFIED)",
                    format!("InstancedDataContextName={name} skipped; returned None"),
                    |l| &mut l.0,
                );
                return Ok(Value::Object(None));
            }
            Self::not_implemented(
                c.vm,
                "BehaviorBase.GetBehaviorContext instance-data path",
                NotYet::not_ported("GetBehaviorContext with an InstancedDataContextName (the instance-data path)", RECORD),
            )?;
        }
        Ok(Value::Object(if named { None } else { base }))
    }

    // GetBehaviorConsumerHandle (IBehaviorConsumer), as the C++ bridge binds it: the director's own ConsumerHandle; any
    // other pawn is outside the binding. The kernel pack runs it in Reference only (Off reads every pawn's field).
    fn n_consumer_handle(&self, c: &mut NativeCall<'_>) -> Result<Value, MissionError> {
        let Some(director) = self.director().filter(|d| c.this == Some(*d)) else {
            return outside_binding(c);
        };
        get(&c.vm.space, director, "ConsumerHandle")
    }

    fn n_dialog_globals(&self, c: &mut NativeCall<'_>) -> Result<Value, MissionError> {
        if let Some(g) = self.inner.state.borrow().dialog_globals {
            return Ok(Value::Object(Some(g)));
        }
        let g = self.mission_object(c.vm, DIALOG_GLOBALS_PATH)?;
        self.inner.state.borrow_mut().dialog_globals = g;
        Ok(Value::Object(g))
    }

    // GearboxDialogComponent.TriggerEvent(EventTag, Other, ObjectParameter, optional EventData) on the director's
    // component (NATIVE_DIALOG.md "Component TriggerEvent", NATIVE_DIALOG_GROUPS.md; UNVERIFIED): the speaker is the
    // director, whose body class gives the name tag and the groups (`DialogSystem::pawn_dialog`); the tag runs through
    // the mission's dialog (`DialogSystem::trigger_on_component`), the same one the tracker's dialog behavior uses, and
    // a line that starts reaches the host as the tracker's `Dialog` effect. The tag, the speaker and the other object's
    // class are recorded too: inside ServerCompleteMission as the turned-in dialog, while the screen closes as the
    // dismissal dialog, otherwise as the on-use dialog (with the speaker's group count, first and last). Returns the
    // zero event data.
    fn n_trigger_event(&self, c: &mut NativeCall<'_>) -> Result<Value, MissionError> {
        let (component, turning_in, closing) = {
            let s = self.inner.state.borrow();
            (s.dialog_component, s.turning_in, s.closing)
        };
        if c.this.is_none() || c.this != component {
            return outside_binding(c);
        }
        let director = self
            .director()
            .ok_or_else(|| data("mission script bridge: the director's component has no director".to_string()))?;
        let tag = c.arg(0)?.clone();
        let other = match arg_object(c, 1)? {
            Some(o) => class_name(&c.vm.space, o)?,
            None => String::new(),
        };
        // The body class is the definition store's object for its path (the director's references are; module
        // documentation), which the dialog loads.
        let body = prop(&c.vm.space, director, "BodyClass")?.unwrap_or(Value::None);
        let dialog = self.inner.mission.dialog();
        let busy = || data("dialog: the dialog system is already in use".to_string());
        let pawn = dialog.try_borrow_mut().map_err(|_| busy())?.pawn_dialog(c.vm, &body)?;
        let tag_path = path_of(c.vm, &tag)?;
        let speaker = stock_path(c.vm, director)?;
        if turning_in {
            self.inner.mission.note(EffectKind::TurnInDialog, &tag_path, &speaker, &other);
        } else if closing {
            self.inner.mission.note(EffectKind::DismissalDialog, &tag_path, &speaker, &other);
        } else {
            let first = match pawn.groups.first() {
                Some(g) => DialogSystem::object_path(c.vm, g)?,
                None => String::new(),
            };
            let last = match pawn.groups.last() {
                Some(g) => DialogSystem::object_path(c.vm, g)?,
                None => String::new(),
            };
            let mut s = self.inner.state.borrow_mut();
            s.use_.on_use_tag = tag_path;
            s.use_.on_use_speaker = speaker;
            s.use_.on_use_target = other;
            s.use_.on_use_group_count = pawn.groups.len();
            s.use_.on_use_first_group = first;
            s.use_.on_use_last_group = last;
        }
        if !pawn.name_tag.is_empty() && matches!(tag, Value::Object(Some(_))) {
            dialog
                .try_borrow_mut()
                .map_err(|_| busy())?
                .trigger_on_component(c.vm, &pawn.name_tag, &pawn.groups, &tag)?;
        }
        Ok(zero_result(c))
    }

    fn n_play_movie(&self, c: &mut NativeCall<'_>) -> Result<Value, MissionError> {
        if !self.on(c, self.inner.o.controller) {
            return outside_binding(c);
        }
        let movie = path_of(c.vm, c.arg(0)?)?;
        let director = path_of(c.vm, c.arg(1)?)?;
        let mut s = self.inner.state.borrow_mut();
        s.use_.interface_opened = true;
        s.use_.movie = movie;
        s.use_.director = director;
        Ok(Value::None)
    }

    /// The screen's lists (NATIVE_USE_INTERACTION.md, UNVERIFIED): the director's own `GetEligibleMissions`,
    /// `GetInProgressMissions` and `GetRedeemableMissions` scripts. Empty without a director.
    pub fn mission_lists(&self, vm: &mut Vm, completed: &DetSet<String>) -> Result<MissionLists, MissionError> {
        let mut lists = MissionLists::default();
        let Some(director) = self.director() else {
            return Ok(lists);
        };
        self.inner.state.borrow_mut().completed = completed.clone();
        self.run(vm, |vm| {
            for (name, into) in [
                ("GetEligibleMissions", &mut lists.eligible),
                ("GetInProgressMissions", &mut lists.in_progress),
                ("GetRedeemableMissions", &mut lists.redeemable),
            ] {
                for m in director_list(vm, director, name)? {
                    if let Value::Object(Some(o)) = m
                        && matches!(vm.space.heap.get(o)?.origin, Origin::Export { .. } | Origin::Resource { .. })
                    {
                        into.push(stock_path(vm, o)?);
                    }
                }
            }
            Ok(())
        })?;
        Ok(lists)
    }

    /// The lists as `--mission-run` prints them (`script:screen`).
    pub fn mission_lists_json(&self, vm: &mut Vm, completed: &DetSet<String>) -> Result<String, MissionError> {
        let l = self.mission_lists(vm, completed)?;
        let one = |paths: &[String]| {
            paths
                .iter()
                .map(|p| ow_core::fmt::json_quote(p))
                .collect::<Vec<_>>()
                .join(",")
        };
        Ok(format!(
            "{{\"eligible\":[{}],\"in_progress\":[{}],\"redeemable\":[{}]}}",
            one(&l.eligible),
            one(&l.in_progress),
            one(&l.redeemable)
        ))
    }

    /// The use key's press on the director, after the host's use ray chose him (NATIVE_MARCUS_USE_CHAIN.md,
    /// UNVERIFIED): `AIDefinition.OnUsed` raises "OnUsed" with link filter 2 on his provider, the payload being the
    /// player's VM pawn and no component. The `ClientGFxPlayMovie` the chain ends in is reported, not run. A movie
    /// opens once: the screen's open runs only while it is closed.
    pub fn use_marcus(&self, vm: &mut Vm, completed: &DetSet<String>) -> Result<MarcusUse, MissionError> {
        self.inner.state.borrow_mut().use_ = MarcusUse::default();
        if !self.inner.has_marcus.get() {
            return Ok(MarcusUse::default());
        }
        self.inner.state.borrow_mut().completed = completed.clone();
        let pawn = self.pawn_for(vm, Toucher::Player)?;
        self.run(vm, |vm| {
            self.with_marcus(vm, |p, vm| p.fire_event(vm, "OnUsed", &DetMap::new(), 2, &[Some(pawn), None]))
        })?;
        let (opened, open) = {
            let s = self.inner.state.borrow();
            (s.use_.interface_opened, s.screen_open)
        };
        if opened && !open {
            self.open_screen(vm)?;
        }
        if let Some(p) = self.inner.marcus.borrow_mut().as_mut() {
            let mut s = self.inner.state.borrow_mut();
            for error in p.errors.drain(..) {
                s.push_error(format!("Marcus provider: {error}"));
            }
        }
        Ok(self.inner.state.borrow().use_.clone())
    }

    /// [`MissionScript::use_marcus`] and its JSON (`script:use`): whether the interface opened, and the record.
    pub fn use_marcus_json(&self, vm: &mut Vm, completed: &DetSet<String>) -> Result<(bool, String), MissionError> {
        let u = self.use_marcus(vm, completed)?;
        let q = ow_core::fmt::json_quote;
        let cascade = u.cascade.iter().map(|l| q(l)).collect::<Vec<_>>().join(",");
        Ok((
            u.interface_opened,
            format!(
                "{{\"interface_opened\":{},\"movie\":{},\"director\":{},\"on_use_tag\":{},\"on_use_speaker\":{},\
                 \"on_use_target\":{},\"on_use_groups\":{{\"count\":{},\"first\":{},\"last\":{}}},\"cascade\":[{}]}}",
                u.interface_opened,
                q(&u.movie),
                q(&u.director),
                q(&u.on_use_tag),
                q(&u.on_use_speaker),
                q(&u.on_use_target),
                u.on_use_group_count,
                q(&u.on_use_first_group),
                q(&u.on_use_last_group),
                cascade
            ),
        ))
    }

    // ---- the mission screen ----------------------------------------------------------------------------------------

    /// The mission screen's stand-in (FIRE_MISSION_GOLDEN_TRACE.md, "The mission screen's close and the reward page";
    /// NATIVE_GFX_BRIDGE.md; UNVERIFIED beyond the observed order). The movie is not hosted: a VM object of the
    /// installed class `QuestAcceptGFxMovie` answers `WillowGFxUIManager.GetPlayingMovie` while the screen is open, so
    /// the controller's own script finds a movie and the movie's own entry-list script decides. The host answers
    /// `GetPlayingMovie`, `Close` (its script event `OnClose`, emulated), `DisplayRewardsPage` (the page waits) and
    /// `PlayUISound` (nothing). A package set without those classes has no screen: a note says why.
    fn bind_screen(&self, vm: &mut Vm, director: ObjRef) {
        if let Err(e) = self.try_bind_screen(vm, director) {
            let mut s = self.inner.state.borrow_mut();
            s.ui_manager = None;
            s.screen_movie = None;
            s.push_note(format!("mission screen not hosted: {}", error_text(&e)));
        }
    }

    fn try_bind_screen(&self, vm: &mut Vm, director: ObjRef) -> Result<(), MissionError> {
        let movie_class = find_class(vm, "WillowGame.QuestAcceptGFxMovie")?;
        let manager_class = find_class(vm, "WillowGame.WillowGFxUIManager")?;
        const BOUND: [(&str, Body); 3] = [
            ("WillowGame.WillowGFxUIManager.GetPlayingMovie", MissionScript::n_playing_movie),
            ("GFxUI.GFxMoviePlayer.Close", MissionScript::n_close),
            ("GearboxFramework.GearboxGFxMovie.PlayUISound", MissionScript::n_ui_sound),
        ];
        for (path, body) in BOUND {
            bind(vm, path, self.native(path, body))?;
        }
        const OVERRIDES: [(&str, Body); 2] = [
            ("WillowGame.QuestAcceptGFxMovie.DisplayRewardsPage", MissionScript::n_rewards_page),
            ("WillowGame.QuestAcceptGFxMovie.DetermineQuestEntries", MissionScript::n_quest_entries),
        ];
        for (path, body) in OVERRIDES {
            vm.override_script(path, self.native(path, body))?;
        }
        let ui = vm.instantiate(manager_class, "")?;
        set_reference(&mut vm.space, self.inner.o.controller, "GFxUIManager", ui)?;
        let movie = vm.instantiate(movie_class, "")?;
        for name in ["MissionDirector", "FocusSubject", "ContextNPC"] {
            set_reference(&mut vm.space, movie, name, director)?;
        }
        let mut s = self.inner.state.borrow_mut();
        s.ui_manager = Some(ui);
        s.screen_movie = Some(movie);
        Ok(())
    }

    fn movie(&self) -> Option<ObjRef> {
        self.inner.state.borrow().screen_movie
    }

    fn n_playing_movie(&self, c: &mut NativeCall<'_>) -> Result<Value, MissionError> {
        let (ui, open, movie) = {
            let s = self.inner.state.borrow();
            (s.ui_manager, s.screen_open, s.screen_movie)
        };
        if c.this.is_none() || c.this != ui {
            return outside_binding(c);
        }
        Ok(Value::Object(if open { movie } else { None }))
    }

    // GFxMoviePlayer.Close(Unload): the script event OnClose is raised, then the movie stops. Only the script half is
    // modelled.
    fn n_close(&self, c: &mut NativeCall<'_>) -> Result<Value, MissionError> {
        if c.this.is_none() || c.this != self.movie() {
            return outside_binding(c);
        }
        self.close_movie(c.vm)?;
        Ok(Value::None)
    }

    fn n_ui_sound(&self, c: &mut NativeCall<'_>) -> Result<Value, MissionError> {
        if c.this.is_none() || c.this != self.movie() {
            return outside_binding(c);
        }
        Ok(Value::None)
    }

    // DisplayRewardsPage(MissionReward): the page is a flag that waits for confirm_reward; nothing is drawn.
    fn n_rewards_page(&self, c: &mut NativeCall<'_>) -> Result<Value, MissionError> {
        if c.this.is_none() || c.this != self.movie() {
            return outside_binding(c);
        }
        let mission = match field(&c.vm.space, c.arg(0)?, "Mission") {
            Some(v) => path_of(c.vm, v)?,
            None => String::new(),
        };
        self.inner.state.borrow_mut().reward_mission = mission.clone();
        self.inner.mission.note(EffectKind::RewardPage, &mission, "", "");
        Ok(Value::None)
    }

    // DetermineQuestEntries: the rows the director's lists give, redeemable first (status 3), then eligible (0); in
    // progress (1) apart. Its script grows arrays of structs from empty, which the C++ VM could not run, so the C++
    // builds the rows with the same rule; so does this port. The director's table names the mission by reference;
    // the row holds the mission object.
    fn n_quest_entries(&self, c: &mut NativeCall<'_>) -> Result<Value, MissionError> {
        let Some(movie) = self.movie().filter(|m| c.this == Some(*m)) else {
            return outside_binding(c);
        };
        let director = self
            .director()
            .ok_or_else(|| data("mission screen: no director".to_string()))?;
        let def = self.inner.mission.definition();
        let collect = |vm: &mut Vm, name: &str| -> Result<Vec<Value>, MissionError> {
            let list = director_list(vm, director, name)?;
            list.into_iter()
                .map(|m| Ok(if self.is_mission(vm, &m)? { Value::Object(Some(def)) } else { m }))
                .collect()
        };
        let redeemable = collect(c.vm, "GetRedeemableMissions")?;
        let eligible = collect(c.vm, "GetEligibleMissions")?;
        let in_progress = collect(c.vm, "GetInProgressMissions")?;
        let ty = c
            .vm
            .space
            .classes
            .struct_by_path("WillowGame.WillowPlayerController.StatusMenuMissionEligibilityData")
            .ok_or_else(|| data("struct not found: WillowGame.WillowPlayerController.StatusMenuMissionEligibilityData".to_string()))?;
        let row_default = c
            .vm
            .space
            .classes
            .struct_defaults(ty)
            .map_err(|e| BehaviorError::Vm(VmError::from(ow_object::heap::HeapError::Layout(e))))?;
        let rows = |space: &ObjectSpace, missions: &[Value], status: u8| -> Result<Vec<Value>, MissionError> {
            missions
                .iter()
                .map(|m| {
                    with_field(space, &row_default, "MissionDef", m.clone())
                        .and_then(|r| with_field(space, &r, "MissionStatus", Value::Byte(status)))
                        .ok_or_else(|| data("mission screen: the row struct lacks MissionDef or MissionStatus".to_string()))
                })
                .collect()
        };
        let mut list = rows(&c.vm.space, &redeemable, 3)?;
        list.extend(rows(&c.vm.space, &eligible, 0)?);
        let progress = rows(&c.vm.space, &in_progress, 1)?;
        let counts = [
            ("RedeemableCount", redeemable.len()),
            ("EligibleCount", eligible.len()),
            ("InProgressCount", in_progress.len()),
        ];
        set(&mut c.vm.space, movie, "MissionList", Value::array(list))?;
        set(&mut c.vm.space, movie, "InProgressMissionList", Value::array(progress))?;
        for (name, n) in counts {
            set(&mut c.vm.space, movie, name, Value::Int(script_int(n as i64)?))?;
        }
        Ok(Value::None)
    }

    /// `QuestAcceptGFxMovie.Start`'s part that reaches script (observed order: the director hears
    /// `OnPlayerOpenedMissionUI`, the entry list is built through his list functions, then the player's pawn begins
    /// using him).
    fn open_screen(&self, vm: &mut Vm) -> Result<(), MissionError> {
        self.inner.state.borrow_mut().screen_open = true;
        let director = self
            .director()
            .ok_or_else(|| data("mission screen: no director".to_string()))?;
        let (c, movie) = (self.inner.o.controller, self.movie());
        let pawn = self.pawn_for(vm, Toucher::Player)?;
        self.run(vm, |vm| {
            call_by_name(vm, director, "OnPlayerOpenedMissionUI", vec![Value::Object(Some(c))])?;
            if let Some(m) = movie {
                call_by_name(vm, m, "DetermineQuestEntries", Vec::new())?;
            }
            call_by_name(vm, director, "BeginUse", vec![Value::Object(Some(pawn))])?;
            Ok(())
        })?;
        Ok(())
    }

    /// The movie's `OnClose`, as far as it reaches script and was observed: the player stops using the director, then
    /// he hears `OnPlayerClosedMissionUI`.
    fn close_movie(&self, vm: &mut Vm) -> Result<(), MissionError> {
        if !self.inner.state.borrow().screen_open {
            return Ok(());
        }
        let director = self
            .director()
            .ok_or_else(|| data("mission screen: no director".to_string()))?;
        {
            let mut s = self.inner.state.borrow_mut();
            s.screen_open = false;
            s.closing = true;
        }
        let pawn = self.pawn_for(vm, Toucher::Player)?;
        let c = self.inner.o.controller;
        let result = call_by_name(vm, pawn, "ServerPlayerEndUseNPC", vec![Value::Object(Some(director))])
            .and_then(|_| call_by_name(vm, director, "OnPlayerClosedMissionUI", vec![Value::Object(Some(c))]));
        self.inner.state.borrow_mut().closing = false;
        result?;
        let path = stock_path(vm, director)?;
        self.inner.mission.note(EffectKind::InterfaceClosed, &path, "", "");
        Ok(())
    }

    pub fn screen_open(&self) -> bool {
        self.inner.state.borrow().screen_open
    }

    pub fn reward_pending(&self) -> bool {
        !self.inner.state.borrow().reward_mission.is_empty()
    }

    /// The player leaves the screen (Escape): the movie's `extChoiceCancelled`. Refused while the reward page waits.
    pub fn close_screen(&self, vm: &mut Vm) -> Result<bool, MissionError> {
        let Some(movie) = self.movie() else {
            return Ok(false);
        };
        if !self.screen_open() || self.reward_pending() {
            return Ok(false);
        }
        self.run(vm, |vm| call_by_name(vm, movie, "extChoiceCancelled", Vec::new()).map(|_| ()))?;
        Ok(!self.screen_open())
    }

    /// The player confirms the reward page: the controller's `MissionRewardsReceived` with the mission (observed).
    pub fn confirm_reward(&self, vm: &mut Vm) -> Result<bool, MissionError> {
        let mission = self.inner.state.borrow().reward_mission.clone();
        if mission.is_empty() {
            return Ok(false);
        }
        let before = self.controller_needs_rewards(vm)?;
        let (c, def) = (self.inner.o.controller, self.inner.mission.definition());
        self.run(vm, |vm| {
            call_by_name(vm, c, "MissionRewardsReceived", vec![Value::Object(Some(def))]).map(|_| ())
        })?;
        self.inner.mission.note(EffectKind::RewardReceived, &mission, "", "");
        self.inner.state.borrow_mut().reward_mission.clear();
        Ok(before && !self.controller_needs_rewards(vm)?)
    }

    // ---- the waypoint and the observers (the slice's) --------------------------------------------------------------

    /// The stock waypoint actor of the GoToRange objective (NATIVE_OBJECTIVE_TRIGGERS.md, UNVERIFIED): the placed
    /// `WillowWaypoint` of `package` at `path` runs its own script (`PostBeginPlay` at placement registers it as an
    /// observer). False when the package has no such actor.
    pub fn place_waypoint(&self, vm: &mut Vm, package: &PackageName, path: &str) -> Result<bool, MissionError> {
        // The map route (review r1 of #556, item 4; review r1 of #571, item 1): the map's own placed waypoint, the actor
        // the map load placed from that export, which the bring-up already routed through begin play; none is made and
        // nothing is loaded: the world's placed actors are matched by their export origins against the packages the
        // store already holds. Not placed (an uncached package, a missing export included): a typed refusal.
        if self.inner.adopted {
            let Some(waypoint) = self.placed_actor(vm, package, path)? else {
                return Err(VmError::NotYet(NotYet::not_read(waypoint_on_map(path), RECORD_MAP_ROUTE)).into());
            };
            self.inner.state.borrow_mut().waypoint = Some(waypoint);
            return Ok(true);
        }
        let (_, store) = vm.defs.code_mut();
        let id = store.load(package).map_err(ow_defs::store::DefError::from)?;
        let Some(index) = store.get(id).find_export(path)?.filter(|&i| i > 0) else {
            return Ok(false);
        };
        let waypoint = vm
            .defs
            .load_export(&mut vm.space, id, index, PropertyPrefix::PlacedActor)?;
        self.inner.state.borrow_mut().waypoint = Some(waypoint);
        set(&mut vm.space, waypoint, "Role", Value::Byte(self.inner.o.authority))?;
        set(&mut vm.space, waypoint, "WorldInfo", Value::Object(Some(self.inner.o.world_info)))?;
        self.run(vm, |vm| call_by_name(vm, waypoint, "PostBeginPlay", Vec::new()).map(|_| ()))?;
        Ok(true)
    }

    /// The actor of the world's list made from export `path` of package `package` (the map route), if any: each
    /// placed actor's own export origin, its package's name and the export at that index read from the package the
    /// store already holds. Nothing is loaded.
    fn placed_actor(&self, vm: &Vm, package: &PackageName, path: &str) -> Result<Option<ObjRef>, MissionError> {
        let Some(actors) = self.inner.actors.as_ref().and_then(Weak::upgrade) else {
            return Err(data("mission script bridge: the map world's actors are gone".to_string()));
        };
        let list = actors.try_borrow().map_err(|_| BehaviorError::Vm(VmError::ServiceBorrowed("Actors")))?.list().to_vec();
        // The export is resolved once per matching cached package (review r2 of #571, item 1), then each actor's origin
        // index is compared with it.
        let mut resolved: DetMap<ow_package::package::PackageId, Option<i32>> = DetMap::new();
        for a in list {
            let Origin::Export { package: id, index } = vm.space.heap.get(a)?.origin else {
                continue;
            };
            let wanted = match resolved.get(&id) {
                Some(w) => *w,
                None => {
                    let held = vm.defs.packages().get(id);
                    let w = if held.name.eq_ignore_ascii_case(package.as_str()) { held.find_export(path)? } else { None };
                    resolved.insert(id, w);
                    w
                }
            };
            if wanted == Some(index) {
                return Ok(Some(a));
            }
        }
        Ok(None)
    }

    pub fn has_waypoint(&self) -> bool {
        self.inner.state.borrow().waypoint.is_some()
    }

    /// Touch: the engine keeps the actor's `Touching` list and raises the script event once per overlapping pair (the
    /// host reports the overlap).
    pub fn touch(&self, vm: &mut Vm, who: Toucher) -> Result<(), MissionError> {
        let Some(waypoint) = self.inner.state.borrow().waypoint else {
            return Ok(());
        };
        let actor = self.pawn_for(vm, who)?;
        let mut touching = match get(&vm.space, waypoint, "Touching")? {
            Value::Array(a) => a.as_ref().clone(),
            _ => Vec::new(),
        };
        if touching.contains(&Value::Object(Some(actor))) {
            return Ok(());
        }
        touching.push(Value::Object(Some(actor)));
        set(&mut vm.space, waypoint, "Touching", Value::array(touching))?;
        self.run(vm, |vm| call_by_name(vm, waypoint, "Touch", vec![Value::Object(Some(actor))]).map(|_| ()))?;
        Ok(())
    }

    pub fn untouch(&self, vm: &mut Vm, who: Toucher) -> Result<(), MissionError> {
        let Some(waypoint) = self.inner.state.borrow().waypoint else {
            return Ok(());
        };
        let actor = self.pawn_for(vm, who)?;
        let Value::Array(items) = get(&vm.space, waypoint, "Touching")? else {
            return Ok(());
        };
        let mut items = items.as_ref().clone();
        let Some(at) = items.iter().position(|v| *v == Value::Object(Some(actor))) else {
            return Ok(());
        };
        items.remove(at);
        set(&mut vm.space, waypoint, "Touching", Value::array(items))?;
        let (class, state) = {
            let x = vm.space.heap.get(waypoint)?;
            (x.class, x.state)
        };
        if vm.find_method(class, "UnTouch", state)?.is_some() {
            self.run(vm, |vm| call_by_name(vm, waypoint, "UnTouch", vec![Value::Object(Some(actor))]).map(|_| ()))?;
        }
        Ok(())
    }

    /// The tracker's observer notifications reach the VM observers (a registered waypoint) as their
    /// `MissionReaction*` script events (arguments beyond the tracker are not passed).
    pub fn notify(&self, vm: &mut Vm, kind: Notification) -> Result<(), MissionError> {
        let name = match kind {
            Notification::LevelLoad => "MissionReactionLevelLoad",
            Notification::StatusChanged => "MissionReactionStatusChanged",
            Notification::ObjectiveSetChanged => "MissionReactionObjectiveSetChanged",
            Notification::ObjectiveUpdated => "MissionReactionObjectiveUpdated",
            Notification::ObjectiveCleared => "MissionReactionObjectiveCleared",
            Notification::ObjectiveComplete => "MissionReactionObjectiveComplete",
        };
        let observers = self.inner.state.borrow().observers.clone();
        let tracker = self.inner.o.tracker;
        for observer in observers {
            self.run(vm, |vm| call_by_name(vm, observer, name, vec![Value::Object(Some(tracker))]).map(|_| ()))?;
        }
        // Off (lane IMPL-BEHAVIOR-KERNEL-PASS2, the hub's ruling 2): then the kernel-registered conditions stored under
        // this mission, a separate list the walk above never reaches, are re-evaluated through the one verdict. The
        // bridge has changed its own state by then, so a refusal is marked "stopped after partial writes".
        if vm.parity == ParityMode::Off {
            let mission = self.inner.mission.path().to_string();
            ow_behavior::kernel::natives::reevaluate_conditions(vm, &mission).map_err(|e| match e {
                VmError::NotYet(n) => VmError::NotYet(n.after_partial_writes()),
                other => other,
            })?;
        }
        Ok(())
    }

    /// Runs a script behavior's `ApplyBehaviorToContext` on the VM with `context` as its `ContextObject` (`None`: the
    /// C++ null context, which the Fire slice passes for the dummy's objective behavior; seam of lane W6-FIRE, decision
    /// 2026-11-16-38).
    pub fn apply_behavior(&self, vm: &mut Vm, behavior: ObjRef, context: Option<ObjRef>) -> Result<(), MissionError> {
        self.run(vm, |vm| {
            call_by_name(vm, behavior, "ApplyBehaviorToContext", vec![Value::Object(context)]).map(|_| ())
        })
    }

    // ---- the report ----------------------------------------------------------------------------------------------

    /// The bridge's report as `--mission-run` prints it: the controller's own record of the mission, every `ExpEarn`
    /// call, the stubs the script reached and the VM notes.
    pub fn report_json(&self, vm: &mut Vm) -> Result<String, MissionError> {
        let q = ow_core::fmt::json_quote;
        let earned = self
            .exp_earned()
            .iter()
            .map(|e| format!("{{\"amount\":{},\"source\":{},\"type\":{}}}", e.amount, e.source, e.exp_type))
            .collect::<Vec<_>>()
            .join(",");
        let stubs = self.stubs().iter().map(|l| q(l)).collect::<Vec<_>>().join(",");
        let notes = self.notes().iter().map(|l| q(l)).collect::<Vec<_>>().join(",");
        Ok(format!(
            "{{\"player_status\":{},\"needs_rewards\":{},\"player_level\":{},\"experience_pool\":{},\
             \"interaction_distance\":{},\"exp_earned\":[{}],\"stubs\":[{}],\"notes\":[{}]}}",
            self.controller_status(vm)?,
            self.controller_needs_rewards(vm)?,
            self.player_level(vm)?,
            ow_core::fmt::fmt_ostream(f64::from(self.experience_pool())),
            ow_core::fmt::fmt_ostream(f64::from(self.player_interaction_distance(vm)?)),
            earned,
            stubs,
            notes
        ))
    }
}

/// `director.<name>(out Missions)`: the missions the list script put in its out array.
fn director_list(vm: &mut Vm, director: ObjRef, name: &str) -> Result<Vec<Value>, MissionError> {
    let (class, state) = {
        let x = vm.space.heap.get(director)?;
        (x.class, x.state)
    };
    let f = vm
        .find_method(class, name, state)?
        .ok_or_else(|| data(format!("mission script bridge: Marcus has no {name}")))?;
    let result = vm.call(f, Some(director), vec![Value::array(Vec::new())])?;
    Ok(result
        .outs
        .first()
        .and_then(|v| v.elements())
        .map(<[Value]>::to_vec)
        .unwrap_or_default())
}

#[cfg(test)]
mod tests;
