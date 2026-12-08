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

use ow_core::{DetMap, DetSet, NotYet, ParityMode};
use ow_core::units::Rotator;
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

/// One instantiated track inside a [`GroupInst`].
#[derive(Debug, Clone, PartialEq)]
pub enum TrackInst {
    Move(track::MoveTrackInst),
    Event(track::EventTrackInst),
    Visibility(track::VisibilityTrackInst),
    Toggle(track::ToggleTrackInst),
    FloatProp(FloatPropInst),
    VectorProp(VectorPropInst),
    ColorProp(ColorPropInst),
    Director(track::DirectorTrackInst),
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

/// Host-side clean-room `SeqAct_Interp` runtime (`ParityMode::Off` only; `NATIVE_KISMET_MATINEE.md`).
#[derive(Debug, Clone, Default)]
pub struct MatineeRuntime {
    ops: DetMap<ObjRef, OpRuntime>,
    op_order: Vec<ObjRef>,
    graph_complete: bool,
    graph_incomplete_reason: Option<String>,
    initialized_load_ops: bool,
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
        MatineeRuntime { ops, op_order, graph_complete, graph_incomplete_reason, initialized_load_ops: false }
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

    /// Checks whether all ops binding an interpolating actor are managed by this runtime (write-free).
    /// Returns `Ok(true)` if any binding op is active/pending-at-load, `Ok(false)` if all are inactive, or
    /// `Err(NotYet)` if the graph is incomplete, an op is unmanaged, or an unmanaged op is already marked `bIsPlaying`.
    pub fn check_actor_ops(&self, vm: &Vm, class: &str, ops: &DetSet<ObjRef>) -> Result<bool, NotYet> {
        if !self.graph_complete {
            let why = self.graph_incomplete_reason.as_deref().unwrap_or("unknown");
            return Err(NotYet::not_read(
                format!("how the Matinee op binding an interpolating {class} starts: the Kismet graph is incomplete ({why})"),
                KISMET_RECORD,
            ));
        }
        let mut any_active = false;
        for &op in ops {
            let Some(state) = self.ops.get(&op) else {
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
        let result = activate_inactive(vm, entry, input);
        result.map_err(|e| mark.mark_all(vm, e))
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
        if !self.initialized_load_ops {
            self.initialized_load_ops = true;
            let order = self.op_order.clone();
            for op in order {
                let pending = self.ops.get(&op).is_some_and(|s| s.pending_at_load);
                if !pending {
                    continue;
                }
                let raw_idx = self.ops[&op].load_input_idx;
                let input = Input::from_index(raw_idx).ok_or_else(|| {
                    NotYet::not_read(
                        format!("SeqAct_Interp level-load activation with unknown InputLinkIdx {raw_idx}"),
                        KISMET_RECORD,
                    )
                })?;
                self.activate(vm, op, input)?;
            }
        }
        let order = self.op_order.clone();
        for op in order {
            let Some(state) = self.ops.get_mut(&op) else {
                continue;
            };
            if !state.active {
                continue;
            }
            update_op(vm, state, dt)?;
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

fn read_op_snapshot(space: &ObjectSpace, op: ObjRef, fallback_position: f32) -> Result<OpSnapshot, VmError> {
    let bad = |e: String| NotYet::not_read(format!("SeqAct_Interp property validation failed: {e}"), KISMET_RECORD);
    if opt_scalar_bool(space, op, "bIsSkipped", false).map_err(&bad)? {
        return Err(NotYet::not_read("SeqAct_Interp with bIsSkipped set", KISMET_RECORD).into());
    }
    if opt_scalar_bool(space, op, "bInterpForPathBuilding", false).map_err(&bad)? {
        return Err(NotYet::not_read("SeqAct_Interp with bInterpForPathBuilding set", KISMET_RECORD).into());
    }
    let position = opt_scalar_float(space, op, "Position", fallback_position).map_err(&bad)?;
    let play_rate = opt_scalar_float(space, op, "PlayRate", 1.0).map_err(&bad)?;
    if play_rate < 0.0 {
        return Err(NotYet::not_read("SeqAct_Interp with negative PlayRate", KISMET_RECORD).into());
    }
    let force_start_position = opt_scalar_float(space, op, "ForceStartPosition", 0.0).map_err(&bad)?;
    Ok(OpSnapshot {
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
    })
}

/// Loads and validates `InterpData`, all non-folder `InterpGroups`, their tracks, and bound group actors for `op`
/// (`NATIVE_KISMET_MATINEE.md`, "InitInterp"). Fails before any heap write to `op` or any actor.
fn build_group_instances(
    vm: &mut Vm,
    op: ObjRef,
    start_position: f32,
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

    // Resolve InterpData and map group descriptions -> bound actor (from SeqVar_Object.ObjValue).
    let mut interp_data: Option<ObjRef> = None;
    let mut group_actors: Vec<(String, ObjRef)> = Vec::new();
    for (desc, vars) in link_entries {
        for var in vars {
            vm.defs.ensure_loaded(&mut vm.space, var)?;
            let class = ow_attr::eval::class_path(&vm.space, var);
            if class == INTERP_DATA_CLASS || class.ends_with(".InterpData") {
                if interp_data.is_none() {
                    interp_data = Some(var);
                }
                continue;
            }
            if class == super::OBJECT_VARIABLE_CLASS {
                if let Some((&Value::Object(Some(actor)), decl)) = scalar_prop_opt(&vm.space, var, "ObjValue")
                    .map_err(|e| NotYet::not_read(format!("SeqVar_Object.ObjValue: {e}"), KISMET_RECORD))?
                    && matches!(decl.kind, PropKind::Object { .. })
                {
                    group_actors.push((desc.clone(), actor));
                }
            } else if !super::NO_ACTOR_VARIABLES.contains(&class.as_str()) {
                return Err(NotYet::not_read(
                    format!("SeqAct_Interp linked variable of unread class {class}"),
                    KISMET_RECORD,
                )
                .into());
            }
        }
    }

    let Some(data_ref) = interp_data else {
        return Ok((None, 0.0, Vec::new(), Vec::new()));
    };

    let length = opt_scalar_float(&vm.space, data_ref, "InterpLength", 0.0)
        .map_err(|e| NotYet::not_read(format!("InterpData.InterpLength: {e}"), KISMET_RECORD))?;
    if length < 0.0 {
        return Err(NotYet::not_read("InterpData with negative InterpLength", KISMET_RECORD).into());
    }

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

        // Resolve director group vs normal group actor bindings (§5.7).
        let director_class = vm.space.classes.by_path(DIRECTOR_GROUP_CLASS);
        let is_director_group = g_class_path == DIRECTOR_GROUP_CLASS
            || director_class.is_some_and(|dc| vm.space.classes.is_child_of(g_class_id, dc));

        let bound_actors: Vec<Option<ObjRef>> = if is_director_group {
            let attached_name = match scalar_prop_opt(&vm.space, g, "AttachedGroupName")
                .map_err(|e| NotYet::not_read(format!("InterpGroupDirector.AttachedGroupName: {e}"), track::TICK1_RECORD))?
            {
                Some((v, _)) => text_of(vm, v).filter(|s| !s.is_empty() && s != "None"),
                None => None,
            };
            let pcs = resolve_director_players(vm, attached_name.as_deref(), &group_actors)?;
            // On AtLoad before any PlayerController joins, no InterpGroupInstDirector is bound (§5.7).
            pcs.into_iter().map(Some).collect()
        } else {
            let actor = group_actors
                .iter()
                .find(|(desc, _)| desc.eq_ignore_ascii_case(&group_name))
                .map(|(_, a)| *a);
            vec![actor]
        };

        for actor in bound_actors {
            let mut tracks = Vec::new();
            for &t in &track_refs {
                vm.defs.ensure_loaded(&mut vm.space, t)?;
                let gate = track::read_track_gate(&vm.space, t)?;
                if gate.skipped_by_group() {
                    continue;
                }
                let bound = instantiate_track(vm, t, gate, actor, start_position, &mut presentation_tracks)?;
                tracks.push(bound);
            }
            groups.push(GroupInst { group_name: group_name.clone(), actor, run_on_last_frame, tracks });
        }
    }
    Ok((Some(data_ref), length, groups, presentation_tracks))
}

fn is_class_or_child(space: &ObjectSpace, class_id: ow_object::ids::ClassId, class_path: &str, target: &str) -> bool {
    class_path == target || space.classes.by_path(target).is_some_and(|c| space.classes.is_child_of(class_id, c))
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
) -> Result<BoundTrack, VmError> {
    let t_class_id = vm.space.heap.get(t)?.class;
    let t_class_path = ow_attr::eval::class_path(&vm.space, t);
    let leaf = t_class_path.rsplit('.').next().unwrap_or_default();

    if is_class_or_child(&vm.space, t_class_id, &t_class_path, MOVE_TRACK_CLASS) {
        let parsed = track::read_move(&vm.space, t)?;
        let inst = match actor {
            Some(a) if !vm.space.heap.get(a)?.destroyed => {
                let (loc, rot) = transform(&vm.space, a).map_err(|why| {
                    NotYet::not_read(format!("Matinee group actor transform unreadable: {why}"), KISMET_RECORD)
                })?;
                let _ = plan_attached_updates(vm, a, loc, rot)?;
                let base = read_base_transform(&vm.space, a)?;
                parsed.init_inst(start_position, loc, rot, base)?
            }
            _ => track::MoveTrackInst { track: parsed, initial: track::RigidTransform::IDENTITY },
        };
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
    // Pure rendering/audio presentation tracks (§5.4, §5.5): LayerAbsent headless no-ops (no gameplay state).
    if is_class_or_child(&vm.space, t_class_id, &t_class_path, FLOAT_MAT_PARAM_TRACK_CLASS)
        || is_class_or_child(&vm.space, t_class_id, &t_class_path, VECTOR_MAT_PARAM_TRACK_CLASS)
        || is_class_or_child(&vm.space, t_class_id, &t_class_path, AK_EVENT_TRACK_CLASS)
        || leaf.eq_ignore_ascii_case("InterpTrackAkEvent")
    {
        presentation_tracks.push(t_class_path.clone());
        return Ok(BoundTrack { gate, inst: TrackInst::PresentationNoOp(t_class_path) });
    }
    // Mixed animation presentation track (§5.6): refuse bEnableRootMotion as LayerAbsent; standard ambient playback
    // without root motion is animation presentation (LayerAbsent headless no-op).
    if is_class_or_child(&vm.space, t_class_id, &t_class_path, ANIM_CONTROL_TRACK_CLASS) {
        let root_motion = opt_scalar_bool(&vm.space, t, "bEnableRootMotion", false)
            .map_err(|e| NotYet::not_read(format!("InterpTrackAnimControl.bEnableRootMotion: {e}"), track::TICK1_RECORD))?;
        if root_motion && actor.is_some() {
            return Err(NotYet::layer_absent(
                "InterpTrackAnimControl with bEnableRootMotion set",
                "skeletal animation root-motion layer",
                track::TICK1_RECORD,
            )
            .into());
        }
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

fn activate_inactive(vm: &mut Vm, state: &mut OpRuntime, input: Input) -> Result<(), VmError> {
    let snap = read_op_snapshot(&vm.space, state.op, state.position)?;
    // Rewind Position to 0 BEFORE building group instances when Play arrives with bRewindOnPlay
    // (NATIVE_KISMET_MATINEE.md, lines 59-60).
    let start_pos = if input == Input::Play && snap.rewind_on_play && (!snap.playing || snap.rewind_if_already_playing) {
        0.0
    } else {
        snap.position
    };
    let (interp_data, interp_length, groups, presentation_tracks) = build_group_instances(vm, state.op, start_pos)?;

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
            run_play_action(vm, state)?;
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
            update_interp(vm, state, state.interp_length, true, true)?;
            state.playing = false;
            state.paused = false;
        }
        Input::Stop | Input::Pause => {}
    }

    sync_op_to_heap(vm, state)?;
    Ok(())
}

/// The "Play" action (`NATIVE_KISMET_MATINEE.md`, lines 92-95).
fn run_play_action(vm: &mut Vm, state: &mut OpRuntime) -> Result<(), VmError> {
    if state.force_start_pos && !state.playing {
        update_interp(vm, state, state.force_start_position, true, false)?;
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
                    if let TrackInst::Move(m) = &mut t.inst {
                        m.rebaseline(loc, rot, base)?;
                    }
                }
            }
        }
        update_interp(vm, state, 0.0, true, false)?;
    }
    state.playing = true;
    state.paused = false;
    state.reverse = false;
    Ok(())
}

/// `SeqAct_Interp::UpdateOp` (`NATIVE_KISMET_MATINEE.md`, lines 77-97).
fn update_op(vm: &mut Vm, state: &mut OpRuntime, dt: f32) -> Result<(), VmError> {
    if state.skip_next_update {
        state.skip_next_update = false;
        sync_op_to_heap(vm, state)?;
        return Ok(());
    }
    let inputs = state.pending_inputs;
    if state.playing && inputs[Input::Pause.index()] {
        state.paused = !state.paused;
    } else if inputs[Input::Play.index()] {
        run_play_action(vm, state)?;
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
    step_interp(vm, state, dt)?;
    sync_op_to_heap(vm, state)?;
    Ok(())
}

/// `SeqAct_Interp::StepInterp` (`NATIVE_KISMET_MATINEE.md`, lines 99-110).
fn step_interp(vm: &mut Vm, state: &mut OpRuntime, dt: f32) -> Result<(), VmError> {
    if !state.playing || state.paused || state.interp_data.is_none() {
        return Ok(());
    }
    let length = state.interp_length;
    let delta = state.play_rate * dt;
    if !delta.is_finite() {
        return Err(VmError::Script {
            function: "SeqAct_Interp::StepInterp".into(),
            message: "PlayRate * DeltaTime is not finite".into(),
        });
    }
    if !state.reverse {
        let new_pos = state.position + delta;
        if new_pos <= length {
            update_interp(vm, state, new_pos, false, false)?;
        } else if !state.looping {
            update_interp(vm, state, length, false, false)?;
            state.playing = false;
            state.paused = false;
        } else {
            update_interp(vm, state, length, false, false)?;
            update_interp(vm, state, 0.0, true, false)?;
            if length > 0.0 {
                let rem = new_pos.rem_euclid(length);
                let wrapped = if rem.is_finite() { rem.clamp(0.0, length) } else { 0.0 };
                update_interp(vm, state, wrapped, false, false)?;
            }
        }
    } else {
        let new_pos = state.position - delta;
        if new_pos >= 0.0 {
            update_interp(vm, state, new_pos, false, false)?;
        } else if !state.looping {
            update_interp(vm, state, 0.0, false, false)?;
            state.playing = false;
            state.paused = false;
        } else {
            update_interp(vm, state, 0.0, false, false)?;
            update_interp(vm, state, length, true, false)?;
            if length > 0.0 {
                let rem = new_pos.rem_euclid(length);
                let wrapped = if rem.is_finite() { rem.clamp(0.0, length) } else { 0.0 };
                update_interp(vm, state, wrapped, false, false)?;
            }
        }
    }
    Ok(())
}

/// `SeqAct_Interp::UpdateInterp` (`NATIVE_KISMET_MATINEE.md`, lines 111-116).
fn update_interp(
    vm: &mut Vm,
    state: &mut OpRuntime,
    new_pos: f32,
    jump: bool,
    last_frame_only: bool,
) -> Result<(), VmError> {
    let length = state.interp_length;
    let clamped = new_pos.clamp(0.0, length);

    // Drop group instances whose actor has been destroyed (NATIVE_KISMET_MATINEE.md, line 113).
    state.groups.retain(|g| match g.actor {
        Some(a) => vm.space.heap.get(a).is_ok_and(|o| !o.destroyed),
        None => true,
    });

    // Order groups so a group whose actor has `Base` equal to another group's actor updates after it (line 112).
    let order = group_update_order(&vm.space, &state.groups);

    // Collect enabled output link descriptions on `state.op` for InterpTrackEvent firing.
    let enabled_outputs = enabled_output_descs(vm, state.op);
    // Snapshot group names -> actors for InterpTrackDirector cut resolution (§5.7).
    let group_actors_snapshot: Vec<(String, Option<ObjRef>)> =
        state.groups.iter().map(|g| (g.group_name.clone(), g.actor)).collect();

    for idx in order {
        let g = &mut state.groups[idx];
        if last_frame_only && !g.run_on_last_frame {
            continue;
        }
        let actor = g.actor;
        let group_name = g.group_name.clone();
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
                    let base = read_base_transform(&vm.space, actor)?;
                    let (new_loc, new_rot) = move_inst.eval_pose(clamped, current_rot, base)?;
                    let effective_rot = if move_inst.track.rot_mode == track::RotMode::Ignore {
                        current_rot
                    } else {
                        new_rot
                    };
                    let attached_updates = plan_attached_updates(vm, actor, new_loc, effective_rot)?;
                    write_actor_pose(&mut vm.space, actor, new_loc, new_rot, move_inst.track.rot_mode)?;
                    apply_attached_updates(&mut vm.space, &attached_updates)?;
                }
                TrackInst::Event(event_inst) => {
                    let fired = event_inst.eval_step(clamped, length, state.reverse, state.playing, jump);
                    for name in fired {
                        if enabled_outputs.iter().any(|desc| desc == &name) {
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
                    let Some(pc) = actor else { continue };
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
                    let (cut_group, transition_time) = dir_inst.track.cut_at_time(clamped, &group_name);
                    let cut_target = group_actors_snapshot
                        .iter()
                        .find(|(name, _)| name.eq_ignore_ascii_case(&cut_group))
                        .and_then(|(_, a)| *a)
                        .filter(|&a| vm.space.heap.get(a).is_ok_and(|o| !o.destroyed));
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
                TrackInst::PresentationNoOp(_) => {}
            }
        }
    }
    state.position = clamped;
    Ok(())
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
        if state.position >= DEACTIVATE_EPSILON {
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
