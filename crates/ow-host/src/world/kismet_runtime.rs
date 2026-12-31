//! Unified VM-native, multi-sublevel, zero-map-hardcoded UE3/Gearbox Kismet runtime (`ParityMode::Off` only).
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Phase 2B implementation over `ow_world::World::game_sequences()`,
//! `ow_world::world::LevelSequenceBringup`, `ow_world::world::add_tick_hook`, [`super::matinee::MatineeRuntime`],
//! and [`ow_mission::dialog::DialogSystem`].
//!
//! **UNVERIFIED status:** All live Kismet execution rules, variable reads/writes, Matinee impulse routing, dialog
//! trigger fallbacks, and structured command emissions here remain **UNVERIFIED** against the running
//! `Borderlands2.exe`.
//!
//! **`ParityMode::Reference` invariance:** Installing or ticking [`KismetRuntime`] refuses `ParityMode::Reference`
//! write-free and load-free with `NotYet::not_ported`.

use std::cell::RefCell;
use std::cmp::Ordering;
use std::collections::{BinaryHeap, VecDeque};
use std::rc::Rc;

use ow_core::rand::{CrtStream, Rand15};
use ow_core::units::Rotator;
use ow_core::{DetMap, DetSet, NotYet, ParityMode};
use ow_mission::dialog::{AkEventInfo, DialogSystem, Handle as DialogHandle, Line as DialogLine, read_ak_event_info};
use ow_mission::kismet::{
    KismetAiCommand, KismetCameraFadeState, KismetDialogCommand, KismetDoorCommand, KismetMissionCommand,
    KismetPopulationCommand, KismetRuntimeDiagnostics, MAX_KISMET_IMPULSES_PER_TICK,
};
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{ClassId, ObjRef, PropAddr};
use ow_object::layout::PropKind;
use ow_object::value::{StructValue, Value};
use ow_package::PackageId;
use ow_vm::api::Vm;
use ow_vm::error::VmError;
use ow_world::world::{GameSequences, SequenceBringupEvent, World, add_tick_hook, set_level_sequence_bringup};

use super::matinee::{
    self, EXTERNAL_VARIABLE_CLASS, Input as MatineeInput, MatineePresentationFrame, MatineeRuntime,
    NAMED_VARIABLE_CLASS, OBJECT_LIST_VARIABLE_CLASS, OBJECT_VOLUME_VARIABLE_CLASS, PLAYER_VARIABLE_CLASS,
};
use super::{OBJECT_VARIABLE_CLASS, field, read, rotator_of, vector_of};

/// Record cited by `NotYet` refusals emitted by this module.
pub const RECORD: &str = "NATIVE_KISMET_MATINEE.md; NATIVE_MISSION_DISPATCH.md (A4); NATIVE_DIALOG.md";

/// Key under which `KismetRuntime` registers its Off-only per-tick hook on `ow-world`.
pub const KISMET_TICK_HOOK_KEY: &str = "ow-host::kismet";

/// Synthetic event input sentinel: an entered `SequenceEvent` fires its outputs directly.
const EVENT_ALL_OUTPUTS: i32 = -1;
/// Specific output index encoded as `-(output_idx + 2)` when an event activates a subset of outputs
/// (e.g. `SeqEvent_LevelLoaded` firing `"Loaded and Visible"` / `"Beginning of Level"` without `"Level Unloaded"`).
const EVENT_SINGLE_OUTPUT_BASE: i32 = -2;

/// Maximum depth when walking nested `Engine.Sequence` trees or dialog node chains (cycle guard).
const MAX_GRAPH_DEPTH: usize = 32;

/// Maximum total visited nodes during one `GearboxDialogGroup` walk (defense against dense graphs).
pub const MAX_DIALOG_WALK_NODES: usize = 256;

/// Maximum per-tick executions allowed for any single Kismet op `ObjRef` before breaking a tight cycle or
/// re-entrant burst (`UNVERIFIED` host cycle/burst guard). Defaults to [`MAX_KISMET_IMPULSES_PER_TICK`] so
/// default cycle handling preserves the global per-tick impulse budget; callers may lower it via
/// [`KismetRuntime::with_max_op_pulses_per_tick`] to break a looping op without starving unrelated ops.
pub const MAX_KISMET_OP_PULSES_PER_TICK: usize = MAX_KISMET_IMPULSES_PER_TICK;

/// Maximum active DFS dispatch stack depth retained per tick (`UNVERIFIED` host depth cap).
pub const MAX_KISMET_DISPATCH_DEPTH: usize = 64;

/// Maximum queued pending input pulses buffered on any single Kismet op (`UNVERIFIED` host queue cap).
pub const MAX_PENDING_INPUTS_PER_OP: usize = 64;

/// Maximum deferred Matinee-to-Kismet callbacks drained in a single tick (`UNVERIFIED` host burst cap).
pub const MAX_MATINEE_CALLBACKS_PER_TICK: usize = 256;

/// Maximum queued delayed Kismet impulses retained simultaneously (prevents unbounded growth).
pub const MAX_DELAYED_IMPULSES: usize = 1024;

/// Maximum concurrent active latent Kismet ops (`Delay`, `Dialog`, `CameraFade`).
pub const MAX_LATENT_OPS: usize = 512;

/// Maximum buffered commands per frame output queue (evicts oldest with diagnostic counter when full).
pub const MAX_FRAME_COMMANDS: usize = 256;

/// Maximum timer/delay/fade duration accepted by Kismet timers (seconds; prevents `INFINITY` stalls).
pub const MAX_KISMET_TIMER_SEC: f64 = 3600.0;

/// Minimum/maximum cooked `AkEvent` duration honored by `DialogSystem`'s timed player (seconds).
const MIN_DIALOG_PLAYER_DURATION_SEC: f64 = 0.1;
const MAX_DIALOG_PLAYER_DURATION_SEC: f64 = 60.0;

/// Fallback line duration (seconds) when a triggered dialog `AkEvent` carries neither `MaxDuration` nor
/// `MinDuration` and no external audio duration callback is wired (**UNVERIFIED**).
const DEFAULT_KISMET_DIALOG_DURATION_SEC: f32 = 1.5;

/// Clamps any timer/delay/fade duration to a finite `[0.0, MAX_KISMET_TIMER_SEC]` range.
#[inline]
fn sanitize_timer_sec(val: f64) -> f64 {
    if val.is_finite() {
        val.clamp(0.0, MAX_KISMET_TIMER_SEC)
    } else {
        0.0
    }
}

/// Pushes an entry into a bounded frame queue, evicting the oldest entry and recording a diagnostic if full.
fn push_bounded_cmd<T>(
    queue: &mut VecDeque<T>,
    diag: &mut KismetRuntimeDiagnostics,
    overflow_label: &str,
    item: T,
) {
    if queue.len() >= MAX_FRAME_COMMANDS {
        queue.pop_front();
        diag.record_error(overflow_label);
    }
    queue.push_back(item);
}

/// Training prompt emitted by `Engine.SeqAct_DisplayTrainingMessage` / `WillowSeqAct_DisplayTrainingMessage`
/// (`UNVERIFIED` in game).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct KismetTrainingMessageCommand {
    pub op_class: String,
    pub op_name: String,
    pub title: Option<String>,
    pub message: Option<String>,
    pub duration_sec: Option<f32>,
}

/// Dynamic collision enable/disable toggle emitted by `Engine.SeqAct_Toggle` or `Engine.SeqAct_ChangeCollision`
/// targeting a `DynamicBlockingVolume` / `BlockingVolume` actor (`UNVERIFIED` in game).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct KismetCollisionToggleCommand {
    pub op_class: String,
    pub op_name: String,
    pub actor_path: String,
    pub enabled: bool,
}

/// Camera fade invocation command emitted whenever `Engine.SeqAct_CameraFade` executes (`UNVERIFIED` in game).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct KismetCameraFadeCommand {
    pub op_class: String,
    pub op_name: String,
    pub state: KismetCameraFadeState,
}

/// Actor attachment command emitted by `Engine.SeqAct_AttachToActor` (`UNVERIFIED` in game).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct KismetAttachmentCommand {
    pub target_actor: String,
    pub parent_actor: String,
    pub bone_or_socket: Option<String>,
    pub detach: bool,
}

/// Instance-data switch command emitted by `WillowGame.Behavior_ChangeInstanceDataSwitch` inside
/// `SeqAct_ApplyBehavior` (e.g. `ClaptrapIntro`'s `ShovelSwitch = 1 -> 0`; `UNVERIFIED` in game).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct KismetSwitchCommand {
    pub actor_path: String,
    pub switch_name: String,
    pub new_value: i32,
}

/// Scalar material parameter command emitted by `Engine.SeqAct_SetMatInstScalarParam` (`UNVERIFIED` in game).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct KismetMaterialScalarCommand {
    pub op_class: String,
    pub op_name: String,
    pub material_path: Option<String>,
    pub param_name: String,
    pub value: f32,
}

/// Camera shake / camera animation command emitted by `GearboxFramework.GearboxSeqAct_CameraShake` or
/// `Engine.SeqAct_PlayCameraAnim` (`UNVERIFIED` in game).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct KismetCameraShakeCommand {
    pub op_class: String,
    pub op_name: String,
    pub asset_path: Option<String>,
    pub scale: f32,
    pub targets: Vec<String>,
}

/// Movie playback / movie-texture control command emitted by `WillowGame.SeqAct_PlayBinkMovie` or
/// `Engine.SeqAct_ControlMovieTexture` (`UNVERIFIED` in game).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct KismetMovieCommand {
    pub op_class: String,
    pub op_name: String,
    pub movie_name: Option<String>,
    pub action: String,
}

/// One frame's drained Kismet + Matinee presentation and gameplay command outputs (`Send` across threads).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct KismetFrameOutputs {
    pub matinee_presentation: MatineePresentationFrame,
    pub dialogs: Vec<KismetDialogCommand>,
    pub camera_fade: Option<KismetCameraFadeState>,
    pub camera_fade_cmds: Vec<KismetCameraFadeCommand>,
    pub training_messages: Vec<KismetTrainingMessageCommand>,
    pub collision_toggles: Vec<KismetCollisionToggleCommand>,
    pub population_cmds: Vec<KismetPopulationCommand>,
    pub ai_cmds: Vec<KismetAiCommand>,
    pub mission_cmds: Vec<KismetMissionCommand>,
    pub door_cmds: Vec<KismetDoorCommand>,
    /// Bounded `(actor_path, visible)` updates emitted by `SeqAct_ToggleHidden` and
    /// `MatineeRuntime`'s `InterpTrackVisibility` (`true` = visible, `false` = hidden; `UNVERIFIED`).
    pub visibility_overrides: Vec<(String, bool)>,
    /// Bounded attachment commands emitted by `Engine.SeqAct_AttachToActor` (`UNVERIFIED`).
    pub attachment_cmds: Vec<KismetAttachmentCommand>,
    /// Bounded instance-data switch updates emitted by `Behavior_ChangeInstanceDataSwitch` (`UNVERIFIED`).
    pub switch_cmds: Vec<KismetSwitchCommand>,
    /// Bounded material scalar parameter updates emitted by `Engine.SeqAct_SetMatInstScalarParam` (`UNVERIFIED`).
    pub material_scalar_cmds: Vec<KismetMaterialScalarCommand>,
    /// Bounded camera shake / camera anim commands emitted by `GearboxSeqAct_CameraShake` / `SeqAct_PlayCameraAnim`
    /// (`UNVERIFIED`).
    pub camera_shake_cmds: Vec<KismetCameraShakeCommand>,
    /// Bounded movie playback/control commands emitted by `SeqAct_PlayBinkMovie` / `SeqAct_ControlMovieTexture`
    /// (`UNVERIFIED`).
    pub movie_cmds: Vec<KismetMovieCommand>,
    /// Active cinematic mode state toggled by `Engine.SeqAct_ToggleCinematicMode` (`UNVERIFIED`).
    pub cinematic_mode: Option<bool>,
    /// Active player input lock state toggled by `Engine.SeqAct_ToggleInput` (`UNVERIFIED`).
    pub input_locked: Option<bool>,
    /// Active god-mode state toggled by `Engine.SeqAct_ToggleGodMode` (`UNVERIFIED`).
    pub god_mode: Option<bool>,
    pub diagnostics: KismetRuntimeDiagnostics,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FloatArithOp {
    Add,
    Sub,
    Mul,
    Div,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum IntArithOp {
    Add,
    Sub,
    Mul,
    Div,
}

#[derive(Debug, Clone)]
struct DelayedImpulse {
    due: f64,
    order: u64,
    op: ObjRef,
    input: i32,
    from_level_startup: bool,
}

impl PartialEq for DelayedImpulse {
    fn eq(&self, other: &Self) -> bool {
        self.due.total_cmp(&other.due) == Ordering::Equal && self.order == other.order
    }
}

impl Eq for DelayedImpulse {}

impl PartialOrd for DelayedImpulse {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for DelayedImpulse {
    /// Min-heap ordering: earliest `due`, tie-broken by lowest `order`, pops first from `BinaryHeap`.
    fn cmp(&self, other: &Self) -> Ordering {
        other
            .due
            .total_cmp(&self.due)
            .then_with(|| other.order.cmp(&self.order))
    }
}

#[derive(Debug, Clone)]
enum LatentOp {
    Delay {
        op: ObjRef,
        remaining_sec: f64,
        paused: bool,
        output_idx: usize,
        from_level_startup: bool,
    },
    Dialog {
        op: ObjRef,
        handle: Option<DialogHandle>,
        remaining_sec: Option<f64>,
        finish_output_idx: usize,
    },
    CameraFade {
        op: ObjRef,
        state: KismetCameraFadeState,
    },
}

#[derive(Debug, Clone)]
struct CapturedDialogLine {
    ak_event_id: Option<u32>,
    event_name: String,
    speaker_hint: Option<String>,
    is_echo: bool,
    output_delay_sec: f32,
    group_path: Option<String>,
    tag_path: Option<String>,
}

/// Save-hydration context installed on [`KismetRuntime`] before its first tick so a mid-chapter
/// `Continue` reload suppresses fresh-entry `SeqEvent_LevelStartup` / opening cinematic `Dialog`,
/// `CameraFade`, `ToggleCinematicMode`, and `ToggleInput` outputs while still permitting active
/// mission remote events and interactive objective triggers (**UNVERIFIED** host reload guard).
#[derive(Debug, Clone, Default)]
pub struct ReloadHydrationContext {
    pub is_mid_chapter_reload: bool,
    pub map_name: String,
    pub completed_missions: DetSet<String>,
    pub active_missions: DetSet<String>,
    pub story_flags: DetSet<String>,
}

impl ReloadHydrationContext {
    /// Builds a [`ReloadHydrationContext`] from a map name and saved [`ow_save::CampaignSaveState`].
    /// Returns `is_mid_chapter_reload == true` whenever the save has progressed past initial arrival
    /// on the target map (`Glacial_P` past `FLAG_HUD_BOOTED`/Eye-Rip/first-gun, or `SouthernShelf_P` /
    /// `Ice_P` / `Sanctuary_P` with saved progress on that map; **UNVERIFIED**).
    pub fn from_campaign_save(map_name: &str, campaign: &ow_save::CampaignSaveState) -> Self {
        let lower = map_name.trim().to_ascii_lowercase();
        let leaf = lower.rsplit(['/', '\\']).next().unwrap_or(&lower);
        let stem = leaf.strip_suffix(".upk").unwrap_or(leaf);
        let is_mid_chapter_reload = if campaign.is_default_empty() {
            false
        } else {
            match stem {
                "glacial_p" | "glacial" | "glacialintro_p" => {
                    campaign.has_story_flag(ow_save::campaign::FLAG_HUD_BOOTED)
                        || campaign.has_story_flag("claptrap_eye_rip_completed")
                        || campaign.has_story_flag("got_first_gun")
                        || campaign.has_story_flag(ow_save::campaign::FLAG_FIRST_GUN_LOOTED)
                        || campaign.has_story_flag("glacial_gate_unlocked")
                        || campaign.has_story_flag(ow_save::campaign::FLAG_KNUCKLE_DRAGGER_DEFEATED)
                        || campaign.has_story_flag("claptrap_eye_picked_up")
                        || campaign.has_story_flag(ow_save::campaign::FLAG_CLAPTRAP_EYE_RETURNED)
                        || campaign.has_story_flag("glacial_exit_unlocked")
                        || campaign.is_boss_defeated("knuckle_dragger")
                }
                "southernshelf_p" | "southernshelf" => {
                    campaign.has_story_flag("ep2_arrival_vo_played")
                        || campaign.has_story_flag("liars_berg_cleared")
                        || campaign.has_story_flag("hammerlock_met")
                        || campaign.has_story_flag(ow_save::campaign::FLAG_LIARS_BERG_POWER_ON)
                        || campaign.has_story_flag(ow_save::campaign::FLAG_BOOM_BEWM_DEFEATED)
                        || campaign.has_story_flag("flynt_elevator_activated")
                        || campaign.has_story_flag(ow_save::campaign::FLAG_CAPTAIN_FLYNT_DEFEATED)
                        || campaign.has_story_flag("southern_shelf_exit_unlocked")
                        || campaign.is_boss_defeated("boom_bewm")
                        || campaign.is_boss_defeated("captain_flynt")
                }
                "ice_p" | "ice" => {
                    campaign.has_story_flag("ep3_arrival_vo_played")
                        || campaign.has_story_flag(ow_save::campaign::FLAG_CATCH_A_RIDE_ACTIVATED)
                        || campaign.has_story_flag("reiss_bandits_defeated")
                        || campaign.has_story_flag(ow_save::campaign::FLAG_POWER_CORE_COLLECTED)
                        || campaign.has_story_flag(ow_save::campaign::FLAG_SANCTUARY_GATE_POWERED)
                        || campaign.has_story_flag(ow_save::campaign::FLAG_SANCTUARY_POWER_CORE_INSTALLED)
                        || campaign.has_story_flag(ow_save::campaign::FLAG_ICE_SANCTUARY_GATE_UNLOCKED)
                }
                "sanctuary_p" | "sanctuary" => {
                    campaign.has_story_flag("sanctuary_arrival_vo_played")
                        || campaign.has_story_flag("sanctuary_arrival_free_roam_ready")
                        || campaign.has_story_flag("sanctuary_arrival_open_gate")
                        || campaign.has_story_flag("sanctuary_arrival_welcome")
                        || campaign.has_story_flag("sanctuary_arrival_hq_entered")
                }
                _ => !campaign.story_flags.is_empty() || !campaign.mission_progress.is_empty(),
            }
        };

        let mut completed_missions = DetSet::new();
        let mut active_missions = DetSet::new();
        for (id, rec) in &campaign.mission_progress {
            match rec.status {
                ow_save::MissionSaveStatus::Completed => {
                    completed_missions.insert(id.to_ascii_lowercase());
                }
                ow_save::MissionSaveStatus::Active | ow_save::MissionSaveStatus::ReadyToTurnIn => {
                    active_missions.insert(id.to_ascii_lowercase());
                }
                _ => {}
            }
        }
        let story_flags: DetSet<String> = campaign
            .story_flags
            .iter()
            .map(|f| f.to_ascii_lowercase())
            .collect();

        Self {
            is_mid_chapter_reload,
            map_name: map_name.to_string(),
            completed_missions,
            active_missions,
            story_flags,
        }
    }
}

/// VM service wrapper exposing [`KismetRuntime`] to native/host callers via `vm.service::<KismetRuntimeService>()`.
pub struct KismetRuntimeService {
    pub runtime: Rc<RefCell<KismetRuntime>>,
}

/// Unified VM-native multi-sublevel Kismet runtime (`ParityMode::Off` only; UNVERIFIED in game).
pub struct KismetRuntime {
    matinee: Rc<RefCell<MatineeRuntime>>,
    dialog_pkg: Option<PackageId>,
    dialog: DialogSystem,
    captured_dialog_lines: Rc<RefCell<Vec<CapturedDialogLine>>>,
    /// Mid-chapter reload hydration context suppressing fresh-entry `LevelStartup` cinematics.
    reload_hydration: ReloadHydrationContext,
    /// True while dispatching an impulse chain rooted at `SeqEvent_LevelStartup` / `LevelLoaded`.
    current_impulse_from_level_startup: bool,
    /// Pending lifecycle flags queued by `LevelSequenceBringup` during map bring-up and drained on tick 1.
    pending_begin_play: bool,
    match_started_notified: bool,
    pending_level_startup: bool,
    pending_level_beginning: bool,
    pending_level_loaded: bool,
    startup_events_fired: bool,
    /// Indexed sequence graph across all loaded levels and nested sub-sequences.
    sequences: DetSet<ObjRef>,
    ops: DetSet<ObjRef>,
    op_classes: DetMap<ObjRef, String>,
    op_outer: DetMap<ObjRef, ObjRef>,
    sub_sequences_by_name: DetMap<String, Vec<ObjRef>>,
    level_loaded_events: Vec<ObjRef>,
    level_startup_events: Vec<ObjRef>,
    remote_events: DetMap<String, Vec<ObjRef>>,
    mission_remote_events: DetMap<String, Vec<ObjRef>>,
    custom_events: DetMap<String, Vec<ObjRef>>,
    sequence_activated_events: DetMap<ObjRef, Vec<(String, ObjRef)>>,
    events_by_originator: DetMap<ObjRef, Vec<ObjRef>>,
    vars_by_seq_and_name: DetMap<(ObjRef, String), Vec<ObjRef>>,
    /// Execution state.
    now: f64,
    order: u64,
    stack: Vec<ObjRef>,
    pending_inputs: DetMap<ObjRef, VecDeque<(i32, bool)>>,
    collected: Vec<(ObjRef, i32, bool)>,
    delayed_queue: BinaryHeap<DelayedImpulse>,
    pending_matinee_callbacks: VecDeque<(ObjRef, String)>,
    latent_ops: Vec<LatentOp>,
    /// Per-event activation bookkeeping (`TriggerCount` & `LastTriggerTime`) for events without heap slots.
    event_trigger_counts: DetMap<ObjRef, i32>,
    event_last_trigger_time: DetMap<ObjRef, f64>,
    /// Per-op runtime state for `SeqAct_Switch` / `SeqAct_Gate` / `SeqAct_AndGate`.
    switch_cursor: DetMap<ObjRef, usize>,
    gate_open: DetMap<ObjRef, bool>,
    gate_close_count: DetMap<ObjRef, i32>,
    and_gate_fired_inputs: DetMap<ObjRef, DetSet<i32>>,
    /// Active camera fade state (persists while fading or `hold_when_finished`).
    active_camera_fade: Option<KismetCameraFadeState>,
    /// Lazily discovered `GearboxDialogGroup` exports across loaded packages for talker-owned `TriggerDialog`
    /// lookups when no explicit `Group` property is set on the op (cached once per runtime; UNVERIFIED).
    discovered_dialog_groups: Option<Vec<ObjRef>>,
    /// Per-frame output command queues drained into `GameplayStepReply` (bounded by [`MAX_FRAME_COMMANDS`]).
    frame_dialogs: VecDeque<KismetDialogCommand>,
    frame_camera_fade_cmds: VecDeque<KismetCameraFadeCommand>,
    frame_training_messages: VecDeque<KismetTrainingMessageCommand>,
    frame_collision_toggles: VecDeque<KismetCollisionToggleCommand>,
    frame_population_cmds: VecDeque<KismetPopulationCommand>,
    frame_ai_cmds: VecDeque<KismetAiCommand>,
    frame_mission_cmds: VecDeque<KismetMissionCommand>,
    frame_door_cmds: VecDeque<KismetDoorCommand>,
    frame_visibility_overrides: VecDeque<(String, bool)>,
    frame_attachment_cmds: VecDeque<KismetAttachmentCommand>,
    frame_switch_cmds: VecDeque<KismetSwitchCommand>,
    frame_material_scalar_cmds: VecDeque<KismetMaterialScalarCommand>,
    frame_camera_shake_cmds: VecDeque<KismetCameraShakeCommand>,
    frame_movie_cmds: VecDeque<KismetMovieCommand>,
    cinematic_mode: Option<bool>,
    input_locked: Option<bool>,
    god_mode: Option<bool>,
    /// Bounded runtime telemetry.
    diagnostics: KismetRuntimeDiagnostics,
    /// Per-op per-tick execution pulse cap (`UNVERIFIED` cycle/burst guard).
    max_op_pulses_per_tick: usize,
    /// Active DFS stack depth cap (`UNVERIFIED` dispatch depth guard).
    max_dispatch_depth: usize,
    /// Count of op activations dropped because a single op hit `max_op_pulses_per_tick` in one tick (`UNVERIFIED`).
    op_pulse_cap_hits: u64,
    /// Count of stack pushes refused because `stack.len()` reached `max_dispatch_depth` (`UNVERIFIED`).
    dispatch_depth_cap_hits: u64,
    /// Count of pending inputs dropped because an op's input queue reached [`MAX_PENDING_INPUTS_PER_OP`] (`UNVERIFIED`).
    pending_inputs_dropped: u64,
    /// Optional execution trace (bounded to last 512 entries for debugging/tests).
    trace: VecDeque<String>,
}

impl std::fmt::Debug for KismetRuntime {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("KismetRuntime")
            .field("sequences", &self.sequences.len())
            .field("ops", &self.ops.len())
            .field("now", &self.now)
            .field("diagnostics", &self.diagnostics)
            .finish_non_exhaustive()
    }
}

fn build_dialog_system(
    dialog_pkg: Option<PackageId>,
    captured: Rc<RefCell<Vec<CapturedDialogLine>>>,
) -> DialogSystem {
    let mut dialog = DialogSystem::new(dialog_pkg);
    dialog.set_timed_line_player(move |line: &DialogLine| {
        let event_name = leaf_of(&line.ak_event).to_string();
        let speaker_hint = (!line.talker.is_empty()).then(|| leaf_of(&line.talker).to_string());
        let output_delay_sec = sanitize_timer_sec(line.output_delay) as f32;
        if let Ok(mut buf) = captured.try_borrow_mut() {
            buf.push(CapturedDialogLine {
                ak_event_id: line.ak_event_id,
                event_name,
                speaker_hint,
                is_echo: line.echo,
                output_delay_sec,
                group_path: (!line.group.is_empty()).then(|| line.group.clone()),
                tag_path: (!line.event_tag.is_empty()).then(|| line.event_tag.clone()),
            });
        }
        line.ak_event_duration
            .filter(|d| d.is_finite() && *d > 0.0)
            .map(|d| f64::from(d).clamp(MIN_DIALOG_PLAYER_DURATION_SEC, MAX_DIALOG_PLAYER_DURATION_SEC))
            .unwrap_or_else(|| f64::from(DEFAULT_KISMET_DIALOG_DURATION_SEC))
    });
    dialog
}

impl KismetRuntime {
    /// Creates a new `KismetRuntime` wrapping `matinee` (switching it into Kismet-driven mode) and a bridged
    /// [`DialogSystem`] for `dialog_pkg`.
    pub fn new(matinee: Rc<RefCell<MatineeRuntime>>, dialog_pkg: Option<PackageId>) -> Self {
        if let Ok(mut rt) = matinee.try_borrow_mut() {
            rt.set_kismet_driven(true);
        }
        let captured = Rc::new(RefCell::new(Vec::<CapturedDialogLine>::new()));
        let dialog = build_dialog_system(dialog_pkg, Rc::clone(&captured));
        Self {
            matinee,
            dialog_pkg,
            dialog,
            captured_dialog_lines: captured,
            reload_hydration: ReloadHydrationContext::default(),
            current_impulse_from_level_startup: false,
            pending_begin_play: false,
            match_started_notified: false,
            pending_level_startup: false,
            pending_level_beginning: false,
            pending_level_loaded: false,
            startup_events_fired: false,
            sequences: DetSet::new(),
            ops: DetSet::new(),
            op_classes: DetMap::new(),
            op_outer: DetMap::new(),
            sub_sequences_by_name: DetMap::new(),
            level_loaded_events: Vec::new(),
            level_startup_events: Vec::new(),
            remote_events: DetMap::new(),
            mission_remote_events: DetMap::new(),
            custom_events: DetMap::new(),
            sequence_activated_events: DetMap::new(),
            events_by_originator: DetMap::new(),
            vars_by_seq_and_name: DetMap::new(),
            now: 0.0,
            order: 0,
            stack: Vec::new(),
            pending_inputs: DetMap::new(),
            collected: Vec::new(),
            delayed_queue: BinaryHeap::new(),
            pending_matinee_callbacks: VecDeque::new(),
            latent_ops: Vec::new(),
            event_trigger_counts: DetMap::new(),
            event_last_trigger_time: DetMap::new(),
            switch_cursor: DetMap::new(),
            gate_open: DetMap::new(),
            gate_close_count: DetMap::new(),
            and_gate_fired_inputs: DetMap::new(),
            active_camera_fade: None,
            discovered_dialog_groups: None,
            frame_dialogs: VecDeque::new(),
            frame_camera_fade_cmds: VecDeque::new(),
            frame_training_messages: VecDeque::new(),
            frame_collision_toggles: VecDeque::new(),
            frame_population_cmds: VecDeque::new(),
            frame_ai_cmds: VecDeque::new(),
            frame_mission_cmds: VecDeque::new(),
            frame_door_cmds: VecDeque::new(),
            frame_visibility_overrides: VecDeque::new(),
            frame_attachment_cmds: VecDeque::new(),
            frame_switch_cmds: VecDeque::new(),
            frame_material_scalar_cmds: VecDeque::new(),
            frame_camera_shake_cmds: VecDeque::new(),
            frame_movie_cmds: VecDeque::new(),
            cinematic_mode: None,
            input_locked: None,
            god_mode: None,
            diagnostics: KismetRuntimeDiagnostics::default(),
            max_op_pulses_per_tick: MAX_KISMET_OP_PULSES_PER_TICK,
            max_dispatch_depth: MAX_KISMET_DISPATCH_DEPTH,
            op_pulse_cap_hits: 0,
            dispatch_depth_cap_hits: 0,
            pending_inputs_dropped: 0,
            trace: VecDeque::new(),
        }
    }

    /// Configures mid-chapter save-reload hydration context on this [`KismetRuntime`] BEFORE
    /// its first tick so fresh-entry `SeqEvent_LevelStartup` opening cinematics (`Dialog`,
    /// `CameraFade`, `ToggleCinematicMode`, `ToggleInput`) are suppressed while active mission
    /// remote events and interactive objective triggers stay active (`UNVERIFIED`).
    pub fn set_mid_chapter_reload(&mut self, ctx: ReloadHydrationContext) {
        self.reload_hydration = ctx;
    }

    /// Returns `true` when this [`KismetRuntime`] is configured for a mid-chapter save reload.
    pub fn is_mid_chapter_reload(&self) -> bool {
        self.reload_hydration.is_mid_chapter_reload
    }

    /// Borrows the installed [`ReloadHydrationContext`].
    pub fn reload_hydration(&self) -> &ReloadHydrationContext {
        &self.reload_hydration
    }

    /// Configures the per-op per-tick execution pulse cap (clamped to `>= 1`; `UNVERIFIED` host guard).
    pub fn with_max_op_pulses_per_tick(mut self, cap: usize) -> Self {
        self.max_op_pulses_per_tick = cap.max(1);
        self
    }

    /// Configures the active DFS dispatch stack depth cap (clamped to `>= 1`; `UNVERIFIED` host guard).
    pub fn with_max_dispatch_depth(mut self, cap: usize) -> Self {
        self.max_dispatch_depth = cap.max(1);
        self
    }

    /// Count of op activations dropped because a single op exceeded `max_op_pulses_per_tick` (`UNVERIFIED`).
    pub fn op_pulse_cap_hits(&self) -> u64 {
        self.op_pulse_cap_hits
    }

    /// Count of stack pushes refused because `stack.len()` reached `max_dispatch_depth` (`UNVERIFIED`).
    pub fn dispatch_depth_cap_hits(&self) -> u64 {
        self.dispatch_depth_cap_hits
    }

    /// Count of queued inputs dropped because an op reached [`MAX_PENDING_INPUTS_PER_OP`] (`UNVERIFIED`).
    pub fn pending_inputs_dropped(&self) -> u64 {
        self.pending_inputs_dropped
    }

    /// Resets all dynamic runtime state (clock, impulse stack/queues, delayed heap, latent ops, Matinee
    /// callbacks and `MatineeRuntime` state, `DialogSystem`, event trigger counts/timers, switch/gate/and-gate
    /// state, camera fade, cinematic/input/god modes, frame output queues, lifecycle flags, trace, diagnostics,
    /// and cycle/burst drop counters) for a clean map reload while keeping static indexed sequences intact
    /// (`UNVERIFIED` host helper).
    pub fn reset_runtime_state(&mut self) {
        if let Ok(mut rt) = self.matinee.try_borrow_mut() {
            rt.reset_runtime_state();
        }
        if let Ok(mut buf) = self.captured_dialog_lines.try_borrow_mut() {
            buf.clear();
        }
        self.dialog = build_dialog_system(self.dialog_pkg, Rc::clone(&self.captured_dialog_lines));
        self.pending_begin_play = false;
        self.match_started_notified = false;
        self.pending_level_startup = false;
        self.pending_level_beginning = false;
        self.pending_level_loaded = false;
        self.startup_events_fired = false;
        self.current_impulse_from_level_startup = false;
        self.now = 0.0;
        self.order = 0;
        self.stack.clear();
        self.pending_inputs.clear();
        self.collected.clear();
        self.delayed_queue.clear();
        self.pending_matinee_callbacks.clear();
        self.latent_ops.clear();
        self.event_trigger_counts.clear();
        self.event_last_trigger_time.clear();
        self.switch_cursor.clear();
        self.gate_open.clear();
        self.gate_close_count.clear();
        self.and_gate_fired_inputs.clear();
        self.active_camera_fade = None;
        self.frame_dialogs.clear();
        self.frame_camera_fade_cmds.clear();
        self.frame_training_messages.clear();
        self.frame_collision_toggles.clear();
        self.frame_population_cmds.clear();
        self.frame_ai_cmds.clear();
        self.frame_mission_cmds.clear();
        self.frame_door_cmds.clear();
        self.frame_visibility_overrides.clear();
        self.frame_attachment_cmds.clear();
        self.frame_switch_cmds.clear();
        self.frame_material_scalar_cmds.clear();
        self.frame_camera_shake_cmds.clear();
        self.frame_movie_cmds.clear();
        self.cinematic_mode = None;
        self.input_locked = None;
        self.god_mode = None;
        self.diagnostics = KismetRuntimeDiagnostics::default();
        self.op_pulse_cap_hits = 0;
        self.dispatch_depth_cap_hits = 0;
        self.pending_inputs_dropped = 0;
        self.trace.clear();
    }

    /// Performs a full map-travel reset: calls [`Self::reset_runtime_state`] and clears all cached sequence,
    /// op, variable, and dialog-group indices so no stale `ObjRef`s from a previous map survive travel
    /// (`UNVERIFIED` host helper).
    pub fn reset_for_map_travel(&mut self) {
        self.reset_runtime_state();
        self.sequences.clear();
        self.ops.clear();
        self.op_classes.clear();
        self.op_outer.clear();
        self.sub_sequences_by_name.clear();
        self.level_loaded_events.clear();
        self.level_startup_events.clear();
        self.remote_events.clear();
        self.mission_remote_events.clear();
        self.custom_events.clear();
        self.sequence_activated_events.clear();
        self.events_by_originator.clear();
        self.vars_by_seq_and_name.clear();
        self.discovered_dialog_groups = None;
    }

    pub fn matinee(&self) -> Rc<RefCell<MatineeRuntime>> {
        Rc::clone(&self.matinee)
    }

    pub fn diagnostics(&self) -> &KismetRuntimeDiagnostics {
        &self.diagnostics
    }

    pub fn now(&self) -> f64 {
        self.now
    }

    pub fn indexed_sequences(&self) -> &DetSet<ObjRef> {
        &self.sequences
    }

    pub fn indexed_ops(&self) -> &DetSet<ObjRef> {
        &self.ops
    }

    pub fn find_subsequences_by_name(&self, name: &str) -> Vec<ObjRef> {
        self.sub_sequences_by_name
            .get(&name.to_ascii_lowercase())
            .cloned()
            .unwrap_or_default()
    }

    /// Returns all indexed sequence names (both export names and `SequenceObject.ObjName` labels) in sorted order.
    pub fn indexed_sequence_names(&self) -> Vec<String> {
        self.sub_sequences_by_name.keys().cloned().collect()
    }

    pub fn trace(&self) -> &VecDeque<String> {
        &self.trace
    }

    pub fn active_camera_fade(&self) -> Option<&KismetCameraFadeState> {
        self.active_camera_fade.as_ref()
    }

    pub fn cinematic_mode(&self) -> Option<bool> {
        self.cinematic_mode
    }

    pub fn input_locked(&self) -> Option<bool> {
        self.input_locked
    }

    pub fn god_mode(&self) -> Option<bool> {
        self.god_mode
    }

    /// Seeds the active camera fade state before Kismet ticks run (e.g. seeding a held white `1.0` screen fade on
    /// new-game entry from `CharacterSelect` `FadeToWhite` so `SeqAct_CameraFade_2` inherits white cleanly),
    /// sanitizing non-finite floats cleanly (`UNVERIFIED` host guard).
    pub fn seed_camera_fade(&mut self, mut state: KismetCameraFadeState) {
        let clamp_alpha = |v: f32| if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 };
        state.alpha = clamp_alpha(state.alpha);
        state.from_alpha = clamp_alpha(state.from_alpha);
        state.to_alpha = clamp_alpha(state.to_alpha);
        state.duration_sec = sanitize_timer_sec(f64::from(state.duration_sec)) as f32;
        state.elapsed_sec = sanitize_timer_sec(f64::from(state.elapsed_sec)) as f32;
        for c in &mut state.color {
            if !c.is_finite() {
                *c = 0.0;
            }
        }
        self.active_camera_fade = Some(state);
    }

    /// Convenience helper that seeds a held full-white camera fade at `alpha` (`[0.0, 1.0]`).
    pub fn seed_white_camera_fade(&mut self, alpha: f32) {
        let a = if alpha.is_finite() { alpha.clamp(0.0, 1.0) } else { 1.0 };
        self.active_camera_fade = Some(KismetCameraFadeState {
            alpha: a,
            from_alpha: a,
            to_alpha: a,
            color: [1.0, 1.0, 1.0],
            duration_sec: 0.0,
            elapsed_sec: 0.0,
            hold_when_finished: true,
            fade_audio: false,
        });
    }

    fn push_trace(&mut self, line: String) {
        if self.trace.len() >= 512 {
            self.trace.pop_front();
        }
        self.trace.push_back(line);
    }

    fn drain_matinee_visibility_overrides(&mut self) {
        let vis = self
            .matinee
            .try_borrow_mut()
            .map(|mut rt| rt.drain_visibility_overrides())
            .unwrap_or_default();
        for entry in vis {
            push_bounded_cmd(
                &mut self.frame_visibility_overrides,
                &mut self.diagnostics,
                "frame_visibility_overrides_overflow",
                entry,
            );
        }
    }

    /// Drains all per-frame commands and pairs them with the latest `MatineePresentationFrame`, active camera fade,
    /// and a clone of `KismetRuntimeDiagnostics`.
    pub fn take_frame_outputs(&mut self) -> KismetFrameOutputs {
        self.drain_matinee_visibility_overrides();
        let matinee_presentation = self
            .matinee
            .try_borrow()
            .map(|rt| rt.last_presentation_frame().clone())
            .unwrap_or_default();
        let visibility_overrides: Vec<(String, bool)> =
            std::mem::take(&mut self.frame_visibility_overrides)
                .into_iter()
                .collect();
        KismetFrameOutputs {
            matinee_presentation,
            dialogs: std::mem::take(&mut self.frame_dialogs).into_iter().collect(),
            camera_fade: self.active_camera_fade.clone(),
            camera_fade_cmds: std::mem::take(&mut self.frame_camera_fade_cmds).into_iter().collect(),
            training_messages: std::mem::take(&mut self.frame_training_messages).into_iter().collect(),
            collision_toggles: std::mem::take(&mut self.frame_collision_toggles).into_iter().collect(),
            population_cmds: std::mem::take(&mut self.frame_population_cmds).into_iter().collect(),
            ai_cmds: std::mem::take(&mut self.frame_ai_cmds).into_iter().collect(),
            mission_cmds: std::mem::take(&mut self.frame_mission_cmds).into_iter().collect(),
            door_cmds: std::mem::take(&mut self.frame_door_cmds).into_iter().collect(),
            visibility_overrides,
            attachment_cmds: std::mem::take(&mut self.frame_attachment_cmds)
                .into_iter()
                .collect(),
            switch_cmds: std::mem::take(&mut self.frame_switch_cmds)
                .into_iter()
                .collect(),
            material_scalar_cmds: std::mem::take(&mut self.frame_material_scalar_cmds)
                .into_iter()
                .collect(),
            camera_shake_cmds: std::mem::take(&mut self.frame_camera_shake_cmds)
                .into_iter()
                .collect(),
            movie_cmds: std::mem::take(&mut self.frame_movie_cmds)
                .into_iter()
                .collect(),
            cinematic_mode: self.cinematic_mode,
            input_locked: self.input_locked,
            god_mode: self.god_mode,
            diagnostics: self.diagnostics.clone(),
        }
    }

    /// Discovers and recursively indexes all root sequences from the VM's `GameSequences` service (plus any extra
    /// root sequences passed in `extra_roots`). Safe to call repeatedly; already-indexed sequences are skipped.
    pub fn index_world_sequences(&mut self, vm: &mut Vm, extra_roots: &[ObjRef]) {
        let mut roots: Vec<ObjRef> = vm
            .service::<GameSequences>()
            .and_then(|gs| gs.try_borrow().ok().map(|g| g.list().to_vec()))
            .unwrap_or_default();
        for &r in extra_roots {
            if !roots.contains(&r) {
                roots.push(r);
            }
        }
        self.index_sequences(vm, &roots);
    }

    /// Recursively indexes `roots` (`Engine.Sequence`) and all nested `SequenceObjects[]` (`Engine.Sequence`,
    /// `SequenceOp`, `SequenceEvent`, `SequenceVariable`).
    pub fn index_sequences(&mut self, vm: &mut Vm, roots: &[ObjRef]) {
        for &root in roots {
            self.index_sequence_recursive(vm, root, 0);
        }
        self.diagnostics.sequences_indexed = self.sequences.len();
        self.diagnostics.ops_indexed = self.ops.len();
    }

    fn index_sequence_recursive(&mut self, vm: &mut Vm, seq: ObjRef, depth: usize) {
        if depth >= MAX_GRAPH_DEPTH || !self.sequences.insert(seq) {
            return;
        }
        let _ = vm.defs.ensure_loaded(&mut vm.space, seq);
        vm.log.extend(vm.defs.take_log());

        let seq_name = object_leaf_name(&vm.space, seq);
        if !seq_name.is_empty() {
            let entry = self
                .sub_sequences_by_name
                .entry(seq_name.to_ascii_lowercase())
                .or_default();
            if !entry.contains(&seq) {
                entry.push(seq);
            }
        }
        if let Some(obj_name) = read_text_prop(&vm.space, seq, "ObjName")
            .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("None"))
        {
            let entry = self
                .sub_sequences_by_name
                .entry(obj_name.to_ascii_lowercase())
                .or_default();
            if !entry.contains(&seq) {
                entry.push(seq);
            }
        }

        // Index the Sequence itself as an op so nested sequences can receive impulses.
        self.record_op_entry(vm, seq, vm.space.heap.get(seq).ok().and_then(|o| o.outer));

        let children: Vec<ObjRef> = match read(&vm.space, seq, "SequenceObjects") {
            Some(Value::Array(items)) => items
                .iter()
                .filter_map(|v| match v {
                    Value::Object(Some(r)) => Some(*r),
                    _ => None,
                })
                .collect(),
            _ => Vec::new(),
        };

        for child in children {
            let _ = vm.defs.ensure_loaded(&mut vm.space, child);
            vm.log.extend(vm.defs.take_log());
            let Ok(obj) = vm.space.heap.get(child) else {
                continue;
            };
            if obj.destroyed {
                continue;
            }
            let cls_id = obj.class;
            let cls_path = ow_attr::eval::class_path(&vm.space, child);
            let outer = obj.outer.unwrap_or(seq);

            if is_class_or_child(&vm.space, cls_id, &cls_path, "Engine.Sequence") {
                self.op_outer.insert(child, seq);
                self.index_sequence_recursive(vm, child, depth + 1);
                continue;
            }

            if is_class_or_child(&vm.space, cls_id, &cls_path, "Engine.SequenceVariable") {
                if let Some(var_name) = read_text_prop(&vm.space, child, "VarName")
                    .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("None"))
                {
                    let key = (seq, var_name.to_ascii_lowercase());
                    let list = self.vars_by_seq_and_name.entry(key).or_default();
                    if !list.contains(&child) {
                        list.push(child);
                    }
                }
                continue;
            }

            if is_class_or_child(&vm.space, cls_id, &cls_path, "Engine.SequenceOp") {
                self.record_op_entry(vm, child, Some(outer));
                self.index_event_metadata(vm, child, seq, cls_id, &cls_path);
            }
        }
    }

    fn record_op_entry(&mut self, vm: &Vm, op: ObjRef, outer: Option<ObjRef>) {
        if self.ops.insert(op) {
            let cls_path = ow_attr::eval::class_path(&vm.space, op);
            self.op_classes.insert(op, cls_path);
            if let Some(o) = outer {
                self.op_outer.insert(op, o);
            }
        }
    }

    fn index_event_metadata(&mut self, vm: &Vm, op: ObjRef, owning_seq: ObjRef, cls_id: ClassId, cls_path: &str) {
        if !is_class_or_child(&vm.space, cls_id, cls_path, "Engine.SequenceEvent") {
            return;
        }
        if is_class_or_child(&vm.space, cls_id, cls_path, "Engine.SeqEvent_LevelLoaded") {
            if !self.level_loaded_events.contains(&op) {
                self.level_loaded_events.push(op);
            }
        } else if is_class_or_child(&vm.space, cls_id, cls_path, "Engine.SeqEvent_LevelStartup") {
            if !self.level_startup_events.contains(&op) {
                self.level_startup_events.push(op);
            }
        } else if is_class_or_child(&vm.space, cls_id, cls_path, "Engine.SeqEvent_SequenceActivated") {
            let label = read_text_prop(&vm.space, op, "InputLabel").unwrap_or_default();
            let list = self.sequence_activated_events.entry(owning_seq).or_default();
            if !list.iter().any(|(_, existing)| *existing == op) {
                list.push((label, op));
            }
        } else if is_class_or_child(&vm.space, cls_id, cls_path, "WillowGame.WillowSeqEvent_MissionRemoteEvent")
            || cls_path.ends_with(".WillowSeqEvent_MissionRemoteEvent")
        {
            if let Some(name) = read_text_prop(&vm.space, op, "EventName")
                .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("None"))
            {
                let list = self.mission_remote_events.entry(name.to_ascii_lowercase()).or_default();
                if !list.contains(&op) {
                    list.push(op);
                }
            }
        } else if is_class_or_child(&vm.space, cls_id, cls_path, "WillowGame.WillowSeqEvent_CustomEvent")
            || cls_path.ends_with(".WillowSeqEvent_CustomEvent")
        {
            if let Some(name) = read_text_prop(&vm.space, op, "EventName")
                .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("None"))
            {
                let list = self.custom_events.entry(name.to_ascii_lowercase()).or_default();
                if !list.contains(&op) {
                    list.push(op);
                }
            }
        } else if is_class_or_child(&vm.space, cls_id, cls_path, "Engine.SeqEvent_RemoteEvent") {
            if let Some(name) = read_text_prop(&vm.space, op, "EventName")
                .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("None"))
            {
                let list = self.remote_events.entry(name.to_ascii_lowercase()).or_default();
                if !list.contains(&op) {
                    list.push(op);
                }
            }
        }

        if let Some(Value::Object(Some(originator))) = read(&vm.space, op, "Originator") {
            let list = self.events_by_originator.entry(originator).or_default();
            if !list.contains(&op) {
                list.push(op);
            }
        }
    }

    /// Handles `LevelSequenceBringup` callbacks (`BeginPlay` and `MatchStarted`). Queues level-load/startup events
    /// so they execute cleanly on the first world tick once the player pawn and `MatineeRuntime` are ready.
    pub fn on_bringup_event(&mut self, vm: &mut Vm, seqs: &[ObjRef], event: SequenceBringupEvent) {
        if vm.parity != ParityMode::Off {
            return;
        }
        self.index_world_sequences(vm, seqs);
        match event {
            SequenceBringupEvent::BeginPlay => {
                self.pending_begin_play = true;
            }
            SequenceBringupEvent::MatchStarted {
                activate_level_startup,
                activate_level_beginning,
                activate_level_loaded,
            } => {
                self.match_started_notified = true;
                self.pending_level_startup |= activate_level_startup;
                self.pending_level_beginning |= activate_level_beginning;
                self.pending_level_loaded |= activate_level_loaded;
            }
        }
    }

    // -----------------------------------------------------------------------------------------------------------
    // Public Event Firing APIs
    // -----------------------------------------------------------------------------------------------------------

    /// Fires all indexed `Engine.SeqEvent_LevelLoaded` events for `"Loaded and Visible"` and/or
    /// `"Beginning of Level"` (never `"Level Unloaded"`). Returns how many events were entered.
    pub fn fire_level_loaded(
        &mut self,
        vm: &mut Vm,
        loaded_and_visible: bool,
        beginning_of_level: bool,
    ) -> usize {
        if !loaded_and_visible && !beginning_of_level {
            return 0;
        }
        let events = self.level_loaded_events.clone();
        let mut fired = 0usize;
        for ev in events {
            if !self.check_event_activatable(vm, ev) {
                continue;
            }
            self.record_event_trigger(vm, ev, None);
            let mut matched_any = false;
            if loaded_and_visible
                && let Some(idx) = output_index_by_desc(&vm.space, ev, "Loaded and Visible").or_else(|| {
                    let desc0 = output_desc_of(&vm.space, ev, 0)?;
                    let is_unloaded = desc0.eq_ignore_ascii_case("Level Unloaded");
                    let is_beginning = desc0.eq_ignore_ascii_case("Beginning of Level");
                    (!is_unloaded && !is_beginning).then_some(0)
                })
            {
                self.queue_impulse_tagged(&vm.space, ev, EVENT_SINGLE_OUTPUT_BASE - idx as i32, true);
                matched_any = true;
            }
            if beginning_of_level
                && let Some(idx) = output_index_by_desc(&vm.space, ev, "Beginning of Level")
            {
                self.queue_impulse_tagged(&vm.space, ev, EVENT_SINGLE_OUTPUT_BASE - idx as i32, true);
                matched_any = true;
            }
            if matched_any {
                fired += 1;
            }
        }
        fired
    }

    /// Fires all indexed `Engine.SeqEvent_LevelStartup` events. Returns how many were entered.
    pub fn fire_level_startup(&mut self, vm: &mut Vm) -> usize {
        let events = self.level_startup_events.clone();
        let mut fired = 0usize;
        for ev in events {
            if self.try_enter_event_tagged(vm, ev, None, true) {
                fired += 1;
            }
        }
        fired
    }

    /// Fires all indexed `Engine.SeqEvent_RemoteEvent` events across all loaded sequences matching `event_name`
    /// (case-insensitive). Returns how many were entered.
    pub fn fire_remote_event(&mut self, vm: &mut Vm, event_name: &str, instigator: Option<ObjRef>) -> usize {
        let key = event_name.to_ascii_lowercase();
        let events = self.remote_events.get(&key).cloned().unwrap_or_default();
        let mut fired = 0usize;
        for ev in events {
            if self.try_enter_event(vm, ev, instigator) {
                fired += 1;
            }
        }
        fired
    }

    /// Fires all indexed `WillowGame.WillowSeqEvent_MissionRemoteEvent` events matching `event_name` (and optional
    /// `mission_path` matching `AssociatedMissionDefinition`). Returns how many were entered.
    pub fn fire_mission_remote_event(
        &mut self,
        vm: &mut Vm,
        mission_path: Option<&str>,
        event_name: &str,
        instigator: Option<ObjRef>,
    ) -> usize {
        let key = event_name.to_ascii_lowercase();
        let events = self.mission_remote_events.get(&key).cloned().unwrap_or_default();
        let mut fired = 0usize;
        for ev in events {
            if let Some(wanted_mission) = mission_path {
                let assoc = read(&vm.space, ev, "AssociatedMissionDefinition")
                    .and_then(|v| object_full_path_from_value(vm, &v));
                if !assoc.as_deref().is_some_and(|p| p.eq_ignore_ascii_case(wanted_mission)) {
                    continue;
                }
            }
            if self.try_enter_event(vm, ev, instigator) {
                let op_class = self.op_class_of(vm, ev);
                push_bounded_cmd(
                    &mut self.frame_mission_cmds,
                    &mut self.diagnostics,
                    "frame_mission_cmds_overflow",
                    KismetMissionCommand {
                        op_class,
                        op_name: object_leaf_name(&vm.space, ev),
                        action: "MissionRemoteEvent".to_string(),
                        mission_path: mission_path.map(str::to_string),
                        objective_name: None,
                        event_name: Some(event_name.to_string()),
                    },
                );
                fired += 1;
            }
        }
        fired
    }

    /// Fires all indexed `WillowGame.WillowSeqEvent_CustomEvent` events matching `event_name` (and optional
    /// `originator`). Returns how many were entered.
    pub fn fire_custom_event(
        &mut self,
        vm: &mut Vm,
        originator: Option<ObjRef>,
        event_name: &str,
        instigator: Option<ObjRef>,
    ) -> usize {
        let key = event_name.to_ascii_lowercase();
        let events = self.custom_events.get(&key).cloned().unwrap_or_default();
        let mut fired = 0usize;
        for ev in events {
            if let Some(orig) = originator {
                let ev_orig = match read(&vm.space, ev, "Originator") {
                    Some(Value::Object(Some(o))) => Some(o),
                    _ => None,
                };
                if ev_orig != Some(orig) {
                    continue;
                }
            }
            if self.try_enter_event(vm, ev, instigator) {
                fired += 1;
            }
        }
        fired
    }

    /// Host overlap API: fires `Engine.SeqEvent_Touch` events whose `Originator` is `actor` (`"Touched"` output).
    pub fn fire_touch_event(&mut self, vm: &mut Vm, actor: ObjRef, instigator: Option<ObjRef>) -> usize {
        self.fire_originator_event_class(vm, actor, "Engine.SeqEvent_Touch", Some("Touched"), instigator)
    }

    /// Host overlap API: fires `Engine.SeqEvent_Touch` (`"UnTouched"` output) and `Engine.SeqEvent_UnTouch` events
    /// whose `Originator` is `actor`.
    pub fn fire_untouch_event(&mut self, vm: &mut Vm, actor: ObjRef, instigator: Option<ObjRef>) -> usize {
        let a = self.fire_originator_event_class(vm, actor, "Engine.SeqEvent_Touch", Some("UnTouched"), instigator);
        let b = self.fire_originator_event_class(vm, actor, "Engine.SeqEvent_UnTouch", None, instigator);
        a + b
    }

    /// Host interaction API: fires `Engine.SeqEvent_Used` events whose `Originator` is `actor`.
    pub fn fire_used_event(&mut self, vm: &mut Vm, actor: ObjRef, instigator: Option<ObjRef>) -> usize {
        self.fire_originator_event_class(vm, actor, "Engine.SeqEvent_Used", None, instigator)
    }

    /// Host destruction API: fires `Engine.SeqEvent_Destroyed` events whose `Originator` is `actor`.
    pub fn fire_destroyed_event(&mut self, vm: &mut Vm, actor: ObjRef) -> usize {
        self.fire_originator_event_class(vm, actor, "Engine.SeqEvent_Destroyed", None, None)
    }

    /// Host combat death API: fires `Engine.SeqEvent_Death` events whose `Originator` is `actor`.
    pub fn fire_death_event(&mut self, vm: &mut Vm, actor: ObjRef, instigator: Option<ObjRef>) -> usize {
        self.fire_originator_event_class(vm, actor, "Engine.SeqEvent_Death", None, instigator)
    }

    fn fire_originator_event_class(
        &mut self,
        vm: &mut Vm,
        actor: ObjRef,
        class_path: &str,
        output_desc: Option<&str>,
        instigator: Option<ObjRef>,
    ) -> usize {
        let candidates = self.events_by_originator.get(&actor).cloned().unwrap_or_default();
        let mut fired = 0usize;
        for ev in candidates {
            let Ok(obj) = vm.space.heap.get(ev) else {
                continue;
            };
            let ev_cls = ow_attr::eval::class_path(&vm.space, ev);
            if !is_class_or_child(&vm.space, obj.class, &ev_cls, class_path) {
                continue;
            }
            if !self.check_event_activatable(vm, ev) {
                continue;
            }
            self.record_event_trigger(vm, ev, instigator);
            if let Some(desc) = output_desc {
                if let Some(idx) = output_index_by_desc(&vm.space, ev, desc) {
                    self.queue_impulse(&vm.space, ev, EVENT_SINGLE_OUTPUT_BASE - idx as i32);
                    fired += 1;
                }
            } else {
                self.queue_impulse(&vm.space, ev, EVENT_ALL_OUTPUTS);
                fired += 1;
            }
        }
        fired
    }

    /// Enters a nested `Engine.Sequence` directly by firing any child `SeqEvent_SequenceActivated` matching
    /// `input_label` (case-insensitive; empty `input_label` matches empty or first entry).
    pub fn activate_subsequence(&mut self, vm: &mut Vm, seq: ObjRef, input_label: &str) -> usize {
        if !self.sequences.contains(&seq) {
            self.index_sequence_recursive(vm, seq, 0);
            self.diagnostics.sequences_indexed = self.sequences.len();
            self.diagnostics.ops_indexed = self.ops.len();
        }
        let entries = self.sequence_activated_events.get(&seq).cloned().unwrap_or_default();
        let mut fired = 0usize;
        for (label, ev) in &entries {
            let matches = if input_label.is_empty() {
                label.is_empty() || label.eq_ignore_ascii_case("In")
            } else {
                label.eq_ignore_ascii_case(input_label)
            };
            if matches && self.try_enter_event(vm, *ev, None) {
                fired += 1;
            }
        }
        if fired == 0 && entries.len() == 1 && self.try_enter_event(vm, entries[0].1, None) {
            fired = 1;
        }
        fired
    }

    /// Queues an impulse on input `input_idx` of `op`.
    pub fn activate_op(&mut self, vm: &mut Vm, op: ObjRef, input_idx: i32) {
        self.queue_impulse(&vm.space, op, input_idx);
    }

    /// Fires the named output `desc` (case-insensitive) of `op`, collecting immediate targets and queuing delayed links.
    pub fn fire_named_output(&mut self, vm: &mut Vm, op: ObjRef, desc: &str) {
        if let Some(idx) = output_index_by_desc(&vm.space, op, desc) {
            self.fire_output_index(vm, op, idx);
        }
    }

    /// Fires output link `output_idx` of `op`.
    pub fn fire_output_index(&mut self, vm: &mut Vm, op: ObjRef, output_idx: usize) {
        let Some(Value::Array(outputs)) = read(&vm.space, op, "OutputLinks") else {
            return;
        };
        let Some(output) = outputs.get(output_idx).cloned() else {
            return;
        };
        if field_bool(&vm.space, &output, "bDisabled").unwrap_or(false) {
            return;
        }
        let output_delay = sanitize_timer_sec(field_f64(&vm.space, &output, "ActivateDelay").unwrap_or(0.0));
        let links: Vec<Value> = match field(&vm.space, &output, "Links") {
            Some(Value::Array(arr)) => arr.to_vec(),
            _ => Vec::new(),
        };
        for link in links {
            let Some(Value::Object(Some(target))) = field(&vm.space, &link, "LinkedOp").cloned() else {
                continue;
            };
            let input_idx = match field(&vm.space, &link, "InputLinkIdx") {
                Some(Value::Int(i)) => *i,
                _ => 0,
            };
            let _ = vm.defs.ensure_loaded(&mut vm.space, target);
            vm.log.extend(vm.defs.take_log());
            if !self.ops.contains(&target) {
                let outer = vm.space.heap.get(target).ok().and_then(|o| o.outer);
                self.record_op_entry(vm, target, outer);
            }
            let input_delay = sanitize_timer_sec(input_activate_delay(&vm.space, target, input_idx));
            let total_delay = sanitize_timer_sec(output_delay + input_delay);
            let from_startup = self.current_impulse_from_level_startup;
            if total_delay > 0.0 {
                self.push_delayed(self.now + total_delay, target, input_idx, from_startup);
            } else {
                self.collected.push((target, input_idx, from_startup));
            }
        }
    }

    // -----------------------------------------------------------------------------------------------------------
    // Main Per-Tick Loop
    // -----------------------------------------------------------------------------------------------------------

    /// Advances the Kismet runtime, nested sub-sequences, delayed impulses, latent ops, `MatineeRuntime`, and
    /// `DialogSystem` by `dt` seconds (`ParityMode::Off` only).
    pub fn tick(&mut self, vm: &mut Vm, dt: f32) -> Result<(), VmError> {
        if vm.parity != ParityMode::Off {
            return Err(NotYet::not_ported(
                "KismetRuntime::tick under ParityMode::Reference",
                RECORD,
            )
            .into());
        }
        if !(dt.is_finite() && dt >= 0.0) {
            return Err(VmError::Script {
                function: "KismetRuntime::tick".into(),
                message: format!("delta must be finite and not negative, got {dt}"),
            });
        }

        // Start a clean Matinee presentation frame for this tick.
        if let Ok(mut rt) = self.matinee.try_borrow_mut() {
            rt.clear_presentation_frame();
        }

        // Lazy-index world GameSequences[] if not yet indexed.
        if self.sequences.is_empty() {
            self.index_world_sequences(vm, &[]);
        }

        // Fire deferred bring-up events on the first tick once Maya + MatineeRuntime are installed.
        if !self.startup_events_fired && (self.pending_begin_play || self.match_started_notified) {
            self.startup_events_fired = true;
            if self.match_started_notified {
                if self.pending_level_loaded || self.pending_level_beginning {
                    self.fire_level_loaded(vm, self.pending_level_loaded, self.pending_level_beginning);
                }
                if self.pending_level_startup {
                    self.fire_level_startup(vm);
                }
            } else {
                self.fire_level_loaded(vm, true, true);
                self.fire_level_startup(vm);
            }
            self.pending_begin_play = false;
            self.pending_level_startup = false;
            self.pending_level_beginning = false;
            self.pending_level_loaded = false;
        }

        let dt_f64 = f64::from(dt);
        if self.now.is_finite() {
            self.now += dt_f64;
        } else {
            self.now = dt_f64;
        }

        let mut tick_steps = 0usize;
        let mut budget_exceeded_this_tick = false;
        let mut op_pulses: DetMap<ObjRef, usize> = DetMap::new();

        // 0. Drain deferred Matinee callbacks from a previous budget-exhausted tick (bounded per tick; UNVERIFIED).
        let mut drained_callbacks = 0usize;
        while drained_callbacks < MAX_MATINEE_CALLBACKS_PER_TICK
            && let Some((op, desc)) = self.pending_matinee_callbacks.pop_front()
        {
            drained_callbacks += 1;
            self.diagnostics.matinee_event_callbacks =
                self.diagnostics.matinee_event_callbacks.saturating_add(1);
            self.push_trace(format!("matinee(deferred) {} -> '{desc}'", object_leaf_name(&vm.space, op)));
            self.fire_named_output(vm, op, &desc);
        }

        // 1. Step DialogSystem (draining any chained lines emitted during tick) and latent Kismet ops.
        self.dialog.tick(dt_f64);
        self.drain_captured_dialog_lines();
        self.step_latent_ops(vm, dt_f64);

        // 2. Run queued & due impulses (DFS, strictly bounded by MAX_KISMET_IMPULSES_PER_TICK and per-op pulse cap).
        self.drain_impulses(vm, &mut tick_steps, &mut budget_exceeded_this_tick, &mut op_pulses);

        // 3. Tick MatineeRuntime and route any fired outputs (Completed, Reversed, InterpTrackEvent) straight back
        //    into Kismet on the same frame — or defer to next tick if this tick already exhausted its impulse budget!
        let matinee_tick_res = {
            let mut rt = self
                .matinee
                .try_borrow_mut()
                .map_err(|_| VmError::ServiceBorrowed("MatineeRuntime"))?;
            let res = rt.tick(vm, dt);
            let fired = rt.drain_fired_outputs();
            let vis = rt.drain_visibility_overrides();
            (res, fired, vis)
        };
        let (matinee_res, fired_outputs, matinee_vis) = matinee_tick_res;
        for entry in matinee_vis {
            push_bounded_cmd(
                &mut self.frame_visibility_overrides,
                &mut self.diagnostics,
                "frame_visibility_overrides_overflow",
                entry,
            );
        }
        if let Err(e) = matinee_res {
            let live_off = self.matinee.try_borrow().is_ok_and(|rt| rt.is_live_play_diagnostics());
            if live_off {
                self.diagnostics.record_error(format!("matinee_tick:{e}"));
            } else {
                return Err(e);
            }
        }
        if !fired_outputs.is_empty() {
            if budget_exceeded_this_tick || tick_steps >= MAX_KISMET_IMPULSES_PER_TICK {
                for cb in fired_outputs {
                    if self.pending_matinee_callbacks.len() >= MAX_DELAYED_IMPULSES {
                        self.diagnostics
                            .record_error("pending_matinee_callbacks_overflow");
                        break;
                    }
                    self.pending_matinee_callbacks.push_back(cb);
                }
            } else {
                for (op, desc) in fired_outputs {
                    self.diagnostics.matinee_event_callbacks =
                        self.diagnostics.matinee_event_callbacks.saturating_add(1);
                    self.push_trace(format!("matinee {} -> '{desc}'", object_leaf_name(&vm.space, op)));
                    self.fire_named_output(vm, op, &desc);
                }
                self.drain_impulses(vm, &mut tick_steps, &mut budget_exceeded_this_tick, &mut op_pulses);
            }
        }

        Ok(())
    }

    /// Runs immediate impulses without advancing time (useful in unit tests after firing an event).
    pub fn flush_impulses(&mut self, vm: &mut Vm) {
        let mut steps = 0usize;
        let mut exceeded = false;
        let mut op_pulses: DetMap<ObjRef, usize> = DetMap::new();
        self.drain_impulses(vm, &mut steps, &mut exceeded, &mut op_pulses);
    }

    fn drain_captured_dialog_lines(&mut self) -> usize {
        let captured: Vec<CapturedDialogLine> = self
            .captured_dialog_lines
            .try_borrow_mut()
            .map(|mut b| std::mem::take(&mut *b))
            .unwrap_or_default();
        let count = captured.len();
        for line in captured {
            self.record_dialog_command(KismetDialogCommand {
                ak_event_id: line.ak_event_id,
                event_name: line.event_name,
                speaker_hint: line.speaker_hint,
                is_echo: line.is_echo,
                output_delay_sec: line.output_delay_sec,
                group_path: line.group_path,
                tag_path: line.tag_path,
            });
        }
        count
    }

    fn push_latent_op(&mut self, latent: LatentOp) {
        match &latent {
            LatentOp::Delay { op, .. } => {
                let target = *op;
                self.latent_ops
                    .retain(|l| !matches!(l, LatentOp::Delay { op: o, .. } if *o == target));
            }
            LatentOp::Dialog { op, .. } => {
                let target = *op;
                self.latent_ops
                    .retain(|l| !matches!(l, LatentOp::Dialog { op: o, .. } if *o == target));
            }
            LatentOp::CameraFade { op, .. } => {
                let target = *op;
                self.latent_ops
                    .retain(|l| !matches!(l, LatentOp::CameraFade { op: o, .. } if *o == target));
            }
        }
        if self.latent_ops.len() >= MAX_LATENT_OPS {
            self.diagnostics.record_error("latent_ops_full");
            return;
        }
        self.latent_ops.push(latent);
    }

    fn step_latent_ops(&mut self, vm: &mut Vm, dt: f64) {
        let mut remaining = Vec::with_capacity(self.latent_ops.len());
        let current = std::mem::take(&mut self.latent_ops);
        for mut latent in current {
            match &mut latent {
                LatentOp::Delay {
                    op,
                    remaining_sec,
                    paused,
                    output_idx,
                    from_level_startup,
                } => {
                    if !remaining_sec.is_finite() {
                        *remaining_sec = 0.0;
                    }
                    if !*paused {
                        *remaining_sec -= dt;
                    }
                    if *remaining_sec <= 1e-6 {
                        let op = *op;
                        let out = *output_idx;
                        let from_startup = *from_level_startup;
                        self.push_trace(format!("delay {} finished", object_leaf_name(&vm.space, op)));
                        let prev = self.current_impulse_from_level_startup;
                        self.current_impulse_from_level_startup = from_startup;
                        self.fire_output_index(vm, op, out);
                        self.current_impulse_from_level_startup = prev;
                    } else {
                        remaining.push(latent);
                    }
                }
                LatentOp::Dialog {
                    op,
                    handle,
                    remaining_sec,
                    finish_output_idx,
                } => {
                    let done = if let Some(h) = handle {
                        !self.dialog.is_active(*h)
                    } else if let Some(rem) = remaining_sec {
                        if !rem.is_finite() {
                            *rem = 0.0;
                        }
                        *rem -= dt;
                        *rem <= 1e-6
                    } else {
                        true
                    };
                    if done {
                        let op = *op;
                        let out = *finish_output_idx;
                        self.push_trace(format!("dialog {} finished", object_leaf_name(&vm.space, op)));
                        self.fire_output_index(vm, op, out);
                    } else {
                        remaining.push(latent);
                    }
                }
                LatentOp::CameraFade { op: _, state } => {
                    let safe_duration = if state.duration_sec.is_finite() && state.duration_sec > 0.0 {
                        state.duration_sec
                    } else {
                        0.0
                    };
                    let safe_elapsed = if state.elapsed_sec.is_finite() && state.elapsed_sec >= 0.0 {
                        state.elapsed_sec
                    } else {
                        0.0
                    };
                    let safe_from = if state.from_alpha.is_finite() {
                        state.from_alpha.clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    let safe_to = if state.to_alpha.is_finite() {
                        state.to_alpha.clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    state.duration_sec = safe_duration;
                    state.from_alpha = safe_from;
                    state.to_alpha = safe_to;
                    state.elapsed_sec = (safe_elapsed + dt as f32).min(safe_duration);
                    let t = if safe_duration > 1e-5 {
                        (state.elapsed_sec / safe_duration).clamp(0.0, 1.0)
                    } else {
                        1.0
                    };
                    state.alpha = (safe_from + (safe_to - safe_from) * t).clamp(0.0, 1.0);
                    self.active_camera_fade = Some(state.clone());
                    if t >= 1.0 {
                        if !state.hold_when_finished {
                            self.active_camera_fade = None;
                        }
                    } else {
                        remaining.push(latent);
                    }
                }
            }
        }
        self.latent_ops.extend(remaining);
    }

    #[inline]
    fn mark_budget_exceeded(&mut self, budget_exceeded_this_tick: &mut bool) {
        if !*budget_exceeded_this_tick {
            *budget_exceeded_this_tick = true;
            self.diagnostics.budget_exceeded_ticks =
                self.diagnostics.budget_exceeded_ticks.saturating_add(1);
        }
    }

    fn drain_impulses(
        &mut self,
        vm: &mut Vm,
        tick_steps: &mut usize,
        budget_exceeded_this_tick: &mut bool,
        op_pulses: &mut DetMap<ObjRef, usize>,
    ) {
        self.apply_collected(&vm.space);
        loop {
            if *tick_steps >= MAX_KISMET_IMPULSES_PER_TICK {
                if !*budget_exceeded_this_tick {
                    self.mark_budget_exceeded(budget_exceeded_this_tick);
                    self.diagnostics
                        .record_error("kismet_impulse_budget_exceeded");
                }
                self.stack.clear();
                self.pending_inputs.clear();
                self.collected.clear();
                return;
            }
            // Pull all due delayed impulses from the min-heap into the DFS stack (O(log N) per pop).
            while let Some(top) = self.delayed_queue.peek() {
                if top.due > self.now {
                    break;
                }
                if let Some(due) = self.delayed_queue.pop() {
                    self.queue_impulse_tagged(&vm.space, due.op, due.input, due.from_level_startup);
                }
            }

            let Some(&op) = self.stack.last() else {
                return;
            };
            self.stack.pop();

            let Some((input_idx, from_level_startup)) = self.pending_inputs.get_mut(&op).and_then(VecDeque::pop_front) else {
                continue;
            };

            // Per-op cycle / re-entrant burst cap (`UNVERIFIED`): breaks tight op loops cleanly without
            // clearing the stack or starving unrelated ops on the same tick. Also flags the tick as
            // budget-exceeded (at most once per tick) so callers observe the cap trigger.
            let pulse_count = op_pulses.entry(op).or_insert(0);
            if *pulse_count >= self.max_op_pulses_per_tick {
                self.op_pulse_cap_hits = self.op_pulse_cap_hits.saturating_add(1);
                self.diagnostics.record_error("kismet_op_pulse_cap_exceeded");
                self.mark_budget_exceeded(budget_exceeded_this_tick);
                self.pending_inputs.remove(&op);
                continue;
            }
            *pulse_count += 1;

            *tick_steps += 1;
            self.diagnostics.impulses_executed = self.diagnostics.impulses_executed.saturating_add(1);

            let prev_from_startup = self.current_impulse_from_level_startup;
            self.current_impulse_from_level_startup = from_level_startup;
            if input_idx == EVENT_ALL_OUTPUTS {
                let count = match read(&vm.space, op, "OutputLinks") {
                    Some(Value::Array(arr)) => arr.len(),
                    _ => 0,
                };
                for out_i in 0..count {
                    self.fire_output_index(vm, op, out_i);
                }
            } else if input_idx <= EVENT_SINGLE_OUTPUT_BASE {
                if let Some(out_i) = EVENT_SINGLE_OUTPUT_BASE
                    .checked_sub(input_idx)
                    .and_then(|v| usize::try_from(v).ok())
                {
                    self.fire_output_index(vm, op, out_i);
                }
            } else {
                self.execute_op(vm, op, input_idx);
            }
            self.current_impulse_from_level_startup = prev_from_startup;

            // Re-queue if this op has another pending activation (UE3 A4 steps 6-7).
            if self.pending_inputs.get(&op).is_some_and(|q| !q.is_empty()) && !self.stack.contains(&op) {
                if self.stack.len() < self.max_dispatch_depth {
                    self.stack.push(op);
                } else {
                    self.dispatch_depth_cap_hits = self.dispatch_depth_cap_hits.saturating_add(1);
                    self.diagnostics.record_error("kismet_dispatch_depth_exceeded");
                    self.mark_budget_exceeded(budget_exceeded_this_tick);
                }
            }
            self.apply_collected(&vm.space);
        }
    }

    fn push_delayed(&mut self, due: f64, op: ObjRef, input: i32, from_level_startup: bool) {
        if !(due.is_finite() && self.now.is_finite()) {
            return;
        }
        let max_due = self.now + MAX_KISMET_TIMER_SEC;
        if !(max_due.is_finite() && self.now <= max_due) {
            return;
        }
        if self.delayed_queue.len() >= MAX_DELAYED_IMPULSES {
            self.diagnostics.record_error("delayed_queue_full");
            return;
        }
        let clamped_due = due.clamp(self.now, max_due);
        let order = self.order;
        self.order = self.order.wrapping_add(1);
        self.delayed_queue.push(DelayedImpulse {
            due: clamped_due,
            order,
            op,
            input,
            from_level_startup,
        });
    }

    fn queue_impulse(&mut self, space: &ObjectSpace, op: ObjRef, input: i32) {
        self.queue_impulse_tagged(space, op, input, false);
    }

    fn queue_impulse_tagged(
        &mut self,
        space: &ObjectSpace,
        op: ObjRef,
        input: i32,
        from_level_startup: bool,
    ) {
        if input >= 0 && input_is_disabled(space, op, input) {
            return;
        }
        let queue = self.pending_inputs.entry(op).or_default();
        if queue.len() >= MAX_PENDING_INPUTS_PER_OP {
            self.pending_inputs_dropped = self.pending_inputs_dropped.saturating_add(1);
            self.diagnostics.record_error("kismet_pending_inputs_overflow");
            return;
        }
        queue.push_back((input, from_level_startup));
        if !self.stack.contains(&op) {
            if self.stack.len() < self.max_dispatch_depth {
                self.stack.push(op);
            } else {
                self.dispatch_depth_cap_hits = self.dispatch_depth_cap_hits.saturating_add(1);
                self.diagnostics.record_error("kismet_dispatch_depth_exceeded");
            }
        }
    }

    fn apply_collected(&mut self, space: &ObjectSpace) {
        if self.collected.is_empty() {
            return;
        }
        let links = std::mem::take(&mut self.collected);
        for &(op, input, from_level_startup) in &links {
            if input >= 0 && input_is_disabled(space, op, input) {
                continue;
            }
            let queue = self.pending_inputs.entry(op).or_default();
            if queue.len() >= MAX_PENDING_INPUTS_PER_OP {
                self.pending_inputs_dropped = self.pending_inputs_dropped.saturating_add(1);
                self.diagnostics.record_error("kismet_pending_inputs_overflow");
                continue;
            }
            queue.push_back((input, from_level_startup));
        }
        // Push in reverse link order so the first link's target sits on top of the DFS stack.
        for &(op, _, _) in links.iter().rev() {
            if self.pending_inputs.get(&op).is_some_and(|q| !q.is_empty()) && !self.stack.contains(&op) {
                if self.stack.len() < self.max_dispatch_depth {
                    self.stack.push(op);
                } else {
                    self.dispatch_depth_cap_hits = self.dispatch_depth_cap_hits.saturating_add(1);
                    self.diagnostics.record_error("kismet_dispatch_depth_exceeded");
                }
            }
        }
    }

    // -----------------------------------------------------------------------------------------------------------
    // Event Activation Helpers
    // -----------------------------------------------------------------------------------------------------------

    fn check_event_activatable(&self, vm: &Vm, ev: ObjRef) -> bool {
        if !vm.space.heap.get(ev).is_ok_and(|o| !o.destroyed) {
            return false;
        }
        if read_bool_prop(&vm.space, ev, "bEnabled") == Some(false) {
            return false;
        }
        let max_triggers = read_int_prop(&vm.space, ev, "MaxTriggerCount").unwrap_or(0);
        if max_triggers > 0 {
            let count = self
                .event_trigger_counts
                .get(&ev)
                .copied()
                .or_else(|| read_int_prop(&vm.space, ev, "TriggerCount"))
                .unwrap_or(0);
            if count >= max_triggers {
                return false;
            }
        }
        let retrigger_delay = read_timer_prop(&vm.space, ev, "ReTriggerDelay").unwrap_or(0.0);
        if retrigger_delay > 0.0
            && let Some(&last) = self.event_last_trigger_time.get(&ev)
            && self.now - last < retrigger_delay
        {
            return false;
        }
        true
    }

    fn record_event_trigger(&mut self, vm: &mut Vm, ev: ObjRef, instigator: Option<ObjRef>) {
        let next = self
            .event_trigger_counts
            .get(&ev)
            .copied()
            .or_else(|| read_int_prop(&vm.space, ev, "TriggerCount"))
            .unwrap_or(0)
            .saturating_add(1);
        self.event_trigger_counts.insert(ev, next);
        self.event_last_trigger_time.insert(ev, self.now);
        let _ = write_int_or_float_prop(&mut vm.space, ev, "TriggerCount", next);
        if let Some(inst) = instigator {
            self.write_object_vars(vm, ev, "Instigator", inst);
        }
        let cls = self.op_class_of(vm, ev);
        self.diagnostics.record_op(&cls);
        self.push_trace(format!("event {} ({cls})", object_leaf_name(&vm.space, ev)));
    }

    fn try_enter_event(&mut self, vm: &mut Vm, ev: ObjRef, instigator: Option<ObjRef>) -> bool {
        self.try_enter_event_tagged(vm, ev, instigator, false)
    }

    fn try_enter_event_tagged(
        &mut self,
        vm: &mut Vm,
        ev: ObjRef,
        instigator: Option<ObjRef>,
        from_level_startup: bool,
    ) -> bool {
        if !self.check_event_activatable(vm, ev) {
            return false;
        }
        self.record_event_trigger(vm, ev, instigator);
        self.queue_impulse_tagged(&vm.space, ev, EVENT_ALL_OUTPUTS, from_level_startup);
        true
    }

    fn op_class_of(&mut self, vm: &Vm, op: ObjRef) -> String {
        if let Some(c) = self.op_classes.get(&op) {
            return c.clone();
        }
        let c = ow_attr::eval::class_path(&vm.space, op);
        self.op_classes.insert(op, c.clone());
        c
    }

    // -----------------------------------------------------------------------------------------------------------
    // Op Dispatch
    // -----------------------------------------------------------------------------------------------------------

    fn execute_op(&mut self, vm: &mut Vm, op: ObjRef, input_idx: i32) {
        let _ = vm.defs.ensure_loaded(&mut vm.space, op);
        vm.log.extend(vm.defs.take_log());
        let Ok(obj) = vm.space.heap.get(op) else {
            return;
        };
        if obj.destroyed {
            return;
        }
        let cls_id = obj.class;
        let cls_path = self.op_class_of(vm, op);
        let leaf = leaf_of(&cls_path).to_string();
        self.diagnostics.record_op(&cls_path);
        let input_desc = input_desc_of(&vm.space, op, input_idx);
        self.push_trace(format!("{} ({leaf}) <- [{input_idx}] '{input_desc}'", object_leaf_name(&vm.space, op)));

        // 1. Nested Engine.Sequence entry
        if is_class_or_child(&vm.space, cls_id, &cls_path, "Engine.Sequence") {
            self.activate_subsequence(vm, op, &input_desc);
            return;
        }

        // 2. Matinee: Engine.SeqAct_Interp
        if is_class_or_child(&vm.space, cls_id, &cls_path, "Engine.SeqAct_Interp") {
            self.exec_matinee(vm, op, input_idx);
            return;
        }

        // 3. Gearbox / Willow Dialog Trigger Ops
        if leaf.contains("TriggerDialog")
            || is_class_or_child(&vm.space, cls_id, &cls_path, "GearboxFramework.GearboxSeqAct_TriggerDialogName")
        {
            self.exec_trigger_dialog(vm, op);
            return;
        }

        // 4. Stock UE3 Flow & Logic Ops
        if is_class_or_child(&vm.space, cls_id, &cls_path, "Engine.SeqAct_FinishSequence") {
            self.exec_finish_sequence(vm, op);
            return;
        }
        if is_class_or_child(&vm.space, cls_id, &cls_path, "Engine.SeqAct_ActivateRemoteEvent") {
            self.exec_activate_remote_event(vm, op);
            return;
        }
        if is_class_or_child(&vm.space, cls_id, &cls_path, "Engine.SeqAct_Delay") {
            self.exec_delay(vm, op, input_idx, &input_desc);
            return;
        }
        if is_class_or_child(&vm.space, cls_id, &cls_path, "Engine.SeqAct_Gate") {
            self.exec_gate(vm, op, input_idx, &input_desc);
            return;
        }
        if is_class_or_child(&vm.space, cls_id, &cls_path, "Engine.SeqAct_RandomSwitch") {
            self.exec_random_switch(vm, op);
            return;
        }
        if is_class_or_child(&vm.space, cls_id, &cls_path, "Engine.SeqAct_Switch") {
            self.exec_switch(vm, op);
            return;
        }
        if is_class_or_child(&vm.space, cls_id, &cls_path, "Engine.SeqAct_AndGate") {
            self.exec_and_gate(vm, op, input_idx);
            return;
        }
        if is_class_or_child(&vm.space, cls_id, &cls_path, "Engine.SeqAct_ToggleHidden") {
            self.exec_toggle_hidden(vm, op, input_idx, &input_desc);
            return;
        }
        if is_class_or_child(&vm.space, cls_id, &cls_path, "Engine.SeqAct_Toggle") {
            self.exec_toggle(vm, op, input_idx, &input_desc);
            return;
        }
        if is_class_or_child(&vm.space, cls_id, &cls_path, "Engine.SeqAct_Teleport") {
            self.exec_teleport(vm, op);
            return;
        }
        if is_class_or_child(&vm.space, cls_id, &cls_path, "Engine.SeqAct_CameraFade") {
            self.exec_camera_fade(vm, op);
            return;
        }
        if is_class_or_child(&vm.space, cls_id, &cls_path, "Engine.SeqAct_Log") {
            self.exec_log(vm, op);
            return;
        }
        if is_class_or_child(&vm.space, cls_id, &cls_path, "Engine.SeqAct_SetBool") {
            self.exec_set_bool(vm, op);
            return;
        }
        if is_class_or_child(&vm.space, cls_id, &cls_path, "Engine.SeqAct_SetInt") {
            self.exec_set_int(vm, op);
            return;
        }
        if is_class_or_child(&vm.space, cls_id, &cls_path, "Engine.SeqAct_SetFloat") {
            self.exec_set_float(vm, op);
            return;
        }
        if is_class_or_child(&vm.space, cls_id, &cls_path, "Engine.SeqAct_SetString") {
            self.exec_set_string(vm, op);
            return;
        }
        if is_class_or_child(&vm.space, cls_id, &cls_path, "Engine.SeqAct_SetVector") {
            self.exec_set_vector(vm, op);
            return;
        }
        if is_class_or_child(&vm.space, cls_id, &cls_path, "Engine.SeqAct_SetObject") {
            self.exec_set_object(vm, op);
            return;
        }
        if is_class_or_child(&vm.space, cls_id, &cls_path, "Engine.SeqCond_CompareBool") {
            self.exec_compare_bool(vm, op);
            return;
        }
        if is_class_or_child(&vm.space, cls_id, &cls_path, "Engine.SeqCond_CompareInt") {
            self.exec_compare_int(vm, op);
            return;
        }
        if is_class_or_child(&vm.space, cls_id, &cls_path, "Engine.SeqCond_CompareFloat") {
            self.exec_compare_float(vm, op);
            return;
        }
        if is_class_or_child(&vm.space, cls_id, &cls_path, "Engine.SeqCond_CompareObject") {
            self.exec_compare_object(vm, op);
            return;
        }
        if is_class_or_child(&vm.space, cls_id, &cls_path, "Engine.SeqCond_CompareString")
            || leaf.eq_ignore_ascii_case("SeqCond_CompareString")
        {
            self.exec_compare_string(vm, op);
            return;
        }
        if is_class_or_child(&vm.space, cls_id, &cls_path, "Engine.SeqAct_AddFloat")
            || leaf.eq_ignore_ascii_case("SeqAct_AddFloat")
        {
            self.exec_float_arith(vm, op, FloatArithOp::Add);
            return;
        }
        if is_class_or_child(&vm.space, cls_id, &cls_path, "Engine.SeqAct_SubtractFloat")
            || leaf.eq_ignore_ascii_case("SeqAct_SubtractFloat")
        {
            self.exec_float_arith(vm, op, FloatArithOp::Sub);
            return;
        }
        if is_class_or_child(&vm.space, cls_id, &cls_path, "Engine.SeqAct_MultiplyFloat")
            || leaf.eq_ignore_ascii_case("SeqAct_MultiplyFloat")
        {
            self.exec_float_arith(vm, op, FloatArithOp::Mul);
            return;
        }
        if is_class_or_child(&vm.space, cls_id, &cls_path, "Engine.SeqAct_DivideFloat")
            || leaf.eq_ignore_ascii_case("SeqAct_DivideFloat")
        {
            self.exec_float_arith(vm, op, FloatArithOp::Div);
            return;
        }
        if is_class_or_child(&vm.space, cls_id, &cls_path, "Engine.SeqAct_AddInt")
            || leaf.eq_ignore_ascii_case("SeqAct_AddInt")
        {
            self.exec_int_arith(vm, op, IntArithOp::Add);
            return;
        }
        if is_class_or_child(&vm.space, cls_id, &cls_path, "Engine.SeqAct_SubtractInt")
            || leaf.eq_ignore_ascii_case("SeqAct_SubtractInt")
        {
            self.exec_int_arith(vm, op, IntArithOp::Sub);
            return;
        }
        if is_class_or_child(&vm.space, cls_id, &cls_path, "Engine.SeqAct_MultiplyInt")
            || leaf.eq_ignore_ascii_case("SeqAct_MultiplyInt")
        {
            self.exec_int_arith(vm, op, IntArithOp::Mul);
            return;
        }
        if is_class_or_child(&vm.space, cls_id, &cls_path, "Engine.SeqAct_DivideInt")
            || leaf.eq_ignore_ascii_case("SeqAct_DivideInt")
        {
            self.exec_int_arith(vm, op, IntArithOp::Div);
            return;
        }
        if is_class_or_child(&vm.space, cls_id, &cls_path, "Engine.SeqAct_ModifyObjectList")
            || leaf.eq_ignore_ascii_case("SeqAct_ModifyObjectList")
        {
            self.exec_modify_object_list(vm, op, input_idx, &input_desc);
            return;
        }
        if is_class_or_child(&vm.space, cls_id, &cls_path, "Engine.SeqAct_SetPhysics")
            || leaf.eq_ignore_ascii_case("SeqAct_SetPhysics")
        {
            self.exec_set_physics(vm, op);
            return;
        }
        if is_class_or_child(&vm.space, cls_id, &cls_path, "Engine.SeqAct_SetVelocity")
            || leaf.eq_ignore_ascii_case("SeqAct_SetVelocity")
        {
            self.exec_set_velocity(vm, op);
            return;
        }
        if is_class_or_child(&vm.space, cls_id, &cls_path, "Engine.SeqAct_ToggleGodMode")
            || leaf.eq_ignore_ascii_case("SeqAct_ToggleGodMode")
        {
            self.exec_toggle_god_mode(vm, op, input_idx, &input_desc);
            return;
        }
        if is_class_or_child(&vm.space, cls_id, &cls_path, "Engine.SeqAct_SetBlockRigidBody")
            || leaf.eq_ignore_ascii_case("SeqAct_SetBlockRigidBody")
        {
            self.exec_set_block_rigid_body(vm, op, input_idx, &input_desc);
            return;
        }
        if is_class_or_child(&vm.space, cls_id, &cls_path, "Engine.SeqAct_SetMatInstScalarParam")
            || leaf.eq_ignore_ascii_case("SeqAct_SetMatInstScalarParam")
        {
            self.exec_set_mat_inst_scalar_param(vm, op, &cls_path);
            return;
        }
        if is_class_or_child(&vm.space, cls_id, &cls_path, "Engine.SeqAct_SetMaterial")
            || leaf.eq_ignore_ascii_case("SeqAct_SetMaterial")
            || is_class_or_child(&vm.space, cls_id, &cls_path, "Engine.SeqAct_SetParticleSysParam")
            || leaf.eq_ignore_ascii_case("SeqAct_SetParticleSysParam")
            || is_class_or_child(&vm.space, cls_id, &cls_path, "Engine.SeqAct_ForceFeedback")
            || leaf.eq_ignore_ascii_case("SeqAct_ForceFeedback")
            || leaf.eq_ignore_ascii_case("WillowSeqAct_TurnOffCombatMusic")
        {
            // Headless-safe presentation / rumble / music no-op (`UNVERIFIED` in game).
            self.fire_named_or_zero(vm, op, "Out");
            return;
        }
        if is_class_or_child(&vm.space, cls_id, &cls_path, "Engine.SeqAct_ConsoleCommand")
            || leaf.eq_ignore_ascii_case("SeqAct_ConsoleCommand")
        {
            // Log-only trace (never executes arbitrary console commands; `UNVERIFIED` in game).
            self.push_trace(format!("console_cmd_noop {}", object_leaf_name(&vm.space, op)));
            self.fire_named_or_zero(vm, op, "Out");
            return;
        }
        if is_class_or_child(&vm.space, cls_id, &cls_path, "Engine.SeqAct_LevelVisibility")
            || leaf.eq_ignore_ascii_case("SeqAct_LevelVisibility")
        {
            if let Some(idx) = output_index_by_desc(&vm.space, op, "Finished") {
                self.fire_output_index(vm, op, idx);
            }
            self.fire_named_or_zero(vm, op, "Out");
            return;
        }
        if is_class_or_child(&vm.space, cls_id, &cls_path, "Engine.SeqAct_PhysXSwitch")
            || leaf.eq_ignore_ascii_case("SeqAct_PhysXSwitch")
        {
            // Host runs CPU/Low PhysX profile (`UNVERIFIED` in game).
            if let Some(idx) = output_index_by_desc(&vm.space, op, "Low") {
                self.fire_output_index(vm, op, idx);
            } else {
                self.fire_named_or_zero(vm, op, "Out");
            }
            return;
        }
        if is_class_or_child(&vm.space, cls_id, &cls_path, "Engine.SeqAct_PlayCameraAnim")
            || leaf.eq_ignore_ascii_case("SeqAct_PlayCameraAnim")
            || leaf.eq_ignore_ascii_case("GearboxSeqAct_CameraShake")
        {
            self.exec_camera_shake(vm, op, &cls_path);
            return;
        }
        if is_class_or_child(&vm.space, cls_id, &cls_path, "Engine.SeqAct_ControlMovieTexture")
            || leaf.eq_ignore_ascii_case("SeqAct_ControlMovieTexture")
            || leaf.eq_ignore_ascii_case("SeqAct_PlayBinkMovie")
        {
            self.exec_movie_op(vm, op, &cls_path, &leaf, &input_desc);
            return;
        }
        if is_class_or_child(&vm.space, cls_id, &cls_path, "Engine.SeqAct_ModifyProperty") {
            self.exec_modify_property(vm, op);
            return;
        }
        if is_class_or_child(&vm.space, cls_id, &cls_path, "Engine.SeqAct_Destroy") {
            self.exec_destroy(vm, op);
            return;
        }
        if is_class_or_child(&vm.space, cls_id, &cls_path, "Engine.SeqAct_MultiLevelStreaming") {
            if let Some(idx) = output_index_by_desc(&vm.space, op, "Finished") {
                self.fire_output_index(vm, op, idx);
            }
            self.fire_named_or_zero(vm, op, "Out");
            return;
        }
        if is_class_or_child(&vm.space, cls_id, &cls_path, "Engine.SeqAct_StreamInTextures")
            || leaf.eq_ignore_ascii_case("SeqAct_StreamInTextures")
        {
            // Textures are already loaded/streamed asynchronously by the host; fire `Out` immediately so
            // opening sequences such as `Glacial_Dynamic.ClaptrapIntro` never stall before dialog/fade/Matinee.
            self.fire_named_or_zero(vm, op, "Out");
            return;
        }
        if is_class_or_child(&vm.space, cls_id, &cls_path, "Engine.SeqCond_IsPIE")
            || leaf.eq_ignore_ascii_case("SeqCond_IsPIE")
        {
            // Host runtime is never Play-In-Editor: fire `No` / `False` (never `Yes` / `True`).
            if let Some(idx) = output_index_by_desc(&vm.space, op, "No")
                .or_else(|| output_index_by_desc(&vm.space, op, "False"))
            {
                self.fire_output_index(vm, op, idx);
            } else if let Some(Value::Array(links)) = read(&vm.space, op, "OutputLinks")
                && links.len() > 1
            {
                self.fire_output_index(vm, op, 1);
            }
            return;
        }
        if is_class_or_child(&vm.space, cls_id, &cls_path, "Engine.SeqAct_DisplayTrainingMessage")
            || leaf.contains("DisplayTrainingMessage")
        {
            self.exec_display_training_message(vm, op, &cls_path);
            return;
        }
        if is_class_or_child(&vm.space, cls_id, &cls_path, "Engine.SeqAct_ChangeCollision") {
            self.exec_change_collision(vm, op, &cls_path);
            return;
        }
        if is_class_or_child(&vm.space, cls_id, &cls_path, "Engine.SeqAct_AttachToActor")
            || leaf.eq_ignore_ascii_case("SeqAct_AttachToActor")
        {
            self.exec_attach_to_actor(vm, op);
            return;
        }
        if is_class_or_child(&vm.space, cls_id, &cls_path, "Engine.SeqAct_ToggleCinematicMode")
            || leaf.contains("ToggleCinematicMode")
        {
            self.exec_toggle_cinematic_mode(vm, op, input_idx, &input_desc);
            return;
        }
        if is_class_or_child(&vm.space, cls_id, &cls_path, "Engine.SeqAct_ToggleInput")
            || leaf.eq_ignore_ascii_case("SeqAct_ToggleInput")
        {
            self.exec_toggle_input(vm, op, input_idx, &input_desc);
            return;
        }
        if is_class_or_child(&vm.space, cls_id, &cls_path, "Engine.SeqAct_AttachToEvent") {
            self.fire_named_or_zero(vm, op, "Out");
            return;
        }
        if is_class_or_child(&vm.space, cls_id, &cls_path, "Engine.SequenceEvent") {
            self.fire_output_index(vm, op, 0);
            return;
        }

        // 5. Gearbox / Willow Domain Ops (Mission, AI, Population, Behavior, Door, AkEvent, Cinematics, Music)
        if leaf.eq_ignore_ascii_case("WillowSeqCond_ShouldStartNewGameCinematics") {
            let start_cinematics = !self.reload_hydration.is_mid_chapter_reload;
            if start_cinematics {
                if let Some(idx) = output_index_by_desc(&vm.space, op, "True")
                    .or_else(|| output_index_by_desc(&vm.space, op, "Yes"))
                {
                    self.fire_output_index(vm, op, idx);
                } else {
                    self.fire_output_index(vm, op, 0);
                }
            } else if let Some(idx) = output_index_by_desc(&vm.space, op, "False")
                .or_else(|| output_index_by_desc(&vm.space, op, "No"))
            {
                self.fire_output_index(vm, op, idx);
            } else {
                self.fire_output_index(vm, op, 1);
            }
            return;
        }
        if leaf.eq_ignore_ascii_case("WillowSeqAct_RunCustomEvent") {
            if let Some(ev_name) = read_text_prop(&vm.space, op, "EventName")
                .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("None"))
            {
                let targets = self.resolve_object_vars(vm, op, "Target");
                if targets.is_empty() {
                    self.fire_custom_event(vm, None, &ev_name, None);
                } else {
                    for target in targets {
                        self.fire_custom_event(vm, Some(target), &ev_name, None);
                    }
                }
            }
            self.fire_named_or_zero(vm, op, "Out");
            return;
        }
        if leaf.eq_ignore_ascii_case("SeqAct_AkLoadBank")
            || leaf.eq_ignore_ascii_case("WillowSeqAct_ConfigureLevelMusic")
        {
            if let Some(idx) = output_index_by_desc(&vm.space, op, "Loaded") {
                self.fire_output_index(vm, op, idx);
            } else {
                self.fire_named_or_zero(vm, op, "Out");
            }
            return;
        }
        if leaf.eq_ignore_ascii_case("WillowSeqAct_ActivateInstancedBehaviorSequences") {
            let targets: Vec<String> = self
                .resolve_object_vars(vm, op, "Target")
                .into_iter()
                .map(|a| object_full_path(vm, a))
                .collect();
            push_bounded_cmd(
                &mut self.frame_ai_cmds,
                &mut self.diagnostics,
                "frame_ai_cmds_overflow",
                KismetAiCommand {
                    op_class: cls_path.clone(),
                    op_name: object_leaf_name(&vm.space, op),
                    action: if input_desc.is_empty() {
                        "ActivateInstancedBehaviorSequences".to_string()
                    } else {
                        input_desc.to_string()
                    },
                    targets,
                    destinations: Vec::new(),
                    look_at: None,
                    behavior_class: None,
                },
            );
            self.fire_named_or_zero(vm, op, "Out");
            return;
        }
        if leaf.contains("Mission") || cls_path.contains("SeqAct_UpdateMission") || cls_path.contains("SeqCond_Mission")
        {
            self.exec_mission_op(vm, op, &cls_path, &leaf, &input_desc);
            return;
        }
        if leaf.contains("AIScripted")
            || leaf.eq_ignore_ascii_case("WillowSeqAct_AIProvoke")
            || leaf.eq_ignore_ascii_case("WillowSeqAct_AICombatVolume")
            || leaf.eq_ignore_ascii_case("SeqAct_AIAbortMoveToActor")
            || leaf.eq_ignore_ascii_case("WillowSeqAct_AILookAt")
            || leaf.eq_ignore_ascii_case("WillowSeqAct_AISetItemTossTarget")
            || leaf.eq_ignore_ascii_case("WillowSeqAct_ExitVehicle")
            || leaf.eq_ignore_ascii_case("WillowSeqAct_InterpPawn")
        {
            self.exec_ai_scripted(vm, op, &cls_path, &leaf, &input_desc);
            return;
        }
        if leaf.eq_ignore_ascii_case("SeqAct_SetChallengeCompleted") {
            let challenge = read(&vm.space, op, "Challenge")
                .or_else(|| read(&vm.space, op, "ChallengeObject"))
                .and_then(|v| object_full_path_from_value(vm, &v))
                .or_else(|| read_text_prop(&vm.space, op, "ChallengeName"));
            push_bounded_cmd(
                &mut self.frame_mission_cmds,
                &mut self.diagnostics,
                "frame_mission_cmds_overflow",
                KismetMissionCommand {
                    op_class: cls_path.clone(),
                    op_name: object_leaf_name(&vm.space, op),
                    action: "SetChallengeCompleted".to_string(),
                    mission_path: None,
                    objective_name: challenge,
                    event_name: None,
                },
            );
            self.fire_named_or_zero(vm, op, "Out");
            return;
        }
        if leaf.eq_ignore_ascii_case("WillowSeqAct_ElevatorFinished") {
            self.exec_door_op(vm, op, &cls_path, if input_desc.is_empty() { "ElevatorFinished" } else { &input_desc });
            return;
        }
        if leaf.eq_ignore_ascii_case("SeqCond_GetLanguage") {
            // Host defaults to INT locale (`UNVERIFIED` in game).
            if let Some(idx) = output_index_by_desc(&vm.space, op, "INT") {
                self.fire_output_index(vm, op, idx);
            } else {
                self.fire_named_or_zero(vm, op, "Out");
            }
            return;
        }
        if leaf.eq_ignore_ascii_case("SeqAct_AllPlayersInVolume") {
            self.exec_all_players_in_volume(vm, op);
            return;
        }
        if leaf.eq_ignore_ascii_case("SeqAct_GetAttributeValue") {
            self.exec_get_attribute_value(vm, op);
            return;
        }
        if leaf.contains("Population") {
            self.exec_population_op(vm, op, &cls_path, &leaf, &input_desc);
            return;
        }
        if leaf.contains("ApplyBehavior") {
            self.exec_apply_behavior(vm, op, &cls_path, &input_desc);
            return;
        }
        if leaf.contains("Door") {
            self.exec_door_op(vm, op, &cls_path, &input_desc);
            return;
        }
        if leaf.contains("AkEvent") || leaf.contains("AkPostEvent") || leaf.contains("PlaySound") {
            self.exec_ak_event_op(vm, op);
            return;
        }

        // 6. Bounded diagnostic telemetry for any unhandled op class (never halts, never silently swallowed).
        self.diagnostics.record_unhandled(&cls_path);
    }

    // -----------------------------------------------------------------------------------------------------------
    // Matinee Integration (`Engine.SeqAct_Interp`)
    // -----------------------------------------------------------------------------------------------------------

    fn exec_matinee(&mut self, vm: &mut Vm, op: ObjRef, input_idx: i32) {
        let Some(input) = MatineeInput::from_index(input_idx) else {
            self.diagnostics
                .record_error(format!("SeqAct_Interp:unknown_input_{input_idx}"));
            return;
        };
        let (res, fired, matinee_vis) = {
            let Ok(mut rt) = self.matinee.try_borrow_mut() else {
                self.diagnostics.record_error("SeqAct_Interp:matinee_borrowed");
                return;
            };
            let res = rt.activate(vm, op, input);
            let fired = rt.drain_fired_outputs();
            let vis = rt.drain_visibility_overrides();
            (res, fired, vis)
        };
        for entry in matinee_vis {
            push_bounded_cmd(
                &mut self.frame_visibility_overrides,
                &mut self.diagnostics,
                "frame_visibility_overrides_overflow",
                entry,
            );
        }
        match res {
            Ok(()) => {
                self.diagnostics.matinee_activations = self.diagnostics.matinee_activations.saturating_add(1);
            }
            Err(e) => {
                self.diagnostics.record_error(format!("SeqAct_Interp:{e}"));
            }
        }
        for (fired_op, desc) in fired {
            self.diagnostics.matinee_event_callbacks =
                self.diagnostics.matinee_event_callbacks.saturating_add(1);
            self.fire_named_output(vm, fired_op, &desc);
        }
    }

    // -----------------------------------------------------------------------------------------------------------
    // Dialog Integration (`GearboxSeqAct_TriggerDialog*`)
    // -----------------------------------------------------------------------------------------------------------

    fn exec_trigger_dialog(&mut self, vm: &mut Vm, op: ObjRef) {
        if self.reload_hydration.is_mid_chapter_reload && self.current_impulse_from_level_startup {
            self.push_trace(format!(
                "dialog {} suppressed (mid-chapter reload level-startup)",
                object_leaf_name(&vm.space, op)
            ));
            return;
        }
        self.diagnostics.dialog_triggers = self.diagnostics.dialog_triggers.saturating_add(1);

        let group_val = read(&vm.space, op, "Group")
            .or_else(|| read(&vm.space, op, "DialogGroup"))
            .or_else(|| self.resolve_first_object_var(vm, op, "Group").map(|o| Value::Object(Some(o))));
        let tag_val = read(&vm.space, op, "EventTag")
            .or_else(|| read(&vm.space, op, "DialogEvent"))
            .or_else(|| read(&vm.space, op, "DialogEventTag"))
            .or_else(|| self.resolve_first_object_var(vm, op, "EventTag").map(|o| Value::Object(Some(o))));
        let name_tag_val = read(&vm.space, op, "NameTag")
            .or_else(|| read(&vm.space, op, "TalkerNameTag"))
            .or_else(|| self.resolve_first_object_var(vm, op, "NameTag").map(|o| Value::Object(Some(o))));
        let direct_ak_val = read(&vm.space, op, "AkEvent").or_else(|| read(&vm.space, op, "DialogAkEvent"));

        let out_idx = output_index_by_desc(&vm.space, op, "Out");
        let finished_idx = output_index_by_desc(&vm.space, op, "Finished");

        // Fire `Out` immediately if there is a distinct `Finished` output (matching `GearboxSeqAct_TriggerDialog`).
        if let (Some(o_i), Some(f_i)) = (out_idx, finished_idx)
            && o_i != f_i
        {
            self.fire_output_index(vm, op, o_i);
        }
        let finish_output = finished_idx.or(out_idx).unwrap_or(0);

        // Register any talker hinted by NameTag so DialogSystem arbitration can resolve non-echo speakers too.
        if let Some(ref nt) = name_tag_val
            && let Some(nt_path) = object_full_path_from_value(vm, nt)
            && !nt_path.is_empty()
        {
            let target_actor = self.resolve_first_object_var(vm, op, "Target");
            self.dialog.register_talker(&nt_path, target_actor);
        }

        // 1. Primary path: route through `ow_mission::dialog::DialogSystem` when both Group & EventTag exist.
        let mut started_via_dialog_system = false;
        if let (Some(g @ Value::Object(Some(_))), Some(t @ Value::Object(Some(_)))) = (&group_val, &tag_val) {
            self.drain_captured_dialog_lines();
            match self.dialog.trigger_group_event(vm, g, t, DialogHandle::default()) {
                Ok(handle) => {
                    // Honor DialogSystem's arbitration (including cooldown/bOncePerSession/priority suppression)
                    // rather than bypassing it through the fallback walker.
                    started_via_dialog_system = true;
                    let emitted = self.drain_captured_dialog_lines();
                    if emitted > 0 && handle.index() >= 0 && self.dialog.is_active(handle) {
                        self.push_latent_op(LatentOp::Dialog {
                            op,
                            handle: Some(handle),
                            remaining_sec: None,
                            finish_output_idx: finish_output,
                        });
                        return;
                    }
                }
                Err(_) => {
                    // Fall through to generic group-graph walker for complex dialog nodes (RandomBranch, Chance,
                    // TalkerVariable, multi-output talk acts).
                }
            }
        }

        // 2. Generic group-graph fallback (extracts exact AkEvent.ShortId + WwiseName from complex GearboxDialogGroups).
        if !started_via_dialog_system
            && let (Some(Value::Object(Some(group_obj))), Some(Value::Object(Some(tag_obj)))) = (&group_val, &tag_val)
            && let Some((cmd, dur_sec)) = self.walk_dialog_group_for_command(
                vm,
                *group_obj,
                *tag_obj,
                name_tag_val.as_ref(),
            )
        {
            self.record_dialog_command(cmd);
            self.push_latent_op(LatentOp::Dialog {
                op,
                handle: None,
                remaining_sec: Some(sanitize_timer_sec(dur_sec).max(0.05)),
                finish_output_idx: finish_output,
            });
            return;
        }

        // 2b. Talker-owned `GearboxSeqAct_TriggerDialog` (no `Group` property on op): collect candidate
        // `GearboxDialogGroup`s from Target actors' `BodyClass` (`DialogSystem::pawn_dialog`), `DialogComponent`,
        // `DialogGlobals`, and loaded package `GearboxDialogGroup` exports matching `EventTag` (UNVERIFIED).
        if !started_via_dialog_system
            && group_val.is_none()
            && let Some(t @ Value::Object(Some(tag_obj))) = &tag_val
        {
            let mut candidate_groups: Vec<Value> = Vec::new();
            let mut resolved_name_tag: Option<String> = name_tag_val
                .as_ref()
                .and_then(|v| object_full_path_from_value(vm, v));

            // Gather groups from any Target / Instigator / Talker linked actors (`BodyClass` / `DialogGroups`).
            for link_desc in ["Target", "Instigator", "Talker"] {
                for actor in self.resolve_object_vars(vm, op, link_desc) {
                    let _ = vm.defs.ensure_loaded(&mut vm.space, actor);
                    vm.log.extend(vm.defs.take_log());
                    if let Some(bc @ Value::Object(Some(_))) = read(&vm.space, actor, "BodyClass")
                        && let Ok(pd) = self.dialog.pawn_dialog(vm, &bc)
                    {
                        if resolved_name_tag.is_none() && !pd.name_tag.is_empty() {
                            resolved_name_tag = Some(pd.name_tag);
                        }
                        candidate_groups.extend(pd.groups);
                    }
                    if let Some(Value::Array(groups)) = read(&vm.space, actor, "DialogGroups") {
                        candidate_groups.extend(groups.iter().cloned());
                    }
                    if let Some(Value::Object(Some(comp))) = read(&vm.space, actor, "DialogComponent") {
                        let _ = vm.defs.ensure_loaded(&mut vm.space, comp);
                        vm.log.extend(vm.defs.take_log());
                        if let Some(Value::Array(groups)) = read(&vm.space, comp, "DialogGroups") {
                            candidate_groups.extend(groups.iter().cloned());
                        }
                    }
                }
            }

            // Try `DialogSystem::trigger_on_component` first when a talker has groups.
            if !candidate_groups.is_empty() {
                let speaker_tag = resolved_name_tag.clone().unwrap_or_default();
                self.drain_captured_dialog_lines();
                if let Ok(true) = self
                    .dialog
                    .trigger_on_component(vm, &speaker_tag, &candidate_groups, t)
                    && self.drain_captured_dialog_lines() > 0
                {
                    self.push_latent_op(LatentOp::Dialog {
                        op,
                        handle: None,
                        remaining_sec: Some(f64::from(DEFAULT_KISMET_DIALOG_DURATION_SEC)),
                        finish_output_idx: finish_output,
                    });
                    return;
                }
            }

            // Walk candidate groups directly, then fall back to discovered `GearboxDialogGroup` exports across
            // loaded packages (tag's package first, then all loaded packages).
            for g_val in &candidate_groups {
                if let Value::Object(Some(g_obj)) = g_val
                    && let Some((cmd, dur_sec)) =
                        self.walk_dialog_group_for_command(vm, *g_obj, *tag_obj, name_tag_val.as_ref())
                {
                    self.record_dialog_command(cmd);
                    self.push_latent_op(LatentOp::Dialog {
                        op,
                        handle: None,
                        remaining_sec: Some(sanitize_timer_sec(dur_sec).max(0.05)),
                        finish_output_idx: finish_output,
                    });
                    return;
                }
            }

            let all_groups = self.ensure_discovered_dialog_groups(vm);
            for g_obj in all_groups {
                if let Some((cmd, dur_sec)) =
                    self.walk_dialog_group_for_command(vm, g_obj, *tag_obj, name_tag_val.as_ref())
                {
                    self.record_dialog_command(cmd);
                    self.push_latent_op(LatentOp::Dialog {
                        op,
                        handle: None,
                        remaining_sec: Some(sanitize_timer_sec(dur_sec).max(0.05)),
                        finish_output_idx: finish_output,
                    });
                    return;
                }
            }
        }

        // 3. Direct AkEvent property fallback (when a dialog action carries an inline AkEvent without a group).
        if !started_via_dialog_system
            && let Some(ak_val) = direct_ak_val
            && let Some(info) = read_ak_event_info(vm, &ak_val)
        {
            let speaker_hint = name_tag_val
                .as_ref()
                .and_then(|v| object_full_path_from_value(vm, v))
                .map(|p| leaf_of(&p).to_string());
            let is_echo = tag_val
                .as_ref()
                .and_then(|v| match v {
                    Value::Object(Some(t)) => {
                        let _ = vm.defs.ensure_loaded(&mut vm.space, *t);
                        read_bool_prop(&vm.space, *t, "bIsEchoEvent")
                    }
                    _ => None,
                })
                .unwrap_or(false);
            let output_delay = sanitize_timer_sec(read_f64_prop(&vm.space, op, "OutputDelay").unwrap_or(0.0));
            let base_dur = info
                .duration_sec
                .filter(|d| d.is_finite() && *d > 0.0)
                .map(f64::from)
                .unwrap_or_else(|| f64::from(DEFAULT_KISMET_DIALOG_DURATION_SEC));
            let total_dur = sanitize_timer_sec(base_dur + output_delay);
            self.record_dialog_command(KismetDialogCommand {
                ak_event_id: info.short_id,
                event_name: info.wwise_name,
                speaker_hint,
                is_echo,
                output_delay_sec: output_delay as f32,
                group_path: group_val.as_ref().and_then(|v| object_full_path_from_value(vm, v)),
                tag_path: tag_val.as_ref().and_then(|v| object_full_path_from_value(vm, v)),
            });
            self.push_latent_op(LatentOp::Dialog {
                op,
                handle: None,
                remaining_sec: Some(total_dur.max(0.05)),
                finish_output_idx: finish_output,
            });
            return;
        }

        // No line started -> fire Finished immediately (matching `NATIVE_DIALOG.md` §0).
        self.fire_output_index(vm, op, finish_output);
    }

    fn record_dialog_command(&mut self, cmd: KismetDialogCommand) {
        if !cmd.event_name.is_empty() {
            self.diagnostics.dialog_ak_events_resolved =
                self.diagnostics.dialog_ak_events_resolved.saturating_add(1);
        }
        if cmd.ak_event_id.is_some() {
            self.diagnostics.dialog_short_ids_resolved =
                self.diagnostics.dialog_short_ids_resolved.saturating_add(1);
        }
        push_bounded_cmd(
            &mut self.frame_dialogs,
            &mut self.diagnostics,
            "frame_dialogs_overflow",
            cmd,
        );
    }

    /// Lazily indexes all `GearboxDialogGroup` (and subclass) exports across already-loaded packages so talker-owned
    /// `GearboxSeqAct_TriggerDialog` ops can resolve their `EventTag` cleanly even when a target pawn was not yet
    /// spawned by a population den (cached once per runtime; UNVERIFIED).
    fn ensure_discovered_dialog_groups(&mut self, vm: &mut Vm) -> Vec<ObjRef> {
        if let Some(ref cached) = self.discovered_dialog_groups {
            return cached.clone();
        }
        let mut candidates: Vec<(PackageId, i32)> = Vec::new();
        {
            let store = vm.defs.packages();
            for raw_id in 0..store.loaded_count() {
                let Ok(pkg_id) = PackageId::try_from(raw_id) else {
                    break;
                };
                let pkg = store.get(pkg_id);
                for (i, exp) in pkg.exports.iter().enumerate() {
                    if exp.class == 0 {
                        continue;
                    }
                    if let Ok(cls_path) = pkg.path_of(exp.class)
                        && (cls_path.ends_with(".GearboxDialogGroup")
                            || cls_path.ends_with(".WillowDialogGroup")
                            || cls_path.contains("DialogGroup"))
                        && let Ok(idx) = i32::try_from(i + 1)
                    {
                        candidates.push((pkg_id, idx));
                    }
                }
            }
        }
        let mut groups = Vec::new();
        for (pkg_id, exp_idx) in candidates {
            if let Ok(Some(obj)) = vm.defs.resolve_ref(&mut vm.space, pkg_id, exp_idx) {
                vm.log.extend(vm.defs.take_log());
                if !groups.contains(&obj) {
                    groups.push(obj);
                }
            }
        }
        self.discovered_dialog_groups = Some(groups.clone());
        groups
    }

    /// Walks a cooked `GearboxDialogGroup` for `tag_obj` across inline `OutputAction`, `OutputLinksToStructs`,
    /// `TalkActs[]`, and `Nodes[]` (handling Talk, Chance, RandomBranch, MissionSwitch, Compare, ObjectParameterSwitch)
    /// to resolve an authentic `AkEvent` (`ShortId` + `WwiseName`) without halting.
    fn walk_dialog_group_for_command(
        &mut self,
        vm: &mut Vm,
        start_group: ObjRef,
        tag_obj: ObjRef,
        name_tag_val: Option<&Value>,
    ) -> Option<(KismetDialogCommand, f64)> {
        let _ = vm.defs.ensure_loaded(&mut vm.space, tag_obj);
        vm.log.extend(vm.defs.take_log());
        let tag_path = object_full_path(vm, tag_obj);
        let is_echo = read_bool_prop(&vm.space, tag_obj, "bIsEchoEvent").unwrap_or(false);
        let wanted_speaker_leaf = name_tag_val
            .and_then(|v| object_full_path_from_value(vm, v))
            .map(|p| leaf_of(&p).to_ascii_lowercase());

        // Collect tag + ParentTag ancestors.
        let mut tag_ancestors = Vec::new();
        let mut cur_tag = tag_obj;
        let mut seen_tags = DetSet::new();
        seen_tags.insert(cur_tag);
        for _ in 0..16 {
            let Some(Value::Object(Some(parent))) = read(&vm.space, cur_tag, "ParentTag") else {
                break;
            };
            if !seen_tags.insert(parent) {
                break;
            }
            let _ = vm.defs.ensure_loaded(&mut vm.space, parent);
            vm.log.extend(vm.defs.take_log());
            tag_ancestors.push(object_full_path(vm, parent));
            cur_tag = parent;
        }

        // Walk group -> ParentGroup chain up to 8 hops.
        let mut cur_group = start_group;
        let mut seen_groups = DetSet::new();
        for _ in 0..8 {
            if !seen_groups.insert(cur_group) {
                break;
            }
            let _ = vm.defs.ensure_loaded(&mut vm.space, cur_group);
            vm.log.extend(vm.defs.take_log());
            let group_path = object_full_path(vm, cur_group);

            let events = match read(&vm.space, cur_group, "DialogEvents") {
                Some(Value::Array(arr)) => arr.to_vec(),
                _ => Vec::new(),
            };
            let mut matched_idx: Option<usize> = None;
            let mut ancestor_idx: Option<usize> = None;
            for (i, entry) in events.iter().enumerate() {
                if !field_bool(&vm.space, entry, "bEnabled").unwrap_or(true) {
                    continue;
                }
                let Some(entry_tag_path) = field(&vm.space, entry, "Tag")
                    .and_then(|v| object_full_path_from_value(vm, v))
                else {
                    continue;
                };
                if entry_tag_path.eq_ignore_ascii_case(&tag_path) {
                    matched_idx = Some(i);
                    break;
                }
                if tag_ancestors.iter().any(|a| a.eq_ignore_ascii_case(&entry_tag_path)) {
                    ancestor_idx = Some(i);
                }
            }
            if let Some(ev_idx) = matched_idx.or(ancestor_idx) {
                let entry = &events[ev_idx];
                let mut visited_nodes = DetSet::new();
                if let Some(Value::Object(Some(action))) = field(&vm.space, entry, "OutputAction").cloned()
                    && let Some((info, speaker, output_delay)) = self.walk_dialog_node(
                        vm,
                        cur_group,
                        action,
                        events.len(),
                        wanted_speaker_leaf.as_deref(),
                        &mut visited_nodes,
                        0,
                    )
                {
                    let output_delay_f64 = sanitize_timer_sec(output_delay);
                    let base_dur = info
                        .duration_sec
                        .filter(|d| d.is_finite() && *d > 0.0)
                        .map(f64::from)
                        .unwrap_or_else(|| f64::from(DEFAULT_KISMET_DIALOG_DURATION_SEC));
                    let dur = sanitize_timer_sec(base_dur + output_delay_f64);
                    return Some((
                        KismetDialogCommand {
                            ak_event_id: info.short_id,
                            event_name: info.wwise_name,
                            speaker_hint: speaker.or_else(|| {
                                name_tag_val
                                    .and_then(|v| object_full_path_from_value(vm, v))
                                    .map(|p| leaf_of(&p).to_string())
                            }),
                            is_echo,
                            output_delay_sec: output_delay_f64 as f32,
                            group_path: Some(group_path),
                            tag_path: Some(tag_path),
                        },
                        dur,
                    ));
                }

                // Follow OutputLinksToStructs for 1-based FromNodeID == ev_idx + 1.
                if let Some(from_id) = i32::try_from(ev_idx + 1).ok()
                    && let Some((info, speaker, output_delay)) = self.follow_dialog_struct_links(
                        vm,
                        cur_group,
                        from_id,
                        events.len(),
                        wanted_speaker_leaf.as_deref(),
                        &mut visited_nodes,
                        0,
                    )
                {
                    let output_delay_f64 = sanitize_timer_sec(output_delay);
                    let base_dur = info
                        .duration_sec
                        .filter(|d| d.is_finite() && *d > 0.0)
                        .map(f64::from)
                        .unwrap_or_else(|| f64::from(DEFAULT_KISMET_DIALOG_DURATION_SEC));
                    let dur = sanitize_timer_sec(base_dur + output_delay_f64);
                    return Some((
                        KismetDialogCommand {
                            ak_event_id: info.short_id,
                            event_name: info.wwise_name,
                            speaker_hint: speaker.or_else(|| {
                                name_tag_val
                                    .and_then(|v| object_full_path_from_value(vm, v))
                                    .map(|p| leaf_of(&p).to_string())
                            }),
                            is_echo,
                            output_delay_sec: output_delay_f64 as f32,
                            group_path: Some(group_path),
                            tag_path: Some(tag_path),
                        },
                        dur,
                    ));
                }
            }

            match read(&vm.space, cur_group, "ParentGroup") {
                Some(Value::Object(Some(parent))) => cur_group = parent,
                _ => break,
            }
        }
        None
    }

    #[allow(clippy::too_many_arguments)]
    fn walk_dialog_node(
        &mut self,
        vm: &mut Vm,
        group: ObjRef,
        node: ObjRef,
        event_count: usize,
        wanted_speaker_leaf: Option<&str>,
        visited: &mut DetSet<ObjRef>,
        depth: usize,
    ) -> Option<(AkEventInfo, Option<String>, f64)> {
        if depth >= MAX_GRAPH_DEPTH || visited.len() >= MAX_DIALOG_WALK_NODES || !visited.insert(node) {
            return None;
        }
        let _ = vm.defs.ensure_loaded(&mut vm.space, node);
        vm.log.extend(vm.defs.take_log());

        // Check if this node is a Talk act (`TalkData` present).
        if let Some(Value::Array(talk_data)) = read(&vm.space, node, "TalkData")
            && !talk_data.is_empty()
        {
            let output_delay = sanitize_timer_sec(read_f64_prop(&vm.space, node, "OutputDelay").unwrap_or(0.0));
            if let Some((info, speaker)) = pick_talk_data_ak_event(vm, &talk_data, wanted_speaker_leaf) {
                return Some((info, speaker, output_delay));
            }
        }

        // Otherwise follow OutputLinks[].Links[] (Chance, RandomBranch, MissionSwitch, Compare, ObjectParameterSwitch).
        if let Some(Value::Array(outputs)) = read(&vm.space, node, "OutputLinks") {
            let outputs = outputs.to_vec();
            for out in &outputs {
                if let Some(Value::Array(links)) = field(&vm.space, out, "Links") {
                    for link in links.iter() {
                        if let Value::Object(Some(next_node)) = link
                            && let Some(hit) = self.walk_dialog_node(
                                vm,
                                group,
                                *next_node,
                                event_count,
                                wanted_speaker_leaf,
                                visited,
                                depth + 1,
                            )
                        {
                            return Some(hit);
                        }
                    }
                }
            }
        }

        // Also check OutputLinksToStructs by this node's NodeID.
        if let Some(node_id) = read_int_prop(&vm.space, node, "NodeID")
            && let Some(hit) = self.follow_dialog_struct_links(
                vm,
                group,
                node_id,
                event_count,
                wanted_speaker_leaf,
                visited,
                depth + 1,
            )
        {
            return Some(hit);
        }

        None
    }

    #[allow(clippy::too_many_arguments)]
    fn follow_dialog_struct_links(
        &mut self,
        vm: &mut Vm,
        group: ObjRef,
        from_id: i32,
        event_count: usize,
        wanted_speaker_leaf: Option<&str>,
        visited: &mut DetSet<ObjRef>,
        depth: usize,
    ) -> Option<(AkEventInfo, Option<String>, f64)> {
        if depth >= MAX_GRAPH_DEPTH || visited.len() >= MAX_DIALOG_WALK_NODES {
            return None;
        }
        let links = match read(&vm.space, group, "OutputLinksToStructs") {
            Some(Value::Array(arr)) => arr.to_vec(),
            _ => return None,
        };
        let templates = match read(&vm.space, group, "TalkActs") {
            Some(Value::Array(arr)) => arr.to_vec(),
            _ => Vec::new(),
        };
        let nodes = match read(&vm.space, group, "Nodes") {
            Some(Value::Array(arr)) => arr.to_vec(),
            _ => Vec::new(),
        };
        for link in &links {
            if visited.len() >= MAX_DIALOG_WALK_NODES {
                break;
            }
            if field_i32(&vm.space, link, "FromNodeID") != Some(from_id) {
                continue;
            }
            let Some(to_id) = field_i32(&vm.space, link, "ToNodeID") else {
                continue;
            };
            let Some(slot) = i32::try_from(event_count).ok().and_then(|ec| to_id.checked_sub(ec)) else {
                continue;
            };
            if slot > 0
                && let Some(idx) = usize::try_from(slot - 1).ok()
                && let Some(tmpl) = templates.get(idx)
            {
                let output_delay = sanitize_timer_sec(field_f64(&vm.space, tmpl, "OutputDelay").unwrap_or(0.0));
                if let Some(Value::Array(talk_data)) = field(&vm.space, tmpl, "TalkData")
                    && let Some((info, speaker)) = pick_talk_data_ak_event(vm, talk_data, wanted_speaker_leaf)
                {
                    return Some((info, speaker, output_delay));
                }
            }
            for node_val in &nodes {
                if let Value::Object(Some(node_obj)) = node_val {
                    let _ = vm.defs.ensure_loaded(&mut vm.space, *node_obj);
                    vm.log.extend(vm.defs.take_log());
                    if read_int_prop(&vm.space, *node_obj, "NodeID") == Some(to_id)
                        && let Some(hit) = self.walk_dialog_node(
                            vm,
                            group,
                            *node_obj,
                            event_count,
                            wanted_speaker_leaf,
                            visited,
                            depth + 1,
                        )
                    {
                        return Some(hit);
                    }
                }
            }
        }
        None
    }

    // -----------------------------------------------------------------------------------------------------------
    // Stock UE3 Flow & Logic Ops
    // -----------------------------------------------------------------------------------------------------------

    fn exec_finish_sequence(&mut self, vm: &mut Vm, op: ObjRef) {
        let label = read_text_prop(&vm.space, op, "OutputLabel").unwrap_or_default();
        let outer = self
            .op_outer
            .get(&op)
            .copied()
            .or_else(|| vm.space.heap.get(op).ok().and_then(|o| o.outer));
        if let Some(seq) = outer {
            if !label.is_empty() {
                self.fire_named_output(vm, seq, &label);
            } else {
                self.fire_output_index(vm, seq, 0);
            }
        }
    }

    fn exec_activate_remote_event(&mut self, vm: &mut Vm, op: ObjRef) {
        if let Some(name) = read_text_prop(&vm.space, op, "EventName")
            .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("None"))
        {
            let instigator = read(&vm.space, op, "Instigator").and_then(|v| match v {
                Value::Object(Some(o)) => Some(o),
                _ => None,
            });
            self.fire_remote_event(vm, &name, instigator);
        }
        self.fire_named_or_zero(vm, op, "Out");
    }

    fn exec_delay(&mut self, vm: &mut Vm, op: ObjRef, input_idx: i32, input_desc: &str) {
        let desc = input_desc.to_ascii_lowercase();
        let finished_idx = output_index_by_desc(&vm.space, op, "Finished").unwrap_or(0);
        let aborted_idx = output_index_by_desc(&vm.space, op, "Aborted").unwrap_or(1);

        if desc == "stop" || (desc.is_empty() && input_idx == 1) {
            let mut removed = false;
            self.latent_ops.retain(|l| {
                if matches!(l, LatentOp::Delay { op: o, .. } if *o == op) {
                    removed = true;
                    false
                } else {
                    true
                }
            });
            if removed {
                self.fire_output_index(vm, op, aborted_idx);
            }
            return;
        }
        if desc == "pause" || (desc.is_empty() && input_idx == 2) {
            for l in &mut self.latent_ops {
                if let LatentOp::Delay { op: o, paused, .. } = l
                    && *o == op
                {
                    *paused = !*paused;
                }
            }
            return;
        }

        // Start (input 0 or "Start"): read linked Duration var or own Duration property.
        let duration = self
            .read_first_float_var(vm, op, "Duration")
            .map(sanitize_timer_sec)
            .or_else(|| read_timer_prop(&vm.space, op, "Duration"))
            .unwrap_or(0.0);
        if duration <= 1e-6 {
            self.fire_output_index(vm, op, finished_idx);
        } else {
            self.push_latent_op(LatentOp::Delay {
                op,
                remaining_sec: duration,
                paused: false,
                output_idx: finished_idx,
                from_level_startup: self.current_impulse_from_level_startup,
            });
        }
    }

    fn exec_gate(&mut self, vm: &mut Vm, op: ObjRef, input_idx: i32, input_desc: &str) {
        let desc = input_desc.to_ascii_lowercase();
        let is_open = self
            .gate_open
            .get(&op)
            .copied()
            .or_else(|| read_bool_prop(&vm.space, op, "bOpen"))
            .unwrap_or(true);
        let action = match desc.as_str() {
            "in" | "enter" => 0,
            "open" => 1,
            "close" => 2,
            "toggle" => 3,
            _ => input_idx,
        };
        match action {
            1 => {
                self.gate_open.insert(op, true);
                let _ = write_bool_prop(&mut vm.space, op, "bOpen", true);
            }
            2 => {
                self.gate_open.insert(op, false);
                let _ = write_bool_prop(&mut vm.space, op, "bOpen", false);
            }
            3 => {
                let next = !is_open;
                self.gate_open.insert(op, next);
                let _ = write_bool_prop(&mut vm.space, op, "bOpen", next);
            }
            _ => {
                if !is_open {
                    return;
                }
                self.fire_named_or_zero(vm, op, "Out");
                let auto_close = read_int_prop(&vm.space, op, "AutoCloseCount").unwrap_or(0);
                if auto_close > 0 {
                    let cur = self
                        .gate_close_count
                        .get(&op)
                        .copied()
                        .or_else(|| read_int_prop(&vm.space, op, "CurrentCloseCount"))
                        .unwrap_or(0)
                        .saturating_add(1);
                    if cur >= auto_close {
                        self.gate_open.insert(op, false);
                        self.gate_close_count.insert(op, 0);
                        let _ = write_bool_prop(&mut vm.space, op, "bOpen", false);
                        let _ = write_int_or_float_prop(&mut vm.space, op, "CurrentCloseCount", 0);
                    } else {
                        self.gate_close_count.insert(op, cur);
                        let _ = write_int_or_float_prop(&mut vm.space, op, "CurrentCloseCount", cur);
                    }
                }
            }
        }
    }

    fn exec_switch(&mut self, vm: &mut Vm, op: ObjRef) {
        let out_count = match read(&vm.space, op, "OutputLinks") {
            Some(Value::Array(arr)) => arr.len(),
            _ => 0,
        };
        if out_count == 0 {
            return;
        }
        let link_count = read_int_prop(&vm.space, op, "LinkCount")
            .and_then(|n| usize::try_from(n).ok())
            .filter(|&n| n > 0)
            .unwrap_or(out_count)
            .min(out_count);
        let inc = read_int_prop(&vm.space, op, "IncrementAmount")
            .and_then(|n| usize::try_from(n).ok())
            .filter(|&n| n > 0)
            .unwrap_or(1);
        let looping = read_bool_prop(&vm.space, op, "bLooping").unwrap_or(false);
        let idx = *self.switch_cursor.entry(op).or_insert(0);
        if idx < link_count {
            self.fire_output_index(vm, op, idx);
            let next = idx + inc;
            self.switch_cursor.insert(
                op,
                if next >= link_count {
                    if looping { next % link_count } else { link_count }
                } else {
                    next
                },
            );
        }
    }

    fn exec_random_switch(&mut self, vm: &mut Vm, op: ObjRef) {
        let enabled: Vec<usize> = match read(&vm.space, op, "OutputLinks") {
            Some(Value::Array(arr)) => arr
                .iter()
                .enumerate()
                .filter(|(_, o)| !field_bool(&vm.space, o, "bDisabled").unwrap_or(false))
                .map(|(i, _)| i)
                .collect(),
            _ => Vec::new(),
        };
        if enabled.is_empty() {
            return;
        }
        let pick = usize::from(vm.rng.crt(CrtStream::Dialog).rand15()) % enabled.len();
        self.fire_output_index(vm, op, enabled[pick]);
    }

    fn exec_and_gate(&mut self, vm: &mut Vm, op: ObjRef, input_idx: i32) {
        let total_inputs = match read(&vm.space, op, "InputLinks") {
            Some(Value::Array(arr)) => arr.len().max(1),
            _ => 1,
        };
        let entry = self.and_gate_fired_inputs.entry(op).or_default();
        entry.insert(input_idx);
        if entry.len() >= total_inputs {
            entry.clear();
            self.fire_named_or_zero(vm, op, "Out");
        }
    }

    fn exec_toggle_hidden(&mut self, vm: &mut Vm, op: ObjRef, input_idx: i32, input_desc: &str) {
        let targets = self.resolve_object_vars(vm, op, "Target");
        let desc = input_desc.to_ascii_lowercase();
        let mode = match desc.as_str() {
            "hide" => 0,
            "unhide" | "show" => 1,
            "toggle" => 2,
            _ => input_idx,
        };
        for target in targets {
            let cur = read_bool_prop(&vm.space, target, "bHidden").unwrap_or(false);
            let next = match mode {
                0 => true,
                1 => false,
                _ => !cur,
            };
            let _ = write_bool_prop(&mut vm.space, target, "bHidden", next);
            let actor_path = object_full_path(vm, target);
            if !actor_path.is_empty() {
                push_bounded_cmd(
                    &mut self.frame_visibility_overrides,
                    &mut self.diagnostics,
                    "frame_visibility_overrides_overflow",
                    (actor_path, !next),
                );
            }
        }
        self.fire_named_or_zero(vm, op, "Out");
    }

    fn exec_attach_to_actor(&mut self, vm: &mut Vm, op: ObjRef) {
        let parents = self.resolve_object_vars(vm, op, "Target");
        let attachments = self.resolve_object_vars(vm, op, "Attachment");
        let bone_or_socket = read_text_prop(&vm.space, op, "BoneName")
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("None"));
        let detach = read_bool_prop(&vm.space, op, "bDetach").unwrap_or(false);
        for attachment in attachments {
            let target_actor = object_full_path(vm, attachment);
            if target_actor.is_empty() {
                continue;
            }
            if parents.is_empty() {
                push_bounded_cmd(
                    &mut self.frame_attachment_cmds,
                    &mut self.diagnostics,
                    "frame_attachment_cmds_overflow",
                    KismetAttachmentCommand {
                        target_actor,
                        parent_actor: String::new(),
                        bone_or_socket: bone_or_socket.clone(),
                        detach,
                    },
                );
            } else {
                for &parent in &parents {
                    let parent_actor = object_full_path(vm, parent);
                    push_bounded_cmd(
                        &mut self.frame_attachment_cmds,
                        &mut self.diagnostics,
                        "frame_attachment_cmds_overflow",
                        KismetAttachmentCommand {
                            target_actor: target_actor.clone(),
                            parent_actor,
                            bone_or_socket: bone_or_socket.clone(),
                            detach,
                        },
                    );
                }
            }
        }
        self.fire_named_or_zero(vm, op, "Out");
    }

    fn exec_toggle_cinematic_mode(
        &mut self,
        vm: &mut Vm,
        op: ObjRef,
        input_idx: i32,
        input_desc: &str,
    ) {
        let desc = input_desc.to_ascii_lowercase();
        let next = match desc.as_str() {
            "enable" | "on" => true,
            "disable" | "off" => false,
            "toggle" => !self.cinematic_mode.unwrap_or(false),
            _ => match input_idx {
                0 => true,
                1 => false,
                _ => !self.cinematic_mode.unwrap_or(false),
            },
        };
        if self.reload_hydration.is_mid_chapter_reload
            && self.current_impulse_from_level_startup
            && next
        {
            self.push_trace(format!(
                "toggle_cinematic_mode {} suppressed (mid-chapter reload level-startup)",
                object_leaf_name(&vm.space, op)
            ));
            self.fire_named_or_zero(vm, op, "Out");
            return;
        }
        self.cinematic_mode = Some(next);
        self.fire_named_or_zero(vm, op, "Out");
    }

    fn exec_toggle_input(&mut self, vm: &mut Vm, op: ObjRef, input_idx: i32, input_desc: &str) {
        let desc = input_desc.to_ascii_lowercase();
        // `SeqAct_ToggleInput` InputLinks: 0 = "Turn On" (input unlocked -> false),
        // 1 = "Turn Off" (input locked -> true), 2 = "Toggle".
        let next_locked = match desc.as_str() {
            "turn on" | "on" | "enable" => false,
            "turn off" | "off" | "disable" => true,
            "toggle" => !self.input_locked.unwrap_or(false),
            _ => match input_idx {
                0 => false,
                1 => true,
                _ => !self.input_locked.unwrap_or(false),
            },
        };
        if self.reload_hydration.is_mid_chapter_reload
            && self.current_impulse_from_level_startup
            && next_locked
        {
            self.push_trace(format!(
                "toggle_input {} suppressed (mid-chapter reload level-startup)",
                object_leaf_name(&vm.space, op)
            ));
            self.fire_named_or_zero(vm, op, "Out");
            return;
        }
        self.input_locked = Some(next_locked);
        self.fire_named_or_zero(vm, op, "Out");
    }

    fn exec_toggle(&mut self, vm: &mut Vm, op: ObjRef, input_idx: i32, input_desc: &str) {
        let targets = self.resolve_object_vars(vm, op, "Target");
        let desc = input_desc.to_ascii_lowercase();
        let mode = match desc.as_str() {
            "turn on" | "on" => 0,
            "turn off" | "off" => 1,
            "toggle" => 2,
            _ => input_idx,
        };
        let mut door_targets = Vec::new();
        let op_class = self.op_class_of(vm, op);
        let op_name = object_leaf_name(&vm.space, op);
        for target in &targets {
            let cls = ow_attr::eval::class_path(&vm.space, *target);
            let target_path = object_full_path(vm, *target);
            if cls.contains("Door") || cls.contains("Mover") || cls.contains("InterpActor") {
                door_targets.push(target_path.clone());
            }
            let is_blocking_vol = cls.contains("BlockingVolume");
            let mut toggled_enabled: Option<bool> = None;
            if let Some(cur) = read_bool_prop(&vm.space, *target, "bCurrentlyActive") {
                let next = match mode {
                    0 => true,
                    1 => false,
                    _ => !cur,
                };
                let _ = write_bool_prop(&mut vm.space, *target, "bCurrentlyActive", next);
                toggled_enabled = Some(next);
            } else if let Some(cur) = read_bool_prop(&vm.space, *target, "bEnabled") {
                let next = match mode {
                    0 => true,
                    1 => false,
                    _ => !cur,
                };
                let _ = write_bool_prop(&mut vm.space, *target, "bEnabled", next);
                toggled_enabled = Some(next);
            } else if is_blocking_vol {
                let cur = read_bool_prop(&vm.space, *target, "bCollideActors").unwrap_or(true);
                let next = match mode {
                    0 => true,
                    1 => false,
                    _ => !cur,
                };
                let _ = write_bool_prop(&mut vm.space, *target, "bCollideActors", next);
                let _ = write_bool_prop(&mut vm.space, *target, "bBlockActors", next);
                toggled_enabled = Some(next);
            }
            if is_blocking_vol && let Some(enabled) = toggled_enabled {
                push_bounded_cmd(
                    &mut self.frame_collision_toggles,
                    &mut self.diagnostics,
                    "frame_collision_toggles_overflow",
                    KismetCollisionToggleCommand {
                        op_class: op_class.clone(),
                        op_name: op_name.clone(),
                        actor_path: target_path,
                        enabled,
                    },
                );
            }
        }
        if !door_targets.is_empty() {
            push_bounded_cmd(
                &mut self.frame_door_cmds,
                &mut self.diagnostics,
                "frame_door_cmds_overflow",
                KismetDoorCommand {
                    op_class,
                    op_name,
                    action: match mode {
                        0 => "TurnOn",
                        1 => "TurnOff",
                        _ => "Toggle",
                    }
                    .to_string(),
                    targets: door_targets,
                    state: None,
                },
            );
        }
        self.fire_named_or_zero(vm, op, "Out");
    }

    fn exec_change_collision(&mut self, vm: &mut Vm, op: ObjRef, cls_path: &str) {
        let targets = self.resolve_object_vars(vm, op, "Target");
        let collide = read_bool_prop(&vm.space, op, "bCollideActors").unwrap_or(true);
        let block = read_bool_prop(&vm.space, op, "bBlockActors").unwrap_or(collide);
        let col_type_blocks = match read(&vm.space, op, "CollisionType") {
            Some(Value::Byte(b)) => matches!(b, 0 | 2 | 6 | 9),
            Some(Value::Name(id)) => {
                let name = vm.space.names.text(id).to_ascii_lowercase();
                name == "collide_customdefault"
                    || name == "collide_blockall"
                    || name == "collide_blockallbutweapons"
                    || (name.starts_with("collide_blockall") && !name.contains("weapon"))
            }
            _ => true,
        };
        let enabled = collide && block && col_type_blocks;
        let op_name = object_leaf_name(&vm.space, op);
        for target in targets {
            let _ = write_bool_prop(&mut vm.space, target, "bCollideActors", collide);
            let _ = write_bool_prop(&mut vm.space, target, "bBlockActors", block);
            let actor_path = object_full_path(vm, target);
            push_bounded_cmd(
                &mut self.frame_collision_toggles,
                &mut self.diagnostics,
                "frame_collision_toggles_overflow",
                KismetCollisionToggleCommand {
                    op_class: cls_path.to_string(),
                    op_name: op_name.clone(),
                    actor_path,
                    enabled,
                },
            );
        }
        self.fire_named_or_zero(vm, op, "Out");
    }

    fn exec_display_training_message(&mut self, vm: &mut Vm, op: ObjRef, cls_path: &str) {
        let title = read_text_prop(&vm.space, op, "MessageTitle")
            .or_else(|| read_text_prop(&vm.space, op, "Title"))
            .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("None"));
        let message = read_text_prop(&vm.space, op, "Message")
            .or_else(|| read_text_prop(&vm.space, op, "MessageBody"))
            .or_else(|| read_text_prop(&vm.space, op, "TrainingMessage"))
            .or_else(|| read_text_prop(&vm.space, op, "ObjComment"))
            .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("None"));
        let duration_sec = read_timer_prop(&vm.space, op, "Duration")
            .or_else(|| read_timer_prop(&vm.space, op, "DisplayTime"))
            .map(|d| d as f32);
        push_bounded_cmd(
            &mut self.frame_training_messages,
            &mut self.diagnostics,
            "frame_training_messages_overflow",
            KismetTrainingMessageCommand {
                op_class: cls_path.to_string(),
                op_name: object_leaf_name(&vm.space, op),
                title,
                message,
                duration_sec,
            },
        );
        self.fire_named_or_zero(vm, op, "Out");
    }

    fn exec_teleport(&mut self, vm: &mut Vm, op: ObjRef) {
        let targets = self.resolve_object_vars(vm, op, "Target");
        let update_rot = read_bool_prop(&vm.space, op, "bUpdateRotation").unwrap_or(true);
        let dest_pose: Option<([f32; 3], Option<Rotator>)> =
            if let Some(dest_actor) = self.resolve_first_object_var(vm, op, "Destination") {
                let loc = read(&vm.space, dest_actor, "Location").and_then(|v| vector_of(&vm.space, &v));
                let rot = read(&vm.space, dest_actor, "Rotation").and_then(|v| rotator_of(&vm.space, &v));
                loc.map(|l| (l, rot))
            } else {
                self.read_first_vector_var(vm, op, "Destination").map(|l| (l, None))
            };
        if let Some((loc, maybe_rot)) = dest_pose {
            for target in targets {
                let _ = write_vector_prop(&mut vm.space, target, "Location", loc);
                if update_rot && let Some(rot) = maybe_rot {
                    let _ = write_rotator_prop(&mut vm.space, target, "Rotation", rot);
                }
            }
        }
        self.fire_named_or_zero(vm, op, "Out");
    }

    fn exec_camera_fade(&mut self, vm: &mut Vm, op: ObjRef) {
        if self.reload_hydration.is_mid_chapter_reload && self.current_impulse_from_level_startup {
            self.push_trace(format!(
                "camera_fade {} suppressed (mid-chapter reload level-startup)",
                object_leaf_name(&vm.space, op)
            ));
            self.fire_named_or_zero(vm, op, "Out");
            return;
        }
        let fade_alpha_vec = read_vector2d_prop(&vm.space, op, "FadeAlpha");
        let explicit_to_prop = read_f64_prop(&vm.space, op, "FadeOpacity")
            .or_else(|| read_f64_prop(&vm.space, op, "ToAlpha"));
        let use_current_fade = read_bool_prop(&vm.space, op, "bUseCurrentFade").unwrap_or(false);
        let prev_fade = self.active_camera_fade.clone();

        let (from_alpha, to_alpha) = if let Some([x, y]) = fade_alpha_vec
            && (x.abs() > 1e-6 || y.abs() > 1e-6)
        {
            let from = if use_current_fade {
                prev_fade.as_ref().map(|f| f.alpha).unwrap_or(x)
            } else {
                x
            };
            (from.clamp(0.0, 1.0), y.clamp(0.0, 1.0))
        } else if let Some(to) = explicit_to_prop {
            let from = prev_fade
                .as_ref()
                .map(|f| f.alpha)
                .or_else(|| read_f64_prop(&vm.space, op, "FromAlpha").map(|v| v as f32))
                .unwrap_or(0.0)
                .clamp(0.0, 1.0);
            (from, to.clamp(0.0, 1.0) as f32)
        } else if let Some([x, y]) = fade_alpha_vec {
            let from = if use_current_fade {
                prev_fade.as_ref().map(|f| f.alpha).unwrap_or(x)
            } else {
                x
            };
            (from.clamp(0.0, 1.0), y.clamp(0.0, 1.0))
        } else {
            let from = prev_fade
                .as_ref()
                .map(|f| f.alpha)
                .or_else(|| read_f64_prop(&vm.space, op, "FromAlpha").map(|v| v as f32))
                .unwrap_or(0.0)
                .clamp(0.0, 1.0);
            (from, 1.0)
        };

        let duration_sec = read_timer_prop(&vm.space, op, "FadeTime")
            .or_else(|| read_timer_prop(&vm.space, op, "Duration"))
            .unwrap_or(1.0) as f32;
        let hold_when_finished = read_bool_prop(&vm.space, op, "bPersistFade")
            .or_else(|| read_bool_prop(&vm.space, op, "bHoldWhenFinished"))
            .unwrap_or(true);
        let fade_audio = read_bool_prop(&vm.space, op, "bFadeAudio").unwrap_or(false);
        let raw_color = read_color_rgb_f32(&vm.space, op, "FadeColor");
        // Preserve/inherit active camera fade color when `FadeColor` is untagged or remains at the black
        // CDO default while fading out an already-seeded colored fade (e.g. white `1.0 -> 0.0` on new-game entry).
        let color = match raw_color {
            Some(c) if c.iter().any(|&v| v > 1e-4) => c,
            Some(_) => {
                if let Some(prev) = &prev_fade
                    && to_alpha < from_alpha
                    && prev.color.iter().any(|&v| v > 1e-4)
                {
                    prev.color
                } else {
                    [0.0, 0.0, 0.0]
                }
            }
            None => prev_fade.as_ref().map(|f| f.color).unwrap_or([0.0, 0.0, 0.0]),
        };

        let initial_alpha = if duration_sec <= 1e-5 { to_alpha } else { from_alpha };
        let state = KismetCameraFadeState {
            alpha: initial_alpha,
            from_alpha,
            to_alpha,
            color,
            duration_sec,
            elapsed_sec: 0.0,
            hold_when_finished,
            fade_audio,
        };
        let op_class = self.op_class_of(vm, op);
        push_bounded_cmd(
            &mut self.frame_camera_fade_cmds,
            &mut self.diagnostics,
            "frame_camera_fade_cmds_overflow",
            KismetCameraFadeCommand {
                op_class,
                op_name: object_leaf_name(&vm.space, op),
                state: state.clone(),
            },
        );
        // Cancel any prior in-flight camera fade so an older latent fade can never overwrite this newer fade.
        self.latent_ops
            .retain(|l| !matches!(l, LatentOp::CameraFade { .. }));
        self.active_camera_fade = Some(state.clone());
        if duration_sec > 1e-5 {
            self.push_latent_op(LatentOp::CameraFade { op, state });
        } else if !hold_when_finished {
            self.active_camera_fade = None;
        }
        self.fire_named_or_zero(vm, op, "Out");
    }

    fn exec_log(&mut self, vm: &mut Vm, op: ObjRef) {
        let comment = read_text_prop(&vm.space, op, "ObjComment").unwrap_or_default();
        let line = format!("kismet log {}: {comment}", object_leaf_name(&vm.space, op));
        vm.log.push(line.clone());
        self.push_trace(line);
        self.fire_named_or_zero(vm, op, "Out");
    }

    fn exec_set_bool(&mut self, vm: &mut Vm, op: ObjRef) {
        let val = self
            .read_first_bool_var(vm, op, "Value")
            .or_else(|| read_bool_prop(&vm.space, op, "DefaultValue"))
            .unwrap_or(false);
        self.write_bool_vars(vm, op, "Target", val);
        self.fire_named_or_zero(vm, op, "Out");
    }

    fn exec_set_int(&mut self, vm: &mut Vm, op: ObjRef) {
        let val = self
            .read_first_int_var(vm, op, "Value")
            .or_else(|| read_int_prop(&vm.space, op, "Value"))
            .or_else(|| read_int_prop(&vm.space, op, "DefaultValue"))
            .unwrap_or(0);
        self.write_int_vars(vm, op, "Target", val);
        self.fire_named_or_zero(vm, op, "Out");
    }

    fn exec_set_float(&mut self, vm: &mut Vm, op: ObjRef) {
        let val = self
            .read_first_float_var(vm, op, "Value")
            .or_else(|| read_f64_prop(&vm.space, op, "Value"))
            .or_else(|| read_f64_prop(&vm.space, op, "DefaultValue"))
            .unwrap_or(0.0) as f32;
        self.write_float_vars(vm, op, "Target", val);
        self.fire_named_or_zero(vm, op, "Out");
    }

    fn exec_set_string(&mut self, vm: &mut Vm, op: ObjRef) {
        let val = self
            .read_first_string_var(vm, op, "Value")
            .or_else(|| read_text_prop(&vm.space, op, "Value"))
            .unwrap_or_default();
        self.write_string_vars(vm, op, "Target", &val);
        self.fire_named_or_zero(vm, op, "Out");
    }

    fn exec_set_vector(&mut self, vm: &mut Vm, op: ObjRef) {
        let val = self
            .read_first_vector_var(vm, op, "Value")
            .or_else(|| read(&vm.space, op, "DefaultValue").and_then(|v| vector_of(&vm.space, &v)))
            .unwrap_or([0.0; 3]);
        self.write_vector_vars(vm, op, "Target", val);
        self.fire_named_or_zero(vm, op, "Out");
    }

    fn exec_set_object(&mut self, vm: &mut Vm, op: ObjRef) {
        let val = self
            .resolve_first_object_var(vm, op, "Value")
            .or_else(|| match read(&vm.space, op, "ObjValue") {
                Some(Value::Object(Some(o))) => Some(o),
                _ => None,
            });
        if let Some(obj) = val {
            self.write_object_vars(vm, op, "Target", obj);
        }
        self.fire_named_or_zero(vm, op, "Out");
    }

    fn exec_compare_bool(&mut self, vm: &mut Vm, op: ObjRef) {
        let result = self.read_first_bool_var(vm, op, "Bool").unwrap_or(false);
        let _ = write_bool_prop(&mut vm.space, op, "bResult", result);
        self.fire_named_output(vm, op, if result { "True" } else { "False" });
    }

    fn exec_compare_int(&mut self, vm: &mut Vm, op: ObjRef) {
        let a = self
            .read_first_int_var(vm, op, "A")
            .or_else(|| read_int_prop(&vm.space, op, "ValueA"))
            .unwrap_or(0);
        let b = self
            .read_first_int_var(vm, op, "B")
            .or_else(|| read_int_prop(&vm.space, op, "ValueB"))
            .unwrap_or(0);
        if a <= b {
            self.fire_named_output(vm, op, "A <= B");
        }
        if a > b {
            self.fire_named_output(vm, op, "A > B");
        }
        if a == b {
            self.fire_named_output(vm, op, "A == B");
        }
        if a < b {
            self.fire_named_output(vm, op, "A < B");
        }
        if a >= b {
            self.fire_named_output(vm, op, "A >= B");
        }
    }

    fn exec_compare_float(&mut self, vm: &mut Vm, op: ObjRef) {
        let a = self
            .read_first_float_var(vm, op, "A")
            .or_else(|| read_f64_prop(&vm.space, op, "ValueA"))
            .unwrap_or(0.0);
        let b = self
            .read_first_float_var(vm, op, "B")
            .or_else(|| read_f64_prop(&vm.space, op, "ValueB"))
            .unwrap_or(0.0);
        if a <= b {
            self.fire_named_output(vm, op, "A <= B");
        }
        if a > b {
            self.fire_named_output(vm, op, "A > B");
        }
        if (a - b).abs() <= 1e-6 {
            self.fire_named_output(vm, op, "A == B");
        }
        if a < b {
            self.fire_named_output(vm, op, "A < B");
        }
        if a >= b {
            self.fire_named_output(vm, op, "A >= B");
        }
    }

    fn exec_compare_object(&mut self, vm: &mut Vm, op: ObjRef) {
        let a = self.resolve_first_object_var(vm, op, "A");
        let b = self.resolve_first_object_var(vm, op, "B");
        if a == b {
            self.fire_named_output(vm, op, "A == B");
        } else {
            self.fire_named_output(vm, op, "A != B");
        }
    }

    /// Stock UE3 `Engine.SeqCond_CompareString` (`UNVERIFIED` in game).
    fn exec_compare_string(&mut self, vm: &mut Vm, op: ObjRef) {
        let a = self
            .read_first_string_var(vm, op, "A")
            .or_else(|| read_text_prop(&vm.space, op, "ValueA"))
            .unwrap_or_default();
        let b = self
            .read_first_string_var(vm, op, "B")
            .or_else(|| read_text_prop(&vm.space, op, "ValueB"))
            .unwrap_or_default();
        if a == b {
            self.fire_named_output(vm, op, "A == B");
        } else {
            self.fire_named_output(vm, op, "A != B");
        }
    }

    /// Stock UE3 float arithmetic (`AddFloat`, `SubtractFloat`, `MultiplyFloat`, `DivideFloat`;
    /// finite & divide-by-zero guarded; `UNVERIFIED` in game).
    fn exec_float_arith(&mut self, vm: &mut Vm, op: ObjRef, kind: FloatArithOp) {
        let a = self
            .read_first_float_var(vm, op, "A")
            .or_else(|| read_f64_prop(&vm.space, op, "ValueA"))
            .unwrap_or(0.0);
        let b = self
            .read_first_float_var(vm, op, "B")
            .or_else(|| read_f64_prop(&vm.space, op, "ValueB"))
            .unwrap_or(0.0);
        let raw = match kind {
            FloatArithOp::Add => a + b,
            FloatArithOp::Sub => a - b,
            FloatArithOp::Mul => a * b,
            FloatArithOp::Div => {
                if !b.is_finite() || b.abs() <= 1e-12 {
                    0.0
                } else {
                    a / b
                }
            }
        };
        let finite_f64 = if raw.is_finite() { raw } else { 0.0 };
        let res_f32 = finite_f64 as f32;
        let res_f32 = if res_f32.is_finite() { res_f32 } else { 0.0 };
        let res_i32 = finite_f64.trunc().clamp(f64::from(i32::MIN), f64::from(i32::MAX)) as i32;
        self.write_float_vars(vm, op, "FloatResult", res_f32);
        self.write_float_vars(vm, op, "Result", res_f32);
        self.write_int_vars(vm, op, "IntResult", res_i32);
        self.fire_named_or_zero(vm, op, "Out");
    }

    /// Stock UE3 integer arithmetic (`AddInt`, `SubtractInt`, `MultiplyInt`, `DivideInt`;
    /// saturating & divide-by-zero guarded; `UNVERIFIED` in game).
    fn exec_int_arith(&mut self, vm: &mut Vm, op: ObjRef, kind: IntArithOp) {
        let a = self
            .read_first_int_var(vm, op, "A")
            .or_else(|| read_int_prop(&vm.space, op, "ValueA"))
            .unwrap_or(0);
        let b = self
            .read_first_int_var(vm, op, "B")
            .or_else(|| read_int_prop(&vm.space, op, "ValueB"))
            .unwrap_or(0);
        let res = match kind {
            IntArithOp::Add => a.saturating_add(b),
            IntArithOp::Sub => a.saturating_sub(b),
            IntArithOp::Mul => a.saturating_mul(b),
            IntArithOp::Div => {
                if b == 0 {
                    0
                } else {
                    a.saturating_div(b)
                }
            }
        };
        self.write_int_vars(vm, op, "IntResult", res);
        self.write_int_vars(vm, op, "Result", res);
        self.write_float_vars(vm, op, "FloatResult", res as f32);
        self.fire_named_or_zero(vm, op, "Out");
    }

    /// Stock UE3 `Engine.SeqAct_ModifyObjectList` (`Add To List` / `Remove From List` / `Empty List`;
    /// `UNVERIFIED` in game).
    fn exec_modify_object_list(&mut self, vm: &mut Vm, op: ObjRef, input_idx: i32, input_desc: &str) {
        let desc = input_desc.to_ascii_lowercase();
        let mode = if desc.contains("empty") || desc.contains("clear") {
            2
        } else if desc.contains("remove") {
            1
        } else if desc.contains("add") {
            0
        } else {
            input_idx
        };
        let list_vars = self.linked_variable_handles(vm, op, "Object List");
        let refs = self.resolve_object_vars(vm, op, "Object Ref");
        let mut last_len: i32 = 0;
        for var in list_vars {
            let mut items: Vec<ObjRef> = match read(&vm.space, var, "ObjList") {
                Some(Value::Array(arr)) => arr
                    .iter()
                    .filter_map(|v| match v {
                        Value::Object(Some(r)) => Some(*r),
                        _ => None,
                    })
                    .collect(),
                _ => Vec::new(),
            };
            match mode {
                0 => {
                    for &r in &refs {
                        if !items.contains(&r) {
                            items.push(r);
                        }
                    }
                }
                1 => {
                    items.retain(|existing| !refs.contains(existing));
                }
                2 => {
                    items.clear();
                }
                _ => {}
            }
            last_len = i32::try_from(items.len()).unwrap_or(i32::MAX);
            let _ = write_object_list_prop(&mut vm.space, var, "ObjList", &items);
        }
        self.write_int_vars(vm, op, "List Entries Count", last_len);
        self.fire_named_or_zero(vm, op, "Out");
    }

    /// Stock UE3 `Engine.SeqAct_SetPhysics` (`NewPhysics` byte/enum written to `Target` actors; `UNVERIFIED`).
    fn exec_set_physics(&mut self, vm: &mut Vm, op: ObjRef) {
        let targets = self.resolve_object_vars(vm, op, "Target");
        if let Some(raw_phys) = read_int_prop(&vm.space, op, "NewPhysics")
            && let Ok(phys_byte) = u8::try_from(raw_phys)
        {
            for target in targets {
                let _ = write_byte_prop(&mut vm.space, target, "Physics", phys_byte);
            }
        }
        self.fire_named_or_zero(vm, op, "Out");
    }

    /// Stock UE3 `Engine.SeqAct_SetVelocity` (finite-guarded `VelocityDir * VelocityMag` written to
    /// `Target` actors' `Velocity`, honoring `bVelocityRelativeToActorRotation`; `UNVERIFIED`).
    fn exec_set_velocity(&mut self, vm: &mut Vm, op: ObjRef) {
        let targets = self.resolve_object_vars(vm, op, "Target");
        let dir = match read(&vm.space, op, "VelocityDir") {
            Some(v) => {
                let Some(vec) = vector_of(&vm.space, &v) else {
                    self.fire_named_or_zero(vm, op, "Out");
                    return;
                };
                vec
            }
            None => [0.0; 3],
        };
        let mag = match read(&vm.space, op, "VelocityMag") {
            Some(Value::Float(f)) => {
                if !f.is_finite() {
                    self.fire_named_or_zero(vm, op, "Out");
                    return;
                }
                f64::from(f)
            }
            Some(Value::Int(i)) => f64::from(i),
            Some(Value::Byte(b)) => f64::from(b),
            None => 1.0,
            _ => {
                self.fire_named_or_zero(vm, op, "Out");
                return;
            }
        };
        let relative = read_bool_prop(&vm.space, op, "bVelocityRelativeToActorRotation").unwrap_or(false);
        if !dir.iter().all(|c| c.is_finite()) || !mag.is_finite() {
            self.fire_named_or_zero(vm, op, "Out");
            return;
        }
        let base_vel = [
            f64::from(dir[0]) * mag,
            f64::from(dir[1]) * mag,
            f64::from(dir[2]) * mag,
        ];
        for target in targets {
            let final_vel_f64 = if relative
                && let Some(rot) = read(&vm.space, target, "Rotation").and_then(|v| rotator_of(&vm.space, &v))
            {
                let axes = crate::frame::rotator_axes(rot);
                [
                    base_vel[0] * axes[0][0] + base_vel[1] * axes[1][0] + base_vel[2] * axes[2][0],
                    base_vel[0] * axes[0][1] + base_vel[1] * axes[1][1] + base_vel[2] * axes[2][1],
                    base_vel[0] * axes[0][2] + base_vel[1] * axes[1][2] + base_vel[2] * axes[2][2],
                ]
            } else {
                base_vel
            };
            if final_vel_f64.iter().all(|c| crate::frame::fits_f32(*c)) {
                let vel = [
                    final_vel_f64[0] as f32,
                    final_vel_f64[1] as f32,
                    final_vel_f64[2] as f32,
                ];
                let _ = write_vector_prop(&mut vm.space, target, "Velocity", vel);
            }
        }
        self.fire_named_or_zero(vm, op, "Out");
    }

    /// Stock UE3 `Engine.SeqAct_ToggleGodMode` (records bounded host god-mode state; `UNVERIFIED` in game).
    fn exec_toggle_god_mode(&mut self, vm: &mut Vm, op: ObjRef, input_idx: i32, input_desc: &str) {
        let desc = input_desc.to_ascii_lowercase();
        let next = match desc.as_str() {
            "enable" | "on" | "turn on" => true,
            "disable" | "off" | "turn off" => false,
            "toggle" => !self.god_mode.unwrap_or(false),
            _ => match input_idx {
                0 => true,
                1 => false,
                _ => !self.god_mode.unwrap_or(false),
            },
        };
        self.god_mode = Some(next);
        self.fire_named_or_zero(vm, op, "Out");
    }

    /// Stock UE3 `Engine.SeqAct_SetBlockRigidBody` (safe collision toggle / state emission; `UNVERIFIED`).
    fn exec_set_block_rigid_body(&mut self, vm: &mut Vm, op: ObjRef, input_idx: i32, input_desc: &str) {
        let targets = self.resolve_object_vars(vm, op, "Target");
        let desc = input_desc.to_ascii_lowercase();
        let enabled = match desc.as_str() {
            "turn on" | "on" | "enable" => true,
            "turn off" | "off" | "disable" => false,
            _ => input_idx == 0,
        };
        let op_class = self.op_class_of(vm, op);
        let op_name = object_leaf_name(&vm.space, op);
        for target in targets {
            let _ = write_bool_prop(&mut vm.space, target, "bBlockActors", enabled);
            let actor_path = object_full_path(vm, target);
            if !actor_path.is_empty() {
                push_bounded_cmd(
                    &mut self.frame_collision_toggles,
                    &mut self.diagnostics,
                    "frame_collision_toggles_overflow",
                    KismetCollisionToggleCommand {
                        op_class: op_class.clone(),
                        op_name: op_name.clone(),
                        actor_path,
                        enabled,
                    },
                );
            }
        }
        self.fire_named_or_zero(vm, op, "Out");
    }

    /// Stock UE3 `Engine.SeqAct_SetMatInstScalarParam` (emits bounded `KismetMaterialScalarCommand`;
    /// finite-guarded; `UNVERIFIED` in game).
    fn exec_set_mat_inst_scalar_param(&mut self, vm: &mut Vm, op: ObjRef, cls_path: &str) {
        let param_name = read_text_prop(&vm.space, op, "ParamName")
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("None"))
            .unwrap_or_default();
        let raw_val = self
            .read_first_float_var(vm, op, "ScalarValue")
            .or_else(|| self.read_first_float_var(vm, op, "Value"))
            .or_else(|| read_f64_prop(&vm.space, op, "ScalarValue"))
            .unwrap_or(0.0);
        let value = if raw_val.is_finite() {
            let v = raw_val as f32;
            if v.is_finite() { v } else { 0.0 }
        } else {
            0.0
        };
        let material_path = read(&vm.space, op, "MatInst")
            .and_then(|v| object_full_path_from_value(vm, &v))
            .or_else(|| self.resolve_first_object_var(vm, op, "Target").map(|a| object_full_path(vm, a)));
        push_bounded_cmd(
            &mut self.frame_material_scalar_cmds,
            &mut self.diagnostics,
            "frame_material_scalar_cmds_overflow",
            KismetMaterialScalarCommand {
                op_class: cls_path.to_string(),
                op_name: object_leaf_name(&vm.space, op),
                material_path,
                param_name,
                value,
            },
        );
        self.fire_named_or_zero(vm, op, "Out");
    }

    /// `GearboxFramework.GearboxSeqAct_CameraShake` & `Engine.SeqAct_PlayCameraAnim` (emits bounded
    /// `KismetCameraShakeCommand`, finite-guarded; `UNVERIFIED` in game).
    fn exec_camera_shake(&mut self, vm: &mut Vm, op: ObjRef, cls_path: &str) {
        let asset_path = read(&vm.space, op, "Shake")
            .or_else(|| read(&vm.space, op, "CameraAnim"))
            .or_else(|| read(&vm.space, op, "Anim"))
            .and_then(|v| object_full_path_from_value(vm, &v));
        let raw_scale = read_f64_prop(&vm.space, op, "Scale")
            .or_else(|| read_f64_prop(&vm.space, op, "IntensityScale"))
            .unwrap_or(1.0);
        let scale = if raw_scale.is_finite() && raw_scale >= 0.0 {
            (raw_scale as f32).clamp(0.0, 100.0)
        } else {
            1.0
        };
        let targets: Vec<String> = self
            .resolve_object_vars(vm, op, "Target")
            .into_iter()
            .map(|a| object_full_path(vm, a))
            .collect();
        push_bounded_cmd(
            &mut self.frame_camera_shake_cmds,
            &mut self.diagnostics,
            "frame_camera_shake_cmds_overflow",
            KismetCameraShakeCommand {
                op_class: cls_path.to_string(),
                op_name: object_leaf_name(&vm.space, op),
                asset_path,
                scale,
                targets,
            },
        );
        self.fire_named_or_zero(vm, op, "Out");
    }

    /// `WillowGame.SeqAct_PlayBinkMovie` & `Engine.SeqAct_ControlMovieTexture` (emits bounded
    /// `KismetMovieCommand` and fires `Out` + `Finished` cleanly so opening/arrival sequences never stall;
    /// `UNVERIFIED` in game).
    fn exec_movie_op(&mut self, vm: &mut Vm, op: ObjRef, cls_path: &str, leaf: &str, input_desc: &str) {
        let movie_name = read_text_prop(&vm.space, op, "MovieName")
            .or_else(|| {
                read(&vm.space, op, "MovieTexture").and_then(|v| object_full_path_from_value(vm, &v))
            })
            .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("None"));
        let action = if input_desc.is_empty() {
            leaf.to_string()
        } else {
            input_desc.to_string()
        };
        push_bounded_cmd(
            &mut self.frame_movie_cmds,
            &mut self.diagnostics,
            "frame_movie_cmds_overflow",
            KismetMovieCommand {
                op_class: cls_path.to_string(),
                op_name: object_leaf_name(&vm.space, op),
                movie_name,
                action,
            },
        );
        let out_idx = output_index_by_desc(&vm.space, op, "Out");
        let fin_idx = output_index_by_desc(&vm.space, op, "Finished");
        if let Some(o) = out_idx {
            self.fire_output_index(vm, op, o);
        }
        if let Some(f) = fin_idx
            && Some(f) != out_idx
        {
            self.fire_output_index(vm, op, f);
        }
        if out_idx.is_none() && fin_idx.is_none() {
            self.fire_named_or_zero(vm, op, "Out");
        }
    }

    /// `GearboxFramework.SeqAct_AllPlayersInVolume` (deterministic host fallback; `UNVERIFIED` in game).
    fn exec_all_players_in_volume(&mut self, vm: &mut Vm, op: ObjRef) {
        if let Some(idx) = output_index_by_desc(&vm.space, op, "False")
            .or_else(|| output_index_by_desc(&vm.space, op, "Not All"))
            .or_else(|| output_index_by_desc(&vm.space, op, "Out"))
        {
            self.fire_output_index(vm, op, idx);
        } else {
            self.fire_named_or_zero(vm, op, "Out");
        }
    }

    /// `WillowGame.SeqAct_GetAttributeValue` (reads linked default or evaluates finite `0.0` into
    /// `Float Value` / `Int Value` / `Result` variables; `UNVERIFIED` in game).
    fn exec_get_attribute_value(&mut self, vm: &mut Vm, op: ObjRef) {
        let val = read_f64_prop(&vm.space, op, "DefaultValue")
            .filter(|v| v.is_finite())
            .unwrap_or(0.0);
        let f32_val = val as f32;
        let i32_val = val.trunc().clamp(f64::from(i32::MIN), f64::from(i32::MAX)) as i32;
        self.write_float_vars(vm, op, "Float Value", f32_val);
        self.write_float_vars(vm, op, "Result", f32_val);
        self.write_int_vars(vm, op, "Int Value", i32_val);
        self.fire_named_or_zero(vm, op, "Out");
    }

    fn exec_modify_property(&mut self, vm: &mut Vm, op: ObjRef) {
        let targets = self.resolve_object_vars(vm, op, "Target");
        let props_arr = match read(&vm.space, op, "Properties") {
            Some(Value::Array(arr)) => arr.to_vec(),
            _ => Vec::new(),
        };
        for target in targets {
            for entry in &props_arr {
                if !field_bool(&vm.space, entry, "bModifyProperty").unwrap_or(true) {
                    continue;
                }
                let Some(prop_name) = field_text(&vm.space, entry, "PropertyName") else {
                    continue;
                };
                let Some(val_str) = field_text(&vm.space, entry, "PropertyValue") else {
                    continue;
                };
                apply_string_property_write(&mut vm.space, target, &prop_name, &val_str);
            }
        }
        self.fire_named_or_zero(vm, op, "Out");
    }

    fn exec_destroy(&mut self, vm: &mut Vm, op: ObjRef) {
        let targets = self.resolve_object_vars(vm, op, "Target");
        for target in targets {
            let _ = write_bool_prop(&mut vm.space, target, "bDeleteMe", true);
            self.fire_destroyed_event(vm, target);
        }
        self.fire_named_or_zero(vm, op, "Out");
    }

    // -----------------------------------------------------------------------------------------------------------
    // Gearbox / Willow Ops (Mission, AI, Population, ApplyBehavior, Door, AkEvent)
    // -----------------------------------------------------------------------------------------------------------

    fn exec_mission_op(&mut self, vm: &mut Vm, op: ObjRef, cls_path: &str, leaf: &str, input_desc: &str) {
        let mission_obj = read(&vm.space, op, "MissionDefinition")
            .or_else(|| read(&vm.space, op, "Mission"))
            .or_else(|| read(&vm.space, op, "AssociatedMissionDefinition"))
            .and_then(|v| match v {
                Value::Object(Some(o)) => Some(o),
                _ => None,
            });

        // Read-only mission condition ops (`SeqCond_Mission*` / `MissionCondition` / `*Status*`)
        // consult the hydrated `WorldMissionBridge` first (then VM `MissionConditions`) and branch
        // outputs WITHOUT emitting any mutating `KismetMissionCommand` side effects (`UNVERIFIED`).
        if cls_path.contains("SeqCond_")
            || leaf.contains("Cond")
            || leaf.contains("Condition")
            || leaf.contains("Status")
        {
            let bridge_status = mission_obj.and_then(|m| {
                let path = object_full_path(vm, m);
                crate::world::mission_bridge::world_mission_bridge(vm)
                    .and_then(|b| b.try_borrow().ok().and_then(|g| g.mission_status_for_path(&path)))
            });
            let complete = bridge_status == Some(ow_mission::tracker::Status::Complete)
                || mission_obj
                    .and_then(|m| {
                        ow_vm::mission_conditions::answers(vm)
                            .ok()
                            .flatten()
                            .and_then(|a| a.mission_complete(vm, m).ok())
                    })
                    .unwrap_or(false);
            if output_index_by_desc(&vm.space, op, "Not Started").is_some() {
                let branch = match bridge_status {
                    Some(ow_mission::tracker::Status::Complete) => "Complete",
                    Some(ow_mission::tracker::Status::ReadyToTurnIn) => {
                        if output_index_by_desc(&vm.space, op, "Ready to Turn In").is_some() {
                            "Ready to Turn In"
                        } else if output_index_by_desc(&vm.space, op, "Ready").is_some() {
                            "Ready"
                        } else {
                            "Active"
                        }
                    }
                    Some(ow_mission::tracker::Status::Active) => {
                        if output_index_by_desc(&vm.space, op, "Active").is_some() {
                            "Active"
                        } else {
                            "Not Started"
                        }
                    }
                    Some(ow_mission::tracker::Status::Failed) => {
                        if output_index_by_desc(&vm.space, op, "Failed").is_some() {
                            "Failed"
                        } else {
                            "Not Started"
                        }
                    }
                    _ => {
                        if complete {
                            "Complete"
                        } else {
                            "Not Started"
                        }
                    }
                };
                self.fire_named_output(vm, op, branch);
            } else if output_index_by_desc(&vm.space, op, "True").is_some() {
                self.fire_named_output(vm, op, if complete { "True" } else { "False" });
            } else {
                self.fire_named_or_zero(vm, op, "Out");
            }
            return;
        }

        let mission_path = mission_obj.map(|m| object_full_path(vm, m));
        let objective_name = read_text_prop(&vm.space, op, "ObjectiveName")
            .or_else(|| read(&vm.space, op, "Objective").and_then(|v| object_full_path_from_value(vm, &v)));
        let event_name = read_text_prop(&vm.space, op, "EventName");

        push_bounded_cmd(
            &mut self.frame_mission_cmds,
            &mut self.diagnostics,
            "frame_mission_cmds_overflow",
            KismetMissionCommand {
                op_class: cls_path.to_string(),
                op_name: object_leaf_name(&vm.space, op),
                action: if input_desc.is_empty() {
                    leaf.to_string()
                } else {
                    input_desc.to_string()
                },
                mission_path,
                objective_name,
                event_name,
            },
        );

        self.fire_named_or_zero(vm, op, "Out");
    }

    fn exec_ai_scripted(&mut self, vm: &mut Vm, op: ObjRef, cls_path: &str, leaf: &str, input_desc: &str) {
        let targets: Vec<String> = self
            .resolve_object_vars(vm, op, "Target")
            .into_iter()
            .map(|a| object_full_path(vm, a))
            .collect();
        let destinations: Vec<String> = self
            .resolve_object_vars(vm, op, "Destination")
            .into_iter()
            .map(|a| object_full_path(vm, a))
            .collect();
        let look_at = read(&vm.space, op, "LookAt")
            .and_then(|v| object_full_path_from_value(vm, &v))
            .or_else(|| self.resolve_first_object_var(vm, op, "LookAt").map(|a| object_full_path(vm, a)));
        push_bounded_cmd(
            &mut self.frame_ai_cmds,
            &mut self.diagnostics,
            "frame_ai_cmds_overflow",
            KismetAiCommand {
                op_class: cls_path.to_string(),
                op_name: object_leaf_name(&vm.space, op),
                action: if input_desc.is_empty() {
                    leaf.to_string()
                } else {
                    input_desc.to_string()
                },
                targets,
                destinations,
                look_at,
                behavior_class: None,
            },
        );
        self.fire_named_or_zero(vm, op, "Out");
    }

    fn exec_population_op(&mut self, vm: &mut Vm, op: ObjRef, cls_path: &str, leaf: &str, input_desc: &str) {
        let targets: Vec<String> = self
            .resolve_object_vars(vm, op, "Target")
            .into_iter()
            .map(|a| object_full_path(vm, a))
            .collect();
        let population_def = read(&vm.space, op, "PopulationDef")
            .or_else(|| read(&vm.space, op, "PopulationDefinition"))
            .and_then(|v| object_full_path_from_value(vm, &v));
        push_bounded_cmd(
            &mut self.frame_population_cmds,
            &mut self.diagnostics,
            "frame_population_cmds_overflow",
            KismetPopulationCommand {
                op_class: cls_path.to_string(),
                op_name: object_leaf_name(&vm.space, op),
                action: if input_desc.is_empty() {
                    leaf.to_string()
                } else {
                    input_desc.to_string()
                },
                targets,
                population_def,
            },
        );
        self.fire_named_or_zero(vm, op, "Out");
    }

    fn exec_apply_behavior(&mut self, vm: &mut Vm, op: ObjRef, cls_path: &str, input_desc: &str) {
        let targets: Vec<String> = self
            .resolve_object_vars(vm, op, "Target")
            .into_iter()
            .map(|a| object_full_path(vm, a))
            .collect();
        let behaviors = match read(&vm.space, op, "Behaviors") {
            Some(Value::Array(arr)) => arr.to_vec(),
            _ => Vec::new(),
        };
        let mut first_behavior_cls = None;
        for b_val in behaviors {
            let Value::Object(Some(b_obj)) = b_val else {
                continue;
            };
            let _ = vm.defs.ensure_loaded(&mut vm.space, b_obj);
            vm.log.extend(vm.defs.take_log());
            let b_cls = ow_attr::eval::class_path(&vm.space, b_obj);
            if first_behavior_cls.is_none() {
                first_behavior_cls = Some(b_cls.clone());
            }
            // Bridge inline Behavior_TriggerDialogEvent and Behavior_MissionRemoteEvent cleanly!
            if b_cls.ends_with(".Behavior_TriggerDialogEvent") {
                if let (Some(Value::Object(Some(g))), Some(Value::Object(Some(t)))) = (
                    read(&vm.space, b_obj, "Group"),
                    read(&vm.space, b_obj, "EventTag"),
                ) {
                    let nt = read(&vm.space, b_obj, "NameTag");
                    if let Some((cmd, _)) = self.walk_dialog_group_for_command(vm, g, t, nt.as_ref()) {
                        self.diagnostics.dialog_triggers = self.diagnostics.dialog_triggers.saturating_add(1);
                        self.record_dialog_command(cmd);
                    }
                }
            } else if b_cls.ends_with(".Behavior_MissionRemoteEvent")
                && let Some(ev_name) = read_text_prop(&vm.space, b_obj, "EventName")
            {
                self.fire_mission_remote_event(vm, None, &ev_name, None);
            } else if b_cls.ends_with(".Behavior_ChangeInstanceDataSwitch")
                || b_cls.contains("Behavior_ChangeInstanceDataSwitch")
            {
                if let Some(switch_name) = read_text_prop(&vm.space, b_obj, "SwitchName")
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("None"))
                {
                    let new_value = read_int_prop(&vm.space, b_obj, "NewValue").unwrap_or(0);
                    if targets.is_empty() {
                        push_bounded_cmd(
                            &mut self.frame_switch_cmds,
                            &mut self.diagnostics,
                            "frame_switch_cmds_overflow",
                            KismetSwitchCommand {
                                actor_path: String::new(),
                                switch_name,
                                new_value,
                            },
                        );
                    } else {
                        for actor_path in &targets {
                            push_bounded_cmd(
                                &mut self.frame_switch_cmds,
                                &mut self.diagnostics,
                                "frame_switch_cmds_overflow",
                                KismetSwitchCommand {
                                    actor_path: actor_path.clone(),
                                    switch_name: switch_name.clone(),
                                    new_value,
                                },
                            );
                        }
                    }
                }
            }
        }
        push_bounded_cmd(
            &mut self.frame_ai_cmds,
            &mut self.diagnostics,
            "frame_ai_cmds_overflow",
            KismetAiCommand {
                op_class: cls_path.to_string(),
                op_name: object_leaf_name(&vm.space, op),
                action: if input_desc.is_empty() {
                    "ApplyBehavior".to_string()
                } else {
                    input_desc.to_string()
                },
                targets,
                destinations: Vec::new(),
                look_at: None,
                behavior_class: first_behavior_cls,
            },
        );
        self.fire_named_or_zero(vm, op, "Out");
    }

    fn exec_door_op(&mut self, vm: &mut Vm, op: ObjRef, cls_path: &str, input_desc: &str) {
        let targets: Vec<String> = self
            .resolve_object_vars(vm, op, "Target")
            .into_iter()
            .map(|a| object_full_path(vm, a))
            .collect();
        let state = read_text_prop(&vm.space, op, "DoorState")
            .or_else(|| read_text_prop(&vm.space, op, "NewState"));
        push_bounded_cmd(
            &mut self.frame_door_cmds,
            &mut self.diagnostics,
            "frame_door_cmds_overflow",
            KismetDoorCommand {
                op_class: cls_path.to_string(),
                op_name: object_leaf_name(&vm.space, op),
                action: if input_desc.is_empty() {
                    "Door".to_string()
                } else {
                    input_desc.to_string()
                },
                targets,
                state,
            },
        );
        self.fire_named_or_zero(vm, op, "Out");
    }

    fn exec_ak_event_op(&mut self, vm: &mut Vm, op: ObjRef) {
        if let Some(ak_val) = read(&vm.space, op, "Event").or_else(|| read(&vm.space, op, "AkEvent"))
            && let Some(info) = read_ak_event_info(vm, &ak_val)
        {
            self.record_dialog_command(KismetDialogCommand {
                ak_event_id: info.short_id,
                event_name: info.wwise_name,
                speaker_hint: None,
                is_echo: false,
                output_delay_sec: 0.0,
                group_path: None,
                tag_path: None,
            });
        }
        self.fire_named_or_zero(vm, op, "Out");
    }

    fn fire_named_or_zero(&mut self, vm: &mut Vm, op: ObjRef, desc: &str) {
        if let Some(idx) = output_index_by_desc(&vm.space, op, desc) {
            self.fire_output_index(vm, op, idx);
        } else if has_output_index(&vm.space, op, 0) {
            self.fire_output_index(vm, op, 0);
        }
    }

    // -----------------------------------------------------------------------------------------------------------
    // Full `SeqVar_*` Variable Read / Write Resolvers
    // -----------------------------------------------------------------------------------------------------------

    fn linked_variable_handles(&mut self, vm: &mut Vm, op: ObjRef, desc: &str) -> Vec<ObjRef> {
        let Some(Value::Array(links)) = read(&vm.space, op, "VariableLinks") else {
            return Vec::new();
        };
        let mut raw = Vec::new();
        for link in links.iter() {
            let link_desc = field_text(&vm.space, link, "LinkDesc").unwrap_or_default();
            if !link_desc.eq_ignore_ascii_case(desc) {
                continue;
            }
            if let Some(Value::Array(vars)) = field(&vm.space, link, "LinkedVariables") {
                for v in vars.iter() {
                    if let Value::Object(Some(r)) = v {
                        raw.push(*r);
                    }
                }
            }
        }
        let mut resolved = Vec::new();
        let mut visited = DetSet::new();
        for var in raw {
            self.resolve_indirected_vars(vm, op, var, &mut visited, &mut resolved);
        }
        resolved
    }

    fn resolve_indirected_vars(
        &mut self,
        vm: &mut Vm,
        op: ObjRef,
        var: ObjRef,
        visited: &mut DetSet<ObjRef>,
        out: &mut Vec<ObjRef>,
    ) {
        if !visited.insert(var) {
            return;
        }
        let _ = vm.defs.ensure_loaded(&mut vm.space, var);
        vm.log.extend(vm.defs.take_log());
        let Ok(obj) = vm.space.heap.get(var) else {
            return;
        };
        if obj.destroyed {
            return;
        }
        let cls_id = obj.class;
        let cls_path = ow_attr::eval::class_path(&vm.space, var);

        if is_class_or_child(&vm.space, cls_id, &cls_path, NAMED_VARIABLE_CLASS) {
            if let Some(find_name) = read_text_prop(&vm.space, var, "FindVarName")
                .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("None"))
            {
                let key_name = find_name.to_ascii_lowercase();
                let mut cur = self
                    .op_outer
                    .get(&op)
                    .copied()
                    .or_else(|| vm.space.heap.get(op).ok().and_then(|o| o.outer));
                let mut guard = 0usize;
                while let Some(seq) = cur {
                    if guard >= MAX_GRAPH_DEPTH {
                        break;
                    }
                    guard += 1;
                    if let Some(found) = self.vars_by_seq_and_name.get(&(seq, key_name.clone())).cloned() {
                        for cand in found {
                            self.resolve_indirected_vars(vm, seq, cand, visited, out);
                        }
                        if !out.is_empty() {
                            return;
                        }
                    }
                    cur = self
                        .op_outer
                        .get(&seq)
                        .copied()
                        .or_else(|| vm.space.heap.get(seq).ok().and_then(|o| o.outer));
                }
            }
            return;
        }

        if is_class_or_child(&vm.space, cls_id, &cls_path, EXTERNAL_VARIABLE_CLASS) {
            let label = read_text_prop(&vm.space, var, "VariableLabel")
                .or_else(|| read_text_prop(&vm.space, var, "VarName"))
                .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("None"));
            if let Some(label) = label
                && let Some(seq) = vm.space.heap.get(var).ok().and_then(|o| o.outer)
                && let Some(Value::Array(links)) = read(&vm.space, seq, "VariableLinks")
            {
                let mut targets = Vec::new();
                for link in links.iter() {
                    if field_text(&vm.space, link, "LinkDesc")
                        .is_some_and(|d| d.eq_ignore_ascii_case(&label))
                        && let Some(Value::Array(vars)) = field(&vm.space, link, "LinkedVariables")
                    {
                        for v in vars.iter() {
                            if let Value::Object(Some(r)) = v {
                                targets.push(*r);
                            }
                        }
                    }
                }
                for t in targets {
                    self.resolve_indirected_vars(vm, seq, t, visited, out);
                }
            }
            return;
        }

        out.push(var);
    }

    fn resolve_object_vars(&mut self, vm: &mut Vm, op: ObjRef, desc: &str) -> Vec<ObjRef> {
        let vars = self.linked_variable_handles(vm, op, desc);
        let mut actors = Vec::new();
        for var in vars {
            let Ok(obj) = vm.space.heap.get(var) else {
                continue;
            };
            let cls_id = obj.class;
            let cls_path = ow_attr::eval::class_path(&vm.space, var);
            if is_class_or_child(&vm.space, cls_id, &cls_path, OBJECT_LIST_VARIABLE_CLASS)
                || is_class_or_child(&vm.space, cls_id, &cls_path, OBJECT_VOLUME_VARIABLE_CLASS)
            {
                if let Some(Value::Array(items)) = read(&vm.space, var, "ObjList") {
                    for elem in items.iter() {
                        if let Value::Object(Some(a)) = elem
                            && !actors.contains(a)
                        {
                            actors.push(*a);
                        }
                    }
                }
                if let Some(Value::Object(Some(a))) = read(&vm.space, var, "ObjValue")
                    && !actors.contains(&a)
                {
                    actors.push(a);
                }
            } else if is_class_or_child(&vm.space, cls_id, &cls_path, PLAYER_VARIABLE_CLASS) {
                for a in matinee::resolve_player_variable_actors(&vm.space, vm, var) {
                    if !actors.contains(&a) {
                        actors.push(a);
                    }
                }
            } else if is_class_or_child(&vm.space, cls_id, &cls_path, OBJECT_VARIABLE_CLASS)
                && let Some(Value::Object(Some(a))) = read(&vm.space, var, "ObjValue")
                && !actors.contains(&a)
            {
                actors.push(a);
            }
        }
        actors
    }

    fn resolve_first_object_var(&mut self, vm: &mut Vm, op: ObjRef, desc: &str) -> Option<ObjRef> {
        self.resolve_object_vars(vm, op, desc).into_iter().next()
    }

    fn write_object_vars(&mut self, vm: &mut Vm, op: ObjRef, desc: &str, value: ObjRef) {
        let vars = self.linked_variable_handles(vm, op, desc);
        for var in vars {
            let _ = write_object_prop(&mut vm.space, var, "ObjValue", Some(value));
        }
    }

    fn read_first_bool_var(&mut self, vm: &mut Vm, op: ObjRef, desc: &str) -> Option<bool> {
        for var in self.linked_variable_handles(vm, op, desc) {
            if let Some(b) = read_bool_prop(&vm.space, var, "bValue") {
                return Some(b);
            }
            if let Some(i) = read_int_prop(&vm.space, var, "bValue") {
                return Some(i != 0);
            }
        }
        None
    }

    fn write_bool_vars(&mut self, vm: &mut Vm, op: ObjRef, desc: &str, value: bool) {
        for var in self.linked_variable_handles(vm, op, desc) {
            if !write_bool_prop(&mut vm.space, var, "bValue", value) {
                let _ = write_int_or_float_prop(&mut vm.space, var, "bValue", i32::from(value));
            }
        }
    }

    fn read_first_int_var(&mut self, vm: &mut Vm, op: ObjRef, desc: &str) -> Option<i32> {
        for var in self.linked_variable_handles(vm, op, desc) {
            let cls_path = ow_attr::eval::class_path(&vm.space, var);
            if let Ok(obj) = vm.space.heap.get(var)
                && is_class_or_child(&vm.space, obj.class, &cls_path, "Engine.SeqVar_RandomInt")
            {
                let lo = read_int_prop(&vm.space, var, "Min")
                    .or_else(|| read_int_prop(&vm.space, var, "MinValue"));
                let hi = read_int_prop(&vm.space, var, "Max")
                    .or_else(|| read_int_prop(&vm.space, var, "MaxValue"));
                if let (Some(lo), Some(hi)) = (lo, hi) {
                    let (min_v, max_v) = if lo <= hi { (lo, hi) } else { (hi, lo) };
                    let span = i64::from(max_v) - i64::from(min_v) + 1;
                    if span <= 1 {
                        return Some(min_v);
                    }
                    let r = i64::from(vm.rng.crt(CrtStream::Dialog).rand15());
                    return Some((i64::from(min_v) + (r % span)) as i32);
                }
            }
            if let Some(i) = read_int_prop(&vm.space, var, "IntValue") {
                return Some(i);
            }
        }
        None
    }

    fn write_int_vars(&mut self, vm: &mut Vm, op: ObjRef, desc: &str, value: i32) {
        for var in self.linked_variable_handles(vm, op, desc) {
            let _ = write_int_or_float_prop(&mut vm.space, var, "IntValue", value);
        }
    }

    fn read_first_float_var(&mut self, vm: &mut Vm, op: ObjRef, desc: &str) -> Option<f64> {
        for var in self.linked_variable_handles(vm, op, desc) {
            let cls_path = ow_attr::eval::class_path(&vm.space, var);
            if let Ok(obj) = vm.space.heap.get(var)
                && is_class_or_child(&vm.space, obj.class, &cls_path, "Engine.SeqVar_RandomFloat")
            {
                let lo = read_f64_prop(&vm.space, var, "Min")
                    .or_else(|| read_f64_prop(&vm.space, var, "MinValue"));
                let hi = read_f64_prop(&vm.space, var, "Max")
                    .or_else(|| read_f64_prop(&vm.space, var, "MaxValue"));
                if let (Some(lo), Some(hi)) = (lo, hi) {
                    if !lo.is_finite() || !hi.is_finite() {
                        return None;
                    }
                    let (min_v, max_v) = if lo <= hi { (lo, hi) } else { (hi, lo) };
                    let t = f64::from(vm.rng.crt(CrtStream::Dialog).rand15()) / 32767.0;
                    return Some(min_v + (max_v - min_v) * t);
                }
            }
            if let Some(f) = read_f64_prop(&vm.space, var, "FloatValue") {
                return Some(f);
            }
            if let Some(i) = read_int_prop(&vm.space, var, "IntValue") {
                return Some(f64::from(i));
            }
        }
        None
    }

    fn write_float_vars(&mut self, vm: &mut Vm, op: ObjRef, desc: &str, value: f32) {
        for var in self.linked_variable_handles(vm, op, desc) {
            let _ = write_float_prop(&mut vm.space, var, "FloatValue", value);
        }
    }

    fn read_first_string_var(&mut self, vm: &mut Vm, op: ObjRef, desc: &str) -> Option<String> {
        for var in self.linked_variable_handles(vm, op, desc) {
            if let Some(s) = read_text_prop(&vm.space, var, "StrValue") {
                return Some(s);
            }
        }
        None
    }

    fn write_string_vars(&mut self, vm: &mut Vm, op: ObjRef, desc: &str, value: &str) {
        for var in self.linked_variable_handles(vm, op, desc) {
            let _ = write_string_prop(&mut vm.space, var, "StrValue", value);
        }
    }

    fn read_first_vector_var(&mut self, vm: &mut Vm, op: ObjRef, desc: &str) -> Option<[f32; 3]> {
        for var in self.linked_variable_handles(vm, op, desc) {
            if let Some(v) = read(&vm.space, var, "VectValue").and_then(|v| vector_of(&vm.space, &v)) {
                return Some(v);
            }
        }
        None
    }

    fn write_vector_vars(&mut self, vm: &mut Vm, op: ObjRef, desc: &str, value: [f32; 3]) {
        for var in self.linked_variable_handles(vm, op, desc) {
            let _ = write_vector_prop(&mut vm.space, var, "VectValue", value);
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// World / VM Installation & Access Helpers
// ---------------------------------------------------------------------------------------------------------------

/// Installs `runtime` on `world` in `ParityMode::Off`:
/// - registers [`KismetRuntimeService`] on `world.vm`;
/// - registers [`LevelSequenceBringup`] hook forwarding `BeginPlay` and `MatchStarted` to `runtime`;
/// - registers [`KISMET_TICK_HOOK_KEY`] via `ow_world::world::add_tick_hook` driving both Kismet and `MatineeRuntime`.
///
/// Refuses `ParityMode::Reference` write-free and load-free with `NotYet::not_ported`.
pub fn install_kismet_runtime(
    world: &mut World,
    runtime: Rc<RefCell<KismetRuntime>>,
) -> Result<(), VmError> {
    if world.vm.parity != ParityMode::Off {
        return Err(NotYet::not_ported(
            "KismetRuntime installation under ParityMode::Reference",
            RECORD,
        )
        .into());
    }
    if world.vm.service::<KismetRuntimeService>().is_none() {
        world.vm.add_service(KismetRuntimeService {
            runtime: Rc::clone(&runtime),
        })?;
    }
    let bringup_rt = Rc::clone(&runtime);
    set_level_sequence_bringup(
        &mut world.vm,
        Rc::new(move |vm: &mut Vm, seqs: &[ObjRef], event: SequenceBringupEvent| {
            let mut rt = bringup_rt
                .try_borrow_mut()
                .map_err(|_| VmError::ServiceBorrowed("KismetRuntime"))?;
            rt.on_bringup_event(vm, seqs, event);
            Ok(())
        }),
    )?;
    let tick_rt = runtime;
    add_tick_hook(
        &mut world.vm,
        KISMET_TICK_HOOK_KEY,
        Rc::new(move |vm: &mut Vm, dt: f32| {
            let mut rt = tick_rt
                .try_borrow_mut()
                .map_err(|_| VmError::ServiceBorrowed("KismetRuntime"))?;
            rt.tick(vm, dt)
        }),
    )?;
    Ok(())
}

/// Returns the installed [`KismetRuntime`] handle from `vm`, if present.
pub fn kismet_runtime_of(vm: &Vm) -> Option<Rc<RefCell<KismetRuntime>>> {
    vm.service::<KismetRuntimeService>()
        .and_then(|s| s.try_borrow().ok().map(|g| Rc::clone(&g.runtime)))
}

/// Drains this frame's Kismet + Matinee outputs from `vm`'s installed [`KismetRuntime`] (default when absent).
pub fn take_frame_outputs(vm: &Vm) -> KismetFrameOutputs {
    kismet_runtime_of(vm)
        .and_then(|rt| rt.try_borrow_mut().ok().map(|mut g| g.take_frame_outputs()))
        .unwrap_or_default()
}

/// Returns a cloned snapshot of `KismetRuntimeDiagnostics` from `vm` (default when absent).
pub fn peek_diagnostics(vm: &Vm) -> KismetRuntimeDiagnostics {
    kismet_runtime_of(vm)
        .and_then(|rt| rt.try_borrow().ok().map(|g| g.diagnostics().clone()))
        .unwrap_or_default()
}

/// Resets dynamic runtime state on the VM's installed [`KismetRuntime`] (and its nested `MatineeRuntime`)
/// for a clean map reload. Returns `true` if a runtime was installed and reset (`UNVERIFIED` host helper).
pub fn reset_kismet_runtime_state(vm: &Vm) -> bool {
    kismet_runtime_of(vm)
        .and_then(|rt| {
            rt.try_borrow_mut().ok().map(|mut g| {
                g.reset_runtime_state();
                true
            })
        })
        .unwrap_or(false)
}

// ---------------------------------------------------------------------------------------------------------------
// Pure Reflection / Value Helpers
// ---------------------------------------------------------------------------------------------------------------

fn leaf_of(path: &str) -> &str {
    path.rsplit('.').next().unwrap_or(path)
}

fn is_class_or_child(space: &ObjectSpace, class_id: ClassId, class_path: &str, target: &str) -> bool {
    matinee::is_class_or_child(space, class_id, class_path, target)
}

fn object_leaf_name(space: &ObjectSpace, o: ObjRef) -> String {
    space
        .heap
        .get(o)
        .map(|obj| space.names.text(obj.name).into_owned())
        .unwrap_or_default()
}

fn object_full_path(vm: &Vm, o: ObjRef) -> String {
    let Ok(obj) = vm.space.heap.get(o) else {
        return String::new();
    };
    match obj.origin {
        Origin::Export { package, index } | Origin::Resource { package, index } => {
            vm.defs.packages().get(package).path_of(index).unwrap_or_else(|_| object_leaf_name(&vm.space, o))
        }
        Origin::Runtime | _ => {
            let mut parts = Vec::new();
            let mut cur = Some(o);
            let mut guard = 0usize;
            while let Some(r) = cur {
                if guard >= 32 {
                    break;
                }
                guard += 1;
                let Ok(obj) = vm.space.heap.get(r) else {
                    break;
                };
                parts.push(vm.space.names.text(obj.name).into_owned());
                cur = obj.outer;
            }
            parts.reverse();
            parts.join(".")
        }
    }
}

fn object_full_path_from_value(vm: &Vm, v: &Value) -> Option<String> {
    match v {
        Value::Object(Some(o)) => {
            let p = object_full_path(vm, *o);
            (!p.is_empty()).then_some(p)
        }
        _ => None,
    }
}

fn pick_talk_data_ak_event(
    vm: &mut Vm,
    talk_data: &[Value],
    wanted_speaker_leaf: Option<&str>,
) -> Option<(AkEventInfo, Option<String>)> {
    let mut fallback: Option<(Value, Option<String>)> = None;
    for entry in talk_data {
        let speaker = field(&vm.space, entry, "NameTag")
            .and_then(|v| object_full_path_from_value(vm, v))
            .map(|p| leaf_of(&p).to_string());
        let Some(ak_val @ Value::Object(Some(_))) = field(&vm.space, entry, "TalkAkEvent").cloned() else {
            continue;
        };
        if let Some(wanted) = wanted_speaker_leaf
            && speaker.as_deref().is_some_and(|s| s.eq_ignore_ascii_case(wanted))
            && let Some(info) = read_ak_event_info(vm, &ak_val)
        {
            return Some((info, speaker));
        }
        if fallback.is_none() {
            fallback = Some((ak_val, speaker));
        }
    }
    let (ak_val, speaker) = fallback?;
    let info = read_ak_event_info(vm, &ak_val)?;
    Some((info, speaker))
}

fn read_text_prop(space: &ObjectSpace, o: ObjRef, name: &str) -> Option<String> {
    match read(space, o, name)? {
        Value::Str(s) => Some(s.to_string()),
        Value::Name(n) => Some(space.names.text(n).into_owned()),
        _ => None,
    }
}

fn read_bool_prop(space: &ObjectSpace, o: ObjRef, name: &str) -> Option<bool> {
    match read(space, o, name)? {
        Value::Bool(b) => Some(b),
        Value::Int(i) => Some(i != 0),
        Value::Byte(b) => Some(b != 0),
        _ => None,
    }
}

fn read_int_prop(space: &ObjectSpace, o: ObjRef, name: &str) -> Option<i32> {
    match read(space, o, name)? {
        Value::Int(i) => Some(i),
        Value::Byte(b) => Some(i32::from(b)),
        Value::Bool(b) => Some(i32::from(b)),
        _ => None,
    }
}

fn read_f64_prop(space: &ObjectSpace, o: ObjRef, name: &str) -> Option<f64> {
    match read(space, o, name)? {
        Value::Float(f) if f.is_finite() => Some(f64::from(f)),
        Value::Int(i) => Some(f64::from(i)),
        Value::Byte(b) => Some(f64::from(b)),
        _ => None,
    }
}

/// Reads a timer property (`FadeTime`, `Duration`, `ReTriggerDelay`) and sanitizes it via `sanitize_timer_sec`,
/// preserving the distinction between an absent property (`None`) and a present non-finite value (`Some(0.0)`).
fn read_timer_prop(space: &ObjectSpace, o: ObjRef, name: &str) -> Option<f64> {
    match read(space, o, name)? {
        Value::Float(f) => Some(sanitize_timer_sec(f64::from(f))),
        Value::Int(i) => Some(sanitize_timer_sec(f64::from(i))),
        Value::Byte(b) => Some(sanitize_timer_sec(f64::from(b))),
        _ => None,
    }
}

fn read_vector2d_prop(space: &ObjectSpace, o: ObjRef, name: &str) -> Option<[f32; 2]> {
    let val = read(space, o, name)?;
    let x = field_f32(space, &val, "X")?;
    let y = field_f32(space, &val, "Y")?;
    (x.is_finite() && y.is_finite()).then_some([x, y])
}

fn read_color_rgb_f32(space: &ObjectSpace, o: ObjRef, name: &str) -> Option<[f32; 3]> {
    let val = read(space, o, name)?;
    if let (Some(r), Some(g), Some(b)) = (
        field_byte(space, &val, "R"),
        field_byte(space, &val, "G"),
        field_byte(space, &val, "B"),
    ) {
        return Some([f32::from(r) / 255.0, f32::from(g) / 255.0, f32::from(b) / 255.0]);
    }
    if let (Some(r), Some(g), Some(b)) = (
        field_f32(space, &val, "R"),
        field_f32(space, &val, "G"),
        field_f32(space, &val, "B"),
    ) && r.is_finite()
        && g.is_finite()
        && b.is_finite()
    {
        return Some([r.clamp(0.0, 1.0), g.clamp(0.0, 1.0), b.clamp(0.0, 1.0)]);
    }
    None
}

fn field_f32(space: &ObjectSpace, v: &Value, name: &str) -> Option<f32> {
    match field(space, v, name)? {
        Value::Float(f) => Some(*f),
        Value::Int(i) => Some(*i as f32),
        _ => None,
    }
}

fn field_text(space: &ObjectSpace, v: &Value, name: &str) -> Option<String> {
    match field(space, v, name)? {
        Value::Str(s) => Some(s.to_string()),
        Value::Name(n) => Some(space.names.text(*n).into_owned()),
        _ => None,
    }
}

fn field_bool(space: &ObjectSpace, v: &Value, name: &str) -> Option<bool> {
    match field(space, v, name)? {
        Value::Bool(b) => Some(*b),
        Value::Int(i) => Some(*i != 0),
        Value::Byte(b) => Some(*b != 0),
        _ => None,
    }
}

fn field_i32(space: &ObjectSpace, v: &Value, name: &str) -> Option<i32> {
    match field(space, v, name)? {
        Value::Int(i) => Some(*i),
        Value::Byte(b) => Some(i32::from(*b)),
        _ => None,
    }
}

fn field_byte(space: &ObjectSpace, v: &Value, name: &str) -> Option<u8> {
    match field(space, v, name)? {
        Value::Byte(b) => Some(*b),
        Value::Int(i) => u8::try_from(*i).ok(),
        _ => None,
    }
}

fn field_f64(space: &ObjectSpace, v: &Value, name: &str) -> Option<f64> {
    match field(space, v, name)? {
        Value::Float(f) if f.is_finite() => Some(f64::from(*f)),
        Value::Int(i) => Some(f64::from(*i)),
        _ => None,
    }
}

fn input_desc_of(space: &ObjectSpace, op: ObjRef, input_idx: i32) -> String {
    let Some(Value::Array(links)) = read(space, op, "InputLinks") else {
        return String::new();
    };
    usize::try_from(input_idx)
        .ok()
        .and_then(|i| links.get(i))
        .and_then(|link| field_text(space, link, "LinkDesc"))
        .unwrap_or_default()
}

fn input_is_disabled(space: &ObjectSpace, op: ObjRef, input_idx: i32) -> bool {
    let Some(Value::Array(links)) = read(space, op, "InputLinks") else {
        return false;
    };
    usize::try_from(input_idx)
        .ok()
        .and_then(|i| links.get(i))
        .and_then(|link| field_bool(space, link, "bDisabled"))
        .unwrap_or(false)
}

fn input_activate_delay(space: &ObjectSpace, op: ObjRef, input_idx: i32) -> f64 {
    let Some(Value::Array(links)) = read(space, op, "InputLinks") else {
        return 0.0;
    };
    usize::try_from(input_idx)
        .ok()
        .and_then(|i| links.get(i))
        .and_then(|link| field_f64(space, link, "ActivateDelay"))
        .unwrap_or(0.0)
}

fn output_desc_of(space: &ObjectSpace, op: ObjRef, idx: usize) -> Option<String> {
    let Value::Array(outputs) = read(space, op, "OutputLinks")? else {
        return None;
    };
    let out = outputs.get(idx)?;
    Some(field_text(space, out, "LinkDesc").unwrap_or_default())
}

fn output_index_by_desc(space: &ObjectSpace, op: ObjRef, desc: &str) -> Option<usize> {
    let Value::Array(outputs) = read(space, op, "OutputLinks")? else {
        return None;
    };
    outputs.iter().enumerate().find_map(|(i, out)| {
        field_text(space, out, "LinkDesc")
            .is_some_and(|d| d.eq_ignore_ascii_case(desc))
            .then_some(i)
    })
}

fn has_output_index(space: &ObjectSpace, op: ObjRef, idx: usize) -> bool {
    matches!(read(space, op, "OutputLinks"), Some(Value::Array(arr)) if idx < arr.len())
}

fn write_bool_prop(space: &mut ObjectSpace, o: ObjRef, name: &str, value: bool) -> bool {
    let Ok(class) = space.heap.get(o).map(|obj| obj.class) else {
        return false;
    };
    let Some(p) = space.prop(class, name) else {
        return false;
    };
    let Some(decl) = space.classes.decl(p) else {
        return false;
    };
    if decl.array_dim != 1 || !matches!(decl.kind, PropKind::Bool) {
        return false;
    }
    space.write(o, PropAddr::scalar(p), Value::Bool(value)).is_ok()
}

fn write_int_or_float_prop(space: &mut ObjectSpace, o: ObjRef, name: &str, value: i32) -> bool {
    let Ok(class) = space.heap.get(o).map(|obj| obj.class) else {
        return false;
    };
    let Some(p) = space.prop(class, name) else {
        return false;
    };
    let Some(decl) = space.classes.decl(p) else {
        return false;
    };
    if decl.array_dim != 1 {
        return false;
    }
    let val = match decl.kind {
        PropKind::Int => Value::Int(value),
        PropKind::Float => Value::Float(value as f32),
        PropKind::Bool => Value::Bool(value != 0),
        PropKind::Byte { .. } => Value::Byte(value.clamp(0, 255) as u8),
        _ => return false,
    };
    space.write(o, PropAddr::scalar(p), val).is_ok()
}

fn write_float_prop(space: &mut ObjectSpace, o: ObjRef, name: &str, value: f32) -> bool {
    if !value.is_finite() {
        return false;
    }
    let Ok(class) = space.heap.get(o).map(|obj| obj.class) else {
        return false;
    };
    let Some(p) = space.prop(class, name) else {
        return false;
    };
    let Some(decl) = space.classes.decl(p) else {
        return false;
    };
    if decl.array_dim != 1 || !matches!(decl.kind, PropKind::Float) {
        return false;
    }
    space.write(o, PropAddr::scalar(p), Value::Float(value)).is_ok()
}

fn write_string_prop(space: &mut ObjectSpace, o: ObjRef, name: &str, value: &str) -> bool {
    let Ok(class) = space.heap.get(o).map(|obj| obj.class) else {
        return false;
    };
    let Some(p) = space.prop(class, name) else {
        return false;
    };
    let Some(decl) = space.classes.decl(p) else {
        return false;
    };
    if decl.array_dim != 1 {
        return false;
    }
    let val = match decl.kind {
        PropKind::Str => Value::Str(value.into()),
        PropKind::Name => Value::Name(space.names.intern(value)),
        _ => return false,
    };
    space.write(o, PropAddr::scalar(p), val).is_ok()
}

fn write_object_prop(space: &mut ObjectSpace, o: ObjRef, name: &str, value: Option<ObjRef>) -> bool {
    let Ok(class) = space.heap.get(o).map(|obj| obj.class) else {
        return false;
    };
    let Some(p) = space.prop(class, name) else {
        return false;
    };
    let Some(decl) = space.classes.decl(p) else {
        return false;
    };
    if decl.array_dim != 1 || !matches!(decl.kind, PropKind::Object { .. }) {
        return false;
    }
    space.write(o, PropAddr::scalar(p), Value::Object(value)).is_ok()
}

fn write_byte_prop(space: &mut ObjectSpace, o: ObjRef, name: &str, value: u8) -> bool {
    let Ok(class) = space.heap.get(o).map(|obj| obj.class) else {
        return false;
    };
    let Some(p) = space.prop(class, name) else {
        return false;
    };
    let Some(decl) = space.classes.decl(p) else {
        return false;
    };
    if decl.array_dim != 1 {
        return false;
    }
    let val = match decl.kind {
        PropKind::Byte { .. } => Value::Byte(value),
        PropKind::Int => Value::Int(i32::from(value)),
        _ => return false,
    };
    space.write(o, PropAddr::scalar(p), val).is_ok()
}

fn write_object_list_prop(space: &mut ObjectSpace, o: ObjRef, name: &str, items: &[ObjRef]) -> bool {
    let Ok(class) = space.heap.get(o).map(|obj| obj.class) else {
        return false;
    };
    let Some(p) = space.prop(class, name) else {
        return false;
    };
    let Some(decl) = space.classes.decl(p) else {
        return false;
    };
    if decl.array_dim != 1 || !matches!(decl.kind, PropKind::Array(_)) {
        return false;
    }
    let arr: Vec<Value> = items.iter().map(|&r| Value::Object(Some(r))).collect();
    space.write(o, PropAddr::scalar(p), Value::array(arr)).is_ok()
}

fn write_vector_prop(space: &mut ObjectSpace, o: ObjRef, name: &str, v: [f32; 3]) -> bool {
    if !v.iter().all(|c| c.is_finite()) {
        return false;
    }
    let Ok(class) = space.heap.get(o).map(|obj| obj.class) else {
        return false;
    };
    let Some(p) = space.prop(class, name) else {
        return false;
    };
    let Ok(old) = space.read(o, PropAddr::scalar(p)).cloned() else {
        return false;
    };
    let Some(s) = old.as_struct() else {
        return false;
    };
    let Some(layout) = space.classes.struct_layout(s.ty) else {
        return false;
    };
    let mut fields = s.fields.clone();
    for (axis, val) in ["X", "Y", "Z"].iter().zip(v) {
        let Some(id) = space.names.find(axis) else {
            return false;
        };
        let Some((entry, _)) = layout.field(id) else {
            return false;
        };
        let Some(slot) = fields.get_mut(entry as usize) else {
            return false;
        };
        *slot = Value::Float(val);
    }
    let ty = s.ty;
    space
        .write(o, PropAddr::scalar(p), Value::Struct(Rc::new(StructValue { ty, fields })))
        .is_ok()
}

fn write_rotator_prop(space: &mut ObjectSpace, o: ObjRef, name: &str, r: Rotator) -> bool {
    let Ok(class) = space.heap.get(o).map(|obj| obj.class) else {
        return false;
    };
    let Some(p) = space.prop(class, name) else {
        return false;
    };
    let Ok(old) = space.read(o, PropAddr::scalar(p)).cloned() else {
        return false;
    };
    let Some(s) = old.as_struct() else {
        return false;
    };
    let Some(layout) = space.classes.struct_layout(s.ty) else {
        return false;
    };
    let mut fields = s.fields.clone();
    for (axis, val) in ["Pitch", "Yaw", "Roll"].iter().zip([r.pitch, r.yaw, r.roll]) {
        let Some(id) = space.names.find(axis) else {
            return false;
        };
        let Some((entry, _)) = layout.field(id) else {
            return false;
        };
        let Some(slot) = fields.get_mut(entry as usize) else {
            return false;
        };
        *slot = Value::Int(val);
    }
    let ty = s.ty;
    space
        .write(o, PropAddr::scalar(p), Value::Struct(Rc::new(StructValue { ty, fields })))
        .is_ok()
}

fn apply_string_property_write(space: &mut ObjectSpace, target: ObjRef, prop_name: &str, val_str: &str) {
    let Ok(class) = space.heap.get(target).map(|o| o.class) else {
        return;
    };
    let Some(p) = space.prop(class, prop_name) else {
        return;
    };
    let Some(decl) = space.classes.decl(p) else {
        return;
    };
    if decl.array_dim != 1 {
        return;
    }
    let trimmed = val_str.trim();
    match decl.kind {
        PropKind::Bool => {
            let b = trimmed.eq_ignore_ascii_case("true") || trimmed == "1";
            let _ = space.write(target, PropAddr::scalar(p), Value::Bool(b));
        }
        PropKind::Int => {
            if let Ok(n) = trimmed.parse::<i32>() {
                let _ = space.write(target, PropAddr::scalar(p), Value::Int(n));
            }
        }
        PropKind::Float => {
            if let Ok(f) = trimmed.parse::<f32>()
                && f.is_finite()
            {
                let _ = space.write(target, PropAddr::scalar(p), Value::Float(f));
            }
        }
        PropKind::Byte { .. } => {
            if let Ok(b) = trimmed.parse::<u8>() {
                let _ = space.write(target, PropAddr::scalar(p), Value::Byte(b));
            }
        }
        PropKind::Str => {
            let _ = space.write(target, PropAddr::scalar(p), Value::Str(trimmed.into()));
        }
        PropKind::Name => {
            let id = space.names.intern(trimmed);
            let _ = space.write(target, PropAddr::scalar(p), Value::Name(id));
        }
        _ => {}
    }
}
