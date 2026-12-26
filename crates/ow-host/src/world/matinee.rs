//! Owner: lane H-MATINEE (extended by lane H-WORLD-TICK1). What could start a Matinee op on the loaded map: the
//! Kismet graph's links read backwards from each op, and the clean-room `SeqAct_Interp` activation and playback
//! runtime (`MatineeRuntime`) from `NATIVE_KISMET_MATINEE.md`.
//!
//! AI-assisted (Claude Code; extended by Antigravity / Gemini 4 Neon). Decisions:
//! `docs/decisions/2026-11/2026-11-19-53-*`, `docs/decisions/2026-12/2026-12-07-03-*`.
//!
//! **The graph** ([`read_graph`]). Every export of the loaded levels' map files (the loader's level packages, streaming
//! levels with no placed actor included) whose class derives from `Engine.SequenceOp` is loaded: events, actions,
//! Matinee ops and the sequences themselves. An edge runs from an op to each op its `OutputLinks` name
//! (`Links[].LinkedOp`, read by property name), except, in `ParityMode::Off`, from a sequence (`Engine.Sequence` or a
//! subclass): a sequence's outputs fire only when a finish op inside it does, so its exits are added from those finish
//! ops alone (delta review of #436, finding 3). Three kinds of edge that no link holds are added:
//! - a remote event: every `SeqAct_ActivateRemoteEvent` (or subclass) to every `SeqEvent_RemoteEvent` (or subclass)
//!   whose `EventName` is the action's;
//! - into a subsequence: a `SeqEvent_SequenceActivated` runs when its sequence (its outer) is activated, and that is
//!   the only way an impulse into a sequence goes on inside it;
//! - out of a subsequence: a `SeqAct_FinishSequence` fires its sequence's output link whose `LinkDesc` is its
//!   `OutputLabel`, so each op that output names has the finish op as a source.
//!
//! **What makes the graph incomplete** ([`KismetGraph::incomplete`], by reason): an export class that does not resolve
//! (outside `super::NOT_OP_CLASSES`) or whose reference cannot be read, an op whose `OutputLinks`, a link's `Links` or a
//! link's `LinkedOp` is missing or of another shape (a decoded null `LinkedOp` is a link to nothing, not a fault), a
//! remote-event action whose `EventName` does not read, in Off a remote event whose `EventName` does not read (delta
//! review of #436, finding 4), and a finish op whose output cannot be resolved. While the graph is incomplete, every
//! op's start is [`Start::Incomplete`].
//!
//! **The start rule** ([`start_of`]). `NATIVE_KISMET_MATINEE.md`: an op is activated by an impulse on one of its
//! inputs; the op class declares no flag that plays it by itself (it has `bLooping`, `bRewindOnPlay`, `bForceStartPos`,
//! but no auto-play or play-on-load property). Walking the graph backwards from the op gives every op an impulse could
//! come from. Among those:
//! - a level-load event ([`LOAD_EVENTS`]): [`Start::AtLoad`];
//! - else an event that something outside the graph can fire, whatever graph sources it also has: any event but a
//!   level-load event, a gameplay event ([`GAMEPLAY_EVENTS`]) or a subsequence's activation event. Mission and
//!   population events, a remote event (a script can fire it by name): [`Start::Outside`], naming the classes;
//! - else [`Start::StartupUnknown`]: through the graph only a touch, a console command or nothing reaches it, an op
//!   no link reaches included.
//!
//! **The `SeqAct_Interp` runtime** ([`MatineeRuntime`], `ParityMode::Off` only; `ParityMode::Reference` unchanged).
//! Implements `Activated`, `InitInterp`, `UpdateOp`, `StepInterp`, `UpdateInterp`, and `Deactivated` from
//! `NATIVE_KISMET_MATINEE.md`:
//! - **Inactive ops** (`!active && !pending_at_load && !bIsPlaying`) do not move their bound actors and do not block
//!   `PHYS_Interpolating` physics until activated by an impulse. (UNVERIFIED: external `SetPosition` calls and
//!   spawn-overlap triggers are not wired yet.)
//! - **Level-load ops** (`Start::AtLoad`) are queued and activated on tick 1 (`Play` or their incoming `InputLinkIdx`),
//!   advancing `Position`, applying `InterpTrackMove` poses to their bound group actors, and recording
//!   `InterpTrackEvent` / `Completed` / `Reversed` outputs. (UNVERIFIED: intermediate Kismet ops such as `SeqAct_Delay`
//!   or `SeqCond_*` between the load event and the Matinee op are not evaluated yet.)
//! - **Unread features stay `NotYet`:** `InterpGroupDirector`, any active track class other than the implemented
//!   gameplay/presentation tracks, sub-tracks, lookup keys, `IMR_LookAtGroup`, `bIsSkipped`,
//!   `bInterpForPathBuilding`, and negative `PlayRate`.
//! - **Attached actor propagation (`ParityMode::Off`, UNVERIFIED in game):** when a Matinee-moved actor has live
//!   resident actors in `Actor.Attached` (excluding `bDeleteMe` and skeletal `BaseSkelComponent != None` attachments),
//!   `ParityMode::Off` validates all attached targets in a write-free preflight and propagates the base's new pose via
//!   rigid transform composition (`RelativeLocation` / `RelativeRotation`, honoring `bIgnoreBaseRotation`) in
//!   deterministic `Attached` array index order (cycle-safe via `DetSet`). Destroyed, `bDeleteMe`, and unloaded
//!   attached handles are skipped safely without lazy loads; `ParityMode::Reference` keeps its strict
//!   `NotYet::not_read` refusal.
//! - **Write-free preflight:** op/data/group/track/actor validation runs before any actor pose or op state write; any
//!   refusal after a lazy load or heap write carries `after_partial_writes` via `WriteMark`.
//!
//! **Reference keeps the graph as it was before the delta review of #436** (its review r3, finding 1): there a
//! sequence's outputs are edges from the sequence itself, and a remote event whose name does not read is skipped. The
//! two delta rules and [`MatineeRuntime`] are Off's.
//!
//! UNVERIFIED in the running game: all of it.

use std::rc::Rc;

use ow_core::num::{atan2_f64, round_half_even, sqrt_f64, trunc_i64_wrap_i32};
use ow_core::units::Rotator;
use ow_core::{DetMap, DetSet, NotYet, ParityMode};
use ow_object::heap::ObjectSpace;
use ow_object::ids::{ObjRef, PropAddr, PropId};
use ow_object::layout::PropKind;
use ow_object::value::{StructValue, Value};
use ow_vm::api::Vm;
use ow_vm::error::VmError;
use ow_world::world::mapload::game_info::WriteMark;

use super::{KISMET_RECORD, field, read, transform};

pub mod track;

/// The base class of every Kismet op.
pub const SEQUENCE_OP_CLASS: &str = "Engine.SequenceOp";
/// A Matinee op.
pub const MATINEE_OP_CLASS: &str = "Engine.SeqAct_Interp";
/// The Matinee data class.
pub const INTERP_DATA_CLASS: &str = "Engine.InterpData";
/// The director group class (`NATIVE_HOST_TICK1_PHYSICS_AND_MATINEE.md` §5.7, UNVERIFIED in game).
pub const DIRECTOR_GROUP_CLASS: &str = "Engine.InterpGroupDirector";
/// The AI group class (supports `StageMarkGroup` and `GroupAnimSets`; UNVERIFIED in game).
pub const AI_GROUP_CLASS: &str = "Engine.InterpGroupAI";
/// Multi-actor Kismet object list variable (`ObjList[]`; UNVERIFIED in game).
pub const OBJECT_LIST_VARIABLE_CLASS: &str = "Engine.SeqVar_ObjectList";
/// Volume-backed Kismet object list variable (inherits `SeqVar_ObjectList`; UNVERIFIED in game).
pub const OBJECT_VOLUME_VARIABLE_CLASS: &str = "Engine.SeqVar_ObjectVolume";
/// Named Kismet variable (`FindVarName`; UNVERIFIED in game).
pub const NAMED_VARIABLE_CLASS: &str = "Engine.SeqVar_Named";
/// Player-targeting Kismet variable (UNVERIFIED in game).
pub const PLAYER_VARIABLE_CLASS: &str = "Engine.SeqVar_Player";
/// Subsequence external variable portal (`VariableLabel`; UNVERIFIED in game).
pub const EXTERNAL_VARIABLE_CLASS: &str = "Engine.SeqVar_External";
/// The movement track class.
pub const MOVE_TRACK_CLASS: &str = "Engine.InterpTrackMove";
/// The event track class.
pub const EVENT_TRACK_CLASS: &str = "Engine.InterpTrackEvent";
/// Gameplay-state and presentation Matinee track classes (`NATIVE_HOST_TICK1_PHYSICS_AND_MATINEE.md` §5, UNVERIFIED).
pub const VISIBILITY_TRACK_CLASS: &str = "Engine.InterpTrackVisibility";
pub const TOGGLE_TRACK_CLASS: &str = "Engine.InterpTrackToggle";
pub const FLOAT_PROP_TRACK_CLASS: &str = "Engine.InterpTrackFloatProp";
pub const VECTOR_PROP_TRACK_CLASS: &str = "Engine.InterpTrackVectorProp";
pub const COLOR_PROP_TRACK_CLASS: &str = "Engine.InterpTrackColorProp";
pub const FLOAT_MAT_PARAM_TRACK_CLASS: &str = "Engine.InterpTrackFloatMaterialParam";
pub const VECTOR_MAT_PARAM_TRACK_CLASS: &str = "Engine.InterpTrackVectorMaterialParam";
pub const AK_EVENT_TRACK_CLASS: &str = "Engine.InterpTrackAkEvent";
pub const ANIM_CONTROL_TRACK_CLASS: &str = "Engine.InterpTrackAnimControl";
pub const DIRECTOR_TRACK_CLASS: &str = "Engine.InterpTrackDirector";
/// Director timing & post-process presentation tracks (UNVERIFIED in game).
pub const SLOMO_TRACK_CLASS: &str = "Engine.InterpTrackSlomo";
pub const FADE_TRACK_CLASS: &str = "Engine.InterpTrackFade";
pub const COLOR_SCALE_TRACK_CLASS: &str = "Engine.InterpTrackColorScale";

/// The event classes that fire while a level loads or starts (stock UE3: "Level Loaded" and "Level Startup"). An
/// event of a class derived from one of these counts too.
pub const LOAD_EVENTS: [&str; 2] = ["Engine.SeqEvent_LevelLoaded", "Engine.SeqEvent_LevelStartup"];

/// A Kismet sequence (an op holding ops).
pub const SEQUENCE_CLASS: &str = "Engine.Sequence";

/// The base class of every Kismet event.
pub const SEQUENCE_EVENT_CLASS: &str = "Engine.SequenceEvent";

/// The event classes only gameplay input fires: an actor touching a trigger, a console command.
pub const GAMEPLAY_EVENTS: [&str; 2] = ["Engine.SeqEvent_Touch", "Engine.SeqEvent_Console"];

/// The touch event (a startup path when an actor spawns overlapping its trigger).
pub const TOUCH_EVENT: &str = "Engine.SeqEvent_Touch";
/// A subsequence's activation event: fired only when its sequence is activated, through the graph.
pub const SEQUENCE_ACTIVATED_EVENT: &str = "Engine.SeqEvent_SequenceActivated";
/// A remote event and the action that fires it by name.
pub const REMOTE_EVENT: &str = "Engine.SeqEvent_RemoteEvent";
pub const REMOTE_ACTION: &str = "Engine.SeqAct_ActivateRemoteEvent";
/// The action that ends a subsequence through one of its sequence's outputs.
pub const FINISH_SEQUENCE: &str = "Engine.SeqAct_FinishSequence";

/// End-of-range tolerance for `Completed` / `Reversed` outputs (`NATIVE_KISMET_MATINEE.md`, "Deactivated").
pub const DEACTIVATE_EPSILON: f32 = 0.0001;

/// The Kismet graph of the loaded map, read backwards.
#[derive(Debug, Clone, Default)]
pub struct KismetGraph {
    /// Every op, with its class path.
    pub ops: DetMap<ObjRef, String>,
    /// For each op, the ops an impulse into it can come from (links, remote events, the outer sequence).
    pub sources: DetMap<ObjRef, DetSet<ObjRef>>,
    /// The Matinee ops.
    pub matinee: Vec<ObjRef>,
    /// The ops that are level-load events.
    pub load_events: DetSet<ObjRef>,
    /// The ops that are events, and those of them only gameplay input fires.
    pub events: DetSet<ObjRef>,
    pub gameplay_events: DetSet<ObjRef>,
    /// The touch events, and the subsequence activation events (fired only through the graph).
    pub touch_events: DetSet<ObjRef>,
    pub activation_events: DetSet<ObjRef>,
    /// Why the graph may miss an edge or an op, with counts (module notes); empty when it is complete.
    pub incomplete: DetMap<String, usize>,
    /// For each op targeted by an output link carrying `InputLinkIdx`, the `(source, input_idx)` edges wired to it.
    pub target_inputs: DetMap<ObjRef, Vec<(ObjRef, i32)>>,
}

/// How a Matinee op can start (module notes).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Start {
    /// Through the graph only a touch, a console command or nothing reaches it (`touch` when a touch does), and the
    /// startup paths outside the graph are not ruled out (module notes): its start is not known.
    StartupUnknown { touch: bool },
    /// The graph is incomplete (the reasons, joined): its start is not known.
    Incomplete(String),
    /// These level-load events (class paths) reach it.
    AtLoad(Vec<String>),
    /// No level-load event reaches it, but events of these classes, which something outside the graph can fire, do.
    Outside(Vec<String>),
}

/// The six `SeqAct_Interp` input links (`NATIVE_KISMET_MATINEE.md`, "SeqAct_Interp: inputs, state and timing").
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Input {
    Play = 0,
    Reverse = 1,
    Stop = 2,
    Pause = 3,
    ChangeDir = 4,
    LastFrame = 5,
}

impl Input {
    pub fn from_index(index: i32) -> Option<Input> {
        match index {
            0 => Some(Input::Play),
            1 => Some(Input::Reverse),
            2 => Some(Input::Stop),
            3 => Some(Input::Pause),
            4 => Some(Input::ChangeDir),
            5 => Some(Input::LastFrame),
            _ => None,
        }
    }

    pub fn index(self) -> usize {
        self as usize
    }
}

fn text_of(vm: &Vm, v: &Value) -> Option<String> {
    match v {
        Value::Name(n) => Some(vm.space.names.text(*n).into_owned()),
        Value::Str(s) => Some(s.to_string()),
        _ => None,
    }
}

/// Reads the Kismet graph of the map files `packages` (module notes). Loads every op.
pub fn read_graph(vm: &mut Vm, packages: &DetSet<ow_package::PackageId>) -> Result<KismetGraph, String> {
    let mut graph = KismetGraph::default();
    // The delta review's two graph rules are Off's (module notes).
    let off = vm.parity == ParityMode::Off;
    let Ok(op_class) = vm.find_class(SEQUENCE_OP_CLASS) else {
        return Ok(graph);
    };
    let class = |vm: &mut Vm, path: &str| vm.find_class(path).ok();
    let matinee_class = class(vm, MATINEE_OP_CLASS);
    let load_classes: Vec<_> = LOAD_EVENTS.iter().filter_map(|c| class(vm, c)).collect();
    let event_class = class(vm, SEQUENCE_EVENT_CLASS);
    let gameplay_classes: Vec<_> = GAMEPLAY_EVENTS.iter().filter_map(|c| class(vm, c)).collect();
    let (touch_class, activated_class) = (class(vm, TOUCH_EVENT), class(vm, SEQUENCE_ACTIVATED_EVENT));
    let (remote_event_class, remote_action_class) = (class(vm, REMOTE_EVENT), class(vm, REMOTE_ACTION));
    let finish_class = class(vm, FINISH_SEQUENCE);
    let sequence_class = class(vm, SEQUENCE_CLASS);
    let note = |graph: &mut KismetGraph, why: String| *graph.incomplete.entry(why).or_insert(0) += 1;
    let mut is_op: DetMap<String, Option<bool>> = DetMap::new();
    let (mut remote_events, mut remote_actions, mut finishes) = (Vec::new(), Vec::new(), Vec::new());
    let mut sequences = DetSet::new();
    for &package in packages {
        let mut candidates = Vec::new();
        {
            let pkg = vm.defs.packages().get(package);
            for (i, entry) in pkg.exports.iter().enumerate() {
                if entry.class == 0 {
                    continue;
                }
                let index = i32::try_from(i + 1).map_err(|e| e.to_string())?;
                match pkg.path_of(entry.class) {
                    Ok(class) => candidates.push((index, class)),
                    Err(e) => note(&mut graph, format!("an export class reference that cannot be read ({e})")),
                }
            }
        }
        for (index, class_path) in candidates {
            let op = match is_op.get(&class_path) {
                Some(&known) => known,
                None => {
                    let known = vm.find_class(&class_path).ok().map(|c| vm.space.classes.is_child_of(c, op_class));
                    is_op.insert(class_path.clone(), known);
                    known
                }
            };
            match op {
                Some(true) => {}
                Some(false) => continue,
                None if super::NOT_OP_CLASSES.contains(&class_path.as_str()) => continue,
                None => {
                    note(&mut graph, format!("the export class {class_path} does not resolve"));
                    continue;
                }
            }
            let Some(o) = vm.defs.resolve_ref(&mut vm.space, package, index).map_err(|e| e.to_string())? else {
                continue;
            };
            let class_id = vm.space.heap.get(o).map_err(|e| e.to_string())?.class;
            let is = |c: Option<ow_object::ids::ClassId>| c.is_some_and(|c| vm.space.classes.is_child_of(class_id, c));
            graph.ops.insert(o, ow_attr::eval::class_path(&vm.space, o));
            if is(matinee_class) {
                graph.matinee.push(o);
            }
            if load_classes.iter().any(|&l| is(Some(l))) {
                graph.load_events.insert(o);
            }
            if is(event_class) {
                graph.events.insert(o);
            }
            if gameplay_classes.iter().any(|&g| is(Some(g))) {
                graph.gameplay_events.insert(o);
            }
            if is(touch_class) {
                graph.touch_events.insert(o);
            }
            if is(activated_class) {
                graph.activation_events.insert(o);
            }
            if is(remote_event_class) {
                remote_events.push(o);
            }
            if is(remote_action_class) {
                remote_actions.push(o);
            }
            if is(finish_class) {
                finishes.push(o);
            }
            if is(sequence_class) {
                sequences.insert(o);
            }
        }
    }
    let ops: Vec<ObjRef> = graph.ops.keys().copied().collect();
    for &o in &ops {
        let class = graph.ops[&o].clone();
        let targets = output_targets(vm, o, &mut |why| note(&mut graph, format!("{class}: {why}")))?;
        // A sequence's outputs fire through its finish ops only (below): an impulse into it is not one out of it.
        if !(off && sequences.contains(&o)) {
            for (target, _, input_idx) in targets {
                graph.sources.entry(target).or_default().insert(o);
                graph.target_inputs.entry(target).or_default().push((o, input_idx));
            }
        }
        // A subsequence's activation event runs when its sequence does.
        if graph.activation_events.contains(&o)
            && let Some(outer) = vm.space.heap.get(o).map_err(|e| e.to_string())?.outer
        {
            graph.sources.entry(o).or_default().insert(outer);
        }
    }
    // Remote events by name, both sides by inheritance; a name that does not read on either side is a fault.
    let named = |vm: &Vm, o: ObjRef| read(&vm.space, o, "EventName").and_then(|v| text_of(vm, &v));
    let mut events_named: Vec<(ObjRef, String)> = Vec::new();
    for &event in &remote_events {
        match named(vm, event) {
            Some(name) => events_named.push((event, name)),
            None if off => note(&mut graph, "a remote event with no EventName".into()),
            None => {}
        }
    }
    for &action in &remote_actions {
        let Some(name) = named(vm, action) else {
            note(&mut graph, "a remote-event action with no EventName".into());
            continue;
        };
        for (event, event_name) in &events_named {
            if *event_name == name {
                graph.sources.entry(*event).or_default().insert(action);
            }
        }
    }
    // Out of a subsequence: the finish op's sequence output whose description is its label.
    for &finish in &finishes {
        let label = read(&vm.space, finish, "OutputLabel").and_then(|v| text_of(vm, &v));
        let sequence = vm.space.heap.get(finish).map_err(|e| e.to_string())?.outer;
        let (Some(label), Some(sequence)) = (label, sequence) else {
            note(&mut graph, "a finish op with no OutputLabel or no sequence".into());
            continue;
        };
        // The sequence is an op too: its faults were noted in the pass above.
        let targets: Vec<(ObjRef, i32)> = output_targets(vm, sequence, &mut |_| {})?
            .into_iter()
            .filter(|(_, desc, _)| desc.as_deref() == Some(label.as_str()))
            .map(|(t, _, idx)| (t, idx))
            .collect();
        let exposed = output_descs(vm, sequence).iter().any(|d| d.as_deref() == Some(label.as_str()));
        if !exposed {
            note(&mut graph, format!("a finish op whose label {label} names no output of its sequence"));
            continue;
        }
        for (target, input_idx) in targets {
            graph.sources.entry(target).or_default().insert(finish);
            graph.target_inputs.entry(target).or_default().push((finish, input_idx));
        }
    }
    Ok(graph)
}

/// The `LinkDesc` of each of `op`'s outputs (`None` where it does not read as text).
fn output_descs(vm: &Vm, op: ObjRef) -> Vec<Option<String>> {
    match read(&vm.space, op, "OutputLinks") {
        Some(Value::Array(outputs)) => {
            outputs.iter().map(|o| field(&vm.space, o, "LinkDesc").and_then(|v| text_of(vm, v))).collect()
        }
        _ => Vec::new(),
    }
}

/// The ops `op`'s outputs link to, each with its output's `LinkDesc` and `InputLinkIdx` (0 when absent). A missing or
/// misshapen `OutputLinks`, `Links` or `LinkedOp` is reported to `fault` (a decoded null `LinkedOp` is not a fault: it
/// links to nothing).
fn output_targets(
    vm: &Vm,
    op: ObjRef,
    fault: &mut dyn FnMut(String),
) -> Result<Vec<(ObjRef, Option<String>, i32)>, String> {
    let mut out = Vec::new();
    let outputs = match read(&vm.space, op, "OutputLinks") {
        Some(Value::Array(outputs)) => outputs,
        Some(other) => {
            fault(format!("OutputLinks is {}, not an array", other.kind_name()));
            return Ok(out);
        }
        None => {
            fault("no OutputLinks".into());
            return Ok(out);
        }
    };
    for output in outputs.iter() {
        let desc = field(&vm.space, output, "LinkDesc").and_then(|v| text_of(vm, v));
        let links = match field(&vm.space, output, "Links") {
            Some(Value::Array(links)) => links,
            _ => {
                fault("an output's Links is missing or not an array".into());
                continue;
            }
        };
        for link in links.iter() {
            let input_idx = match field(&vm.space, link, "InputLinkIdx") {
                Some(Value::Int(i)) => *i,
                _ => 0,
            };
            match field(&vm.space, link, "LinkedOp") {
                Some(Value::Object(Some(target))) => out.push((*target, desc.clone(), input_idx)),
                Some(Value::Object(None)) => {}
                _ => fault("a link's LinkedOp is missing or not an object".into()),
            }
        }
    }
    Ok(out)
}

/// Every op an impulse into `op` can come from, directly or not.
pub fn upstream(graph: &KismetGraph, op: ObjRef) -> DetSet<ObjRef> {
    let mut seen = DetSet::new();
    let mut todo = vec![op];
    while let Some(o) = todo.pop() {
        for &s in graph.sources.get(&o).into_iter().flatten() {
            if seen.insert(s) {
                todo.push(s);
            }
        }
    }
    seen
}

/// How `op` can start (module notes).
pub fn start_of(graph: &KismetGraph, op: ObjRef) -> Start {
    if !graph.incomplete.is_empty() {
        let mut reasons: Vec<String> = graph.incomplete.iter().map(|(why, n)| format!("{why} (x{n})")).collect();
        reasons.sort();
        return Start::Incomplete(reasons.join("; "));
    }
    let up = upstream(graph, op);
    let classes = |pick: &dyn Fn(ObjRef) -> bool| {
        let mut out: Vec<String> =
            up.iter().copied().filter(|&o| pick(o)).map(|o| graph.ops.get(&o).cloned().unwrap_or_default()).collect();
        out.sort();
        out.dedup();
        out
    };
    let load = classes(&|o| graph.load_events.contains(&o));
    if !load.is_empty() {
        return Start::AtLoad(load);
    }
    // Eligible to be fired from outside the graph whatever sources it has in it (review r1 of #436).
    let outside = classes(&|o| {
        graph.events.contains(&o) && !graph.gameplay_events.contains(&o) && !graph.activation_events.contains(&o)
    });
    if !outside.is_empty() {
        return Start::Outside(outside);
    }
    Start::StartupUnknown { touch: up.iter().any(|o| graph.touch_events.contains(o)) }
}

// ------------------------------------------------------------------------------------------------------ playback

/// Reflective float property track instance (`InterpTrackFloatProp`, §5.3).
#[derive(Debug, Clone, PartialEq)]
pub struct FloatPropInst {
    pub track: track::FloatPropTrack,
    pub target: Option<(ObjRef, PropId)>,
    pub reset: Option<f32>,
}

/// Reflective vector property track instance (`InterpTrackVectorProp`, §5.3).
#[derive(Debug, Clone, PartialEq)]
pub struct VectorPropInst {
    pub track: track::VectorPropTrack,
    pub target: Option<(ObjRef, PropId)>,
    pub reset: Option<[f32; 3]>,
}

/// Reflective color property track instance (`InterpTrackColorProp`, §5.3). `reset` is `[R, G, B, A]`.
#[derive(Debug, Clone, PartialEq)]
pub struct ColorPropInst {
    pub track: track::ColorPropTrack,
    pub target: Option<(ObjRef, PropId)>,
    pub reset: Option<[u8; 4]>,
}

/// One evaluated `InterpTrackAnimControl` pose command emitted during a Matinee update (UNVERIFIED in game).
#[derive(Debug, Clone, PartialEq)]
pub struct AnimControlCommand {
    pub actor_key: String,
    pub group_anim_sets: Vec<String>,
    pub seq_name: String,
    pub time_sec: f32,
    pub play_rate: f32,
    pub looping: bool,
}

/// One edge-triggered `InterpTrackAkEvent` audio command emitted during a Matinee update (UNVERIFIED in game).
#[derive(Debug, Clone, PartialEq)]
pub struct AkEventCommand {
    pub time_sec: f32,
    pub event_name: String,
}

/// One evaluated `InterpTrackFloatMaterialParam` scalar material parameter command (UNVERIFIED in game).
#[derive(Debug, Clone, PartialEq)]
pub struct MaterialScalarCommand {
    pub actor_key: String,
    pub param_name: String,
    pub value: f32,
}

/// Snapshot of the active Matinee director camera (`InterpTrackDirector` `ViewTarget` actor pose +
/// `FOVAngle`, paired with `InterpTrackFade` alpha and `InterpTrackColorScale` RGB) captured by
/// [`MatineeRuntime`] on the most recent tick or activation (**UNVERIFIED** in game).
#[derive(Debug, Clone, PartialEq)]
pub struct DirectorCameraState {
    /// Active `ViewTarget` actor (`CameraActor`) selected by `InterpTrackDirector`.
    pub view_target: ObjRef,
    /// Name of the active camera group selected by `InterpTrackDirector` (e.g. `"Camera"`, `"Camera2"`).
    pub camera_group: String,
    /// Director cut transition blend duration in seconds (`DirectorTrackCut.TransitionTime`).
    pub transition_time: f32,
    /// Evaluated world-space location `[x, y, z]` uu of `view_target`.
    pub location: [f32; 3],
    /// Evaluated world-space Unreal `Rotator` of `view_target`.
    pub rotation: Rotator,
    /// Evaluated `FOVAngle` in degrees from `view_target` (or its owned camera component), if finite and positive.
    pub fov_angle_deg: Option<f32>,
    /// Active `InterpTrackFade` alpha (`[0.0, 1.0]`), when evaluated.
    pub fade_alpha: Option<f32>,
    /// Active `InterpTrackColorScale` RGB multiplier, when evaluated.
    pub color_scale: Option<[f32; 3]>,
}

/// Structured presentation outputs captured by [`MatineeRuntime`] on the most recent tick or activation
/// (UNVERIFIED in game).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MatineePresentationFrame {
    /// Active `InterpTrackSlomo` time-dilation scale (`[0.01, 10.0]`), when evaluated.
    pub slomo_scale: Option<f32>,
    /// Active `InterpTrackFade` alpha (`[0.0, 1.0]`), when evaluated.
    pub fade_alpha: Option<f32>,
    /// Active `InterpTrackColorScale` RGB multiplier (unclamped, e.g. HDR flash), when evaluated.
    pub color_scale: Option<[f32; 3]>,
    /// Active `InterpTrackDirector` `ViewTarget` camera pose, `FOVAngle`, fade, and color scale, when a
    /// director cut is active on the most recent tick or activation.
    pub director_camera: Option<DirectorCameraState>,
    /// Evaluated `InterpTrackAnimControl` animation commands for this frame.
    pub anim_controls: Vec<AnimControlCommand>,
    /// Edge-triggered `InterpTrackAkEvent` audio triggers fired during this step.
    pub ak_events: Vec<AkEventCommand>,
    /// Evaluated `InterpTrackFloatMaterialParam` scalar material commands for this frame.
    pub material_scalars: Vec<MaterialScalarCommand>,
}

/// Structured categorization of Matinee features/tracks skipped or degraded during live-play
/// `ParityMode::Off` (`UNVERIFIED` in game). Fixed-variant enum key space guarantees exact per-reason
/// totals with bounded memory and zero silent truncation.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum MatineeSkipReason {
    /// Unrelated Kismet graph incompleteness degraded during live-play startup.
    GraphIncomplete,
    /// `SeqAct_Interp` activation arrived with an unknown `InputLinkIdx`.
    UnknownInputLinkIdx,
    /// `SeqAct_Interp.bIsSkipped` was set.
    OpMarkedSkipped,
    /// `SeqAct_Interp.bInterpForPathBuilding` was set.
    OpForPathBuilding,
    /// `SeqAct_Interp.PlayRate < 0.0`.
    NegativePlayRate,
    /// `SeqAct_Interp.PlayRate` (or `Position`/`ForceStartPosition`) was non-finite (`NaN`/`Inf`; `UNVERIFIED`).
    NonFinitePlayRate,
    /// `PlayRate * DeltaTime * Slomo` overflowed or became non-finite on a frame hitch (`UNVERIFIED`).
    NonFiniteStepDelta,
    /// `InterpData.InterpLength` was negative or non-finite (`UNVERIFIED`).
    InvalidInterpLength,
    /// Linked `SeqVar_*` class is unread/unsupported.
    UnreadVariableClass,
    /// `InterpTrackMove` carries non-empty `SubTracks` (evaluated via legacy `PosTrack`/`EulerTrack`).
    MoveSubTracks,
    /// `InterpTrackMove` carries non-empty `LookupTrack` group keys.
    MoveLookupTrack,
    /// `InterpTrackMove` has an unsupported `MoveFrame` enum value.
    MoveUnsupportedFrame,
    /// `InterpTrackMove` has an unsupported `RotMode` enum value.
    MoveUnsupportedRotMode,
    /// `InterpTrackMove` with `IMR_LookAtGroup` had an unset `LookAtGroupName` or missing/destroyed target actor.
    LookAtGroupMissingTarget,
    /// `InterpTrackMove` with `IMR_LookAtGroup` had a zero-length or non-finite delta to its target actor.
    LookAtGroupDegenerateDelta,
    /// `InterpTrackMove` could not read its bound actor's transform or base transform.
    MoveUnreadableTransform,
    /// `InterpTrackMove` attached-actor propagation preflight or update was skipped.
    MoveAttachedUpdateSkipped,
    /// `InterpTrackAnimControl` had `bEnableRootMotion = true`.
    AnimRootMotion,
    /// An `InterpTrack` class is unsupported or failed decoding.
    UnsupportedTrackClass,
}

/// Paired live-play skip sink updating both legacy capped string keys (`skipped_diagnostics`) and
/// exact untruncated [`MatineeSkipReason`] counters (`skip_reason_counts`).
struct LiveSkipSink<'a> {
    strings: &'a mut DetMap<String, usize>,
    reasons: &'a mut DetMap<MatineeSkipReason, usize>,
}

impl LiveSkipSink<'_> {
    fn record(&mut self, reason: MatineeSkipReason, key: String, delta: usize) {
        if delta == 0 {
            return;
        }
        super::insert_capped_diag(self.strings, key, delta);
        let slot = self.reasons.entry(reason).or_insert(0);
        *slot = slot.saturating_add(delta);
    }

    fn reborrow(&mut self) -> LiveSkipSink<'_> {
        LiveSkipSink {
            strings: self.strings,
            reasons: self.reasons,
        }
    }
}

/// Evaluates a UE3 look-at orientation (`Rotator`, roll `0`) aiming from `origin` toward `target` in the
/// X-forward / Y-right / Z-up engine frame (`crate::frame::rotator_axes`; `UNVERIFIED` in game).
///
/// Returns `None` when any coordinate is non-finite or when `target - origin` is zero-length / degenerate
/// (`len_sq <= 1e-12`).
pub fn eval_look_at_rotator(origin: [f32; 3], target: [f32; 3]) -> Option<Rotator> {
    if !origin.iter().all(|v| v.is_finite()) || !target.iter().all(|v| v.is_finite()) {
        return None;
    }
    let dx = f64::from(target[0]) - f64::from(origin[0]);
    let dy = f64::from(target[1]) - f64::from(origin[1]);
    let dz = f64::from(target[2]) - f64::from(origin[2]);
    let len_sq = dx * dx + dy * dy + dz * dz;
    if !(len_sq.is_finite() && len_sq > 1e-12) {
        return None;
    }
    let horiz = sqrt_f64(dx * dx + dy * dy);
    if !horiz.is_finite() {
        return None;
    }
    let yaw_rad = if horiz > 1e-9 { atan2_f64(dy, dx) } else { 0.0 };
    let pitch_rad = atan2_f64(dz, horiz);
    if !(yaw_rad.is_finite() && pitch_rad.is_finite()) {
        return None;
    }
    let scale = crate::frame::HALF_TURN / std::f64::consts::PI;
    let yaw = crate::frame::normalize_axis(trunc_i64_wrap_i32(round_half_even(yaw_rad * scale)));
    let pitch = crate::frame::normalize_axis(trunc_i64_wrap_i32(round_half_even(pitch_rad * scale)));
    Some(Rotator::new(pitch, yaw, 0))
}

/// One instantiated track inside a [`GroupInst`].
#[derive(Debug, Clone, PartialEq)]
pub enum TrackInst {
    Move(track::MoveTrackInst),
    /// `InterpTrackMove` with `RotMode == IMR_LookAtGroup` (live-play `ParityMode::Off`; `UNVERIFIED` in game):
    /// moves the actor via `inst` and overrides its rotation to aim at the actor bound to `look_at_group`.
    MoveLookAt {
        inst: track::MoveTrackInst,
        look_at_group: Option<String>,
    },
    Event(track::EventTrackInst),
    Visibility(track::VisibilityTrackInst),
    Toggle(track::ToggleTrackInst),
    FloatProp(FloatPropInst),
    VectorProp(VectorPropInst),
    ColorProp(ColorPropInst),
    Director(track::DirectorTrackInst),
    Slomo(track::SlomoTrack),
    Fade(track::FadeTrack),
    ColorScale(track::ColorScaleTrack),
    AnimControl(track::AnimControlTrack),
    AkEvent(track::AkEventTrackInst),
    FloatMaterialParam(track::FloatMaterialParamTrack),
    /// Pure rendering/audio/ambient-animation presentation track (`LayerAbsent` headless no-op, §5).
    PresentationNoOp(String),
}

/// A track paired with its wrapper gate (`NATIVE_KISMET_MATINEE.md`, "InterpGroup.UpdateGroup and the
/// InterpTrack.UpdateTrack wrapper").
#[derive(Debug, Clone, PartialEq)]
pub struct BoundTrack {
    pub gate: track::TrackGate,
    pub inst: TrackInst,
}

/// One instantiated `InterpGroup` inside a `SeqAct_Interp` op.
#[derive(Debug, Clone, PartialEq)]
pub struct GroupInst {
    pub group_name: String,
    pub actor: Option<ObjRef>,
    pub run_on_last_frame: bool,
    pub group_anim_sets: Vec<String>,
    pub stage_mark_group: Option<String>,
    pub is_ai_group: bool,
    pub tracks: Vec<BoundTrack>,
}

/// Runtime state of one `SeqAct_Interp` op (`NATIVE_KISMET_MATINEE.md`, "SeqAct_Interp: inputs, state and timing").
#[derive(Debug, Clone, PartialEq)]
pub struct OpRuntime {
    pub op: ObjRef,
    pub start: Start,
    /// True while the op is active in the Kismet latent list (`UpdateOp` runs each tick).
    pub active: bool,
    /// True for a `Start::AtLoad` op waiting to be activated on tick 1.
    pub pending_at_load: bool,
    /// Incoming input index wired to this op at load (default `Input::Play`).
    pub load_input_idx: i32,
    pub playing: bool,
    pub paused: bool,
    pub reverse: bool,
    pub looping: bool,
    pub rewind_on_play: bool,
    pub no_reset_on_rewind: bool,
    pub rewind_if_already_playing: bool,
    pub force_start_pos: bool,
    pub force_start_position: f32,
    pub position: f32,
    pub play_rate: f32,
    pub skip_next_update: bool,
    pub last_frame_event_fired: bool,
    pub fire_complete_on_last_frame: bool,
    pub client_side_only: bool,
    pub show_gore: bool,
    pub interp_length: f32,
    pub interp_data: Option<ObjRef>,
    pub groups: Vec<GroupInst>,
    pub latent_actors: Vec<ObjRef>,
    pub pending_inputs: [bool; 6],
    /// Output link names fired during playback (`Completed`, `Reversed`, and `InterpTrackEvent` keys).
    pub fired_outputs: Vec<String>,
    /// Class paths of pure presentation tracks treated as `LayerAbsent` headless no-ops (§5).
    pub presentation_tracks: Vec<String>,
}

impl OpRuntime {
    fn new(op: ObjRef, start: Start, load_input_idx: i32) -> OpRuntime {
        let pending_at_load = matches!(start, Start::AtLoad(_));
        OpRuntime {
            op,
            start,
            active: false,
            pending_at_load,
            load_input_idx,
            playing: false,
            paused: false,
            reverse: false,
            looping: false,
            rewind_on_play: false,
            no_reset_on_rewind: false,
            rewind_if_already_playing: false,
            force_start_pos: false,
            force_start_position: 0.0,
            position: 0.0,
            play_rate: 1.0,
            skip_next_update: false,
            last_frame_event_fired: false,
            fire_complete_on_last_frame: false,
            client_side_only: false,
            show_gore: true,
            interp_length: 0.0,
            interp_data: None,
            groups: Vec::new(),
            latent_actors: Vec::new(),
            pending_inputs: [false; 6],
            fired_outputs: Vec::new(),
            presentation_tracks: Vec::new(),
        }
    }
}

/// Maximum per-frame `InterpTrackVisibility` actor visibility overrides buffered by
/// [`MatineeRuntime`] (host guard, **UNVERIFIED**).
pub const MAX_MATINEE_VISIBILITY_OVERRIDES: usize = 256;

/// Host-side clean-room `SeqAct_Interp` runtime (`ParityMode::Off` only; `NATIVE_KISMET_MATINEE.md`).
#[derive(Debug, Clone, Default)]
pub struct MatineeRuntime {
    ops: DetMap<ObjRef, OpRuntime>,
    op_order: Vec<ObjRef>,
    graph_complete: bool,
    graph_incomplete_reason: Option<String>,
    graph_incomplete: DetMap<String, usize>,
    initialized_load_ops: bool,
    last_presentation: MatineePresentationFrame,
    /// Bounded `(actor_path, visible)` visibility overrides emitted whenever `InterpTrackVisibility`
    /// writes `Actor.bHidden` (`true` = visible, `false` = hidden; `UNVERIFIED` in game).
    last_visibility_overrides: Vec<(String, bool)>,
    /// Number of visibility overrides evicted because `last_visibility_overrides` reached
    /// [`MAX_MATINEE_VISIBILITY_OVERRIDES`] (`UNVERIFIED` host diagnostic).
    visibility_overrides_dropped: u64,
    /// Number of overlapping visibility overrides for the same actor coalesced onto their latest state
    /// (`UNVERIFIED` host diagnostic).
    visibility_overrides_coalesced: u64,
    /// When true (live-play `ParityMode::Off` only), unsupported track classes, `bIsSkipped` /
    /// `bInterpForPathBuilding`, `SubTracks` / `IMR_LookAtGroup`, and unrelated graph incompleteness degrade
    /// gracefully into structured `skipped_diagnostics` counters instead of halting Tick 1 (UNVERIFIED).
    live_play_diagnostics: bool,
    /// Total `SeqAct_Interp` activations executed by this runtime.
    activations: usize,
    /// Structured counts of skipped/deferred Matinee features in live-play `ParityMode::Off`.
    skipped_diagnostics: DetMap<String, usize>,
    /// Exact structured breakdown of skipped/deferred Matinee features keyed by [`MatineeSkipReason`].
    skip_reason_counts: DetMap<MatineeSkipReason, usize>,
    /// When true, `KismetRuntime` owns `SeqAct_Interp` activation (no auto-start of `Start::AtLoad` ops in
    /// `tick_inner`, auto-registers ops activated by Kismet, and preserves frame presentation across
    /// `activate()` + `tick()` within the same frame; UNVERIFIED).
    kismet_driven: bool,
}

/// The `InputLinkIdx` on an incoming link to `op` whose source is a level-load event or reachable from one
/// (defaulting to `0` = `Input::Play` if none is recorded). Unrelated edges (e.g. a touch or mission event wired to
/// `Stop` or `Reverse`) are ignored so they cannot hijack `AtLoad` activation.
pub fn load_input_of(graph: &KismetGraph, op: ObjRef) -> i32 {
    let Some(edges) = graph.target_inputs.get(&op) else {
        return 0;
    };
    for &(source, input_idx) in edges {
        if graph.load_events.contains(&source)
            || upstream(graph, source).iter().any(|u| graph.load_events.contains(u))
        {
            return input_idx;
        }
    }
    0
}

impl MatineeRuntime {
    /// Builds a runtime from the scanned Kismet graph (write-free and load-free).
    pub fn from_graph(graph: &KismetGraph) -> MatineeRuntime {
        let graph_complete = graph.incomplete.is_empty();
        let graph_incomplete_reason = if graph_complete {
            None
        } else {
            let mut reasons: Vec<String> = graph.incomplete.iter().map(|(why, n)| format!("{why} (x{n})")).collect();
            reasons.sort();
            Some(reasons.join("; "))
        };
        let mut ops = DetMap::new();
        let mut op_order = Vec::new();
        for &op in &graph.matinee {
            let start = start_of(graph, op);
            let load_input_idx = load_input_of(graph, op);
            if ops.insert(op, OpRuntime::new(op, start, load_input_idx)).is_none() {
                op_order.push(op);
            }
        }
        MatineeRuntime {
            ops,
            op_order,
            graph_complete,
            graph_incomplete_reason,
            graph_incomplete: graph.incomplete.clone(),
            initialized_load_ops: false,
            last_presentation: MatineePresentationFrame::default(),
            last_visibility_overrides: Vec::new(),
            visibility_overrides_dropped: 0,
            visibility_overrides_coalesced: 0,
            live_play_diagnostics: false,
            activations: 0,
            skipped_diagnostics: DetMap::new(),
            skip_reason_counts: DetMap::new(),
            kismet_driven: false,
        }
    }

    /// Enables or disables Kismet-driven activation mode (used when `KismetRuntime` drives `SeqAct_Interp` directly
    /// instead of relying on `Start::AtLoad` auto-activation; UNVERIFIED).
    pub fn with_kismet_driven(mut self, enabled: bool) -> Self {
        self.kismet_driven = enabled;
        self
    }

    /// Sets whether `KismetRuntime` drives `SeqAct_Interp` activations directly.
    pub fn set_kismet_driven(&mut self, enabled: bool) {
        self.kismet_driven = enabled;
    }

    /// Whether `KismetRuntime` drives `SeqAct_Interp` activations directly.
    pub fn is_kismet_driven(&self) -> bool {
        self.kismet_driven
    }

    /// Clears `last_presentation` at the start of a Kismet-driven frame so `activate()` and
    /// `tick()` accumulate cleanly into one presentation frame. Undrained visibility overrides
    /// are preserved until explicitly drained via [`Self::drain_visibility_overrides`].
    pub fn clear_presentation_frame(&mut self) {
        self.last_presentation = MatineePresentationFrame::default();
    }

    /// Returns bounded `(actor_path, visible)` updates emitted by `InterpTrackVisibility` during
    /// the most recent tick or activation (`true` = visible, `false` = hidden; `UNVERIFIED`).
    pub fn last_visibility_overrides(&self) -> &[(String, bool)] {
        &self.last_visibility_overrides
    }

    /// Drains bounded `(actor_path, visible)` updates emitted by `InterpTrackVisibility`
    /// (`true` = visible, `false` = hidden; `UNVERIFIED`).
    pub fn drain_visibility_overrides(&mut self) -> Vec<(String, bool)> {
        std::mem::take(&mut self.last_visibility_overrides)
    }

    /// Total number of visibility overrides evicted because [`MAX_MATINEE_VISIBILITY_OVERRIDES`] was full
    /// (`UNVERIFIED` host diagnostic).
    pub fn visibility_overrides_dropped(&self) -> u64 {
        self.visibility_overrides_dropped
    }

    /// Total number of overlapping same-actor visibility overrides coalesced onto their latest visibility
    /// state across consecutive ticks or multi-key frame hitches (`UNVERIFIED` host diagnostic).
    pub fn visibility_overrides_coalesced(&self) -> u64 {
        self.visibility_overrides_coalesced
    }

    /// Resets all dynamic playback state (active ops, positions, bound track instances, pending inputs,
    /// presentation frame, visibility override queue, and drop/coalesce counters) for a clean map reload
    /// or travel while preserving static op registrations and mode flags (`UNVERIFIED` host helper).
    pub fn reset_runtime_state(&mut self) {
        self.initialized_load_ops = false;
        self.last_presentation = MatineePresentationFrame::default();
        self.last_visibility_overrides.clear();
        self.visibility_overrides_dropped = 0;
        self.visibility_overrides_coalesced = 0;
        self.activations = 0;
        for state in self.ops.values_mut() {
            let op = state.op;
            let start = state.start.clone();
            let load_input_idx = state.load_input_idx;
            *state = OpRuntime::new(op, start, load_input_idx);
        }
    }

    /// Drains all `fired_outputs` (`Completed`, `Reversed`, and `InterpTrackEvent` keys) across all registered ops
    /// in deterministic op order so `KismetRuntime` can route them straight back into `OutputLinks`.
    pub fn drain_fired_outputs(&mut self) -> Vec<(ObjRef, String)> {
        let mut out = Vec::new();
        for &op in &self.op_order {
            if let Some(state) = self.ops.get_mut(&op)
                && !state.fired_outputs.is_empty()
            {
                for desc in state.fired_outputs.drain(..) {
                    out.push((op, desc));
                }
            }
        }
        out
    }

    /// Total number of registered `SeqAct_Interp` ops.
    pub fn op_count(&self) -> usize {
        self.op_order.len()
    }

    /// Deterministic registration order of all `SeqAct_Interp` ops known to this runtime.
    pub fn op_order(&self) -> &[ObjRef] {
        &self.op_order
    }

    /// Number of currently active `SeqAct_Interp` ops.
    pub fn active_op_count(&self) -> usize {
        self.ops.values().filter(|s| s.active).count()
    }

    /// Enables or disables live-play `ParityMode::Off` diagnostic fallbacks for unsupported Matinee tracks,
    /// `bIsSkipped` / `bInterpForPathBuilding`, `SubTracks`, and unrelated graph incompleteness
    /// (while evaluating `IMR_LookAtGroup` look-at overrides cleanly; UNVERIFIED). Has no effect in
    /// `ParityMode::Reference`, which always refuses strictly.
    pub fn with_live_play_diagnostics(mut self, enabled: bool) -> Self {
        self.live_play_diagnostics = enabled;
        if enabled {
            let mut sink = LiveSkipSink {
                strings: &mut self.skipped_diagnostics,
                reasons: &mut self.skip_reason_counts,
            };
            for (why, &n) in &self.graph_incomplete {
                sink.record(
                    MatineeSkipReason::GraphIncomplete,
                    format!("KismetGraph.incomplete:{why}"),
                    n,
                );
            }
        }
        self
    }

    /// Whether live-play diagnostic fallbacks are enabled on this runtime.
    pub fn is_live_play_diagnostics(&self) -> bool {
        self.live_play_diagnostics
    }

    /// Total `SeqAct_Interp` activations executed by this runtime.
    pub fn activations(&self) -> usize {
        self.activations
    }

    /// Structured counts of Matinee tracks/flags/variables skipped or degraded during live-play `ParityMode::Off`.
    pub fn skipped_diagnostics(&self) -> &DetMap<String, usize> {
        &self.skipped_diagnostics
    }

    /// Exact structured breakdown of skipped/deferred Matinee features by [`MatineeSkipReason`]
    /// (bounded fixed-variant enum map; never loses counts to key-cap overflow).
    pub fn skip_reason_counts(&self) -> &DetMap<MatineeSkipReason, usize> {
        &self.skip_reason_counts
    }

    /// Exact count recorded for a single [`MatineeSkipReason`].
    pub fn skip_reason_count(&self, reason: MatineeSkipReason) -> usize {
        self.skip_reason_counts.get(&reason).copied().unwrap_or(0)
    }

    /// Exact total count of all recorded Matinee skips across every [`MatineeSkipReason`].
    pub fn total_skips(&self) -> usize {
        self.skip_reason_counts
            .values()
            .fold(0usize, |acc, &n| acc.saturating_add(n))
    }

    /// Registers a single `SeqAct_Interp` op directly (useful for synthetic unit tests).
    pub fn register_op(&mut self, op: ObjRef, start: Start, load_input_idx: i32) {
        self.graph_complete = true;
        self.graph_incomplete_reason = None;
        if self.ops.insert(op, OpRuntime::new(op, start, load_input_idx)).is_none() {
            self.op_order.push(op);
        }
    }

    pub fn graph_complete(&self) -> bool {
        self.graph_complete
    }

    pub fn op_state(&self, op: ObjRef) -> Option<&OpRuntime> {
        self.ops.get(&op)
    }

    /// Returns the structured presentation outputs evaluated on the most recent tick or activation (UNVERIFIED in game).
    pub fn last_presentation_frame(&self) -> &MatineePresentationFrame {
        &self.last_presentation
    }

    /// Returns the active Matinee director camera state (world pose, `FOVAngle`, `fade_alpha`, and
    /// `color_scale` for the current `InterpTrackDirector` `ViewTarget` actor) evaluated on the most
    /// recent tick or activation (**UNVERIFIED** in game).
    pub fn active_director_camera_state(&self) -> Option<&DirectorCameraState> {
        self.last_presentation.director_camera.as_ref()
    }

    /// Checks whether all ops binding an interpolating actor are managed by this runtime (write-free).
    /// Returns `Ok(true)` if any binding op is active/pending-at-load, `Ok(false)` if all are inactive, or
    /// `Err(NotYet)` if the graph is incomplete, an op is unmanaged, or an unmanaged op is already marked `bIsPlaying`.
    pub fn check_actor_ops(&self, vm: &Vm, class: &str, ops: &DetSet<ObjRef>) -> Result<bool, NotYet> {
        let live_off = self.live_play_diagnostics && vm.parity == ParityMode::Off;
        if !self.graph_complete && !live_off {
            let why = self.graph_incomplete_reason.as_deref().unwrap_or("unknown");
            return Err(NotYet::not_read(
                format!("how the Matinee op binding an interpolating {class} starts: the Kismet graph is incomplete ({why})"),
                KISMET_RECORD,
            ));
        }
        let mut any_active = false;
        for &op in ops {
            let Some(state) = self.ops.get(&op) else {
                if live_off {
                    continue;
                }
                return Err(NotYet::layer_absent(
                    format!("the Matinee playback that moves a bound interpolating {class}"),
                    "Kismet and Matinee playback in the world",
                    KISMET_RECORD,
                ));
            };
            if state.active || state.pending_at_load {
                any_active = true;
            } else {
                // Verify the op was not already set playing outside the runtime.
                let heap_playing = opt_scalar_bool(&vm.space, op, "bIsPlaying", false)
                    .map_err(|e| NotYet::not_read(format!("SeqAct_Interp.bIsPlaying: {e}"), KISMET_RECORD))?;
                if heap_playing {
                    if live_off {
                        continue;
                    }
                    return Err(NotYet::not_read(
                        format!(
                            "a SeqAct_Interp binding {class} that is already marked bIsPlaying outside MatineeRuntime"
                        ),
                        KISMET_RECORD,
                    ));
                }
            }
        }
        Ok(any_active)
    }

    /// Delivers an input impulse to `op` (`NATIVE_KISMET_MATINEE.md`, "Activated" / "UpdateOp").
    /// Refuses under `ParityMode::Reference` (rule R3). Preflight is write-free; any refusal after a lazy load or
    /// heap write is tagged with `after_partial_writes`.
    pub fn activate(&mut self, vm: &mut Vm, op: ObjRef, input: Input) -> Result<(), VmError> {
        if vm.parity != ParityMode::Off {
            return Err(NotYet::not_ported(
                "Matinee SeqAct_Interp playback under ParityMode::Reference (the C++ has no host)",
                KISMET_RECORD,
            )
            .into());
        }
        let live_off = self.live_play_diagnostics;
        if self.kismet_driven && !self.ops.contains_key(&op) {
            let mut runtime_op = OpRuntime::new(op, Start::StartupUnknown { touch: false }, 0);
            runtime_op.pending_at_load = false;
            self.ops.insert(op, runtime_op);
            self.op_order.push(op);
        }
        let Some(entry) = self.ops.get_mut(&op) else {
            return Err(NotYet::layer_absent(
                "activating a SeqAct_Interp op not registered in MatineeRuntime",
                "Kismet and Matinee playback in the world",
                KISMET_RECORD,
            )
            .into());
        };
        entry.pending_at_load = false;
        // Already active: queue impulse for `UpdateOp` (NATIVE_KISMET_MATINEE.md, "Activated": "Does nothing if the
        // op is already playing (the running UpdateOp handles later impulses)").
        if entry.active {
            entry.pending_inputs[input.index()] = true;
            return Ok(());
        }
        // Inactive: Stop and Pause impulses are ignored (line 58).
        if matches!(input, Input::Stop | Input::Pause) {
            return Ok(());
        }
        let mark = WriteMark::now(vm);
        let mut vis_sink = VisibilityOverrideSink {
            overrides: &mut self.last_visibility_overrides,
            dropped: &mut self.visibility_overrides_dropped,
            coalesced: &mut self.visibility_overrides_coalesced,
        };
        let result = activate_inactive(
            vm,
            entry,
            input,
            &mut self.last_presentation,
            &mut vis_sink,
            live_off.then_some(LiveSkipSink {
                strings: &mut self.skipped_diagnostics,
                reasons: &mut self.skip_reason_counts,
            }),
        );
        match result {
            Ok(activated) => {
                if activated {
                    self.activations += 1;
                }
                Ok(())
            }
            Err(e) => Err(mark.mark_all(vm, e)),
        }
    }

    /// Advances all active `SeqAct_Interp` ops by `dt` seconds (`UpdateOp` -> `StepInterp` -> `UpdateInterp` ->
    /// `Deactivated`). On tick 1, activates queued `Start::AtLoad` ops first. Refuses under `ParityMode::Reference`.
    pub fn tick(&mut self, vm: &mut Vm, dt: f32) -> Result<(), VmError> {
        if vm.parity != ParityMode::Off {
            return Err(NotYet::not_ported(
                "Matinee SeqAct_Interp tick under ParityMode::Reference (the C++ has no host)",
                KISMET_RECORD,
            )
            .into());
        }
        if !(dt.is_finite() && dt >= 0.0) {
            return Err(VmError::Script {
                function: "MatineeRuntime::tick".into(),
                message: format!("delta must be finite and not negative, got {dt}"),
            });
        }
        let mark = WriteMark::now(vm);
        let res = self.tick_inner(vm, dt);
        res.map_err(|e| mark.mark_all(vm, e))
    }

    fn tick_inner(&mut self, vm: &mut Vm, dt: f32) -> Result<(), VmError> {
        if !self.kismet_driven {
            self.last_presentation = MatineePresentationFrame::default();
        }
        if !self.initialized_load_ops {
            self.initialized_load_ops = true;
            if !self.kismet_driven {
                let order = self.op_order.clone();
                for op in order {
                    let Some(raw_idx) = self
                        .ops
                        .get(&op)
                        .and_then(|s| s.pending_at_load.then_some(s.load_input_idx))
                    else {
                        continue;
                    };
                    let input = match Input::from_index(raw_idx) {
                        Some(i) => i,
                        None if self.live_play_diagnostics => {
                            let mut sink = LiveSkipSink {
                                strings: &mut self.skipped_diagnostics,
                                reasons: &mut self.skip_reason_counts,
                            };
                            sink.record(
                                MatineeSkipReason::UnknownInputLinkIdx,
                                format!("SeqAct_Interp.UnknownInputLinkIdx({raw_idx})"),
                                1,
                            );
                            if let Some(entry) = self.ops.get_mut(&op) {
                                entry.pending_at_load = false;
                            }
                            continue;
                        }
                        None => {
                            return Err(NotYet::not_read(
                                format!("SeqAct_Interp level-load activation with unknown InputLinkIdx {raw_idx}"),
                                KISMET_RECORD,
                            )
                            .into());
                        }
                    };
                    self.activate(vm, op, input)?;
                }
            }
        }
        let live_off = self.live_play_diagnostics;
        let order = self.op_order.clone();
        for op in order {
            let Some(state) = self.ops.get_mut(&op) else {
                continue;
            };
            if !state.active {
                continue;
            }
            let mut vis_sink = VisibilityOverrideSink {
                overrides: &mut self.last_visibility_overrides,
                dropped: &mut self.visibility_overrides_dropped,
                coalesced: &mut self.visibility_overrides_coalesced,
            };
            update_op(
                vm,
                state,
                dt,
                &mut self.last_presentation,
                &mut vis_sink,
                live_off.then_some(LiveSkipSink {
                    strings: &mut self.skipped_diagnostics,
                    reasons: &mut self.skip_reason_counts,
                }),
            )?;
        }
        if let Some(cam) = &mut self.last_presentation.director_camera {
            cam.fade_alpha = self.last_presentation.fade_alpha;
            cam.color_scale = self.last_presentation.color_scale;
        }
        Ok(())
    }
}

/// Snapshot of an op's validated properties read during preflight.
struct OpSnapshot {
    position: f32,
    play_rate: f32,
    playing: bool,
    paused: bool,
    reverse: bool,
    looping: bool,
    rewind_on_play: bool,
    no_reset_on_rewind: bool,
    rewind_if_already_playing: bool,
    force_start_pos: bool,
    force_start_position: f32,
    skip_next_update: bool,
    last_frame_event_fired: bool,
    fire_complete_on_last_frame: bool,
    client_side_only: bool,
}

fn read_op_snapshot(
    space: &ObjectSpace,
    op: ObjRef,
    fallback_position: f32,
    mut skipped: Option<LiveSkipSink<'_>>,
) -> Result<Option<OpSnapshot>, VmError> {
    let bad = |e: String| NotYet::not_read(format!("SeqAct_Interp property validation failed: {e}"), KISMET_RECORD);
    if opt_scalar_bool(space, op, "bIsSkipped", false).map_err(&bad)? {
        if let Some(sink) = skipped.as_mut() {
            sink.record(MatineeSkipReason::OpMarkedSkipped, "SeqAct_Interp.bIsSkipped".to_string(), 1);
            return Ok(None);
        }
        return Err(NotYet::not_read("SeqAct_Interp with bIsSkipped set", KISMET_RECORD).into());
    }
    if opt_scalar_bool(space, op, "bInterpForPathBuilding", false).map_err(&bad)? {
        if let Some(sink) = skipped.as_mut() {
            sink.record(
                MatineeSkipReason::OpForPathBuilding,
                "SeqAct_Interp.bInterpForPathBuilding".to_string(),
                1,
            );
            return Ok(None);
        }
        return Err(NotYet::not_read("SeqAct_Interp with bInterpForPathBuilding set", KISMET_RECORD).into());
    }
    let position = match opt_scalar_float(space, op, "Position", fallback_position) {
        Ok(v) => v,
        Err(e) => {
            if let Some(sink) = skipped.as_mut() {
                sink.record(
                    MatineeSkipReason::NonFinitePlayRate,
                    format!("SeqAct_Interp.InvalidPosition:{e}"),
                    1,
                );
                return Ok(None);
            }
            return Err(bad(e).into());
        }
    };
    let play_rate = match opt_scalar_float(space, op, "PlayRate", 1.0) {
        Ok(v) => v,
        Err(e) => {
            if let Some(sink) = skipped.as_mut() {
                sink.record(
                    MatineeSkipReason::NonFinitePlayRate,
                    format!("SeqAct_Interp.NonFinitePlayRate:{e}"),
                    1,
                );
                return Ok(None);
            }
            return Err(bad(e).into());
        }
    };
    if !play_rate.is_finite() || play_rate < 0.0 {
        if let Some(sink) = skipped.as_mut() {
            let reason = if play_rate.is_finite() {
                MatineeSkipReason::NegativePlayRate
            } else {
                MatineeSkipReason::NonFinitePlayRate
            };
            sink.record(reason, "SeqAct_Interp.NegativePlayRate".to_string(), 1);
            return Ok(None);
        }
        return Err(NotYet::not_read("SeqAct_Interp with negative PlayRate", KISMET_RECORD).into());
    }
    let force_start_position = match opt_scalar_float(space, op, "ForceStartPosition", 0.0) {
        Ok(v) => v,
        Err(e) => {
            if let Some(sink) = skipped.as_mut() {
                sink.record(
                    MatineeSkipReason::NonFinitePlayRate,
                    format!("SeqAct_Interp.InvalidForceStartPosition:{e}"),
                    1,
                );
                return Ok(None);
            }
            return Err(bad(e).into());
        }
    };
    Ok(Some(OpSnapshot {
        position,
        play_rate,
        playing: opt_scalar_bool(space, op, "bIsPlaying", false).map_err(&bad)?,
        paused: opt_scalar_bool(space, op, "bPaused", false).map_err(&bad)?,
        reverse: opt_scalar_bool(space, op, "bReversePlayback", false).map_err(&bad)?,
        looping: opt_scalar_bool(space, op, "bLooping", false).map_err(&bad)?,
        rewind_on_play: opt_scalar_bool(space, op, "bRewindOnPlay", false).map_err(&bad)?,
        no_reset_on_rewind: opt_scalar_bool(space, op, "bNoResetOnRewind", false).map_err(&bad)?,
        rewind_if_already_playing: opt_scalar_bool(space, op, "bRewindIfAlreadyPlaying", false).map_err(&bad)?,
        force_start_pos: opt_scalar_bool(space, op, "bForceStartPos", false).map_err(&bad)?,
        force_start_position,
        skip_next_update: opt_scalar_bool(space, op, "bSkipNextUpdate", false).map_err(&bad)?,
        last_frame_event_fired: opt_scalar_bool(space, op, "bLastFrameEventFired", false).map_err(&bad)?,
        fire_complete_on_last_frame: opt_scalar_bool(space, op, "bFireCompleteEventWhenJumpToLastFrame", false)
            .map_err(&bad)?,
        client_side_only: opt_scalar_bool(space, op, "bClientSideOnly", false).map_err(&bad)?,
    }))
}

/// Loads and validates `InterpData`, all non-folder `InterpGroups`, their tracks, and bound group actors for `op`
/// (`NATIVE_KISMET_MATINEE.md`, "InitInterp"). Fails before any heap write to `op` or any actor.
fn build_group_instances(
    vm: &mut Vm,
    op: ObjRef,
    start_position: f32,
    mut skipped: Option<LiveSkipSink<'_>>,
) -> Result<(Option<ObjRef>, f32, Vec<GroupInst>, Vec<String>), VmError> {
    let links = match scalar_prop_opt(&vm.space, op, "VariableLinks")
        .map_err(|e| NotYet::not_read(format!("SeqAct_Interp.VariableLinks: {e}"), KISMET_RECORD))?
    {
        Some((Value::Array(arr), decl)) if matches!(decl.kind, PropKind::Array(_)) => arr.clone(),
        _ => return Ok((None, 0.0, Vec::new(), Vec::new())),
    };

    // Collect (LinkDesc, LinkedVariables) before any ensure_loaded calls.
    let mut link_entries: Vec<(String, Vec<ObjRef>)> = Vec::new();
    for link in links.iter() {
        let desc = field(&vm.space, link, "LinkDesc").and_then(|v| text_of(vm, v)).unwrap_or_default();
        let vars = match field(&vm.space, link, "LinkedVariables") {
            Some(Value::Array(vs)) => vs
                .iter()
                .filter_map(|v| match v {
                    Value::Object(Some(r)) => Some(*r),
                    _ => None,
                })
                .collect(),
            _ => Vec::new(),
        };
        link_entries.push((desc, vars));
    }

    // Resolve InterpData and map group descriptions -> bound actors (SeqVar_Object, SeqVar_ObjectList, SeqVar_Named).
    let mut interp_data: Option<ObjRef> = None;
    let mut group_actors: Vec<(String, ObjRef)> = Vec::new();
    for (desc, vars) in link_entries {
        for var in vars {
            vm.defs.ensure_loaded(&mut vm.space, var)?;
            let var_class_id = vm.space.heap.get(var)?.class;
            let class = ow_attr::eval::class_path(&vm.space, var);
            if class == INTERP_DATA_CLASS || class.ends_with(".InterpData") {
                if interp_data.is_none() {
                    interp_data = Some(var);
                }
                continue;
            }
            if is_class_or_child(&vm.space, var_class_id, &class, OBJECT_LIST_VARIABLE_CLASS)
                || is_class_or_child(&vm.space, var_class_id, &class, OBJECT_VOLUME_VARIABLE_CLASS)
            {
                if let Some((Value::Array(items), decl)) = scalar_prop_opt(&vm.space, var, "ObjList")
                    .map_err(|e| NotYet::not_read(format!("SeqVar_ObjectList.ObjList: {e}"), KISMET_RECORD))?
                    && matches!(decl.kind, PropKind::Array(_))
                {
                    for item in items.iter() {
                        if let Value::Object(Some(actor)) = item {
                            group_actors.push((desc.clone(), *actor));
                        }
                    }
                }
                if let Some((&Value::Object(Some(actor)), decl)) = scalar_prop_opt(&vm.space, var, "ObjValue")
                    .map_err(|e| NotYet::not_read(format!("SeqVar_ObjectList.ObjValue: {e}"), KISMET_RECORD))?
                    && matches!(decl.kind, PropKind::Object { .. })
                {
                    group_actors.push((desc.clone(), actor));
                }
            } else if is_class_or_child(&vm.space, var_class_id, &class, PLAYER_VARIABLE_CLASS) {
                for actor in resolve_player_variable_actors(&vm.space, vm, var) {
                    group_actors.push((desc.clone(), actor));
                }
            } else if is_class_or_child(&vm.space, var_class_id, &class, EXTERNAL_VARIABLE_CLASS) {
                let mut visited = DetSet::new();
                for actor in resolve_external_variable_actors(vm, var, &mut visited) {
                    group_actors.push((desc.clone(), actor));
                }
            } else if class == super::OBJECT_VARIABLE_CLASS {
                if let Some((&Value::Object(Some(actor)), decl)) = scalar_prop_opt(&vm.space, var, "ObjValue")
                    .map_err(|e| NotYet::not_read(format!("SeqVar_Object.ObjValue: {e}"), KISMET_RECORD))?
                    && matches!(decl.kind, PropKind::Object { .. })
                {
                    group_actors.push((desc.clone(), actor));
                }
            } else if is_class_or_child(&vm.space, var_class_id, &class, NAMED_VARIABLE_CLASS) {
                let find_name = match scalar_prop_opt(&vm.space, var, "FindVarName")
                    .map_err(|e| NotYet::not_read(format!("SeqVar_Named.FindVarName: {e}"), KISMET_RECORD))?
                {
                    Some((v, _)) => text_of(vm, v).filter(|s| !s.is_empty() && s != "None"),
                    None => None,
                };
                if let Some(target_name) = find_name {
                    for actor in resolve_named_variable_actors(&vm.space, op, &target_name) {
                        group_actors.push((desc.clone(), actor));
                    }
                }
            } else if !super::NO_ACTOR_VARIABLES.contains(&class.as_str()) {
                if let Some(sink) = skipped.as_mut() {
                    sink.record(
                        MatineeSkipReason::UnreadVariableClass,
                        format!("SeqAct_Interp.UnreadVar:{class}"),
                        1,
                    );
                } else {
                    return Err(NotYet::not_read(
                        format!("SeqAct_Interp linked variable of unread class {class}"),
                        KISMET_RECORD,
                    )
                    .into());
                }
            }
        }
    }

    let Some(data_ref) = interp_data else {
        return Ok((None, 0.0, Vec::new(), Vec::new()));
    };

    let length = match opt_scalar_float(&vm.space, data_ref, "InterpLength", 0.0) {
        Ok(v) if v.is_finite() && v >= 0.0 => v,
        Ok(_) => {
            if let Some(sink) = skipped.as_mut() {
                sink.record(
                    MatineeSkipReason::InvalidInterpLength,
                    "InterpData.NegativeInterpLength".to_string(),
                    1,
                );
                0.0
            } else {
                return Err(NotYet::not_read("InterpData with negative InterpLength", KISMET_RECORD).into());
            }
        }
        Err(e) => {
            if let Some(sink) = skipped.as_mut() {
                sink.record(
                    MatineeSkipReason::InvalidInterpLength,
                    format!("InterpData.InterpLength:{e}"),
                    1,
                );
                0.0
            } else {
                return Err(NotYet::not_read(format!("InterpData.InterpLength: {e}"), KISMET_RECORD).into());
            }
        }
    };

    let group_refs: Vec<ObjRef> = match scalar_prop_opt(&vm.space, data_ref, "InterpGroups")
        .map_err(|e| NotYet::not_read(format!("InterpData.InterpGroups: {e}"), KISMET_RECORD))?
    {
        Some((Value::Array(arr), decl)) if matches!(decl.kind, PropKind::Array(_)) => arr
            .iter()
            .filter_map(|v| match v {
                Value::Object(Some(r)) => Some(*r),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    };

    let mut groups = Vec::new();
    let mut presentation_tracks = Vec::new();
    for g in group_refs {
        vm.defs.ensure_loaded(&mut vm.space, g)?;
        let g_class_id = vm.space.heap.get(g)?.class;
        let g_class_path = ow_attr::eval::class_path(&vm.space, g);
        if opt_scalar_bool(&vm.space, g, "bIsFolder", false)
            .map_err(|e| NotYet::not_read(format!("InterpGroup.bIsFolder: {e}"), KISMET_RECORD))?
        {
            continue;
        }
        let group_name = match scalar_prop_opt(&vm.space, g, "GroupName")
            .map_err(|e| NotYet::not_read(format!("InterpGroup.GroupName: {e}"), KISMET_RECORD))?
        {
            Some((v, _)) => text_of(vm, v).unwrap_or_default(),
            None => String::new(),
        };
        let run_on_last_frame = opt_scalar_bool(&vm.space, g, "bRunTracksWhenSkippingToLastFrame", false)
            .map_err(|e| {
                NotYet::not_read(format!("InterpGroup.bRunTracksWhenSkippingToLastFrame: {e}"), KISMET_RECORD)
            })?;
        let group_anim_sets = read_group_anim_sets(&vm.space, g);

        let track_refs: Vec<ObjRef> = match scalar_prop_opt(&vm.space, g, "InterpTracks")
            .map_err(|e| NotYet::not_read(format!("InterpGroup.InterpTracks: {e}"), KISMET_RECORD))?
        {
            Some((Value::Array(arr), decl)) if matches!(decl.kind, PropKind::Array(_)) => arr
                .iter()
                .filter_map(|v| match v {
                    Value::Object(Some(r)) => Some(*r),
                    _ => None,
                })
                .collect(),
            _ => Vec::new(),
        };

        // Resolve director group, AI group, or normal (single/multi-actor) group bindings.
        let is_director_group = is_class_or_child(&vm.space, g_class_id, &g_class_path, DIRECTOR_GROUP_CLASS);
        let is_ai_group = is_class_or_child(&vm.space, g_class_id, &g_class_path, AI_GROUP_CLASS);
        let stage_mark_group = if is_ai_group {
            match scalar_prop_opt(&vm.space, g, "StageMarkGroup")
                .map_err(|e| NotYet::not_read(format!("InterpGroupAI.StageMarkGroup: {e}"), track::TICK1_RECORD))?
            {
                Some((v, _)) => text_of(vm, v).filter(|s| !s.is_empty() && s != "None"),
                None => None,
            }
        } else {
            None
        };

        let bound_actors: Vec<Option<ObjRef>> = if is_director_group {
            let attached_name = match scalar_prop_opt(&vm.space, g, "AttachedGroupName")
                .map_err(|e| NotYet::not_read(format!("InterpGroupDirector.AttachedGroupName: {e}"), track::TICK1_RECORD))?
            {
                Some((v, _)) => text_of(vm, v).filter(|s| !s.is_empty() && s != "None"),
                None => None,
            };
            let pcs = resolve_director_players(vm, attached_name.as_deref(), &group_actors)?;
            if !pcs.is_empty() {
                pcs.into_iter().map(Some).collect()
            } else {
                // Keep 0 bound groups when no PlayerController exists and there are no global director
                // timing/post-process tracks (preserves §5.7 AtLoad behavior), while still evaluating
                // Slomo / Fade / ColorScale / Event / AkEvent tracks in a director group without a PC.
                let mut has_global_director_track = false;
                for &t in &track_refs {
                    vm.defs.ensure_loaded(&mut vm.space, t)?;
                    let tc_id = vm.space.heap.get(t)?.class;
                    let tc_path = ow_attr::eval::class_path(&vm.space, t);
                    let leaf = tc_path.rsplit('.').next().unwrap_or_default();
                    if is_class_or_child(&vm.space, tc_id, &tc_path, DIRECTOR_TRACK_CLASS)
                        || is_class_or_child(&vm.space, tc_id, &tc_path, SLOMO_TRACK_CLASS)
                        || is_class_or_child(&vm.space, tc_id, &tc_path, FADE_TRACK_CLASS)
                        || is_class_or_child(&vm.space, tc_id, &tc_path, COLOR_SCALE_TRACK_CLASS)
                        || is_class_or_child(&vm.space, tc_id, &tc_path, EVENT_TRACK_CLASS)
                        || is_class_or_child(&vm.space, tc_id, &tc_path, AK_EVENT_TRACK_CLASS)
                        || leaf.eq_ignore_ascii_case("InterpTrackAkEvent")
                    {
                        has_global_director_track = true;
                        break;
                    }
                }
                if has_global_director_track { vec![None] } else { Vec::new() }
            }
        } else {
            let mut matched = collect_group_actors(&group_actors, &group_name);
            if matched.is_empty()
                && let Some(mark) = stage_mark_group.as_deref()
            {
                matched = collect_group_actors(&group_actors, mark);
            }
            if matched.is_empty() {
                vec![None]
            } else {
                matched.into_iter().map(Some).collect()
            }
        };

        for actor in bound_actors {
            let mut tracks = Vec::new();
            for &t in &track_refs {
                vm.defs.ensure_loaded(&mut vm.space, t)?;
                let gate = track::read_track_gate(&vm.space, t)?;
                if gate.skipped_by_group() {
                    continue;
                }
                let bound = instantiate_track(
                    vm,
                    t,
                    gate,
                    actor,
                    start_position,
                    &mut presentation_tracks,
                    skipped.as_mut().map(LiveSkipSink::reborrow),
                )?;
                tracks.push(bound);
            }
            groups.push(GroupInst {
                group_name: group_name.clone(),
                actor,
                run_on_last_frame,
                group_anim_sets: group_anim_sets.clone(),
                stage_mark_group: stage_mark_group.clone(),
                is_ai_group,
                tracks,
            });
        }
    }
    Ok((Some(data_ref), length, groups, presentation_tracks))
}

fn collect_group_actors(group_actors: &[(String, ObjRef)], target_name: &str) -> Vec<ObjRef> {
    let mut matched = Vec::new();
    for (desc, a) in group_actors {
        if desc.eq_ignore_ascii_case(target_name) && !matched.contains(a) {
            matched.push(*a);
        }
    }
    matched
}

fn object_path(space: &ObjectSpace, o: ObjRef) -> String {
    let mut parts = Vec::new();
    let mut cur = Some(o);
    let mut guard = 0usize;
    while let Some(r) = cur {
        if guard >= 32 {
            break;
        }
        guard += 1;
        let Ok(obj) = space.heap.get(r) else { break };
        parts.push(space.names.text(obj.name).into_owned());
        cur = obj.outer;
    }
    parts.reverse();
    parts.join(".")
}

fn actor_full_path_for_visibility(vm: &Vm, actor: ObjRef) -> String {
    let Ok(obj) = vm.space.heap.get(actor) else {
        return String::new();
    };
    match obj.origin {
        ow_object::heap::Origin::Export { package, index }
        | ow_object::heap::Origin::Resource { package, index } => {
            vm.defs
                .packages()
                .get(package)
                .path_of(index)
                .unwrap_or_else(|_| vm.space.names.text(obj.name).into_owned())
        }
        ow_object::heap::Origin::Runtime | _ => {
            let mut parts = Vec::new();
            let mut cur = Some(actor);
            let mut guard = 0usize;
            while let Some(r) = cur {
                if guard >= 32 {
                    break;
                }
                guard += 1;
                let Ok(o) = vm.space.heap.get(r) else {
                    break;
                };
                parts.push(vm.space.names.text(o.name).into_owned());
                cur = o.outer;
            }
            parts.reverse();
            parts.join(".")
        }
    }
}

fn actor_key_of(space: &ObjectSpace, actor: Option<ObjRef>, group_name: &str) -> String {
    match actor {
        Some(a) => {
            let path = object_path(space, a);
            if path.is_empty() { group_name.to_string() } else { path }
        }
        None => group_name.to_string(),
    }
}

fn read_group_anim_sets(space: &ObjectSpace, group: ObjRef) -> Vec<String> {
    let Ok(Some((Value::Array(items), decl))) = scalar_prop_opt(space, group, "GroupAnimSets") else {
        return Vec::new();
    };
    if !matches!(decl.kind, PropKind::Array(_)) {
        return Vec::new();
    }
    let mut out = Vec::new();
    for item in items.iter() {
        match item {
            Value::Object(Some(r)) => {
                let p = object_path(space, *r);
                if !p.is_empty() {
                    out.push(p);
                }
            }
            Value::Name(n) => {
                let text = space.names.text(*n);
                if text != "None" && !text.is_empty() {
                    out.push(text.into_owned());
                }
            }
            Value::Str(s) if !s.is_empty() => out.push(s.to_string()),
            _ => {}
        }
    }
    out
}

/// Resolves a `SeqVar_Named` (`FindVarName`) against resident `SequenceObjects` in `op`'s owning `Sequence` chain
/// without triggering lazy loads (UNVERIFIED in game).
pub(crate) fn resolve_named_variable_actors(space: &ObjectSpace, op: ObjRef, target_name: &str) -> Vec<ObjRef> {
    let mut out = Vec::new();
    let mut cur = space.heap.get(op).ok().and_then(|o| o.outer);
    let mut guard = 0usize;
    while let Some(seq) = cur {
        if guard >= 16 {
            break;
        }
        guard += 1;
        if let Ok(Some((Value::Array(items), decl))) = scalar_prop_opt(space, seq, "SequenceObjects")
            && matches!(decl.kind, PropKind::Array(_))
        {
            for item in items.iter() {
                let Value::Object(Some(cand)) = item else { continue };
                let Ok(obj) = space.heap.get(*cand) else { continue };
                if obj.destroyed {
                    continue;
                }
                let var_name = match scalar_prop_opt(space, *cand, "VarName") {
                    Ok(Some((Value::Name(n), _))) => Some(space.names.text(*n).into_owned()),
                    Ok(Some((Value::Str(s), _))) => Some(s.to_string()),
                    _ => None,
                };
                if !var_name.as_deref().is_some_and(|n| n.eq_ignore_ascii_case(target_name)) {
                    continue;
                }
                let cpath = ow_attr::eval::class_path(space, *cand);
                if is_class_or_child(space, obj.class, &cpath, OBJECT_LIST_VARIABLE_CLASS)
                    || is_class_or_child(space, obj.class, &cpath, OBJECT_VOLUME_VARIABLE_CLASS)
                {
                    if let Ok(Some((Value::Array(list), _))) = scalar_prop_opt(space, *cand, "ObjList") {
                        for elem in list.iter() {
                            if let Value::Object(Some(a)) = elem
                                && !out.contains(a)
                            {
                                out.push(*a);
                            }
                        }
                    }
                    if let Ok(Some((&Value::Object(Some(a)), _))) = scalar_prop_opt(space, *cand, "ObjValue")
                        && !out.contains(&a)
                    {
                        out.push(a);
                    }
                } else if is_class_or_child(space, obj.class, &cpath, super::OBJECT_VARIABLE_CLASS)
                    && let Ok(Some((&Value::Object(Some(a)), _))) = scalar_prop_opt(space, *cand, "ObjValue")
                    && !out.contains(&a)
                {
                    out.push(a);
                }
            }
        }
        cur = space.heap.get(seq).ok().and_then(|o| o.outer);
    }
    out
}

pub(crate) fn is_class_or_child(
    space: &ObjectSpace,
    class_id: ow_object::ids::ClassId,
    class_path: &str,
    target: &str,
) -> bool {
    class_path == target || space.classes.by_path(target).is_some_and(|c| space.classes.is_child_of(class_id, c))
}

/// Resolves a `SeqVar_Player` variable: binds any explicit `ObjValue` and live local player pawns/controllers from
/// `Actors::local_players()` (UNVERIFIED in game).
pub(crate) fn resolve_player_variable_actors(space: &ObjectSpace, vm: &Vm, var: ObjRef) -> Vec<ObjRef> {
    let mut out = Vec::new();
    if let Ok(Some((&Value::Object(Some(a)), _))) = scalar_prop_opt(space, var, "ObjValue") {
        out.push(a);
    }
    if let Ok(actors) = ow_world::actors::actors_of(vm)
        && let Ok(guard) = actors.try_borrow()
    {
        for &ctrl in guard.local_players() {
            if space.heap.get(ctrl).is_ok_and(|o| !o.destroyed) {
                if let Some(pawn) = super::read_scalar_object(space, ctrl, "Pawn")
                    && space.heap.get(pawn).is_ok_and(|o| !o.destroyed)
                    && !out.contains(&pawn)
                {
                    out.push(pawn);
                }
                if !out.contains(&ctrl) {
                    out.push(ctrl);
                }
            }
        }
    }
    out
}

/// Resolves a `SeqVar_External` subsequence portal by walking up to its outer `Sequence`'s `VariableLinks` matching
/// `VariableLabel` (or `VarName`), cycle-safe via `visited` (UNVERIFIED in game).
pub(crate) fn resolve_external_variable_actors(
    vm: &mut Vm,
    var: ObjRef,
    visited: &mut DetSet<ObjRef>,
) -> Vec<ObjRef> {
    if !visited.insert(var) {
        return Vec::new();
    }
    let label = match scalar_prop_opt(&vm.space, var, "VariableLabel") {
        Ok(Some((v, _))) => text_of(vm, v).filter(|s| !s.is_empty() && s != "None"),
        _ => None,
    }
    .or_else(|| match scalar_prop_opt(&vm.space, var, "VarName") {
        Ok(Some((v, _))) => text_of(vm, v).filter(|s| !s.is_empty() && s != "None"),
        _ => None,
    });
    let Some(label) = label else {
        return Vec::new();
    };
    let Some(seq) = vm.space.heap.get(var).ok().and_then(|o| o.outer) else {
        return Vec::new();
    };
    let linked: Vec<ObjRef> = match read(&vm.space, seq, "VariableLinks") {
        Some(Value::Array(links)) => {
            let mut found = Vec::new();
            for link in links.iter() {
                let desc = field(&vm.space, link, "LinkDesc").and_then(|v| text_of(vm, v));
                if !desc.as_deref().is_some_and(|d| d.eq_ignore_ascii_case(&label)) {
                    continue;
                }
                if let Some(Value::Array(vars)) = field(&vm.space, link, "LinkedVariables") {
                    for v in vars.iter() {
                        if let Value::Object(Some(r)) = v {
                            found.push(*r);
                        }
                    }
                }
            }
            found
        }
        _ => Vec::new(),
    };
    let mut out = Vec::new();
    for target in linked {
        if vm.defs.ensure_loaded(&mut vm.space, target).is_err() {
            continue;
        }
        let Ok(obj) = vm.space.heap.get(target) else {
            continue;
        };
        let cls_id = obj.class;
        let cpath = ow_attr::eval::class_path(&vm.space, target);
        if is_class_or_child(&vm.space, cls_id, &cpath, EXTERNAL_VARIABLE_CLASS) {
            for a in resolve_external_variable_actors(vm, target, visited) {
                if !out.contains(&a) {
                    out.push(a);
                }
            }
        } else if is_class_or_child(&vm.space, cls_id, &cpath, OBJECT_LIST_VARIABLE_CLASS)
            || is_class_or_child(&vm.space, cls_id, &cpath, OBJECT_VOLUME_VARIABLE_CLASS)
        {
            if let Ok(Some((Value::Array(items), _))) = scalar_prop_opt(&vm.space, target, "ObjList") {
                for item in items.iter() {
                    if let Value::Object(Some(a)) = item
                        && !out.contains(a)
                    {
                        out.push(*a);
                    }
                }
            }
            if let Ok(Some((&Value::Object(Some(a)), _))) = scalar_prop_opt(&vm.space, target, "ObjValue")
                && !out.contains(&a)
            {
                out.push(a);
            }
        } else if is_class_or_child(&vm.space, cls_id, &cpath, PLAYER_VARIABLE_CLASS) {
            for a in resolve_player_variable_actors(&vm.space, vm, target) {
                if !out.contains(&a) {
                    out.push(a);
                }
            }
        } else if is_class_or_child(&vm.space, cls_id, &cpath, NAMED_VARIABLE_CLASS) {
            if let Ok(Some((v, _))) = scalar_prop_opt(&vm.space, target, "FindVarName")
                && let Some(find_name) = text_of(vm, v).filter(|s| !s.is_empty() && s != "None")
            {
                for a in resolve_named_variable_actors(&vm.space, seq, &find_name) {
                    if !out.contains(&a) {
                        out.push(a);
                    }
                }
            }
        } else if let Ok(Some((&Value::Object(Some(a)), _))) = scalar_prop_opt(&vm.space, target, "ObjValue")
            && !out.contains(&a)
        {
            out.push(a);
        }
    }
    out
}

fn resolve_director_players(
    vm: &Vm,
    attached_group: Option<&str>,
    group_actors: &[(String, ObjRef)],
) -> Result<Vec<ObjRef>, VmError> {
    let is_pc = |o: ObjRef| -> bool {
        let Ok(obj) = vm.space.heap.get(o) else { return false };
        if obj.destroyed {
            return false;
        }
        let path = ow_attr::eval::class_path(&vm.space, o);
        is_class_or_child(&vm.space, obj.class, &path, "Engine.PlayerController")
    };
    if let Some(name) = attached_group {
        let mut out = Vec::new();
        for (desc, actor) in group_actors {
            if !desc.eq_ignore_ascii_case(name) {
                continue;
            }
            if is_pc(*actor) {
                if !out.contains(actor) {
                    out.push(*actor);
                }
            } else if let Some(ctrl) = super::read_scalar_object(&vm.space, *actor, "Controller")
                && is_pc(ctrl)
                && !out.contains(&ctrl)
            {
                out.push(ctrl);
            }
        }
        return Ok(out);
    }
    let Ok(actors_svc) = ow_world::actors::actors_of(vm) else {
        return Ok(Vec::new());
    };
    let local = actors_svc
        .try_borrow()
        .map_err(|_| VmError::ServiceBorrowed("Actors"))?
        .local_players()
        .to_vec();
    Ok(local.into_iter().filter(|&pc| is_pc(pc)).collect())
}

fn instantiate_track(
    vm: &mut Vm,
    t: ObjRef,
    gate: track::TrackGate,
    actor: Option<ObjRef>,
    start_position: f32,
    presentation_tracks: &mut Vec<String>,
    mut skipped: Option<LiveSkipSink<'_>>,
) -> Result<BoundTrack, VmError> {
    let t_class_id = vm.space.heap.get(t)?.class;
    let t_class_path = ow_attr::eval::class_path(&vm.space, t);
    let leaf = t_class_path.rsplit('.').next().unwrap_or_default();

    if is_class_or_child(&vm.space, t_class_id, &t_class_path, MOVE_TRACK_CLASS) {
        let mut is_look_at_group = false;
        let parsed = match skipped.as_mut() {
            Some(sink) => {
                let mut local_diag: DetMap<String, usize> = DetMap::new();
                let res = track::read_move_live_play(&vm.space, t, &mut local_diag);
                for (k, v) in local_diag {
                    if k == "InterpTrackMove.RotMode(IMR_LookAtGroup)" {
                        is_look_at_group = true;
                        continue;
                    }
                    let reason = if k == "InterpTrackMove.SubTracks" {
                        MatineeSkipReason::MoveSubTracks
                    } else if k == "InterpTrackMove.LookupTrack" {
                        MatineeSkipReason::MoveLookupTrack
                    } else if k.starts_with("InterpTrackMove.MoveFrame") {
                        MatineeSkipReason::MoveUnsupportedFrame
                    } else if k.starts_with("InterpTrackMove.RotMode") {
                        MatineeSkipReason::MoveUnsupportedRotMode
                    } else {
                        MatineeSkipReason::UnsupportedTrackClass
                    };
                    sink.record(reason, k, v);
                }
                match res {
                    Ok(p) => p,
                    Err(_) => {
                        sink.record(
                            MatineeSkipReason::UnsupportedTrackClass,
                            format!("InterpTrack.ReadError:{t_class_path}"),
                            1,
                        );
                        presentation_tracks.push(t_class_path.clone());
                        return Ok(BoundTrack { gate, inst: TrackInst::PresentationNoOp(t_class_path) });
                    }
                }
            }
            None => track::read_move(&vm.space, t)?,
        };
        let inst = match actor {
            Some(a) if !vm.space.heap.get(a)?.destroyed => {
                let (loc, rot) = match transform(&vm.space, a) {
                    Ok(pose) => pose,
                    Err(why) => {
                        if let Some(sink) = skipped.as_mut() {
                            sink.record(
                                MatineeSkipReason::MoveUnreadableTransform,
                                format!("InterpTrackMove.UnreadableActorTransform:{why}"),
                                1,
                            );
                            return Ok(BoundTrack { gate, inst: TrackInst::PresentationNoOp(t_class_path) });
                        }
                        return Err(NotYet::not_read(
                            format!("Matinee group actor transform unreadable: {why}"),
                            KISMET_RECORD,
                        )
                        .into());
                    }
                };
                if let Err(err) = plan_attached_updates(vm, a, loc, rot) {
                    if let Some(sink) = skipped.as_mut() {
                        sink.record(
                            MatineeSkipReason::MoveAttachedUpdateSkipped,
                            "InterpTrackMove.AttachedPreflightSkipped".to_string(),
                            1,
                        );
                    } else {
                        return Err(err);
                    }
                }
                let base = match read_base_transform(&vm.space, a) {
                    Ok(b) => b,
                    Err(err) => {
                        if let Some(sink) = skipped.as_mut() {
                            sink.record(
                                MatineeSkipReason::MoveUnreadableTransform,
                                "InterpTrackMove.BaseTransformSkipped".to_string(),
                                1,
                            );
                            None
                        } else {
                            return Err(err);
                        }
                    }
                };
                parsed.init_inst(start_position, loc, rot, base)?
            }
            _ => track::MoveTrackInst { track: parsed, initial: track::RigidTransform::IDENTITY },
        };
        if is_look_at_group {
            let look_at_group = scalar_prop_opt(&vm.space, t, "LookAtGroupName")
                .ok()
                .flatten()
                .and_then(|(v, _)| text_of(vm, v))
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("None"));
            return Ok(BoundTrack { gate, inst: TrackInst::MoveLookAt { inst, look_at_group } });
        }
        return Ok(BoundTrack { gate, inst: TrackInst::Move(inst) });
    }
    if is_class_or_child(&vm.space, t_class_id, &t_class_path, EVENT_TRACK_CLASS) {
        let parsed = track::read_event(&vm.space, t)?;
        return Ok(BoundTrack { gate, inst: TrackInst::Event(track::EventTrackInst::new(parsed, start_position)) });
    }
    if is_class_or_child(&vm.space, t_class_id, &t_class_path, VISIBILITY_TRACK_CLASS) {
        let parsed = track::read_visibility(&vm.space, t)?;
        return Ok(BoundTrack { gate, inst: TrackInst::Visibility(track::VisibilityTrackInst::new(parsed)) });
    }
    if is_class_or_child(&vm.space, t_class_id, &t_class_path, TOGGLE_TRACK_CLASS) {
        let parsed = track::read_toggle(&vm.space, t)?;
        return Ok(BoundTrack { gate, inst: TrackInst::Toggle(track::ToggleTrackInst::new(parsed, start_position)) });
    }
    if is_class_or_child(&vm.space, t_class_id, &t_class_path, FLOAT_PROP_TRACK_CLASS) {
        let parsed = track::read_float_prop(&vm.space, t)?;
        let target = resolve_reflective_prop(&vm.space, actor, &parsed.property_name, ReflectiveKind::Float);
        let reset = target.and_then(|(o, p)| match vm.space.read(o, PropAddr::scalar(p)).ok()? {
            Value::Float(f) if f.is_finite() => Some(*f),
            _ => None,
        });
        return Ok(BoundTrack { gate, inst: TrackInst::FloatProp(FloatPropInst { track: parsed, target, reset }) });
    }
    if is_class_or_child(&vm.space, t_class_id, &t_class_path, VECTOR_PROP_TRACK_CLASS) {
        let parsed = track::read_vector_prop(&vm.space, t)?;
        let target = resolve_reflective_prop(&vm.space, actor, &parsed.property_name, ReflectiveKind::Vector);
        let reset = target.and_then(|(o, p)| {
            let v = vm.space.read(o, PropAddr::scalar(p)).ok()?;
            super::vector_of(&vm.space, v)
        });
        return Ok(BoundTrack { gate, inst: TrackInst::VectorProp(VectorPropInst { track: parsed, target, reset }) });
    }
    if is_class_or_child(&vm.space, t_class_id, &t_class_path, COLOR_PROP_TRACK_CLASS) {
        let parsed = track::read_color_prop(&vm.space, t)?;
        let target = resolve_reflective_prop(&vm.space, actor, &parsed.property_name, ReflectiveKind::Color);
        let reset = target.and_then(|(o, p)| {
            let v = vm.space.read(o, PropAddr::scalar(p)).ok()?;
            read_color_rgba(&vm.space, v)
        });
        return Ok(BoundTrack { gate, inst: TrackInst::ColorProp(ColorPropInst { track: parsed, target, reset }) });
    }
    if is_class_or_child(&vm.space, t_class_id, &t_class_path, DIRECTOR_TRACK_CLASS) {
        let parsed = track::read_director(&vm.space, t)?;
        return Ok(BoundTrack { gate, inst: TrackInst::Director(track::DirectorTrackInst::new(parsed)) });
    }
    if is_class_or_child(&vm.space, t_class_id, &t_class_path, SLOMO_TRACK_CLASS) {
        let parsed = track::read_slomo(&vm.space, t)?;
        return Ok(BoundTrack { gate, inst: TrackInst::Slomo(parsed) });
    }
    if is_class_or_child(&vm.space, t_class_id, &t_class_path, FADE_TRACK_CLASS) {
        let parsed = track::read_fade(&vm.space, t)?;
        return Ok(BoundTrack { gate, inst: TrackInst::Fade(parsed) });
    }
    if is_class_or_child(&vm.space, t_class_id, &t_class_path, COLOR_SCALE_TRACK_CLASS) {
        let parsed = track::read_color_scale(&vm.space, t)?;
        return Ok(BoundTrack { gate, inst: TrackInst::ColorScale(parsed) });
    }
    if is_class_or_child(&vm.space, t_class_id, &t_class_path, FLOAT_MAT_PARAM_TRACK_CLASS) {
        let parsed = track::read_float_material_param(&vm.space, t)?;
        presentation_tracks.push(t_class_path);
        return Ok(BoundTrack { gate, inst: TrackInst::FloatMaterialParam(parsed) });
    }
    if is_class_or_child(&vm.space, t_class_id, &t_class_path, AK_EVENT_TRACK_CLASS)
        || leaf.eq_ignore_ascii_case("InterpTrackAkEvent")
    {
        let parsed = track::read_ak_event(&vm.space, t)?;
        presentation_tracks.push(t_class_path);
        return Ok(BoundTrack { gate, inst: TrackInst::AkEvent(track::AkEventTrackInst::new(parsed, start_position)) });
    }
    if is_class_or_child(&vm.space, t_class_id, &t_class_path, VECTOR_MAT_PARAM_TRACK_CLASS) {
        presentation_tracks.push(t_class_path.clone());
        return Ok(BoundTrack { gate, inst: TrackInst::PresentationNoOp(t_class_path) });
    }
    // Mixed animation presentation track (§5.6): refuse bEnableRootMotion as LayerAbsent in strict mode;
    // in live-play ParityMode::Off, log structured diagnostic and continue emitting AnimControlCommand outputs.
    if is_class_or_child(&vm.space, t_class_id, &t_class_path, ANIM_CONTROL_TRACK_CLASS) {
        let parsed = track::read_anim_control(&vm.space, t)?;
        if parsed.enable_root_motion && actor.is_some() {
            if let Some(sink) = skipped.as_mut() {
                sink.record(
                    MatineeSkipReason::AnimRootMotion,
                    "InterpTrackAnimControl.bEnableRootMotion".to_string(),
                    1,
                );
            } else {
                return Err(NotYet::layer_absent(
                    "InterpTrackAnimControl with bEnableRootMotion set",
                    "skeletal animation root-motion layer",
                    track::TICK1_RECORD,
                )
                .into());
            }
        }
        presentation_tracks.push(t_class_path);
        return Ok(BoundTrack { gate, inst: TrackInst::AnimControl(parsed) });
    }

    if let Some(sink) = skipped.as_mut() {
        sink.record(
            MatineeSkipReason::UnsupportedTrackClass,
            format!("InterpTrack.Unsupported:{t_class_path}"),
            1,
        );
        presentation_tracks.push(t_class_path.clone());
        return Ok(BoundTrack { gate, inst: TrackInst::PresentationNoOp(t_class_path) });
    }

    Err(NotYet::not_read(format!("Matinee playback of unread track class {t_class_path}"), KISMET_RECORD).into())
}

#[derive(Clone, Copy)]
enum ReflectiveKind {
    Float,
    Vector,
    Color,
}

fn prop_matches_kind(space: &ObjectSpace, o: ObjRef, prop: PropId, kind: ReflectiveKind) -> bool {
    let Some(decl) = space.classes.decl(prop) else { return false };
    if decl.array_dim != 1 {
        return false;
    }
    let Ok(val) = space.read(o, PropAddr::scalar(prop)) else { return false };
    match kind {
        ReflectiveKind::Float => matches!(decl.kind, PropKind::Float) && matches!(val, Value::Float(f) if f.is_finite()),
        ReflectiveKind::Vector => matches!(decl.kind, PropKind::Struct(_)) && super::vector_of(space, val).is_some(),
        ReflectiveKind::Color => matches!(decl.kind, PropKind::Struct(_)) && read_color_rgba(space, val).is_some(),
    }
}

fn resolve_reflective_prop(
    space: &ObjectSpace,
    actor: Option<ObjRef>,
    name: &str,
    kind: ReflectiveKind,
) -> Option<(ObjRef, PropId)> {
    let actor = actor?;
    if name.is_empty() || space.heap.get(actor).is_err_and(|_| true) || space.heap.get(actor).ok()?.destroyed {
        return None;
    }
    let class = space.heap.get(actor).ok()?.class;
    if let Some(p) = space.prop(class, name)
        && prop_matches_kind(space, actor, p, kind)
    {
        return Some((actor, p));
    }
    // Search owned components (`Components`, then `AllComponents`) in array order (§5.3).
    for arr_name in ["Components", "AllComponents"] {
        let Some(Value::Array(items)) = read(space, actor, arr_name) else { continue };
        for item in items.iter() {
            let Value::Object(Some(comp)) = item else { continue };
            let Ok(obj) = space.heap.get(*comp) else { continue };
            if obj.destroyed {
                continue;
            }
            if let Some(p) = space.prop(obj.class, name)
                && prop_matches_kind(space, *comp, p, kind)
            {
                return Some((*comp, p));
            }
        }
    }
    None
}

fn read_color_rgba(space: &ObjectSpace, v: &Value) -> Option<[u8; 4]> {
    let mut out = [0u8; 4];
    for (slot, ch) in out.iter_mut().zip(["R", "G", "B", "A"]) {
        match super::field_with_decl(space, v, ch) {
            Some((Value::Byte(b), d)) if matches!(d.kind, PropKind::Byte { .. }) => *slot = *b,
            _ => return None,
        }
    }
    Some(out)
}

fn write_color_rgba(space: &mut ObjectSpace, target: ObjRef, prop: PropId, rgba: [u8; 4]) -> Result<(), VmError> {
    let old = space.read(target, PropAddr::scalar(prop))?.clone();
    let s = old.as_struct().ok_or_else(|| VmError::Script {
        function: "MatineeRuntime::write_color_rgba".into(),
        message: "Color property is not a struct".into(),
    })?;
    let layout = space.classes.struct_layout(s.ty).ok_or_else(|| VmError::Script {
        function: "MatineeRuntime::write_color_rgba".into(),
        message: "Color property has no struct layout".into(),
    })?;
    let mut fields = s.fields.clone();
    for (ch, val) in ["R", "G", "B", "A"].iter().zip(rgba) {
        let id = space.names.find(ch).ok_or_else(|| VmError::Script {
            function: "MatineeRuntime::write_color_rgba".into(),
            message: format!("Color missing {ch}"),
        })?;
        let (entry, _) = layout.field(id).ok_or_else(|| VmError::Script {
            function: "MatineeRuntime::write_color_rgba".into(),
            message: format!("Color layout missing {ch}"),
        })?;
        let idx = usize::try_from(entry).map_err(|_| VmError::Script {
            function: "MatineeRuntime::write_color_rgba".into(),
            message: format!("Color field index {entry} out of range for {ch}"),
        })?;
        let slot = fields.get_mut(idx).ok_or_else(|| VmError::Script {
            function: "MatineeRuntime::write_color_rgba".into(),
            message: format!("Color struct missing slot {idx} for {ch}"),
        })?;
        *slot = Value::Byte(val);
    }
    let ty = s.ty;
    space.write(target, PropAddr::scalar(prop), Value::Struct(Rc::new(StructValue { ty, fields })))?;
    Ok(())
}

fn write_vector_prop_by_id(space: &mut ObjectSpace, target: ObjRef, prop: PropId, v: [f32; 3]) -> Result<(), VmError> {
    let old = space.read(target, PropAddr::scalar(prop))?.clone();
    let s = old.as_struct().ok_or_else(|| VmError::Script {
        function: "MatineeRuntime::write_vector_prop".into(),
        message: "Vector property is not a struct".into(),
    })?;
    let layout = space.classes.struct_layout(s.ty).ok_or_else(|| VmError::Script {
        function: "MatineeRuntime::write_vector_prop".into(),
        message: "Vector property has no struct layout".into(),
    })?;
    let mut fields = s.fields.clone();
    for (axis, val) in ["X", "Y", "Z"].iter().zip(v) {
        let id = space.names.find(axis).ok_or_else(|| VmError::Script {
            function: "MatineeRuntime::write_vector_prop".into(),
            message: format!("Vector missing {axis}"),
        })?;
        let (entry, _) = layout.field(id).ok_or_else(|| VmError::Script {
            function: "MatineeRuntime::write_vector_prop".into(),
            message: format!("Vector layout missing {axis}"),
        })?;
        let idx = usize::try_from(entry).map_err(|_| VmError::Script {
            function: "MatineeRuntime::write_vector_prop".into(),
            message: format!("Vector field index {entry} out of range for {axis}"),
        })?;
        let slot = fields.get_mut(idx).ok_or_else(|| VmError::Script {
            function: "MatineeRuntime::write_vector_prop".into(),
            message: format!("Vector struct missing slot {idx} for {axis}"),
        })?;
        *slot = Value::Float(val);
    }
    let ty = s.ty;
    space.write(target, PropAddr::scalar(prop), Value::Struct(Rc::new(StructValue { ty, fields })))?;
    Ok(())
}

/// Bounded sink for `InterpTrackVisibility` actor visibility overrides (`UNVERIFIED` host guard).
///
/// Coalesces overlapping overrides for the same actor onto their latest state (preserving tail causal order
/// relative to other actors) and counts both coalesced overrides and oldest-entry evictions when the
/// [`MAX_MATINEE_VISIBILITY_OVERRIDES`] cap is reached.
struct VisibilityOverrideSink<'a> {
    overrides: &'a mut Vec<(String, bool)>,
    dropped: &'a mut u64,
    coalesced: &'a mut u64,
}

impl VisibilityOverrideSink<'_> {
    fn push(&mut self, actor_path: String, visible: bool) {
        if actor_path.is_empty() {
            return;
        }
        if let Some(pos) = self.overrides.iter().position(|(p, _)| p == &actor_path) {
            self.overrides.remove(pos);
            *self.coalesced = self.coalesced.saturating_add(1);
        } else if self.overrides.len() >= MAX_MATINEE_VISIBILITY_OVERRIDES {
            self.overrides.remove(0);
            *self.dropped = self.dropped.saturating_add(1);
        }
        self.overrides.push((actor_path, visible));
    }
}

fn activate_inactive(
    vm: &mut Vm,
    state: &mut OpRuntime,
    input: Input,
    presentation: &mut MatineePresentationFrame,
    visibility_overrides: &mut VisibilityOverrideSink<'_>,
    mut skipped: Option<LiveSkipSink<'_>>,
) -> Result<bool, VmError> {
    let Some(snap) = read_op_snapshot(&vm.space, state.op, state.position, skipped.as_mut().map(LiveSkipSink::reborrow))? else {
        return Ok(false);
    };
    // Rewind Position to 0 BEFORE building group instances when Play arrives with bRewindOnPlay
    // (NATIVE_KISMET_MATINEE.md, lines 59-60).
    let start_pos = if input == Input::Play && snap.rewind_on_play && (!snap.playing || snap.rewind_if_already_playing) {
        0.0
    } else {
        snap.position
    };
    let (interp_data, interp_length, groups, presentation_tracks) =
        build_group_instances(vm, state.op, start_pos, skipped.as_mut().map(LiveSkipSink::reborrow))?;

    // Commit validated snapshot & group instances.
    state.position = start_pos;
    state.play_rate = snap.play_rate;
    state.playing = snap.playing;
    state.paused = snap.paused;
    state.reverse = snap.reverse;
    state.looping = snap.looping;
    state.rewind_on_play = snap.rewind_on_play;
    state.no_reset_on_rewind = snap.no_reset_on_rewind;
    state.rewind_if_already_playing = snap.rewind_if_already_playing;
    state.force_start_pos = snap.force_start_pos;
    state.force_start_position = snap.force_start_position;
    state.skip_next_update = snap.skip_next_update;
    state.last_frame_event_fired = snap.last_frame_event_fired;
    state.fire_complete_on_last_frame = snap.fire_complete_on_last_frame;
    state.client_side_only = snap.client_side_only;
    state.interp_data = interp_data;
    state.interp_length = interp_length;
    state.groups = groups;
    state.presentation_tracks = presentation_tracks;
    state.pending_inputs = [false; 6];
    state.active = true;

    // Record LatentActors (deduplicated, in group order).
    state.latent_actors.clear();
    for g in &state.groups {
        if let Some(a) = g.actor
            && !state.latent_actors.contains(&a)
        {
            state.latent_actors.push(a);
        }
    }

    match input {
        Input::Play => {
            run_play_action(vm, state, presentation, visibility_overrides, skipped.as_mut().map(LiveSkipSink::reborrow))?;
        }
        Input::Reverse => {
            state.playing = true;
            state.reverse = true;
            state.paused = false;
        }
        Input::ChangeDir => {
            state.playing = true;
            state.paused = false;
            state.reverse = !state.reverse;
        }
        Input::LastFrame => {
            state.last_frame_event_fired = true;
            state.skip_next_update = true;
            update_interp(
                vm,
                state,
                state.interp_length,
                true,
                true,
                presentation,
                visibility_overrides,
                skipped.as_mut().map(LiveSkipSink::reborrow),
            )?;
            state.playing = false;
            state.paused = false;
        }
        Input::Stop | Input::Pause => {}
    }

    sync_op_to_heap(vm, state)?;
    Ok(true)
}

/// The "Play" action (`NATIVE_KISMET_MATINEE.md`, lines 92-95).
fn run_play_action(
    vm: &mut Vm,
    state: &mut OpRuntime,
    presentation: &mut MatineePresentationFrame,
    visibility_overrides: &mut VisibilityOverrideSink<'_>,
    mut skipped: Option<LiveSkipSink<'_>>,
) -> Result<(), VmError> {
    if state.force_start_pos && !state.playing {
        update_interp(
            vm,
            state,
            state.force_start_position,
            true,
            false,
            presentation,
            visibility_overrides,
            skipped.as_mut().map(LiveSkipSink::reborrow),
        )?;
    } else if state.rewind_on_play && (!state.playing || state.rewind_if_already_playing) {
        if state.no_reset_on_rewind {
            for g in &mut state.groups {
                let Some(actor) = g.actor else { continue };
                if vm.space.heap.get(actor)?.destroyed {
                    continue;
                }
                let (loc, rot) = transform(&vm.space, actor).map_err(|why| {
                    NotYet::not_read(format!("Matinee rebaseline actor transform unreadable: {why}"), KISMET_RECORD)
                })?;
                let base = read_base_transform(&vm.space, actor)?;
                for t in &mut g.tracks {
                    match &mut t.inst {
                        TrackInst::Move(m) | TrackInst::MoveLookAt { inst: m, .. } => {
                            m.rebaseline(loc, rot, base)?;
                        }
                        _ => {}
                    }
                }
            }
        }
        update_interp(
            vm,
            state,
            0.0,
            true,
            false,
            presentation,
            visibility_overrides,
            skipped.as_mut().map(LiveSkipSink::reborrow),
        )?;
    }
    state.playing = true;
    state.paused = false;
    state.reverse = false;
    Ok(())
}

/// `SeqAct_Interp::UpdateOp` (`NATIVE_KISMET_MATINEE.md`, lines 77-97).
fn update_op(
    vm: &mut Vm,
    state: &mut OpRuntime,
    dt: f32,
    presentation: &mut MatineePresentationFrame,
    visibility_overrides: &mut VisibilityOverrideSink<'_>,
    mut skipped: Option<LiveSkipSink<'_>>,
) -> Result<(), VmError> {
    if state.skip_next_update {
        state.skip_next_update = false;
        sync_op_to_heap(vm, state)?;
        return Ok(());
    }
    let inputs = state.pending_inputs;
    if state.playing && inputs[Input::Pause.index()] {
        state.paused = !state.paused;
    } else if inputs[Input::Play.index()] {
        run_play_action(vm, state, presentation, visibility_overrides, skipped.as_mut().map(LiveSkipSink::reborrow))?;
    } else if inputs[Input::Reverse.index()] {
        state.playing = true;
        state.reverse = true;
        state.paused = false;
    } else if inputs[Input::Stop.index()] {
        state.playing = false;
        state.paused = false;
    } else if inputs[Input::ChangeDir.index()] {
        state.playing = true;
        state.paused = false;
        state.reverse = !state.reverse;
    } else if !state.playing {
        deactivated(vm, state)?;
        return Ok(());
    }
    // Clear inputs 0 to 4 (not input 5; NATIVE_KISMET_MATINEE.md, line 87).
    for slot in &mut state.pending_inputs[0..5] {
        *slot = false;
    }
    step_interp(vm, state, dt, presentation, visibility_overrides, skipped.as_mut().map(LiveSkipSink::reborrow))?;
    sync_op_to_heap(vm, state)?;
    Ok(())
}

/// Evaluates the active `InterpTrackSlomo` time-dilation scale at `state.position` (defaults to `1.0`, clamped to
/// `[0.01, 10.0]`; UNVERIFIED in game).
fn active_slomo_scale(state: &OpRuntime) -> f32 {
    let mut scale = 1.0f32;
    for g in &state.groups {
        for bound in &g.tracks {
            if !bound.gate.is_active(state.show_gore, state.reverse) {
                continue;
            }
            if let TrackInst::Slomo(slomo) = &bound.inst {
                scale = slomo.eval_scale(state.position);
            }
        }
    }
    scale
}

/// `SeqAct_Interp::StepInterp` (`NATIVE_KISMET_MATINEE.md`, lines 99-110).
///
/// Includes `UNVERIFIED` host edge-case guards for zero-length tracks (`InterpLength <= 0.0`), non-finite
/// `dt` / `play_rate` / overflowed step deltas, and precision-safe `f64` reverse/forward looping wrap so
/// frame hitches never panic, emit `NaN`, or double-fire boundary keys.
fn step_interp(
    vm: &mut Vm,
    state: &mut OpRuntime,
    dt: f32,
    presentation: &mut MatineePresentationFrame,
    visibility_overrides: &mut VisibilityOverrideSink<'_>,
    mut skipped: Option<LiveSkipSink<'_>>,
) -> Result<(), VmError> {
    if !state.playing || state.paused || state.interp_data.is_none() {
        return Ok(());
    }
    if !(dt.is_finite() && dt >= 0.0) {
        return Err(VmError::Script {
            function: "SeqAct_Interp::StepInterp".into(),
            message: format!("DeltaTime must be finite and non-negative, got {dt}"),
        });
    }
    if !(state.play_rate.is_finite() && state.play_rate >= 0.0) {
        if let Some(sink) = skipped.as_mut() {
            sink.record(
                MatineeSkipReason::NonFinitePlayRate,
                "SeqAct_Interp.StepInterp.InvalidPlayRate".to_string(),
                1,
            );
            state.playing = false;
            state.paused = false;
            return Ok(());
        }
        return Err(VmError::Script {
            function: "SeqAct_Interp::StepInterp".into(),
            message: format!("PlayRate must be finite and non-negative, got {}", state.play_rate),
        });
    }
    let length = if state.interp_length.is_finite() && state.interp_length > 0.0 {
        state.interp_length
    } else {
        0.0
    };
    let safe_pos = if state.position.is_finite() {
        state.position.clamp(0.0, length)
    } else {
        0.0
    };
    state.position = safe_pos;

    let slomo_scale = active_slomo_scale(state);
    let delta_f64 = f64::from(state.play_rate) * f64::from(dt) * f64::from(slomo_scale);
    if !(delta_f64.is_finite() && delta_f64 >= 0.0 && delta_f64 <= f64::from(f32::MAX)) {
        if let Some(sink) = skipped.as_mut() {
            sink.record(
                MatineeSkipReason::NonFiniteStepDelta,
                "SeqAct_Interp.StepInterp.NonFiniteDelta".to_string(),
                1,
            );
            return Ok(());
        }
        return Err(VmError::Script {
            function: "SeqAct_Interp::StepInterp".into(),
            message: "PlayRate * DeltaTime is not finite".into(),
        });
    }

    // Zero-length track guard (`UNVERIFIED`): evaluate once at `0.0` without spurious wrap/jump double-fires
    // or `rem_euclid(0.0)` NaNs, and complete cleanly when non-looping.
    if length <= 0.0 {
        update_interp(
            vm,
            state,
            0.0,
            false,
            false,
            presentation,
            visibility_overrides,
            skipped.as_mut().map(LiveSkipSink::reborrow),
        )?;
        if !state.looping {
            state.playing = false;
            state.paused = false;
        }
        return Ok(());
    }

    let length_f64 = f64::from(length);
    if !state.reverse {
        let new_pos_f64 = f64::from(safe_pos) + delta_f64;
        if new_pos_f64 <= length_f64 {
            let new_pos = (new_pos_f64 as f32).clamp(0.0, length);
            update_interp(
                vm,
                state,
                new_pos,
                false,
                false,
                presentation,
                visibility_overrides,
                skipped.as_mut().map(LiveSkipSink::reborrow),
            )?;
        } else if !state.looping {
            update_interp(
                vm,
                state,
                length,
                false,
                false,
                presentation,
                visibility_overrides,
                skipped.as_mut().map(LiveSkipSink::reborrow),
            )?;
            state.playing = false;
            state.paused = false;
        } else {
            update_interp(
                vm,
                state,
                length,
                false,
                false,
                presentation,
                visibility_overrides,
                skipped.as_mut().map(LiveSkipSink::reborrow),
            )?;
            update_interp(
                vm,
                state,
                0.0,
                true,
                false,
                presentation,
                visibility_overrides,
                skipped.as_mut().map(LiveSkipSink::reborrow),
            )?;
            let rem_f64 = new_pos_f64.rem_euclid(length_f64);
            let wrapped = if rem_f64.is_finite() {
                let w = (rem_f64 as f32).clamp(0.0, length);
                if w >= length { 0.0 } else { w }
            } else {
                0.0
            };
            if wrapped > 0.0 {
                update_interp(
                    vm,
                    state,
                    wrapped,
                    false,
                    false,
                    presentation,
                    visibility_overrides,
                    skipped.as_mut().map(LiveSkipSink::reborrow),
                )?;
            }
        }
    } else {
        let new_pos_f64 = f64::from(safe_pos) - delta_f64;
        if new_pos_f64 >= 0.0 {
            let new_pos = (new_pos_f64 as f32).clamp(0.0, length);
            update_interp(
                vm,
                state,
                new_pos,
                false,
                false,
                presentation,
                visibility_overrides,
                skipped.as_mut().map(LiveSkipSink::reborrow),
            )?;
        } else if !state.looping {
            update_interp(
                vm,
                state,
                0.0,
                false,
                false,
                presentation,
                visibility_overrides,
                skipped.as_mut().map(LiveSkipSink::reborrow),
            )?;
            state.playing = false;
            state.paused = false;
        } else {
            update_interp(
                vm,
                state,
                0.0,
                false,
                false,
                presentation,
                visibility_overrides,
                skipped.as_mut().map(LiveSkipSink::reborrow),
            )?;
            update_interp(
                vm,
                state,
                length,
                true,
                false,
                presentation,
                visibility_overrides,
                skipped.as_mut().map(LiveSkipSink::reborrow),
            )?;
            let rem_f64 = new_pos_f64.rem_euclid(length_f64);
            let wrapped = if rem_f64.is_finite() {
                (rem_f64 as f32).clamp(0.0, length)
            } else {
                length
            };
            if wrapped < length {
                update_interp(
                    vm,
                    state,
                    wrapped,
                    false,
                    false,
                    presentation,
                    visibility_overrides,
                    skipped.as_mut().map(LiveSkipSink::reborrow),
                )?;
            }
        }
    }
    Ok(())
}

/// `SeqAct_Interp::UpdateInterp` (`NATIVE_KISMET_MATINEE.md`, lines 111-116).
#[allow(clippy::too_many_arguments)]
fn update_interp(
    vm: &mut Vm,
    state: &mut OpRuntime,
    new_pos: f32,
    jump: bool,
    last_frame_only: bool,
    presentation: &mut MatineePresentationFrame,
    visibility_overrides: &mut VisibilityOverrideSink<'_>,
    mut skipped: Option<LiveSkipSink<'_>>,
) -> Result<(), VmError> {
    let length = if state.interp_length.is_finite() && state.interp_length > 0.0 {
        state.interp_length
    } else {
        0.0
    };
    let clamped = if new_pos.is_finite() {
        new_pos.clamp(0.0, length)
    } else {
        0.0
    };

    // Drop group instances whose actor has been destroyed (NATIVE_KISMET_MATINEE.md, line 113).
    state.groups.retain(|g| match g.actor {
        Some(a) => vm.space.heap.get(a).is_ok_and(|o| !o.destroyed),
        None => true,
    });

    // Order groups so a group whose actor has `Base` equal to another group's actor updates after it (line 112).
    let order = group_update_order(&vm.space, &state.groups);

    // Collect enabled output link descriptions on `state.op` for InterpTrackEvent firing.
    let enabled_outputs = enabled_output_descs(vm, state.op);
    // Snapshot group names -> actors for InterpTrackDirector cut resolution (§5.7) and IMR_LookAtGroup targets.
    let group_actors_snapshot: Vec<(String, Option<ObjRef>)> =
        state.groups.iter().map(|g| (g.group_name.clone(), g.actor)).collect();
    // Active director cut resolved during this update; its ViewTarget pose and FOVAngle are
    // sampled AFTER all camera groups finish evaluating Move / LookAt / FloatProp tracks at `clamped`.
    let mut active_director_cut: Option<(ObjRef, String, f32)> = None;
    // Deferred `IMR_LookAtGroup` orientation overrides resolved after all groups finish moving.
    let mut pending_look_ats: Vec<(ObjRef, [f32; 3], Rotator, Option<String>)> = Vec::new();

    for idx in order {
        let g = &mut state.groups[idx];
        if last_frame_only && !g.run_on_last_frame {
            continue;
        }
        let actor = g.actor;
        let group_name = g.group_name.clone();
        let group_anim_sets = g.group_anim_sets.clone();
        for bound in &mut g.tracks {
            if !bound.gate.is_active(state.show_gore, state.reverse) {
                restore_track_state(&mut vm.space, &bound.inst)?;
                continue;
            }
            match &mut bound.inst {
                TrackInst::Move(move_inst) => {
                    let Some(actor) = actor else { continue };
                    let (_, current_rot) = transform(&vm.space, actor).map_err(|why| {
                        NotYet::not_read(format!("Matinee actor transform unreadable: {why}"), KISMET_RECORD)
                    })?;
                    let base = match read_base_transform(&vm.space, actor) {
                        Ok(b) => b,
                        Err(err) => {
                            if let Some(sink) = skipped.as_mut() {
                                sink.record(
                                    MatineeSkipReason::MoveUnreadableTransform,
                                    "InterpTrackMove.BaseTransformSkipped".to_string(),
                                    1,
                                );
                                None
                            } else {
                                return Err(err);
                            }
                        }
                    };
                    let (new_loc, new_rot) = move_inst.eval_pose(clamped, current_rot, base)?;
                    let effective_rot = if move_inst.track.rot_mode == track::RotMode::Ignore {
                        current_rot
                    } else {
                        new_rot
                    };
                    let attached_updates = match plan_attached_updates(vm, actor, new_loc, effective_rot) {
                        Ok(u) => u,
                        Err(err) => {
                            if let Some(sink) = skipped.as_mut() {
                                sink.record(
                                    MatineeSkipReason::MoveAttachedUpdateSkipped,
                                    "InterpTrackMove.AttachedUpdateSkipped".to_string(),
                                    1,
                                );
                                Vec::new()
                            } else {
                                return Err(err);
                            }
                        }
                    };
                    write_actor_pose(&mut vm.space, actor, new_loc, new_rot, move_inst.track.rot_mode)?;
                    apply_attached_updates(&mut vm.space, &attached_updates)?;
                }
                TrackInst::MoveLookAt { inst: move_inst, look_at_group } => {
                    let Some(actor) = actor else { continue };
                    let (_, current_rot) = transform(&vm.space, actor).map_err(|why| {
                        NotYet::not_read(format!("Matinee actor transform unreadable: {why}"), KISMET_RECORD)
                    })?;
                    let base = match read_base_transform(&vm.space, actor) {
                        Ok(b) => b,
                        Err(err) => {
                            if let Some(sink) = skipped.as_mut() {
                                sink.record(
                                    MatineeSkipReason::MoveUnreadableTransform,
                                    "InterpTrackMove.BaseTransformSkipped".to_string(),
                                    1,
                                );
                                None
                            } else {
                                return Err(err);
                            }
                        }
                    };
                    // Move actor to evaluated position first (preserving current_rot until all groups move).
                    let (new_loc, _) = move_inst.eval_pose(clamped, current_rot, base)?;
                    write_actor_pose(&mut vm.space, actor, new_loc, current_rot, track::RotMode::Ignore)?;
                    pending_look_ats.push((actor, new_loc, current_rot, look_at_group.clone()));
                }
                TrackInst::Event(event_inst) => {
                    let fired = event_inst.eval_step(clamped, length, state.reverse, state.playing, jump);
                    for name in fired {
                        if enabled_outputs.iter().any(|desc| desc.eq_ignore_ascii_case(&name)) {
                            state.fired_outputs.push(name);
                        }
                    }
                }
                TrackInst::Visibility(vis_inst) => {
                    let Some(actor) = actor else { continue };
                    if vm.space.heap.get(actor)?.destroyed {
                        continue;
                    }
                    let actions =
                        vis_inst.eval_step(clamped, length, state.reverse, state.playing, jump, state.show_gore);
                    for (action, cond, backwards) in actions {
                        let cur_hidden = opt_scalar_bool(&vm.space, actor, "bHidden", false)
                            .map_err(|e| NotYet::not_read(format!("Actor.bHidden: {e}"), track::TICK1_RECORD))?;
                        let new_hidden = match action {
                            track::VisibilityAction::Hide => !backwards,
                            track::VisibilityAction::Show => backwards,
                            track::VisibilityAction::Toggle => !cur_hidden,
                        };
                        write_opt_scalar(&mut vm.space, actor, "bHidden", Value::Bool(new_hidden), PropKind::Bool)?;
                        if !state.client_side_only && cond == track::VisibilityCondition::Always {
                            write_opt_scalar(&mut vm.space, actor, "bNetDirty", Value::Bool(true), PropKind::Bool)?;
                        }
                        let actor_path = actor_full_path_for_visibility(vm, actor);
                        visibility_overrides.push(actor_path, !new_hidden);
                    }
                }
                TrackInst::Toggle(tog_inst) => {
                    let Some(actor) = actor else { continue };
                    if vm.space.heap.get(actor)?.destroyed {
                        continue;
                    }
                    let Some((action, backwards)) =
                        tog_inst.eval_step(clamped, length, state.reverse, state.playing, jump)
                    else {
                        continue;
                    };
                    let a_cls = vm.space.heap.get(actor)?.class;
                    let a_path = ow_attr::eval::class_path(&vm.space, actor);
                    if is_class_or_child(&vm.space, a_cls, &a_path, "Engine.Emitter") {
                        // Particle system activation is presentation; record bCurrentlyActive & bNetDirty if declared.
                        if let Some(new_active) = match action {
                            track::ToggleAction::Off => Some(backwards),
                            track::ToggleAction::On => Some(!backwards),
                            track::ToggleAction::Toggle => {
                                let cur = opt_scalar_bool(&vm.space, actor, "bCurrentlyActive", false).unwrap_or(false);
                                Some(!cur)
                            }
                            track::ToggleAction::Trigger => None,
                        } {
                            write_opt_scalar(
                                &mut vm.space,
                                actor,
                                "bCurrentlyActive",
                                Value::Bool(new_active),
                                PropKind::Bool,
                            )?;
                            write_opt_scalar(&mut vm.space, actor, "bNetDirty", Value::Bool(true), PropKind::Bool)?;
                        }
                    } else if is_class_or_child(&vm.space, a_cls, &a_path, "Engine.LensFlareSource")
                        || is_class_or_child(&vm.space, a_cls, &a_path, "Engine.Light")
                    {
                        // Pure rendering presentation no-op (§5.2).
                    } else {
                        // Generic actor gameplay-state dispatch: invoke OnInterpToggle(bool bActive) if declared (§5.2).
                        let mut active = matches!(action, track::ToggleAction::On | track::ToggleAction::Trigger);
                        if backwards {
                            active = !active;
                        }
                        invoke_on_interp_toggle(vm, actor, active)?;
                    }
                }
                TrackInst::FloatProp(fp_inst) => {
                    if let Some((target, prop)) = fp_inst.target
                        && !vm.space.heap.get(target)?.destroyed
                    {
                        let cur = match vm.space.read(target, PropAddr::scalar(prop))? {
                            Value::Float(f) if f.is_finite() => *f,
                            _ => 0.0,
                        };
                        let next = fp_inst.track.curve.eval_or(clamped, cur);
                        if next.is_finite() {
                            vm.space.write(target, PropAddr::scalar(prop), Value::Float(next))?;
                        }
                    }
                }
                TrackInst::VectorProp(vp_inst) => {
                    if let Some((target, prop)) = vp_inst.target
                        && !vm.space.heap.get(target)?.destroyed
                    {
                        let cur = super::vector_of(&vm.space, vm.space.read(target, PropAddr::scalar(prop))?)
                            .unwrap_or([0.0; 3]);
                        let next = vp_inst.track.curve.eval_or(clamped, cur);
                        if next.iter().all(|v| v.is_finite()) {
                            write_vector_prop_by_id(&mut vm.space, target, prop, next)?;
                        }
                    }
                }
                TrackInst::ColorProp(cp_inst) => {
                    if let Some((target, prop)) = cp_inst.target
                        && !vm.space.heap.get(target)?.destroyed
                    {
                        let cur_rgba = read_color_rgba(&vm.space, vm.space.read(target, PropAddr::scalar(prop))?)
                            .unwrap_or([0, 0, 0, 255]);
                        let default_lin = [
                            track::srgb_byte_to_linear(cur_rgba[0]),
                            track::srgb_byte_to_linear(cur_rgba[1]),
                            track::srgb_byte_to_linear(cur_rgba[2]),
                        ];
                        let next_lin = cp_inst.track.curve.eval_or(clamped, default_lin);
                        let rgba = [
                            track::linear_to_srgb_byte(next_lin[0]),
                            track::linear_to_srgb_byte(next_lin[1]),
                            track::linear_to_srgb_byte(next_lin[2]),
                            255u8,
                        ];
                        write_color_rgba(&mut vm.space, target, prop, rgba)?;
                    }
                }
                TrackInst::Director(dir_inst) => {
                    let (cut_group, transition_time) = dir_inst.track.cut_at_time(clamped, &group_name);
                    let cut_target = group_actors_snapshot
                        .iter()
                        .find(|(name, _)| name.eq_ignore_ascii_case(&cut_group))
                        .and_then(|(_, a)| *a)
                        .filter(|&a| vm.space.heap.get(a).is_ok_and(|o| !o.destroyed));
                    let Some(pc) = actor else {
                        if let Some(target) = cut_target {
                            active_director_cut = Some((target, cut_group, transition_time));
                        }
                        continue;
                    };
                    if vm.space.heap.get(pc)?.destroyed {
                        continue;
                    }
                    let is_authority = match scalar_prop_opt(&vm.space, pc, "Role") {
                        Ok(Some((&Value::Byte(r), _))) => r == ow_world::actors::ROLE_AUTHORITY,
                        _ => true,
                    };
                    if !(is_authority || state.client_side_only || dir_inst.track.simulate_camera_cuts_on_clients) {
                        continue;
                    }
                    if let Some(target) = cut_target
                        && target != pc
                    {
                        if dir_inst.old_view_target.is_none() {
                            let saved = super::read_scalar_object(&vm.space, pc, "ViewTarget").unwrap_or(pc);
                            dir_inst.old_view_target = Some(saved);
                            ow_world::actors::send_event(
                                vm,
                                pc,
                                "NotifyDirectorControl",
                                vec![Value::Bool(true), Value::Object(Some(state.op))],
                            )?;
                        }
                        apply_view_target(vm, pc, target, transition_time)?;
                        active_director_cut = Some((target, cut_group, transition_time));
                    } else if let Some(old_vt) = dir_inst.old_view_target.take() {
                        if vm.space.heap.get(old_vt).is_ok_and(|o| !o.destroyed) {
                            apply_view_target(vm, pc, old_vt, 0.0)?;
                        }
                        ow_world::actors::send_event(
                            vm,
                            pc,
                            "NotifyDirectorControl",
                            vec![Value::Bool(false), Value::Object(Some(state.op))],
                        )?;
                    }
                }
                TrackInst::Slomo(slomo) => {
                    presentation.slomo_scale = Some(slomo.eval_scale(clamped));
                }
                TrackInst::Fade(fade) => {
                    let alpha = fade.eval_alpha(clamped);
                    if !fade.curve.keys.is_empty() || presentation.fade_alpha.is_none() {
                        presentation.fade_alpha = Some(alpha);
                    }
                }
                TrackInst::ColorScale(cs) => {
                    let scale = cs.eval_scale(clamped);
                    if !cs.curve.keys.is_empty() || presentation.color_scale.is_none() {
                        presentation.color_scale = Some(scale);
                    }
                }
                TrackInst::AnimControl(anim) => {
                    if let Some((seq_name, time_sec, play_rate, looping)) = anim.eval_at(clamped) {
                        let actor_key = actor_key_of(&vm.space, actor, &group_name);
                        presentation.anim_controls.push(AnimControlCommand {
                            actor_key,
                            group_anim_sets: group_anim_sets.clone(),
                            seq_name: seq_name.to_string(),
                            time_sec,
                            play_rate,
                            looping,
                        });
                    }
                }
                TrackInst::AkEvent(ak_inst) => {
                    let fired = ak_inst.eval_step(clamped, length, state.reverse, state.playing, jump);
                    for (time_sec, event_name) in fired {
                        presentation.ak_events.push(AkEventCommand { time_sec, event_name });
                    }
                }
                TrackInst::FloatMaterialParam(fmp) => {
                    if !fmp.param_name.is_empty() && !fmp.curve.keys.is_empty() {
                        let value = fmp.curve.eval_or(clamped, 0.0);
                        if value.is_finite() {
                            let actor_key = actor_key_of(&vm.space, actor, &group_name);
                            presentation.material_scalars.push(MaterialScalarCommand {
                                actor_key,
                                param_name: fmp.param_name.clone(),
                                value,
                            });
                        }
                    }
                }
                TrackInst::PresentationNoOp(_) => {}
            }
        }
    }
    // Resolve deferred `IMR_LookAtGroup` camera/actor look-at overrides after all groups have moved to
    // their new locations at `clamped` (and before `DirectorCameraState` samples `view_target`; UNVERIFIED).
    for (actor, actor_loc, current_rot, look_at_group) in pending_look_ats {
        if !vm.space.heap.get(actor).is_ok_and(|o| !o.destroyed) {
            continue;
        }
        let target_actor = look_at_group.as_deref().and_then(|target_name| {
            group_actors_snapshot
                .iter()
                .find(|(name, _)| name.eq_ignore_ascii_case(target_name))
                .and_then(|(_, a)| *a)
                .filter(|&a| vm.space.heap.get(a).is_ok_and(|o| !o.destroyed))
        });
        let Some(target_actor) = target_actor else {
            if let Some(sink) = skipped.as_mut() {
                let label = look_at_group.as_deref().unwrap_or("<unset>");
                sink.record(
                    MatineeSkipReason::LookAtGroupMissingTarget,
                    format!("InterpTrackMove.LookAtGroupMissingTarget({label})"),
                    1,
                );
            }
            let attached_updates = match plan_attached_updates(vm, actor, actor_loc, current_rot) {
                Ok(u) => u,
                Err(err) => {
                    if let Some(sink) = skipped.as_mut() {
                        sink.record(
                            MatineeSkipReason::MoveAttachedUpdateSkipped,
                            "InterpTrackMove.AttachedUpdateSkipped".to_string(),
                            1,
                        );
                        Vec::new()
                    } else {
                        return Err(err);
                    }
                }
            };
            apply_attached_updates(&mut vm.space, &attached_updates)?;
            continue;
        };
        let target_loc = match transform(&vm.space, target_actor) {
            Ok((loc, _)) => loc,
            Err(_) => {
                if let Some(sink) = skipped.as_mut() {
                    let label = look_at_group.as_deref().unwrap_or("<unset>");
                    sink.record(
                        MatineeSkipReason::LookAtGroupMissingTarget,
                        format!("InterpTrackMove.LookAtGroupUnreadableTarget({label})"),
                        1,
                    );
                }
                continue;
            }
        };
        let effective_rot = match eval_look_at_rotator(actor_loc, target_loc) {
            Some(look_rot) => {
                write_actor_pose(&mut vm.space, actor, actor_loc, look_rot, track::RotMode::Keyframed)?;
                look_rot
            }
            None => {
                if let Some(sink) = skipped.as_mut() {
                    sink.record(
                        MatineeSkipReason::LookAtGroupDegenerateDelta,
                        "InterpTrackMove.LookAtGroupDegenerateDelta".to_string(),
                        1,
                    );
                }
                current_rot
            }
        };
        let attached_updates = match plan_attached_updates(vm, actor, actor_loc, effective_rot) {
            Ok(u) => u,
            Err(err) => {
                if let Some(sink) = skipped.as_mut() {
                    sink.record(
                        MatineeSkipReason::MoveAttachedUpdateSkipped,
                        "InterpTrackMove.AttachedUpdateSkipped".to_string(),
                        1,
                    );
                    Vec::new()
                } else {
                    return Err(err);
                }
            }
        };
        apply_attached_updates(&mut vm.space, &attached_updates)?;
    }
    if let Some((view_target, camera_group, transition_time)) = active_director_cut
        && vm.space.heap.get(view_target).is_ok_and(|o| !o.destroyed)
        && let Ok((location, rotation)) = transform(&vm.space, view_target)
        && location.iter().all(|c| c.is_finite())
    {
        let fov_angle_deg = read_camera_fov_angle(&vm.space, view_target);
        presentation.director_camera = Some(DirectorCameraState {
            view_target,
            camera_group,
            transition_time: if transition_time.is_finite() && transition_time >= 0.0 {
                transition_time
            } else {
                0.0
            },
            location,
            rotation,
            fov_angle_deg,
            fade_alpha: presentation.fade_alpha,
            color_scale: presentation.color_scale,
        });
    }
    state.position = clamped;
    Ok(())
}

fn read_camera_fov_angle(space: &ObjectSpace, actor: ObjRef) -> Option<f32> {
    let (target, prop) = resolve_reflective_prop(space, Some(actor), "FOVAngle", ReflectiveKind::Float)?;
    match space.read(target, PropAddr::scalar(prop)).ok()? {
        // Clamp positive finite camera FOV to [1.0, 179.0] deg so degenerate values never blow up projection (UNVERIFIED).
        Value::Float(f) if f.is_finite() && *f > 0.0 => Some(f.clamp(1.0, 179.0)),
        _ => None,
    }
}

fn restore_track_state(space: &mut ObjectSpace, inst: &TrackInst) -> Result<(), VmError> {
    match inst {
        TrackInst::FloatProp(fp) => {
            if let (Some((target, prop)), Some(val)) = (fp.target, fp.reset)
                && space.heap.get(target).is_ok_and(|o| !o.destroyed)
            {
                space.write(target, PropAddr::scalar(prop), Value::Float(val))?;
            }
        }
        TrackInst::VectorProp(vp) => {
            if let (Some((target, prop)), Some(val)) = (vp.target, vp.reset)
                && space.heap.get(target).is_ok_and(|o| !o.destroyed)
            {
                write_vector_prop_by_id(space, target, prop, val)?;
            }
        }
        TrackInst::ColorProp(cp) => {
            if let (Some((target, prop)), Some(val)) = (cp.target, cp.reset)
                && space.heap.get(target).is_ok_and(|o| !o.destroyed)
            {
                write_color_rgba(space, target, prop, val)?;
            }
        }
        _ => {}
    }
    Ok(())
}

fn invoke_on_interp_toggle(vm: &mut Vm, actor: ObjRef, active: bool) -> Result<(), VmError> {
    let (class, state) = {
        let obj = vm.space.heap.get(actor)?;
        (obj.class, obj.state)
    };
    let Some(f) = vm.find_method(class, "OnInterpToggle", state)? else {
        return Ok(());
    };
    let params = vm.function(f).map(|d| d.params.clone()).unwrap_or_default();
    if params.len() == 1 && params[0].array_dim == 1 && matches!(params[0].kind, PropKind::Bool) {
        vm.call(f, Some(actor), vec![Value::Bool(active)])?;
    }
    Ok(())
}

fn apply_view_target(vm: &mut Vm, pc: ObjRef, target: ObjRef, _transition_time: f32) -> Result<(), VmError> {
    let called = ow_world::actors::send_event(vm, pc, "SetViewTarget", vec![Value::Object(Some(target))])?;
    if !called {
        let class = vm.space.heap.get(pc)?.class;
        if let Some(prop) = vm.space.prop(class, "ViewTarget")
            && let Some(decl) = vm.space.classes.decl(prop)
            && decl.array_dim == 1
            && matches!(decl.kind, PropKind::Object { .. })
        {
            vm.space.write(pc, PropAddr::scalar(prop), Value::Object(Some(target)))?;
        }
    }
    Ok(())
}

/// `SeqAct_Interp::Deactivated` (`NATIVE_KISMET_MATINEE.md`, lines 117-126; `InterpTrackInstDirector.TermTrackInst` §5.7).
fn deactivated(vm: &mut Vm, state: &mut OpRuntime) -> Result<(), VmError> {
    for g in &mut state.groups {
        let Some(pc) = g.actor else { continue };
        if vm.space.heap.get(pc).is_err_and(|_| true) || vm.space.heap.get(pc)?.destroyed {
            continue;
        }
        for bound in &mut g.tracks {
            if let TrackInst::Director(dir_inst) = &mut bound.inst
                && let Some(old_vt) = dir_inst.old_view_target.take()
            {
                if vm.space.heap.get(old_vt).is_ok_and(|o| !o.destroyed) {
                    apply_view_target(vm, pc, old_vt, 0.0)?;
                }
                ow_world::actors::send_event(
                    vm,
                    pc,
                    "NotifyDirectorControl",
                    vec![Value::Bool(false), Value::Object(Some(state.op))],
                )?;
            }
        }
    }
    if state.interp_data.is_some() {
        let zero_or_tiny = !state.interp_length.is_finite() || state.interp_length <= DEACTIVATE_EPSILON;
        if zero_or_tiny {
            // Zero-length or sub-epsilon Matinee guard (`UNVERIFIED`): forward playback fires `Completed`
            // rather than falling through to `Reversed` just because `position == 0.0 < DEACTIVATE_EPSILON`.
            if !state.reverse {
                let suppressed = state.last_frame_event_fired && !state.fire_complete_on_last_frame;
                if !suppressed && !is_output_disabled(&vm.space, state.op, 0) {
                    state.fired_outputs.push("Completed".to_string());
                }
            } else if !is_output_disabled(&vm.space, state.op, 1) {
                state.fired_outputs.push("Reversed".to_string());
            }
        } else if state.position >= DEACTIVATE_EPSILON {
            if state.position > state.interp_length - DEACTIVATE_EPSILON {
                let suppressed = state.last_frame_event_fired && !state.fire_complete_on_last_frame;
                if !suppressed && !is_output_disabled(&vm.space, state.op, 0) {
                    state.fired_outputs.push("Completed".to_string());
                }
            }
        } else if !is_output_disabled(&vm.space, state.op, 1) {
            state.fired_outputs.push("Reversed".to_string());
        }
    }
    state.last_frame_event_fired = false;
    state.skip_next_update = false;
    state.latent_actors.clear();
    state.active = false;
    sync_op_to_heap(vm, state)?;
    Ok(())
}

/// Topological order over `groups` so any group whose actor is based on another group's actor runs after its base,
/// preserving array order for unrelated groups (`NATIVE_KISMET_MATINEE.md`, line 112).
fn group_update_order(space: &ObjectSpace, groups: &[GroupInst]) -> Vec<usize> {
    let n = groups.len();
    let actor_to_idx: DetMap<ObjRef, usize> = groups
        .iter()
        .enumerate()
        .filter_map(|(i, g)| g.actor.map(|a| (a, i)))
        .collect();
    let mut base_idx: Vec<Option<usize>> = vec![None; n];
    for (i, g) in groups.iter().enumerate() {
        if let Some(a) = g.actor
            && let Ok(Some((Value::Object(Some(base)), _))) = scalar_prop_opt(space, a, "Base")
            && let Some(&b_idx) = actor_to_idx.get(base)
            && b_idx != i
        {
            base_idx[i] = Some(b_idx);
        }
    }
    let mut placed = vec![false; n];
    let mut order = Vec::with_capacity(n);
    while order.len() < n {
        let mut progressed = false;
        for i in 0..n {
            if !placed[i] && base_idx[i].is_none_or(|b| placed[b]) {
                placed[i] = true;
                order.push(i);
                progressed = true;
            }
        }
        if !progressed {
            // Cycle fallback: append remaining in array order.
            for (i, done) in placed.iter().enumerate() {
                if !*done {
                    order.push(i);
                }
            }
            break;
        }
    }
    order
}

/// Refuses when `actor` declares an `Attached` array containing any live non-null actor (`NATIVE_KISMET_MATINEE.md`,
/// "Not read yet": "attached-actor update details"). Preserved verbatim for `ParityMode::Reference`.
fn check_no_attached_actors(space: &ObjectSpace, actor: ObjRef) -> Result<(), VmError> {
    let Some((val, decl)) = scalar_prop_opt(space, actor, "Attached")
        .map_err(|e| NotYet::not_read(format!("Actor.Attached: {e}"), KISMET_RECORD))?
    else {
        return Ok(());
    };
    if !matches!(decl.kind, PropKind::Array(_)) {
        return Ok(());
    }
    if let Value::Array(items) = val {
        let has_live = items.iter().any(|v| match v {
            Value::Object(Some(r)) => space.heap.get(*r).is_ok_and(|o| !o.destroyed),
            _ => false,
        });
        if has_live {
            return Err(NotYet::not_read(
                "refreshing actors attached to a Matinee-moved actor (Actor.Attached)",
                KISMET_RECORD,
            )
            .into());
        }
    }
    Ok(())
}

/// One preflighted rigid-transform pose update for an actor attached to a Matinee-moved base (`ParityMode::Off`,
/// UNVERIFIED in game).
struct AttachedPoseUpdate {
    actor: ObjRef,
    loc_prop: PropId,
    loc_val: Value,
    rot_prop: PropId,
    rot_val: Value,
}

fn is_resident_attached(vm: &Vm, o: ObjRef) -> bool {
    let Ok(obj) = vm.space.heap.get(o) else {
        return false;
    };
    if obj.destroyed {
        return false;
    }
    if vm.defs.is_unloaded(&vm.space, o) || vm.defs.is_failed(&vm.space, o) {
        return false;
    }
    let short = !matches!(obj.origin, ow_object::heap::Origin::Runtime)
        && vm
            .space
            .classes
            .get_layout(obj.class)
            .is_none_or(|l| !l.is_defined() || obj.slots.len() < l.slot_count() as usize);
    !short
}

fn build_vector_prop_write(
    space: &ObjectSpace,
    actor: ObjRef,
    name: &str,
    v: [f32; 3],
) -> Result<(PropId, Value), VmError> {
    let class = space.heap.get(actor)?.class;
    let prop = space.prop(class, name).ok_or_else(|| VmError::Script {
        function: "MatineeRuntime::write_actor_pose".into(),
        message: format!("actor declares no {name}"),
    })?;
    let old = space.read(actor, PropAddr::scalar(prop))?.clone();
    let s = old.as_struct().ok_or_else(|| VmError::Script {
        function: "MatineeRuntime::write_actor_pose".into(),
        message: format!("{name} is not a struct"),
    })?;
    let layout = space.classes.struct_layout(s.ty).ok_or_else(|| VmError::Script {
        function: "MatineeRuntime::write_actor_pose".into(),
        message: format!("{name} has no struct layout"),
    })?;
    let mut fields = s.fields.clone();
    for (axis, val) in ["X", "Y", "Z"].iter().zip(v) {
        let name_id = space.names.find(axis).ok_or_else(|| VmError::Script {
            function: "MatineeRuntime::write_actor_pose".into(),
            message: format!("Vector missing {axis}"),
        })?;
        let (entry, _) = layout.field(name_id).ok_or_else(|| VmError::Script {
            function: "MatineeRuntime::write_actor_pose".into(),
            message: format!("Vector layout missing {axis}"),
        })?;
        let idx = usize::try_from(entry).map_err(|_| VmError::Script {
            function: "MatineeRuntime::write_actor_pose".into(),
            message: format!("Vector field index {entry} out of range for {axis}"),
        })?;
        let slot = fields.get_mut(idx).ok_or_else(|| VmError::Script {
            function: "MatineeRuntime::write_actor_pose".into(),
            message: format!("Vector struct missing slot {idx} for {axis}"),
        })?;
        *slot = Value::Float(val);
    }
    let ty = s.ty;
    Ok((prop, Value::Struct(Rc::new(StructValue { ty, fields }))))
}

fn build_rotator_prop_write(
    space: &ObjectSpace,
    actor: ObjRef,
    name: &str,
    r: Rotator,
) -> Result<(PropId, Value), VmError> {
    let class = space.heap.get(actor)?.class;
    let prop = space.prop(class, name).ok_or_else(|| VmError::Script {
        function: "MatineeRuntime::write_actor_pose".into(),
        message: format!("actor declares no {name}"),
    })?;
    let old = space.read(actor, PropAddr::scalar(prop))?.clone();
    let s = old.as_struct().ok_or_else(|| VmError::Script {
        function: "MatineeRuntime::write_actor_pose".into(),
        message: format!("{name} is not a struct"),
    })?;
    let layout = space.classes.struct_layout(s.ty).ok_or_else(|| VmError::Script {
        function: "MatineeRuntime::write_actor_pose".into(),
        message: format!("{name} has no struct layout"),
    })?;
    let mut fields = s.fields.clone();
    for (axis, val) in ["Pitch", "Yaw", "Roll"].iter().zip([r.pitch, r.yaw, r.roll]) {
        let name_id = space.names.find(axis).ok_or_else(|| VmError::Script {
            function: "MatineeRuntime::write_actor_pose".into(),
            message: format!("Rotator missing {axis}"),
        })?;
        let (entry, _) = layout.field(name_id).ok_or_else(|| VmError::Script {
            function: "MatineeRuntime::write_actor_pose".into(),
            message: format!("Rotator layout missing {axis}"),
        })?;
        let idx = usize::try_from(entry).map_err(|_| VmError::Script {
            function: "MatineeRuntime::write_actor_pose".into(),
            message: format!("Rotator field index {entry} out of range for {axis}"),
        })?;
        let slot = fields.get_mut(idx).ok_or_else(|| VmError::Script {
            function: "MatineeRuntime::write_actor_pose".into(),
            message: format!("Rotator struct missing slot {idx} for {axis}"),
        })?;
        *slot = Value::Int(val);
    }
    let ty = s.ty;
    Ok((prop, Value::Struct(Rc::new(StructValue { ty, fields }))))
}

/// Write-free, load-free preflight and planning for propagating a Matinee-moved actor's pose to its `Actor.Attached`
/// hierarchy (`ParityMode::Off` only; **UNVERIFIED** in the running game, clean-room rule from
/// `NATIVE_HOST_TICK1_PHYSICS_AND_MATINEE.md` §2-§3 and `NATIVE_KISMET_MATINEE.md`).
///
/// - In `ParityMode::Reference`, delegates directly to [`check_no_attached_actors`] (`NotYet::not_read`).
/// - In `ParityMode::Off`, walks `Attached` in deterministic array index order (cycle-safe via `DetSet`), skips
///   destroyed, `bDeleteMe`, unloaded/failed/short-slot handles, and skeletal bone/socket attachments
///   (`BaseSkelComponent != None`), and computes rigid base-relative updates from `RelativeLocation` and
///   `RelativeRotation` (honoring `bIgnoreBaseRotation`). Every write is dry-run with `check_write_in` before any
///   mutation occurs.
fn plan_attached_updates(
    vm: &Vm,
    root: ObjRef,
    root_loc: [f32; 3],
    root_rot: Rotator,
) -> Result<Vec<AttachedPoseUpdate>, VmError> {
    if vm.parity != ParityMode::Off {
        check_no_attached_actors(&vm.space, root)?;
        return Ok(Vec::new());
    }
    let parent_tf = track::RigidTransform::from_pose(root_loc, root_rot)
        .map_err(|why| NotYet::not_read(format!("Actor.Attached base transform invalid: {why}"), KISMET_RECORD))?;
    let mut visited = DetSet::new();
    visited.insert(root);
    let mut updates = Vec::new();
    collect_attached_updates(vm, root, parent_tf, &mut visited, &mut updates)?;
    Ok(updates)
}

fn collect_attached_updates(
    vm: &Vm,
    parent: ObjRef,
    parent_tf: track::RigidTransform,
    visited: &mut DetSet<ObjRef>,
    out: &mut Vec<AttachedPoseUpdate>,
) -> Result<(), VmError> {
    let space = &vm.space;
    let Some((val, decl)) = scalar_prop_opt(space, parent, "Attached")
        .map_err(|e| NotYet::not_read(format!("Actor.Attached: {e}"), KISMET_RECORD))?
    else {
        return Ok(());
    };
    if !matches!(decl.kind, PropKind::Array(_)) {
        return Ok(());
    }
    let Value::Array(items) = val else {
        return Ok(());
    };
    let children: Vec<ObjRef> = items
        .iter()
        .filter_map(|v| match v {
            Value::Object(Some(r)) => Some(*r),
            _ => None,
        })
        .collect();

    for child in children {
        if !visited.insert(child) {
            continue;
        }
        if !is_resident_attached(vm, child) {
            continue;
        }
        if opt_scalar_bool(space, child, "bDeleteMe", false)
            .map_err(|e| NotYet::not_read(format!("Actor.Attached child bDeleteMe: {e}"), KISMET_RECORD))?
        {
            continue;
        }
        // Skeletal bone/socket attachments update with the skeletal mesh component (`NATIVE_HOST_TICK1_PHYSICS_AND_MATINEE.md` §2-§3).
        if super::read_scalar_object(space, child, "BaseSkelComponent").is_some() {
            continue;
        }

        let rel_loc = match scalar_prop_opt(space, child, "RelativeLocation")
            .map_err(|e| NotYet::not_read(format!("Actor.Attached child RelativeLocation: {e}"), KISMET_RECORD))?
        {
            Some((v, d)) if matches!(d.kind, PropKind::Struct(_)) => super::vector_of(space, v).ok_or_else(|| {
                NotYet::not_read("Actor.Attached child RelativeLocation is not a finite Vector", KISMET_RECORD)
            })?,
            _ => {
                return Err(NotYet::not_read(
                    "Actor.Attached: attached actor declares no RelativeLocation",
                    KISMET_RECORD,
                )
                .into());
            }
        };
        let rel_rot = match scalar_prop_opt(space, child, "RelativeRotation")
            .map_err(|e| NotYet::not_read(format!("Actor.Attached child RelativeRotation: {e}"), KISMET_RECORD))?
        {
            Some((v, d)) if matches!(d.kind, PropKind::Struct(_)) => super::rotator_of(space, v).ok_or_else(|| {
                NotYet::not_read("Actor.Attached child RelativeRotation is not a Rotator", KISMET_RECORD)
            })?,
            _ => {
                return Err(NotYet::not_read(
                    "Actor.Attached: attached actor declares no RelativeRotation",
                    KISMET_RECORD,
                )
                .into());
            }
        };
        let ignore_base_rot = opt_scalar_bool(space, child, "bIgnoreBaseRotation", false)
            .map_err(|e| NotYet::not_read(format!("Actor.Attached child bIgnoreBaseRotation: {e}"), KISMET_RECORD))?;
        let (_, child_cur_rot) = transform(space, child)
            .map_err(|why| NotYet::not_read(format!("Actor.Attached child transform unreadable: {why}"), KISMET_RECORD))?;

        let rel_tf = track::RigidTransform::from_pose(rel_loc, rel_rot)
            .map_err(|why| NotYet::not_read(format!("Actor.Attached child relative transform invalid: {why}"), KISMET_RECORD))?;
        let composed = rel_tf.then(&parent_tf);
        let new_loc = composed.location().ok_or_else(|| {
            NotYet::not_read("Actor.Attached child composed Location is not finite", KISMET_RECORD)
        })?;
        let new_rot = if ignore_base_rot {
            child_cur_rot
        } else {
            composed.rotation().ok_or_else(|| {
                NotYet::not_read("Actor.Attached child composed Rotation is degenerate", KISMET_RECORD)
            })?
        };
        let child_tf = track::RigidTransform::from_pose(new_loc, new_rot)
            .map_err(|why| NotYet::not_read(format!("Actor.Attached child pose invalid: {why}"), KISMET_RECORD))?;

        let (loc_prop, loc_val) = build_vector_prop_write(space, child, "Location", new_loc)?;
        let (rot_prop, rot_val) = build_rotator_prop_write(space, child, "Rotation", new_rot)?;
        space
            .heap
            .check_write_in(&space.classes, child, PropAddr::scalar(loc_prop), &[], &loc_val)?;
        space
            .heap
            .check_write_in(&space.classes, child, PropAddr::scalar(rot_prop), &[], &rot_val)?;

        out.push(AttachedPoseUpdate { actor: child, loc_prop, loc_val, rot_prop, rot_val });
        collect_attached_updates(vm, child, child_tf, visited, out)?;
    }
    Ok(())
}

fn apply_attached_updates(space: &mut ObjectSpace, updates: &[AttachedPoseUpdate]) -> Result<(), VmError> {
    for u in updates {
        space.write(u.actor, PropAddr::scalar(u.loc_prop), u.loc_val.clone())?;
        space.write(u.actor, PropAddr::scalar(u.rot_prop), u.rot_val.clone())?;
    }
    Ok(())
}

/// Reads `actor.Base`'s rigid transform when `Base` is set and live (`None` when unset).
fn read_base_transform(space: &ObjectSpace, actor: ObjRef) -> Result<Option<track::RigidTransform>, VmError> {
    let Some((val, decl)) = scalar_prop_opt(space, actor, "Base")
        .map_err(|e| NotYet::not_read(format!("Actor.Base: {e}"), KISMET_RECORD))?
    else {
        return Ok(None);
    };
    if !matches!(decl.kind, PropKind::Object { .. }) {
        return Err(NotYet::not_read("Actor.Base is not an object property", KISMET_RECORD).into());
    }
    let &Value::Object(Some(base)) = val else {
        return Ok(None);
    };
    if space.heap.get(base)?.destroyed {
        return Ok(None);
    }
    let (loc, rot) = transform(space, base)
        .map_err(|why| NotYet::not_read(format!("Matinee actor Base transform unreadable: {why}"), KISMET_RECORD))?;
    let tf = track::RigidTransform::from_pose(loc, rot)
        .map_err(|why| NotYet::not_read(format!("Matinee actor Base transform: {why}"), KISMET_RECORD))?;
    Ok(Some(tf))
}

/// Writes `location` and (unless `RotMode::Ignore`) `rotation` to `actor` in `space` after write-free preflight.
fn write_actor_pose(
    space: &mut ObjectSpace,
    actor: ObjRef,
    location: [f32; 3],
    rotation: Rotator,
    rot_mode: track::RotMode,
) -> Result<(), VmError> {
    let (loc_prop, loc_val) = build_vector_prop_write(space, actor, "Location", location)?;
    space
        .heap
        .check_write_in(&space.classes, actor, PropAddr::scalar(loc_prop), &[], &loc_val)?;
    let rot_write = if rot_mode != track::RotMode::Ignore {
        let (rot_prop, rot_val) = build_rotator_prop_write(space, actor, "Rotation", rotation)?;
        space
            .heap
            .check_write_in(&space.classes, actor, PropAddr::scalar(rot_prop), &[], &rot_val)?;
        Some((rot_prop, rot_val))
    } else {
        None
    };
    space.write(actor, PropAddr::scalar(loc_prop), loc_val)?;
    if let Some((rot_prop, rot_val)) = rot_write {
        space.write(actor, PropAddr::scalar(rot_prop), rot_val)?;
    }
    Ok(())
}

/// Writes runtime state fields back to `state.op` for whichever fields its class declares.
fn sync_op_to_heap(vm: &mut Vm, state: &OpRuntime) -> Result<(), VmError> {
    write_opt_scalar(&mut vm.space, state.op, "Position", Value::Float(state.position), PropKind::Float)?;
    write_opt_scalar(&mut vm.space, state.op, "bIsPlaying", Value::Bool(state.playing), PropKind::Bool)?;
    write_opt_scalar(&mut vm.space, state.op, "bPaused", Value::Bool(state.paused), PropKind::Bool)?;
    write_opt_scalar(&mut vm.space, state.op, "bReversePlayback", Value::Bool(state.reverse), PropKind::Bool)?;
    write_opt_scalar(&mut vm.space, state.op, "bSkipNextUpdate", Value::Bool(state.skip_next_update), PropKind::Bool)?;
    write_opt_scalar(
        &mut vm.space,
        state.op,
        "bLastFrameEventFired",
        Value::Bool(state.last_frame_event_fired),
        PropKind::Bool,
    )?;
    Ok(())
}

fn write_opt_scalar(
    space: &mut ObjectSpace,
    o: ObjRef,
    name: &str,
    val: Value,
    expected: PropKind,
) -> Result<(), VmError> {
    let class = space.heap.get(o)?.class;
    let Some(prop) = space.prop(class, name) else {
        return Ok(());
    };
    let Some(decl) = space.classes.decl(prop) else {
        return Ok(());
    };
    if decl.array_dim == 1 && decl.kind == expected {
        space.write(o, PropAddr::scalar(prop), val)?;
    }
    Ok(())
}

fn enabled_output_descs(vm: &Vm, op: ObjRef) -> Vec<String> {
    let Some(Value::Array(outputs)) = read(&vm.space, op, "OutputLinks") else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for output in outputs.iter() {
        let disabled = matches!(field(&vm.space, output, "bDisabled"), Some(Value::Bool(true)));
        if !disabled
            && let Some(desc) = field(&vm.space, output, "LinkDesc").and_then(|v| text_of(vm, v))
        {
            out.push(desc);
        }
    }
    out
}

fn is_output_disabled(space: &ObjectSpace, op: ObjRef, index: usize) -> bool {
    let Some(Value::Array(outputs)) = read(space, op, "OutputLinks") else {
        return false;
    };
    outputs
        .get(index)
        .is_some_and(|o| matches!(field(space, o, "bDisabled"), Some(Value::Bool(true))))
}

fn scalar_prop_opt<'a>(
    space: &'a ObjectSpace,
    o: ObjRef,
    name: &str,
) -> Result<Option<(&'a Value, &'a ow_object::layout::PropertyDecl)>, String> {
    let class = space.heap.get(o).map_err(|e| format!("{name}: {e}"))?.class;
    let Some(p) = space.prop(class, name) else {
        return Ok(None);
    };
    let decl = space.classes.decl(p).ok_or_else(|| format!("{name} has no declaration"))?;
    if decl.array_dim != 1 {
        return Err(format!("{name} has array_dim {}, expected scalar", decl.array_dim));
    }
    let val = space.read(o, PropAddr::scalar(p)).map_err(|e| format!("{name}: {e}"))?;
    Ok(Some((val, decl)))
}

fn opt_scalar_bool(space: &ObjectSpace, o: ObjRef, name: &str, default: bool) -> Result<bool, String> {
    match scalar_prop_opt(space, o, name)? {
        None => Ok(default),
        Some((&Value::Bool(b), decl)) if matches!(decl.kind, PropKind::Bool) => Ok(b),
        Some((other, _)) => Err(format!("{name} holds {}, expected scalar bool", other.kind_name())),
    }
}

fn opt_scalar_float(space: &ObjectSpace, o: ObjRef, name: &str, default: f32) -> Result<f32, String> {
    match scalar_prop_opt(space, o, name)? {
        None => Ok(default),
        Some((&Value::Float(f), decl)) if matches!(decl.kind, PropKind::Float) && f.is_finite() => Ok(f),
        Some((Value::Float(_), _)) => Err(format!("{name} is not finite")),
        Some((other, _)) => Err(format!("{name} holds {}, expected scalar float", other.kind_name())),
    }
}

#[cfg(test)]
mod l6_7_tests {
    use super::*;
    use ow_attr::AttributeSystem;
    use ow_defs::DefStore;
    use ow_object::heap::Origin;
    use ow_object::ids::{ClassId, StructId};
    use ow_object::layout::PropertyDecl;

    struct Schema {
        vec_ty: StructId,
        rot_ty: StructId,
        fpt_ty: StructId,
        fcv_ty: StructId,
        vpt_ty: StructId,
        vcv_ty: StructId,
        var_link_ty: StructId,
        anim_key_ty: StructId,
        ak_key_ty: StructId,
        seq_cls: ClassId,
        actor_cls: ClassId,
        anim_set_cls: ClassId,
        ak_asset_cls: ClassId,
        op_cls: ClassId,
        data_cls: ClassId,
        group_cls: ClassId,
        dir_group_cls: ClassId,
        ai_group_cls: ClassId,
        move_cls: ClassId,
        slomo_cls: ClassId,
        fade_cls: ClassId,
        color_scale_cls: ClassId,
        anim_cls: ClassId,
        ak_cls: ClassId,
        fmp_cls: ClassId,
        var_obj_cls: ClassId,
        var_list_cls: ClassId,
        var_named_cls: ClassId,
    }

    fn define_struct(space: &mut ObjectSpace, path: &str, fields: &[(&str, PropKind)]) -> StructId {
        let decls = fields.iter().map(|(n, k)| PropertyDecl::new(space.names.intern(n), k.clone())).collect();
        space.classes.define_struct(path, None, decls).unwrap()
    }

    fn define_class(
        space: &mut ObjectSpace,
        path: &str,
        parent: Option<ClassId>,
        fields: &[(&str, PropKind)],
    ) -> ClassId {
        let decls = fields.iter().map(|(n, k)| PropertyDecl::new(space.names.intern(n), k.clone())).collect();
        space.classes.define(path, parent, decls).unwrap()
    }

    fn make_vm(parity: ParityMode) -> (Vm, Schema) {
        let mut space = ObjectSpace::new();
        let mode_enum = space
            .classes
            .define_enum(
                "Core.Object.EInterpCurveMode",
                [
                    "CIM_Linear",
                    "CIM_CurveAuto",
                    "CIM_Constant",
                    "CIM_CurveUser",
                    "CIM_CurveBreak",
                    "CIM_CurveAutoClamped",
                ]
                .into_iter()
                .map(|s| space.names.intern(s))
                .collect(),
            )
            .unwrap();
        let move_frame_enum = space
            .classes
            .define_enum(
                "Engine.InterpTrackMove.EInterpTrackMoveFrame",
                ["IMF_World", "IMF_RelativeToInitial"].into_iter().map(|s| space.names.intern(s)).collect(),
            )
            .unwrap();
        let rot_mode_enum = space
            .classes
            .define_enum(
                "Engine.InterpTrackMove.EInterpTrackMoveRotMode",
                ["IMR_Keyframed", "IMR_LookAtGroup", "IMR_Ignore"]
                    .into_iter()
                    .map(|s| space.names.intern(s))
                    .collect(),
            )
            .unwrap();

        let obj_cls = define_class(&mut space, "Core.Object", None, &[]);
        let any_obj = PropKind::Object { class: obj_cls };

        let vec_ty = define_struct(&mut space, "Core.Object.Vector", &[
            ("X", PropKind::Float),
            ("Y", PropKind::Float),
            ("Z", PropKind::Float),
        ]);
        let rot_ty = define_struct(&mut space, "Core.Object.Rotator", &[
            ("Pitch", PropKind::Int),
            ("Yaw", PropKind::Int),
            ("Roll", PropKind::Int),
        ]);
        let fpt_ty = define_struct(&mut space, "Core.Object.InterpCurvePointFloat", &[
            ("InVal", PropKind::Float),
            ("OutVal", PropKind::Float),
            ("ArriveTangent", PropKind::Float),
            ("LeaveTangent", PropKind::Float),
            ("InterpMode", PropKind::Byte { enum_: Some(mode_enum) }),
        ]);
        let fcv_ty = define_struct(&mut space, "Core.Object.InterpCurveFloat", &[
            ("Points", PropKind::Array(Box::new(PropKind::Struct(fpt_ty)))),
        ]);
        let vpt_ty = define_struct(&mut space, "Core.Object.InterpCurvePointVector", &[
            ("InVal", PropKind::Float),
            ("OutVal", PropKind::Struct(vec_ty)),
            ("ArriveTangent", PropKind::Struct(vec_ty)),
            ("LeaveTangent", PropKind::Struct(vec_ty)),
            ("InterpMode", PropKind::Byte { enum_: Some(mode_enum) }),
        ]);
        let vcv_ty = define_struct(&mut space, "Core.Object.InterpCurveVector", &[
            ("Points", PropKind::Array(Box::new(PropKind::Struct(vpt_ty)))),
        ]);
        let var_link_ty = define_struct(&mut space, "Engine.SequenceOp.SeqVarLink", &[
            ("LinkDesc", PropKind::Str),
            ("LinkedVariables", PropKind::Array(Box::new(any_obj.clone()))),
        ]);
        let anim_key_ty = define_struct(&mut space, "Engine.InterpTrackAnimControl.AnimControlTrackKey", &[
            ("StartTime", PropKind::Float),
            ("AnimSeqName", PropKind::Name),
            ("AnimStartOffset", PropKind::Float),
            ("AnimPlayRate", PropKind::Float),
            ("bLooping", PropKind::Bool),
        ]);
        let ak_key_ty = define_struct(&mut space, "Engine.InterpTrackAkEvent.AkEventTrackKey", &[
            ("Time", PropKind::Float),
            ("Event", any_obj.clone()),
        ]);

        let seq_cls = define_class(&mut space, "Engine.Sequence", Some(obj_cls), &[
            ("SequenceObjects", PropKind::Array(Box::new(any_obj.clone()))),
        ]);
        let actor_cls = define_class(&mut space, "Engine.Actor", Some(obj_cls), &[
            ("Location", PropKind::Struct(vec_ty)),
            ("Rotation", PropKind::Struct(rot_ty)),
        ]);
        let anim_set_cls = define_class(&mut space, "Engine.AnimSet", Some(obj_cls), &[]);
        let ak_asset_cls = define_class(&mut space, "Engine.AkEvent", Some(obj_cls), &[
            ("WwiseName", PropKind::Str),
        ]);
        let op_cls = define_class(&mut space, "Engine.SeqAct_Interp", Some(obj_cls), &[
            ("Position", PropKind::Float),
            ("PlayRate", PropKind::Float),
            ("bIsPlaying", PropKind::Bool),
            ("bPaused", PropKind::Bool),
            ("bReversePlayback", PropKind::Bool),
            ("bLooping", PropKind::Bool),
            ("VariableLinks", PropKind::Array(Box::new(PropKind::Struct(var_link_ty)))),
        ]);
        let data_cls = define_class(&mut space, "Engine.InterpData", Some(obj_cls), &[
            ("InterpLength", PropKind::Float),
            ("InterpGroups", PropKind::Array(Box::new(any_obj.clone()))),
        ]);
        let group_cls = define_class(&mut space, "Engine.InterpGroup", Some(obj_cls), &[
            ("GroupName", PropKind::Name),
            ("InterpTracks", PropKind::Array(Box::new(any_obj.clone()))),
            ("GroupAnimSets", PropKind::Array(Box::new(any_obj.clone()))),
        ]);
        let dir_group_cls = define_class(&mut space, "Engine.InterpGroupDirector", Some(group_cls), &[
            ("AttachedGroupName", PropKind::Name),
        ]);
        let ai_group_cls = define_class(&mut space, "Engine.InterpGroupAI", Some(group_cls), &[
            ("StageMarkGroup", PropKind::Name),
        ]);
        let move_cls = define_class(&mut space, "Engine.InterpTrackMove", Some(obj_cls), &[
            ("PosTrack", PropKind::Struct(vcv_ty)),
            ("EulerTrack", PropKind::Struct(vcv_ty)),
            ("MoveFrame", PropKind::Byte { enum_: Some(move_frame_enum) }),
            ("RotMode", PropKind::Byte { enum_: Some(rot_mode_enum) }),
        ]);
        let slomo_cls = define_class(&mut space, "Engine.InterpTrackSlomo", Some(obj_cls), &[
            ("FloatTrack", PropKind::Struct(fcv_ty)),
        ]);
        let fade_cls = define_class(&mut space, "Engine.InterpTrackFade", Some(obj_cls), &[
            ("FloatTrack", PropKind::Struct(fcv_ty)),
            ("bPersistFade", PropKind::Bool),
        ]);
        let color_scale_cls = define_class(&mut space, "Engine.InterpTrackColorScale", Some(obj_cls), &[
            ("VectorTrack", PropKind::Struct(vcv_ty)),
        ]);
        let anim_cls = define_class(&mut space, "Engine.InterpTrackAnimControl", Some(obj_cls), &[
            ("AnimSeqs", PropKind::Array(Box::new(PropKind::Struct(anim_key_ty)))),
            ("bEnableRootMotion", PropKind::Bool),
        ]);
        let ak_cls = define_class(&mut space, "Engine.InterpTrackAkEvent", Some(obj_cls), &[
            ("AkEvents", PropKind::Array(Box::new(PropKind::Struct(ak_key_ty)))),
        ]);
        let fmp_cls = define_class(&mut space, "Engine.InterpTrackFloatMaterialParam", Some(obj_cls), &[
            ("ParamName", PropKind::Name),
            ("FloatTrack", PropKind::Struct(fcv_ty)),
        ]);
        let var_obj_cls = define_class(&mut space, "Engine.SeqVar_Object", Some(obj_cls), &[
            ("VarName", PropKind::Name),
            ("ObjValue", any_obj.clone()),
        ]);
        let var_list_cls = define_class(&mut space, "Engine.SeqVar_ObjectList", Some(var_obj_cls), &[
            ("ObjList", PropKind::Array(Box::new(any_obj))),
        ]);
        let var_named_cls = define_class(&mut space, "Engine.SeqVar_Named", Some(obj_cls), &[
            ("FindVarName", PropKind::Name),
        ]);

        let sys = Rc::new(AttributeSystem::standard().unwrap());
        let vm = Vm::new(space, DefStore::new_empty(), sys, parity);
        let schema = Schema {
            vec_ty,
            rot_ty,
            fpt_ty,
            fcv_ty,
            vpt_ty,
            vcv_ty,
            var_link_ty,
            anim_key_ty,
            ak_key_ty,
            seq_cls,
            actor_cls,
            anim_set_cls,
            ak_asset_cls,
            op_cls,
            data_cls,
            group_cls,
            dir_group_cls,
            ai_group_cls,
            move_cls,
            slomo_cls,
            fade_cls,
            color_scale_cls,
            anim_cls,
            ak_cls,
            fmp_cls,
            var_obj_cls,
            var_list_cls,
            var_named_cls,
        };
        (vm, schema)
    }

    fn set_prop(vm: &mut Vm, o: ObjRef, name: &str, v: Value) {
        let cls = vm.space.heap.get(o).unwrap().class;
        let p = vm.space.prop(cls, name).unwrap();
        vm.space.write(o, PropAddr::scalar(p), v).unwrap();
    }

    fn mk_vec(s: &Schema, xyz: [f32; 3]) -> Value {
        Value::structure(s.vec_ty, vec![Value::Float(xyz[0]), Value::Float(xyz[1]), Value::Float(xyz[2])])
    }

    fn mk_rot(s: &Schema, r: Rotator) -> Value {
        Value::structure(s.rot_ty, vec![Value::Int(r.pitch), Value::Int(r.yaw), Value::Int(r.roll)])
    }

    fn mk_fcurve(s: &Schema, keys: &[(f32, f32, u8)]) -> Value {
        let pts = keys
            .iter()
            .map(|&(t, v, mode)| {
                Value::structure(s.fpt_ty, vec![
                    Value::Float(t),
                    Value::Float(v),
                    Value::Float(0.0),
                    Value::Float(0.0),
                    Value::Byte(mode),
                ])
            })
            .collect();
        Value::structure(s.fcv_ty, vec![Value::array(pts)])
    }

    fn mk_vcurve(s: &Schema, keys: &[(f32, [f32; 3], u8)]) -> Value {
        let pts = keys
            .iter()
            .map(|&(t, v, mode)| {
                Value::structure(s.vpt_ty, vec![
                    Value::Float(t),
                    mk_vec(s, v),
                    mk_vec(s, [0.0; 3]),
                    mk_vec(s, [0.0; 3]),
                    Value::Byte(mode),
                ])
            })
            .collect();
        Value::structure(s.vcv_ty, vec![Value::array(pts)])
    }

    fn mk_link(s: &Schema, desc: &str, vars: Vec<ObjRef>) -> Value {
        Value::structure(s.var_link_ty, vec![
            Value::Str(desc.into()),
            Value::array(vars.into_iter().map(|r| Value::Object(Some(r))).collect()),
        ])
    }

    #[test]
    fn slomo_fade_color_scale_object_list_ai_group_and_presentation_commands() {
        let (mut vm, s) = make_vm(ParityMode::Off);
        let seq = vm.space.alloc(s.seq_cls, "Main_Sequence", None, Origin::Runtime).unwrap();

        // Three actors bound through a single SeqVar_ObjectList (`ObjList[]`).
        let mut list_actors = Vec::new();
        for name in ["SynthHair", "SynthNecklace", "SynthDust"] {
            let a = vm.space.alloc(s.actor_cls, name, None, Origin::Runtime).unwrap();
            set_prop(&mut vm, a, "Location", mk_vec(&s, [0.0; 3]));
            set_prop(&mut vm, a, "Rotation", mk_rot(&s, Rotator::new(0, 0, 0)));
            list_actors.push(a);
        }
        // Actor resolved via SeqVar_Named -> SeqVar_Object inside SequenceObjects.
        let named_target = vm.space.alloc(s.actor_cls, "SynthCardBg", None, Origin::Runtime).unwrap();
        set_prop(&mut vm, named_target, "Location", mk_vec(&s, [0.0; 3]));
        set_prop(&mut vm, named_target, "Rotation", mk_rot(&s, Rotator::new(0, 0, 0)));
        let named_src = vm.space.alloc(s.var_obj_cls, "SeqVar_Object_Bg", Some(seq), Origin::Runtime).unwrap();
        let bg_var_name = vm.space.names.intern("KV_SynthBg");
        set_prop(&mut vm, named_src, "VarName", Value::Name(bg_var_name));
        set_prop(&mut vm, named_src, "ObjValue", Value::Object(Some(named_target)));
        set_prop(&mut vm, seq, "SequenceObjects", Value::array(vec![Value::Object(Some(named_src))]));

        // Stage-mark actor for InterpGroupAI fallback lookup.
        let stage_actor = vm.space.alloc(s.actor_cls, "SynthBossRig", None, Origin::Runtime).unwrap();
        set_prop(&mut vm, stage_actor, "Location", mk_vec(&s, [0.0; 3]));
        set_prop(&mut vm, stage_actor, "Rotation", mk_rot(&s, Rotator::new(0, 0, 0)));

        // Director tracks: Slomo (1.0 -> 0.10 constant at t=1.0), Fade (1.0 -> 0.0 linear over 0..2),
        // ColorScale ([1,1,1] -> [3,3,3] flash at t=1.0).
        let slomo_t = vm.space.alloc(s.slomo_cls, "Slomo_0", None, Origin::Runtime).unwrap();
        set_prop(&mut vm, slomo_t, "FloatTrack", mk_fcurve(&s, &[(0.0, 1.0, 2), (1.0, 0.10, 2)]));
        let fade_t = vm.space.alloc(s.fade_cls, "Fade_0", None, Origin::Runtime).unwrap();
        set_prop(&mut vm, fade_t, "FloatTrack", mk_fcurve(&s, &[(0.0, 1.0, 0), (2.0, 0.0, 0)]));
        let cs_t = vm.space.alloc(s.color_scale_cls, "ColorScale_0", None, Origin::Runtime).unwrap();
        set_prop(&mut vm, cs_t, "VectorTrack", mk_vcurve(&s, &[(0.0, [1.0, 1.0, 1.0], 2), (1.0, [3.0, 3.0, 3.0], 2)]));
        let dir_grp = vm.space.alloc(s.dir_group_cls, "DirGroup", None, Origin::Runtime).unwrap();
        let dir_name = vm.space.names.intern("DirGroup");
        set_prop(&mut vm, dir_grp, "GroupName", Value::Name(dir_name));
        set_prop(
            &mut vm,
            dir_grp,
            "InterpTracks",
            Value::array(vec![Value::Object(Some(slomo_t)), Value::Object(Some(fade_t)), Value::Object(Some(cs_t))]),
        );

        // Multi-actor MoveTrack (moves all 3 actors from X=0 -> X=200 over 0..2s).
        let move_t = vm.space.alloc(s.move_cls, "Move_Multi", None, Origin::Runtime).unwrap();
        set_prop(&mut vm, move_t, "PosTrack", mk_vcurve(&s, &[(0.0, [0.0; 3], 0), (2.0, [200.0, 0.0, 0.0], 0)]));
        set_prop(&mut vm, move_t, "EulerTrack", mk_vcurve(&s, &[(0.0, [0.0; 3], 0)]));
        set_prop(&mut vm, move_t, "MoveFrame", Value::Byte(0));
        set_prop(&mut vm, move_t, "RotMode", Value::Byte(0));
        let multi_grp = vm.space.alloc(s.group_cls, "MultiGroup", None, Origin::Runtime).unwrap();
        let multi_name = vm.space.names.intern("MultiGroup");
        set_prop(&mut vm, multi_grp, "GroupName", Value::Name(multi_name));
        set_prop(&mut vm, multi_grp, "InterpTracks", Value::array(vec![Value::Object(Some(move_t))]));

        // AI Group using StageMarkGroup + GroupAnimSets + AnimControl + AkEvent.
        let anim_set = vm.space.alloc(s.anim_set_cls, "AnimSet_Boss", None, Origin::Runtime).unwrap();
        let anim_t = vm.space.alloc(s.anim_cls, "Anim_Boss", None, Origin::Runtime).unwrap();
        let seq_nm = vm.space.names.intern("Boss_Intro_Pose");
        let akey = Value::structure(s.anim_key_ty, vec![
            Value::Float(0.0),
            Value::Name(seq_nm),
            Value::Float(0.0),
            Value::Float(1.0),
            Value::Bool(true),
        ]);
        set_prop(&mut vm, anim_t, "AnimSeqs", Value::array(vec![akey]));
        let ak_asset = vm.space.alloc(s.ak_asset_cls, "Ak_Boss_Sting", None, Origin::Runtime).unwrap();
        set_prop(&mut vm, ak_asset, "WwiseName", Value::Str("Play_Synth_Sting".into()));
        let ak_t = vm.space.alloc(s.ak_cls, "Ak_Boss", None, Origin::Runtime).unwrap();
        let ak_key = Value::structure(s.ak_key_ty, vec![Value::Float(0.5), Value::Object(Some(ak_asset))]);
        set_prop(&mut vm, ak_t, "AkEvents", Value::array(vec![ak_key]));
        let ai_grp = vm.space.alloc(s.ai_group_cls, "AiGroup", None, Origin::Runtime).unwrap();
        let ai_name = vm.space.names.intern("AiGroup");
        let mark_name = vm.space.names.intern("StageMark");
        set_prop(&mut vm, ai_grp, "GroupName", Value::Name(ai_name));
        set_prop(&mut vm, ai_grp, "StageMarkGroup", Value::Name(mark_name));
        set_prop(&mut vm, ai_grp, "GroupAnimSets", Value::array(vec![Value::Object(Some(anim_set))]));
        set_prop(&mut vm, ai_grp, "InterpTracks", Value::array(vec![Value::Object(Some(anim_t)), Value::Object(Some(ak_t))]));

        // Named-variable group driving FloatMaterialParam `p_fade`.
        let fmp_t = vm.space.alloc(s.fmp_cls, "Fmp_Bg", None, Origin::Runtime).unwrap();
        let p_fade = vm.space.names.intern("p_fade");
        set_prop(&mut vm, fmp_t, "ParamName", Value::Name(p_fade));
        set_prop(&mut vm, fmp_t, "FloatTrack", mk_fcurve(&s, &[(0.0, 0.0, 0), (2.0, 1.0, 0)]));
        let bg_grp = vm.space.alloc(s.group_cls, "BgGroup", None, Origin::Runtime).unwrap();
        let bg_name = vm.space.names.intern("BgGroup");
        set_prop(&mut vm, bg_grp, "GroupName", Value::Name(bg_name));
        set_prop(&mut vm, bg_grp, "InterpTracks", Value::array(vec![Value::Object(Some(fmp_t))]));

        let data = vm.space.alloc(s.data_cls, "InterpData_Synth", None, Origin::Runtime).unwrap();
        set_prop(&mut vm, data, "InterpLength", Value::Float(2.0));
        set_prop(
            &mut vm,
            data,
            "InterpGroups",
            Value::array(vec![
                Value::Object(Some(dir_grp)),
                Value::Object(Some(multi_grp)),
                Value::Object(Some(ai_grp)),
                Value::Object(Some(bg_grp)),
            ]),
        );

        let obj_list_var = vm.space.alloc(s.var_list_cls, "Var_Multi", None, Origin::Runtime).unwrap();
        set_prop(
            &mut vm,
            obj_list_var,
            "ObjList",
            Value::array(list_actors.iter().map(|&a| Value::Object(Some(a))).collect()),
        );
        let stage_var = vm.space.alloc(s.var_obj_cls, "Var_Stage", None, Origin::Runtime).unwrap();
        set_prop(&mut vm, stage_var, "ObjValue", Value::Object(Some(stage_actor)));
        let named_var = vm.space.alloc(s.var_named_cls, "Var_BgNamed", None, Origin::Runtime).unwrap();
        set_prop(&mut vm, named_var, "FindVarName", Value::Name(bg_var_name));
        let unresolved_named = vm.space.alloc(s.var_named_cls, "Var_Unresolved", None, Origin::Runtime).unwrap();
        let missing_name = vm.space.names.intern("KV_Missing");
        set_prop(&mut vm, unresolved_named, "FindVarName", Value::Name(missing_name));

        let op = vm.space.alloc(s.op_cls, "SeqAct_Interp_Synth", Some(seq), Origin::Runtime).unwrap();
        set_prop(&mut vm, op, "PlayRate", Value::Float(1.0));
        set_prop(
            &mut vm,
            op,
            "VariableLinks",
            Value::array(vec![
                mk_link(&s, "Data", vec![data]),
                mk_link(&s, "MultiGroup", vec![obj_list_var]),
                mk_link(&s, "StageMark", vec![stage_var]),
                mk_link(&s, "BgGroup", vec![named_var]),
                mk_link(&s, "MissingGroup", vec![unresolved_named]),
            ]),
        );

        let mut rt = MatineeRuntime::default();
        rt.register_op(op, Start::AtLoad(vec!["Engine.SeqEvent_LevelLoaded".into()]), 0);
        rt.activate(&mut vm, op, Input::Play).unwrap();

        // Tick 1: dt = 1.0 at slomo=1.0 -> Position reaches 1.0!
        rt.tick(&mut vm, 1.0).unwrap();
        assert!((rt.op_state(op).unwrap().position - 1.0).abs() < 1e-5);
        let f1 = rt.last_presentation_frame().clone();
        assert!((f1.slomo_scale.unwrap() - 0.10).abs() < 1e-5);
        assert!((f1.fade_alpha.unwrap() - 0.5).abs() < 1e-5);
        assert_eq!(f1.color_scale, Some([3.0, 3.0, 3.0]));
        assert_eq!(f1.ak_events, vec![AkEventCommand { time_sec: 0.5, event_name: "Play_Synth_Sting".into() }]);
        assert_eq!(f1.anim_controls.len(), 1);
        assert_eq!(f1.anim_controls[0].actor_key, "SynthBossRig");
        assert_eq!(f1.anim_controls[0].group_anim_sets, vec!["AnimSet_Boss".to_string()]);
        assert_eq!(f1.anim_controls[0].seq_name, "Boss_Intro_Pose");
        assert!((f1.anim_controls[0].time_sec - 1.0).abs() < 1e-5);
        assert_eq!(f1.material_scalars.len(), 1);
        assert_eq!(f1.material_scalars[0].actor_key, "SynthCardBg");
        assert_eq!(f1.material_scalars[0].param_name, "p_fade");
        assert!((f1.material_scalars[0].value - 0.5).abs() < 1e-5);
        // All 3 actors from SeqVar_ObjectList moved to X = 100.0.
        for &a in &list_actors {
            let (loc, _) = transform(&vm.space, a).unwrap();
            assert!((loc[0] - 100.0).abs() < 1e-4, "expected X=100, got {loc:?}");
        }

        // Tick 2: dt = 0.5 during 0.10x slomo -> Position advances 10x slower (+0.05 -> 1.05), AkEvent does NOT re-fire!
        rt.tick(&mut vm, 0.5).unwrap();
        assert!((rt.op_state(op).unwrap().position - 1.05).abs() < 1e-5);
        let f2 = rt.last_presentation_frame();
        assert!(f2.ak_events.is_empty(), "AkEvent must be edge-triggered once, got {:?}", f2.ak_events);
        assert_eq!(f2.color_scale, Some([3.0, 3.0, 3.0]));
        for &a in &list_actors {
            let (loc, _) = transform(&vm.space, a).unwrap();
            assert!((loc[0] - 105.0).abs() < 1e-4, "expected X=105, got {loc:?}");
        }
    }

    #[test]
    fn parity_mode_reference_still_refuses_matinee_activate_and_tick() {
        let (mut vm, s) = make_vm(ParityMode::Reference);
        let op = vm.space.alloc(s.op_cls, "SeqAct_Interp_Ref", None, Origin::Runtime).unwrap();
        let mut rt = MatineeRuntime::default();
        rt.register_op(op, Start::StartupUnknown { touch: false }, 0);
        let err_act = rt.activate(&mut vm, op, Input::Play).unwrap_err();
        assert!(matches!(err_act, VmError::NotYet(_)), "{err_act:?}");
        let err_tick = rt.tick(&mut vm, 0.016).unwrap_err();
        assert!(matches!(err_tick, VmError::NotYet(_)), "{err_tick:?}");
    }

    #[test]
    fn active_director_camera_state_tracks_camera_pose_fov_fade_and_color_scale_across_cuts() {
        let (mut vm, s) = make_vm(ParityMode::Off);
        let obj_cls = vm.space.classes.by_path("Core.Object").unwrap();
        let cam_cls = define_class(&mut vm.space, "Engine.CameraActor", Some(s.actor_cls), &[
            ("FOVAngle", PropKind::Float),
        ]);
        let cut_ty = define_struct(&mut vm.space, "Engine.Object.DirectorTrackCut", &[
            ("Time", PropKind::Float),
            ("TransitionTime", PropKind::Float),
            ("TargetCamGroup", PropKind::Name),
        ]);
        let dir_track_cls = define_class(&mut vm.space, "Engine.InterpTrackDirector", Some(obj_cls), &[
            ("CutTrack", PropKind::Array(Box::new(PropKind::Struct(cut_ty)))),
        ]);
        let fprop_cls = define_class(&mut vm.space, "Engine.InterpTrackFloatProp", Some(obj_cls), &[
            ("PropertyName", PropKind::Name),
            ("FloatTrack", PropKind::Struct(s.fcv_ty)),
        ]);

        // Two synthetic cameras: CameraA (FOV 50 -> 30, X 100 -> 200) and CameraB (FOV 50 -> 45, X 500 -> 600).
        let cam_a = vm.space.alloc(cam_cls, "SynthCamA", None, Origin::Runtime).unwrap();
        set_prop(&mut vm, cam_a, "Location", mk_vec(&s, [0.0; 3]));
        set_prop(&mut vm, cam_a, "Rotation", mk_rot(&s, Rotator::new(0, 0, 0)));
        set_prop(&mut vm, cam_a, "FOVAngle", Value::Float(90.0));

        let cam_b = vm.space.alloc(cam_cls, "SynthCamB", None, Origin::Runtime).unwrap();
        set_prop(&mut vm, cam_b, "Location", mk_vec(&s, [0.0; 3]));
        set_prop(&mut vm, cam_b, "Rotation", mk_rot(&s, Rotator::new(0, 0, 0)));
        set_prop(&mut vm, cam_b, "FOVAngle", Value::Float(90.0));

        // Director track cuts to "Camera" at t=0.0, then to "Camera2" at t=3.0 (transition 0.25s).
        let cam_name = vm.space.names.intern("Camera");
        let cam2_name = vm.space.names.intern("Camera2");
        let dir_t = vm.space.alloc(dir_track_cls, "Dir_Cuts", None, Origin::Runtime).unwrap();
        let cut1 = Value::structure(cut_ty, vec![Value::Float(0.0), Value::Float(0.0), Value::Name(cam_name)]);
        let cut2 = Value::structure(cut_ty, vec![Value::Float(3.0), Value::Float(0.25), Value::Name(cam2_name)]);
        set_prop(&mut vm, dir_t, "CutTrack", Value::array(vec![cut1, cut2]));

        let fade_t = vm.space.alloc(s.fade_cls, "Dir_Fade", None, Origin::Runtime).unwrap();
        set_prop(&mut vm, fade_t, "FloatTrack", mk_fcurve(&s, &[(0.0, 0.8, 0), (4.0, 0.0, 0)]));
        let cs_t = vm.space.alloc(s.color_scale_cls, "Dir_ColorScale", None, Origin::Runtime).unwrap();
        set_prop(
            &mut vm,
            cs_t,
            "VectorTrack",
            mk_vcurve(&s, &[(0.0, [1.0, 1.0, 1.0], 2), (3.0, [1.5, 1.25, 0.9], 2)]),
        );
        let dir_grp = vm.space.alloc(s.dir_group_cls, "DirGroup", None, Origin::Runtime).unwrap();
        let dir_name = vm.space.names.intern("DirGroup");
        set_prop(&mut vm, dir_grp, "GroupName", Value::Name(dir_name));
        set_prop(
            &mut vm,
            dir_grp,
            "InterpTracks",
            Value::array(vec![
                Value::Object(Some(dir_t)),
                Value::Object(Some(fade_t)),
                Value::Object(Some(cs_t)),
            ]),
        );

        let fov_prop_name = vm.space.names.intern("FOVAngle");
        // Camera group (index 1, AFTER DirGroup to verify post-update pose & FOV sampling!).
        let move_a = vm.space.alloc(s.move_cls, "Move_A", None, Origin::Runtime).unwrap();
        set_prop(&mut vm, move_a, "PosTrack", mk_vcurve(&s, &[(0.0, [100.0, 10.0, 50.0], 0), (2.0, [200.0, 10.0, 50.0], 0)]));
        set_prop(&mut vm, move_a, "EulerTrack", mk_vcurve(&s, &[(0.0, [0.0, 0.0, 90.0], 0)]));
        set_prop(&mut vm, move_a, "MoveFrame", Value::Byte(0));
        set_prop(&mut vm, move_a, "RotMode", Value::Byte(0));
        let fov_a = vm.space.alloc(fprop_cls, "Fov_A", None, Origin::Runtime).unwrap();
        set_prop(&mut vm, fov_a, "PropertyName", Value::Name(fov_prop_name));
        set_prop(&mut vm, fov_a, "FloatTrack", mk_fcurve(&s, &[(0.0, 50.0, 0), (2.0, 30.0, 0)]));
        let grp_a = vm.space.alloc(s.group_cls, "Grp_CamA", None, Origin::Runtime).unwrap();
        set_prop(&mut vm, grp_a, "GroupName", Value::Name(cam_name));
        set_prop(&mut vm, grp_a, "InterpTracks", Value::array(vec![Value::Object(Some(move_a)), Value::Object(Some(fov_a))]));

        // Camera2 group (index 2).
        let move_b = vm.space.alloc(s.move_cls, "Move_B", None, Origin::Runtime).unwrap();
        set_prop(&mut vm, move_b, "PosTrack", mk_vcurve(&s, &[(3.0, [500.0, -40.0, 180.0], 0), (5.0, [600.0, -40.0, 180.0], 0)]));
        set_prop(&mut vm, move_b, "EulerTrack", mk_vcurve(&s, &[(3.0, [0.0, 0.0, 180.0], 0)]));
        set_prop(&mut vm, move_b, "MoveFrame", Value::Byte(0));
        set_prop(&mut vm, move_b, "RotMode", Value::Byte(0));
        let fov_b = vm.space.alloc(fprop_cls, "Fov_B", None, Origin::Runtime).unwrap();
        set_prop(&mut vm, fov_b, "PropertyName", Value::Name(fov_prop_name));
        set_prop(&mut vm, fov_b, "FloatTrack", mk_fcurve(&s, &[(3.0, 50.0, 0), (5.0, 45.0, 0)]));
        let grp_b = vm.space.alloc(s.group_cls, "Grp_CamB", None, Origin::Runtime).unwrap();
        set_prop(&mut vm, grp_b, "GroupName", Value::Name(cam2_name));
        set_prop(&mut vm, grp_b, "InterpTracks", Value::array(vec![Value::Object(Some(move_b)), Value::Object(Some(fov_b))]));

        let data = vm.space.alloc(s.data_cls, "InterpData_Cuts", None, Origin::Runtime).unwrap();
        set_prop(&mut vm, data, "InterpLength", Value::Float(5.0));
        set_prop(
            &mut vm,
            data,
            "InterpGroups",
            Value::array(vec![
                Value::Object(Some(dir_grp)),
                Value::Object(Some(grp_a)),
                Value::Object(Some(grp_b)),
            ]),
        );

        let var_a = vm.space.alloc(s.var_obj_cls, "Var_CamA", None, Origin::Runtime).unwrap();
        set_prop(&mut vm, var_a, "ObjValue", Value::Object(Some(cam_a)));
        let var_b = vm.space.alloc(s.var_obj_cls, "Var_CamB", None, Origin::Runtime).unwrap();
        set_prop(&mut vm, var_b, "ObjValue", Value::Object(Some(cam_b)));

        let op = vm.space.alloc(s.op_cls, "SeqAct_Interp_Cuts", None, Origin::Runtime).unwrap();
        set_prop(&mut vm, op, "PlayRate", Value::Float(1.0));
        set_prop(
            &mut vm,
            op,
            "VariableLinks",
            Value::array(vec![
                mk_link(&s, "Data", vec![data]),
                mk_link(&s, "Camera", vec![var_a]),
                mk_link(&s, "Camera2", vec![var_b]),
            ]),
        );

        let mut rt = MatineeRuntime::default();
        rt.register_op(op, Start::AtLoad(vec!["Engine.SeqEvent_LevelLoaded".into()]), 0);
        assert!(rt.active_director_camera_state().is_none());
        rt.activate(&mut vm, op, Input::Play).unwrap();

        // t = 1.0 s -> active cut is CameraA: X=150, FOV=40.0, fade=0.6, color_scale=[1,1,1].
        rt.tick(&mut vm, 1.0).unwrap();
        let st1 = rt.active_director_camera_state().expect("Camera cut active at t=1.0");
        assert_eq!(st1.view_target, cam_a);
        assert_eq!(st1.camera_group, "Camera");
        assert!((st1.location[0] - 150.0).abs() < 1e-3, "loc={:?}", st1.location);
        assert!((st1.location[1] - 10.0).abs() < 1e-3, "loc={:?}", st1.location);
        assert!((st1.location[2] - 50.0).abs() < 1e-3, "loc={:?}", st1.location);
        assert!((st1.rotation.yaw - 16384).abs() <= 2, "rot={:?}", st1.rotation);
        assert!((st1.fov_angle_deg.unwrap() - 40.0).abs() < 1e-3, "fov={:?}", st1.fov_angle_deg);
        assert!((st1.fade_alpha.unwrap() - 0.6).abs() < 1e-3, "fade={:?}", st1.fade_alpha);
        assert_eq!(st1.color_scale, Some([1.0, 1.0, 1.0]));

        // t = 4.0 s -> director cuts to Camera2 (CameraB): X=550, FOV=47.5, fade=0.0, color_scale=[1.5,1.25,0.9].
        rt.tick(&mut vm, 3.0).unwrap();
        let st2 = rt.active_director_camera_state().expect("Camera2 cut active at t=4.0");
        assert_eq!(st2.view_target, cam_b);
        assert_eq!(st2.camera_group, "Camera2");
        assert!((st2.transition_time - 0.25).abs() < 1e-5);
        assert!((st2.location[0] - 550.0).abs() < 1e-3, "loc={:?}", st2.location);
        assert!((st2.location[1] - (-40.0)).abs() < 1e-3, "loc={:?}", st2.location);
        assert!((st2.location[2] - 180.0).abs() < 1e-3, "loc={:?}", st2.location);
        assert!((st2.fov_angle_deg.unwrap() - 47.5).abs() < 1e-3, "fov={:?}", st2.fov_angle_deg);
        assert!((st2.fade_alpha.unwrap() - 0.0).abs() < 1e-3, "fade={:?}", st2.fade_alpha);
        assert_eq!(st2.color_scale, Some([1.5, 1.25, 0.9]));

        // Advance past end (t = 5.0 s -> playing=false), then tick once more to deactivate -> None.
        rt.tick(&mut vm, 1.5).unwrap();
        let st_end = rt.active_director_camera_state().expect("final frame Camera2");
        assert!((st_end.fov_angle_deg.unwrap() - 45.0).abs() < 1e-3);
        rt.tick(&mut vm, 0.1).unwrap();
        assert!(rt.active_director_camera_state().is_none(), "deactivated op must clear director camera state");
    }
}
