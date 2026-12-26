//! Owner: lane STORY-B1 (`lane/story-b1-live-kismet-story-runner`; extended by WD-9
//! `lane/wd-9-fast-travel-arrival-kismet`). Live Kismet / Matinee story
//! sequence runner for early-game Borderlands 2 campaign events, bridging cooked UE3 Kismet graphs
//! extracted from installed map `.upk` packages and clean-room early-game story sequences into
//! `ow-host --play`.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon).
//!
//! # Design & Verification Status
//! - **Cooked map Kismet graph extractor ([`extract_map_kismet_graph`])**: reads `Sequence`,
//!   `SeqEvent_LevelLoaded`, `SeqEvent_Touch` / `TriggerVolume`, `SeqAct_Gate`, `SeqAct_Delay`,
//!   `SeqAct_Interp` (Matinee), `SeqAct_ToggleHidden`, `SeqAct_Teleport`, `SeqAct_ActivateRemoteEvent`,
//!   `SeqEvent_RemoteEvent`, `WillowSeqAct_Mission*` / `SeqAct_UpdateMission*`, and
//!   `SeqAct_PlayDialog*` / `WillowSeqAct_PlayDialog*` exports together with their `OutputLinks` and
//!   `VariableLinks` via `ow_package::props::read_tagged`. Uses only the existing `PropertyPrefix`
//!   offsets (zero invented offsets) with clean fallback when a property is absent or raw.
//! - **Live execution engine ([`StoryKismetRunner`])**: deterministic, NaN/Inf-safe, strictly bounded
//!   per-tick impulse evaluator (`MAX_KISMET_STEPS_PER_TICK`) using `ow_core::DetMap` / `DetSet`.
//! - **Early-game & hub stand-in graphs ([`build_early_game_kismet_graph`],
//!   [`build_southern_shelf_kismet_graph_with_anchors`], [`build_sanctuary_kismet_graph_with_anchors`])**:
//!   clean-room host stand-in event graphs for `GlacialIntro_P` / `Glacial_P` (Windshear Waste),
//!   `SouthernShelf_P` (Southern Shelf / Liar's Berg / Boom & Bewm / Captain Flynt / Claptrap ferry),
//!   `Ice_P` (Three Horns Divide), and `Sanctuary_P` (Firing Range / Marcus intro gate / Fast Travel
//!   plaza / Moxxi / Zed / Crazy Earl). All default anchor coordinates, trigger extents, own-words
//!   subtitles, and timing constants in those stand-in graphs are **UNVERIFIED** against the running
//!   game (AGENTS.md rules 1 and 7); zero verbatim game text, real map coordinates, or payloads appear
//!   in this file.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};

use ow_core::{DetMap, DetSet};
use ow_object::prefix::PropertyPrefix;
use ow_package::package::Package;
use ow_package::props::{self, ArrayScope, ArrayTyper, ElementType, NoArrayTypes, PropEntry, PropValue};

/// Maximum number of Kismet nodes admitted into a single [`MapKismetGraph`].
pub const MAX_KISMET_NODES: usize = 2048;

/// Maximum number of trigger volumes extracted into a single [`MapKismetGraph`].
pub const MAX_TRIGGER_VOLUMES: usize = 256;

/// Maximum number of Matinee tracks extracted into a single [`MapKismetGraph`].
pub const MAX_MATINEE_TRACKS: usize = 128;

/// Maximum outgoing edges extracted per Kismet node (`UNVERIFIED` host extraction cap).
pub const MAX_EDGES_PER_NODE: usize = 128;

/// Maximum total directed edges extracted across one [`MapKismetGraph`] (`UNVERIFIED` host extraction cap).
pub const MAX_KISMET_EDGES: usize = 8192;

/// Maximum variable link labels extracted per Kismet node (`UNVERIFIED` host extraction cap).
pub const MAX_VAR_LINKS_PER_NODE: usize = 64;

/// Maximum keyframes extracted per Matinee track (`UNVERIFIED` host extraction cap).
pub const MAX_MATINEE_KEYFRAMES: usize = 256;

/// Canonical First-Hour Borderlands 2 campaign map stems audited by [`audit_first_hour_kismet_graphs`].
pub const FIRST_HOUR_MAPS: [&str; 4] = ["Glacial_P", "SouthernShelf_P", "Ice_P", "Sanctuary_P"];

/// Maximum Kismet impulse evaluations permitted in a single [`StoryKismetRunner::step`] call.
/// Prevents infinite loops in cyclic Kismet graphs.
pub const MAX_KISMET_STEPS_PER_TICK: usize = 256;

/// Recommended maximum causal chain depth for a single Kismet impulse wave (`UNVERIFIED` host
/// cycle-protection cap; opt in via [`StoryKismetRunner::with_default_chain_depth_cap`] or
/// [`StoryKismetRunner::set_max_chain_depth`]).
///
/// [`StoryKismetRunner::new`] defaults `max_chain_depth` to [`MAX_KISMET_STEPS_PER_TICK`] so
/// existing step-budget cycle tests retain exact backward-compatible step counts.
pub const MAX_KISMET_CHAIN_DEPTH: usize = 64;

/// Hard upper bound on queued impulses inside a single [`StoryKismetRunner::step`] call to bound
/// memory growth on pathological fan-out cycles (`UNVERIFIED` host safety cap; lane WD-9).
pub const MAX_KISMET_QUEUE_PER_TICK: usize = MAX_KISMET_STEPS_PER_TICK * 8;

/// Maximum single-step delta time (seconds) accepted before clamping, preventing runaway timers
/// on pathological finite deltas (`UNVERIFIED` host safety bound).
pub const MAX_STEP_DT_SEC: f32 = 60.0;

/// Default half-extents (uu) assigned to an extracted `TriggerVolume` / `SeqEvent_Touch` when its
/// collision/brush bounds cannot be decoded from properties (`UNVERIFIED` host stand-in).
pub const DEFAULT_TRIGGER_HALF_EXTENTS_UU: [f32; 3] = [180.0, 180.0, 150.0];

/// UE3 `SeqAct_Gate` standard input pin indices.
pub const GATE_INPUT_IN: usize = 0;
pub const GATE_INPUT_OPEN: usize = 1;
pub const GATE_INPUT_CLOSE: usize = 2;
pub const GATE_INPUT_TOGGLE: usize = 3;

/// UE3 `SeqAct_Delay` standard input pin indices.
pub const DELAY_INPUT_START: usize = 0;
pub const DELAY_INPUT_STOP: usize = 1;

/// UE3 `SeqAct_Interp` (Matinee) standard input pin indices.
pub const MATINEE_INPUT_PLAY: usize = 0;
pub const MATINEE_INPUT_REVERSE: usize = 1;
pub const MATINEE_INPUT_STOP: usize = 2;

/// Counter node input pin indices (`UNVERIFIED` host stand-in).
pub const COUNTER_INPUT_INCREMENT: usize = 0;
pub const COUNTER_INPUT_RESET: usize = 1;

/// UE3 `SeqAct_Toggle` standard input pin indices (`0 = TurnOn`, `1 = TurnOff`, `2 = Toggle`;
/// `UNVERIFIED` host mapping; lane WD-9).
pub const TOGGLE_INPUT_ON: usize = 0;
pub const TOGGLE_INPUT_OFF: usize = 1;
pub const TOGGLE_INPUT_TOGGLE: usize = 2;

/// UE3 `SeqAct_ToggleHidden` standard input pin indices (`0 = Hide`, `1 = UnHide`, `2 = Toggle`;
/// `UNVERIFIED` host mapping; lane WD-9).
pub const TOGGLE_HIDDEN_INPUT_HIDE: usize = 0;
pub const TOGGLE_HIDDEN_INPUT_UNHIDE: usize = 1;
pub const TOGGLE_HIDDEN_INPUT_TOGGLE: usize = 2;

/// Stable node identifier within a [`MapKismetGraph`].
pub type NodeId = u32;

// ------------------------------------------------------------------------------------------------
// Graph data model
// ------------------------------------------------------------------------------------------------

/// One directed link from an output pin of a [`KismetNode`] to an input pin of another node.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct KismetOutputEdge {
    /// Output pin index on the source node (`0` = primary output / `Out` / `Finished`).
    pub output_idx: usize,
    /// Target node ID in [`MapKismetGraph::nodes`].
    pub target_node: NodeId,
    /// Target input pin index (e.g. [`GATE_INPUT_IN`], [`GATE_INPUT_OPEN`], [`GATE_INPUT_TOGGLE`]).
    pub target_input: usize,
    /// Optional per-link activation delay in seconds (`ActivateDelay`).
    pub delay_sec: f32,
}

impl KismetOutputEdge {
    /// Convenience constructor for an immediate link from output `0` to `target_node` input `0`.
    pub const fn to(target_node: NodeId) -> Self {
        Self {
            output_idx: 0,
            target_node,
            target_input: 0,
            delay_sec: 0.0,
        }
    }

    /// Convenience constructor targeting a specific input pin on `target_node`.
    pub const fn to_input(target_node: NodeId, target_input: usize) -> Self {
        Self {
            output_idx: 0,
            target_node,
            target_input,
            delay_sec: 0.0,
        }
    }

    /// Convenience constructor specifying source output pin, target node, target input pin, and delay.
    pub const fn new(output_idx: usize, target_node: NodeId, target_input: usize, delay_sec: f32) -> Self {
        Self {
            output_idx,
            target_node,
            target_input,
            delay_sec,
        }
    }
}

/// One spatial trigger volume associated with a `SeqEvent_Touch` / `TriggerVolume`.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct StoryTriggerVolume {
    pub volume_id: String,
    pub center: [f32; 3],
    pub half_extents: [f32; 3],
    pub once_only: bool,
}

impl StoryTriggerVolume {
    pub fn new(
        volume_id: impl Into<String>,
        center: [f32; 3],
        half_extents: [f32; 3],
        once_only: bool,
    ) -> Self {
        Self {
            volume_id: volume_id.into(),
            center,
            half_extents,
            once_only,
        }
    }

    /// Returns true when `point` is finite and lies inside this trigger AABB.
    pub fn contains_point(&self, point: [f32; 3]) -> bool {
        if !is_finite_vec3(point) || !is_finite_vec3(self.center) || !is_finite_vec3(self.half_extents) {
            return false;
        }
        for i in 0..3 {
            let ext = self.half_extents[i];
            if ext < 0.0 {
                return false;
            }
            if (point[i] - self.center[i]).abs() > ext {
                return false;
            }
        }
        true
    }
}

/// One pose keyframe along a Matinee actor/door/lift/NPC path.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MatineeKeyframe {
    /// Timestamp along the track in seconds.
    pub time_sec: f32,
    /// World-space position `[x, y, z]` in Unreal Units (uu).
    pub pos: [f32; 3],
    /// Facing yaw in degrees.
    pub yaw_deg: f32,
}

impl MatineeKeyframe {
    pub const fn new(time_sec: f32, pos: [f32; 3], yaw_deg: f32) -> Self {
        Self {
            time_sec,
            pos,
            yaw_deg,
        }
    }
}

/// One Matinee interpolation track describing an actor's waypoint path over time.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct StoryMatineeTrack {
    pub track_id: String,
    pub actor_tag: String,
    pub keyframes: Vec<MatineeKeyframe>,
    pub duration_sec: f32,
}

impl StoryMatineeTrack {
    pub fn new(
        track_id: impl Into<String>,
        actor_tag: impl Into<String>,
        keyframes: Vec<MatineeKeyframe>,
        duration_sec: f32,
    ) -> Self {
        Self {
            track_id: track_id.into(),
            actor_tag: actor_tag.into(),
            keyframes,
            duration_sec,
        }
    }

    /// Evaluates `[pos, yaw_deg]` at `time_sec` by linearly interpolating position and shortest-arc
    /// interpolating yaw between surrounding keyframes. Returns `None` when no finite keyframes exist.
    pub fn sample(&self, time_sec: f32) -> Option<([f32; 3], f32)> {
        sample_matinee_keyframes(&self.keyframes, time_sec)
    }
}

/// Commands emitted by [`StoryKismetRunner::step`] for `ow-host --play` subsystems (doors, dialog,
/// world discovery banners, mission tracker, Chapter 1 HUD bootup, encounter director, story actors,
/// and boss intro cards).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub enum StoryKismetCommand {
    UnlockDoor {
        tag: String,
    },
    SetDoorOpen {
        tag: String,
        open: bool,
    },
    PlayDialog {
        speaker: String,
        line_key: String,
        subtitle: String,
        portrait_hint: String,
        is_echo: bool,
    },
    ShowWorldDiscovery {
        area_name: String,
        is_first: bool,
    },
    AdvanceMission {
        mission_id: String,
        objective_id: String,
    },
    /// Triggers the Chapter 1 Claptrap ECHO HUD digistruct bootup sequence (`UNVERIFIED`).
    TriggerHudBootup,
    SpawnEncounterWave {
        wave_tag: String,
        enemy_kind: String,
        count: u32,
        origin: [f32; 3],
    },
    MoveStoryActor {
        actor_tag: String,
        pos: [f32; 3],
        yaw_deg: f32,
    },
    ShowBossIntro {
        boss_name: String,
        subtitle_tag: String,
    },
    /// Opens a door / gate / shutter actor by tag (`UNVERIFIED`; lane WD-9).
    OpenDoor {
        tag: String,
    },
    /// Closes a door / gate / shutter actor by tag (`UNVERIFIED`; lane WD-9).
    CloseDoor {
        tag: String,
    },
    /// Starts or reverses a cooked Matinee sequence whose track has no decoded inline `PosTrack`
    /// keyframes, handing off playback to the host Matinee / animation subsystem (`UNVERIFIED`;
    /// lane WD-9).
    PlayMatinee {
        track_id: String,
        actor_tag: String,
        duration_sec: f32,
        reverse: bool,
    },
    /// Advances a mission objective directly from a cooked objective-update Kismet action
    /// (`UNVERIFIED`; lane WD-9).
    AdvanceObjective {
        mission_id: String,
        objective_id: String,
    },
    /// Sets or clears a named Kismet / story progression flag (`UNVERIFIED`; lane WD-9).
    SetFlag {
        flag: String,
        value: bool,
    },
    /// Enables or disables a zone-transition portal or travel station gateway (`UNVERIFIED`;
    /// lane WD-9).
    EnablePortal {
        portal_tag: String,
        enabled: bool,
    },
    /// Applies a cooked `SeqAct_ToggleHidden` visibility change to `target_tag` (`UNVERIFIED`;
    /// lane WD-9).
    SetActorHidden {
        target_tag: String,
        hidden: bool,
    },
    /// Applies a cooked `SeqAct_Teleport` move of `target_tag` to `destination_tag` (`UNVERIFIED`;
    /// lane WD-9).
    TeleportActor {
        target_tag: String,
        destination_tag: String,
    },
}

impl StoryKismetCommand {
    /// Extracts `(door_tag, open)` uniformly from `OpenDoor`, `CloseDoor`, and `SetDoorOpen`
    /// commands (`UNVERIFIED`; lane WD-9).
    pub fn door_open_state(&self) -> Option<(&str, bool)> {
        match self {
            StoryKismetCommand::OpenDoor { tag } => Some((tag.as_str(), true)),
            StoryKismetCommand::CloseDoor { tag } => Some((tag.as_str(), false)),
            StoryKismetCommand::SetDoorOpen { tag, open } => Some((tag.as_str(), *open)),
            _ => None,
        }
    }

    /// Extracts `(mission_id, objective_id)` uniformly from `AdvanceMission` and
    /// `AdvanceObjective` commands (`UNVERIFIED`; lane WD-9).
    pub fn objective_advance(&self) -> Option<(&str, &str)> {
        match self {
            StoryKismetCommand::AdvanceMission {
                mission_id,
                objective_id,
            }
            | StoryKismetCommand::AdvanceObjective {
                mission_id,
                objective_id,
            } => Some((mission_id.as_str(), objective_id.as_str())),
            _ => None,
        }
    }
}

/// External gameplay / host events fed into [`StoryKismetRunner::step`].
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StoryKismetSignal {
    /// Fires any `RemoteEvent` node listening for `event_name`.
    RemoteEvent(String),
    /// Fires when the player activates an interactive switch, cabinet, fuse box, or socket.
    InteractableActivated { tag: String },
    /// Fires when an enemy belonging to `wave_tag` is defeated.
    EnemyDefeated { wave_tag: String },
    /// Fires when a mission objective completes externally.
    MissionObjectiveCompleted { mission_id: String, objective_id: String },
    /// Directly pulses a node's input pin (host hooks and synthetic tests).
    PulseNode { node_id: NodeId, input_idx: usize },
}

/// Semantic operation performed by one [`KismetNode`].
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub enum KismetNodeKind {
    /// Fires once on the first tick after map load (`SeqEvent_LevelLoaded` / `SeqEvent_LevelStartup`).
    LevelLoaded,
    /// Fires when the player enters the trigger AABB (`SeqEvent_Touch` + `TriggerVolume`).
    TriggerVolumeTouch {
        volume_id: String,
        center: [f32; 3],
        half_extents: [f32; 3],
        once_only: bool,
    },
    /// Fires when a matching [`StoryKismetSignal`] or internal `ActivateRemoteEvent` triggers it.
    RemoteEvent {
        event_name: String,
        once_only: bool,
    },
    /// `SeqAct_Gate`: routes input `0` (`In`) to output `0` (`Out`) only when `open == true`.
    /// Inputs `1` (`Open`), `2` (`Close`), `3` (`Toggle`) update the gate state.
    Gate {
        open: bool,
        auto_close: bool,
    },
    /// `SeqAct_Delay`: accumulates `dt` for `duration_sec`, then fires output `0` (`Finished`).
    Delay {
        duration_sec: f32,
    },
    /// Counts impulses on input `0`; fires output `0` once `current >= target_count`. Input `1` resets.
    Counter {
        target_count: u32,
        current: u32,
    },
    /// `SeqAct_Interp` (Matinee): interpolates `[x, y, z, yaw_deg]` across `keyframes` over `duration_sec`,
    /// emitting [`StoryKismetCommand::MoveStoryActor`] each active tick and firing output `0` on finish.
    MatineeInterp {
        track_id: String,
        actor_tag: String,
        keyframes: Vec<MatineeKeyframe>,
        duration_sec: f32,
    },
    /// Emits a [`StoryKismetCommand`] and immediately forwards the impulse to output `0`.
    EmitCommand(StoryKismetCommand),
    /// `SeqAct_ActivateRemoteEvent`: broadcasts an internal remote event and forwards to output `0`.
    ActivateRemoteEvent {
        event_name: String,
    },
    /// `SeqAct_ToggleHidden`: recorded from cooked UPKs; forwards impulse to output `0`.
    ToggleHidden {
        target_tag: String,
        hidden: bool,
    },
    /// `SeqAct_Teleport`: emits [`StoryKismetCommand::TeleportActor`] and forwards impulse to output `0`.
    Teleport {
        target_tag: String,
        destination_tag: String,
    },
    /// Emits a [`StoryKismetCommand`] at most once per map run (idempotent one-shot latch cleared
    /// by [`StoryKismetRunner::reset_runtime_state`] / [`StoryKismetRunner::rebuild_for_map`];
    /// `UNVERIFIED`; lane WD-9).
    OneShotCommand(StoryKismetCommand),
    /// `SeqAct_Toggle` action supporting `TurnOn` (`0`), `TurnOff` (`1`), and `Toggle` (`2`) input
    /// pins mapped to doors, portals, or story flags (`UNVERIFIED`; lane WD-9).
    ToggleAction {
        target_tag: String,
        target_kind: KismetToggleTargetKind,
        initial_state: bool,
    },
    /// Generic sequence container or extracted pass-through Kismet op (`Sequence`, etc.).
    PassThrough,
}

/// Target semantic category for a [`KismetNodeKind::ToggleAction`] node (`UNVERIFIED`; lane WD-9).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KismetToggleTargetKind {
    Door,
    Portal,
    Flag,
}

/// One node in a [`MapKismetGraph`].
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct KismetNode {
    pub id: NodeId,
    pub name: String,
    pub source_class: String,
    pub kind: KismetNodeKind,
    pub outputs: Vec<KismetOutputEdge>,
    pub variable_links: Vec<String>,
}

impl KismetNode {
    pub fn new(id: NodeId, name: impl Into<String>, source_class: impl Into<String>, kind: KismetNodeKind) -> Self {
        Self {
            id,
            name: name.into(),
            source_class: source_class.into(),
            kind,
            outputs: Vec::new(),
            variable_links: Vec::new(),
        }
    }

    pub fn with_outputs(mut self, outputs: Vec<KismetOutputEdge>) -> Self {
        self.outputs = outputs;
        self
    }
}

/// Extracted or stand-in Kismet graph for one map.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Default)]
pub struct MapKismetGraph {
    pub map_stem: String,
    pub nodes: Vec<KismetNode>,
    pub triggers: Vec<StoryTriggerVolume>,
    pub matinee_tracks: Vec<StoryMatineeTrack>,
    /// True when generated by [`build_early_game_kismet_graph`] (`UNVERIFIED` host stand-in).
    pub is_stand_in: bool,
    /// True when extraction hit a safety cap (`MAX_KISMET_NODES`, `MAX_TRIGGER_VOLUMES`, or `MAX_MATINEE_TRACKS`).
    pub truncated: bool,
}

impl MapKismetGraph {
    /// Looks up a node by its [`NodeId`].
    pub fn node(&self, id: NodeId) -> Option<&KismetNode> {
        self.nodes.iter().find(|n| n.id == id)
    }

    /// Count of nodes whose [`KismetNodeKind`] is a `LevelLoaded` event.
    pub fn level_loaded_count(&self) -> usize {
        self.nodes
            .iter()
            .filter(|n| matches!(n.kind, KismetNodeKind::LevelLoaded))
            .count()
    }

    /// Computes a deterministic structural and cycle-detection diagnostic summary of this graph
    /// using an iterative DFS (zero recursion stack growth, panic-free; `UNVERIFIED` host diagnostic).
    pub fn summary(&self) -> MapKismetSummary {
        let mut edge_count = 0usize;
        let mut level_loaded_count = 0usize;
        let mut remote_event_count = 0usize;
        let mut gate_count = 0usize;
        let mut delay_count = 0usize;
        let mut command_node_count = 0usize;
        let mut self_loop_count = 0usize;

        let mut id_to_idx: DetMap<NodeId, usize> = DetMap::new();
        for (idx, node) in self.nodes.iter().enumerate() {
            id_to_idx.insert(node.id, idx);
            edge_count = edge_count.saturating_add(node.outputs.len());
            for edge in &node.outputs {
                if edge.target_node == node.id {
                    self_loop_count = self_loop_count.saturating_add(1);
                }
            }
            match node.kind {
                KismetNodeKind::LevelLoaded => level_loaded_count += 1,
                KismetNodeKind::RemoteEvent { .. } | KismetNodeKind::ActivateRemoteEvent { .. } => {
                    remote_event_count += 1;
                }
                KismetNodeKind::Gate { .. } => gate_count += 1,
                KismetNodeKind::Delay { .. } => delay_count += 1,
                KismetNodeKind::EmitCommand(_) | KismetNodeKind::OneShotCommand(_) => {
                    command_node_count += 1;
                }
                _ => {}
            }
        }

        // Iterative 3-color DFS (0 = unvisited, 1 = on active stack, 2 = finished) to count cycle back-edges.
        let mut color = vec![0u8; self.nodes.len()];
        let mut cycle_back_edge_count = 0usize;
        let mut stack: Vec<(usize, usize)> = Vec::new();
        for start in 0..self.nodes.len() {
            if color[start] != 0 {
                continue;
            }
            color[start] = 1;
            stack.push((start, 0));
            while let Some((u, edge_pos)) = stack.last_mut() {
                let u_idx = *u;
                if *edge_pos < self.nodes[u_idx].outputs.len() {
                    let target_id = self.nodes[u_idx].outputs[*edge_pos].target_node;
                    *edge_pos += 1;
                    if let Some(&v_idx) = id_to_idx.get(&target_id) {
                        match color[v_idx] {
                            0 => {
                                color[v_idx] = 1;
                                stack.push((v_idx, 0));
                            }
                            1 => {
                                cycle_back_edge_count = cycle_back_edge_count.saturating_add(1);
                            }
                            _ => {}
                        }
                    }
                } else {
                    color[u_idx] = 2;
                    stack.pop();
                }
            }
        }

        MapKismetSummary {
            map_stem: self.map_stem.clone(),
            node_count: self.nodes.len(),
            edge_count,
            trigger_count: self.triggers.len(),
            matinee_track_count: self.matinee_tracks.len(),
            level_loaded_count,
            remote_event_count,
            gate_count,
            delay_count,
            command_node_count,
            self_loop_count,
            cycle_back_edge_count,
            truncated: self.truncated,
            is_stand_in: self.is_stand_in,
        }
    }
}

/// Deterministic diagnostic summary of one extracted or stand-in [`MapKismetGraph`] (`UNVERIFIED` host diagnostic).
#[non_exhaustive]
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MapKismetSummary {
    pub map_stem: String,
    pub node_count: usize,
    pub edge_count: usize,
    pub trigger_count: usize,
    pub matinee_track_count: usize,
    pub level_loaded_count: usize,
    pub remote_event_count: usize,
    pub gate_count: usize,
    pub delay_count: usize,
    pub command_node_count: usize,
    pub self_loop_count: usize,
    pub cycle_back_edge_count: usize,
    pub truncated: bool,
    pub is_stand_in: bool,
}

/// Multi-map First-Hour Kismet extraction audit across [`FIRST_HOUR_MAPS`] (`Glacial_P`, `SouthernShelf_P`,
/// `Ice_P`, `Sanctuary_P`; `UNVERIFIED` host diagnostic).
#[non_exhaustive]
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FirstHourKismetAudit {
    pub maps: Vec<MapKismetSummary>,
    pub missing_maps: Vec<String>,
    pub total_nodes: usize,
    pub total_edges: usize,
    pub total_triggers: usize,
    pub total_matinee_tracks: usize,
    pub total_cycle_back_edges: usize,
    pub any_truncated: bool,
}

impl FirstHourKismetAudit {
    fn push_summary(&mut self, summary: MapKismetSummary) {
        self.total_nodes = self.total_nodes.saturating_add(summary.node_count);
        self.total_edges = self.total_edges.saturating_add(summary.edge_count);
        self.total_triggers = self.total_triggers.saturating_add(summary.trigger_count);
        self.total_matinee_tracks = self
            .total_matinee_tracks
            .saturating_add(summary.matinee_track_count);
        self.total_cycle_back_edges = self
            .total_cycle_back_edges
            .saturating_add(summary.cycle_back_edge_count);
        self.any_truncated |= summary.truncated;
        self.maps.push(summary);
    }
}

/// Extracts and summarizes cooked Kismet graphs across all 4 First-Hour maps (`Glacial_P`, `SouthernShelf_P`,
/// `Ice_P`, `Sanctuary_P`) under `cooked`, recording any missing maps cleanly without panicking (`UNVERIFIED`).
pub fn audit_first_hour_kismet_graphs(cooked: &Path) -> FirstHourKismetAudit {
    let mut audit = FirstHourKismetAudit::default();
    for &map_stem in &FIRST_HOUR_MAPS {
        match extract_map_kismet_graph_from_cooked(cooked, map_stem) {
            Some(graph) => audit.push_summary(graph.summary()),
            None => audit.missing_maps.push(map_stem.to_string()),
        }
    }
    audit
}

/// Summarizes the 4 clean-room First-Hour stand-in Kismet graphs (`Glacial_P`, `SouthernShelf_P`, `Ice_P`,
/// `Sanctuary_P`) for CI/headless diagnostics without requiring a local game install (`UNVERIFIED`).
pub fn summarize_stand_in_first_hour_kismet_graphs() -> FirstHourKismetAudit {
    let mut audit = FirstHourKismetAudit::default();
    for &map_stem in &FIRST_HOUR_MAPS {
        let graph = build_early_game_kismet_graph(map_stem);
        audit.push_summary(graph.summary());
    }
    audit
}

// ------------------------------------------------------------------------------------------------
// Cooked map Kismet graph extractor (read-only over ow_package::Package)
// ------------------------------------------------------------------------------------------------

/// Scoped `ArrayTyper` for UE3 Kismet / Matinee tagged property arrays.
///
/// Uses only documented UE3 struct/array property names (`OutputLinks`, `Links`, `InputLinks`,
/// `VariableLinks`, `LinkedVariables`, `InterpGroups`, `InterpTracks`, `Points`). Any unknown array
/// stays `None` (`PropValue::Raw`), and [`read_kismet_props`] falls back to [`NoArrayTypes`] if any
/// BL2 subclass uses an unexpected array layout.
struct KismetArrayTyper;

impl ArrayTyper for KismetArrayTyper {
    fn element(&self, scope: &ArrayScope<'_>, property: &str) -> Option<ElementType> {
        match property {
            "OutputLinks" => Some(ElementType::Struct("SeqOpOutputLink".to_string())),
            "InputLinks" => Some(ElementType::Struct("SeqOpInputLink".to_string())),
            "VariableLinks" => Some(ElementType::Struct("SeqVarLink".to_string())),
            "Links" if scope.owner == "SeqOpOutputLink" => {
                Some(ElementType::Struct("SeqOpOutputInputLink".to_string()))
            }
            "LinkedVariables" if scope.owner == "SeqVarLink" => Some(ElementType::Object),
            "SequenceObjects" | "Targets" | "ObjList" | "InterpGroups" | "InterpTracks" => {
                Some(ElementType::Object)
            }
            "Points" if scope.owner == "InterpCurveVector" => {
                Some(ElementType::Struct("InterpCurvePointVector".to_string()))
            }
            _ => None,
        }
    }
}

/// Extracts a deterministic, bounded [`MapKismetGraph`] from a single loaded cooked `ow_package::Package`.
///
/// Inspects `Sequence`, `SeqEvent_*`, `SeqAct_*`, `WillowSeqEvent_*`, `WillowSeqAct_*`, and
/// `TriggerVolume` / `Trigger` exports read-only using `ow_package::props::read_tagged`. Missing or
/// unreadable properties fall back cleanly without panicking; graphs are capped at
/// [`MAX_KISMET_NODES`], [`MAX_TRIGGER_VOLUMES`], and [`MAX_MATINEE_TRACKS`].
pub fn extract_map_kismet_graph(pkg: &Package) -> MapKismetGraph {
    let mut graph = MapKismetGraph {
        map_stem: pkg.name.clone(),
        nodes: Vec::new(),
        triggers: Vec::new(),
        matinee_tracks: Vec::new(),
        is_stand_in: false,
        truncated: false,
    };

    // Pass 1: collect TriggerVolume / Trigger actor placements so SeqEvent_Touch exports can resolve
    // spatial bounds from their Originator reference (or stand-in fallback if absent).
    let mut actor_locations: DetMap<i32, ([f32; 3], [f32; 3], String)> = DetMap::new();
    let mut seq_exports: Vec<(i32, String, String)> = Vec::new();

    for idx in 1..=pkg.exports.len() as i32 {
        let Ok(exp) = pkg.object(idx) else {
            continue;
        };
        if exp.class == 0 {
            continue;
        }
        let Ok(class_path) = pkg.path_of(exp.class) else {
            continue;
        };
        let leaf = class_leaf(&class_path);
        let obj_path = pkg.path_of(idx).unwrap_or_else(|_| exp.name.clone());

        if is_trigger_actor_class(leaf) {
            if let Some(entries) = read_actor_props(pkg, idx) {
                let center = find_vec3_prop(&entries, "Location").unwrap_or([0.0, 0.0, 0.0]);
                let half_extents = extract_trigger_extents(pkg, &entries)
                    .unwrap_or(DEFAULT_TRIGGER_HALF_EXTENTS_UU);
                actor_locations.insert(idx, (center, half_extents, obj_path.clone()));
                if graph.triggers.len() < MAX_TRIGGER_VOLUMES {
                    graph.triggers.push(StoryTriggerVolume {
                        volume_id: obj_path,
                        center,
                        half_extents,
                        once_only: false,
                    });
                } else {
                    graph.truncated = true;
                }
            }
            continue;
        }

        if is_kismet_node_class(leaf) {
            if seq_exports.len() < MAX_KISMET_NODES {
                seq_exports.push((idx, obj_path, class_path));
            } else {
                graph.truncated = true;
            }
        }
    }

    // Map export index -> assigned deterministic NodeId (1-based sequential in export order).
    let mut export_to_node: DetMap<i32, NodeId> = DetMap::new();
    for (pos, (export_idx, _, _)) in seq_exports.iter().enumerate() {
        export_to_node.insert(*export_idx, (pos + 1) as NodeId);
    }

    // Pass 2: decode each Kismet export's properties, variable links, and output edges (strictly bounded).
    let mut total_edges = 0usize;
    for (export_idx, obj_path, class_path) in &seq_exports {
        let node_id = export_to_node[export_idx];
        let leaf = class_leaf(class_path);
        let entries = read_kismet_props(pkg, *export_idx).unwrap_or_default();

        let (mut var_links, var_refs) = extract_variable_links(pkg, &entries);
        if var_links.len() > MAX_VAR_LINKS_PER_NODE {
            var_links.truncate(MAX_VAR_LINKS_PER_NODE);
            graph.truncated = true;
        }
        let mut outputs = extract_output_links(&entries, &export_to_node);
        let edge_room = MAX_KISMET_EDGES.saturating_sub(total_edges).min(MAX_EDGES_PER_NODE);
        if outputs.len() > edge_room {
            outputs.truncate(edge_room);
            graph.truncated = true;
        }
        total_edges = total_edges.saturating_add(outputs.len());
        let kind = classify_extracted_node(
            pkg,
            *export_idx,
            obj_path,
            leaf,
            &entries,
            &var_links,
            &var_refs,
            &actor_locations,
            &mut graph.triggers,
            &mut graph.matinee_tracks,
            &mut graph.truncated,
        );

        graph.nodes.push(KismetNode {
            id: node_id,
            name: obj_path.clone(),
            source_class: class_path.clone(),
            kind,
            outputs,
            variable_links: var_links,
        });
    }

    graph
}

/// Maximum number of streaming sublevel packages visited during BFS extraction.
const MAX_COOKED_STREAMING_PACKAGES: usize = 64;

/// Loads a persistent map `.upk` (and any transitive `LevelStreaming*` sublevels via BFS) from
/// `cooked` and merges extracted Kismet nodes, triggers, and Matinee tracks into a single
/// [`MapKismetGraph`].
///
/// Returns `None` if the persistent map package cannot be found or loaded.
pub fn extract_map_kismet_graph_from_cooked(cooked: &Path, map_stem: &str) -> Option<MapKismetGraph> {
    let root_path = resolve_level_upk(cooked, map_stem)?;
    let root_pkg = Package::load(&root_path).ok()?;
    let mut merged = extract_map_kismet_graph(&root_pkg);
    let mut seen_packages: DetSet<String> = DetSet::new();
    seen_packages.insert(root_pkg.name.to_ascii_lowercase());
    if let Some(stem) = root_path
        .file_stem()
        .map(|s| s.to_string_lossy().to_ascii_lowercase())
    {
        seen_packages.insert(stem);
    }

    let mut sublevel_queue: VecDeque<String> =
        discover_streaming_sublevels(&root_pkg).into_iter().collect();
    let mut visited_count = 1usize;

    while let Some(sub) = sublevel_queue.pop_front() {
        if merged.nodes.len() >= MAX_KISMET_NODES || visited_count >= MAX_COOKED_STREAMING_PACKAGES
        {
            merged.truncated = true;
            break;
        }
        let Some(sub_path) = resolve_level_upk(cooked, &sub) else {
            continue;
        };
        let key = sub_path
            .file_stem()
            .map(|s| s.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();
        if !seen_packages.insert(key) {
            continue;
        }
        let Ok(sub_pkg) = Package::load(&sub_path) else {
            continue;
        };
        visited_count += 1;
        for nested in discover_streaming_sublevels(&sub_pkg) {
            if sublevel_queue.len() >= MAX_COOKED_STREAMING_PACKAGES {
                merged.truncated = true;
                break;
            }
            sublevel_queue.push_back(nested);
        }
        let sub_graph = extract_map_kismet_graph(&sub_pkg);
        let id_offset = merged.nodes.len() as NodeId;
        if sub_graph.truncated {
            merged.truncated = true;
        }
        for mut node in sub_graph.nodes {
            if merged.nodes.len() >= MAX_KISMET_NODES {
                merged.truncated = true;
                break;
            }
            node.id = node.id.saturating_add(id_offset);
            for edge in &mut node.outputs {
                edge.target_node = edge.target_node.saturating_add(id_offset);
            }
            merged.nodes.push(node);
        }
        for trig in sub_graph.triggers {
            if merged.triggers.len() >= MAX_TRIGGER_VOLUMES {
                merged.truncated = true;
                break;
            }
            merged.triggers.push(trig);
        }
        for track in sub_graph.matinee_tracks {
            if merged.matinee_tracks.len() >= MAX_MATINEE_TRACKS {
                merged.truncated = true;
                break;
            }
            merged.matinee_tracks.push(track);
        }
    }

    Some(merged)
}

fn class_leaf(class_path: &str) -> &str {
    class_path.rsplit('.').next().unwrap_or(class_path)
}

fn is_trigger_actor_class(leaf: &str) -> bool {
    matches!(leaf, "TriggerVolume" | "Trigger" | "WillowTrigger" | "WillowTriggerVolume")
        || leaf.ends_with("TriggerVolume")
}

fn is_kismet_node_class(leaf: &str) -> bool {
    leaf == "Sequence"
        || leaf.starts_with("SeqEvent_")
        || leaf.starts_with("SeqAct_")
        || leaf.starts_with("SeqCond_")
        || leaf.starts_with("WillowSeqEvent_")
        || leaf.starts_with("WillowSeqAct_")
        || leaf.starts_with("WillowSeqCond_")
        || leaf.starts_with("GearboxSeqEvent_")
        || leaf.starts_with("GearboxSeqAct_")
        || leaf.starts_with("GearboxSeqCond_")
}

fn read_kismet_props(pkg: &Package, export_idx: i32) -> Option<Vec<PropEntry>> {
    for prefix in [
        PropertyPrefix::Ordinary.bytes(),
        PropertyPrefix::Component.bytes(),
        PropertyPrefix::PlacedActor.bytes(),
    ] {
        if let Ok(stream) = props::read_tagged(pkg, export_idx, prefix, &KismetArrayTyper) {
            return Some(stream.entries);
        }
        if let Ok(stream) = props::read_tagged(pkg, export_idx, prefix, &NoArrayTypes) {
            return Some(stream.entries);
        }
    }
    None
}

fn read_actor_props(pkg: &Package, export_idx: i32) -> Option<Vec<PropEntry>> {
    for prefix in [
        PropertyPrefix::PlacedActor.bytes(),
        PropertyPrefix::Component.bytes(),
        PropertyPrefix::Ordinary.bytes(),
    ] {
        if let Ok(stream) = props::read_tagged(pkg, export_idx, prefix, &NoArrayTypes)
            && !stream.entries.is_empty()
        {
            return Some(stream.entries);
        }
    }
    None
}

fn find_prop<'a>(entries: &'a [PropEntry], name: &str) -> Option<&'a PropValue> {
    entries.iter().find(|e| e.name.eq_ignore_ascii_case(name)).map(|e| &e.value)
}

fn find_bool_prop(entries: &[PropEntry], name: &str) -> Option<bool> {
    match find_prop(entries, name)? {
        PropValue::Bool(b) => Some(*b),
        PropValue::Int(i) => Some(*i != 0),
        _ => None,
    }
}

fn find_int_prop(entries: &[PropEntry], name: &str) -> Option<i32> {
    match find_prop(entries, name)? {
        PropValue::Int(i) => Some(*i),
        PropValue::Byte(b) => Some(i32::from(*b)),
        _ => None,
    }
}

fn find_float_prop(entries: &[PropEntry], name: &str) -> Option<f32> {
    match find_prop(entries, name)? {
        PropValue::Float(v) if v.is_finite() => Some(*v),
        PropValue::Int(i) => Some(*i as f32),
        _ => None,
    }
}

fn find_text_prop(entries: &[PropEntry], name: &str) -> Option<String> {
    match find_prop(entries, name)? {
        PropValue::Str(s) if !s.is_empty() => Some(s.clone()),
        PropValue::Name(s) if !s.is_empty() && !s.eq_ignore_ascii_case("None") => Some(s.clone()),
        _ => None,
    }
}

fn find_object_prop(entries: &[PropEntry], name: &str) -> Option<i32> {
    match find_prop(entries, name)? {
        PropValue::Object(r) if *r != 0 => Some(*r),
        _ => None,
    }
}

fn find_vec3_prop(entries: &[PropEntry], name: &str) -> Option<[f32; 3]> {
    let PropValue::Struct { fields, .. } = find_prop(entries, name)? else {
        return None;
    };
    read_vec3_from_fields(fields)
}

fn read_vec3_from_fields(fields: &[PropEntry]) -> Option<[f32; 3]> {
    let read_axis = |axis: &str, idx: usize| -> Option<f32> {
        if let Some(f) = fields.iter().find(|f| f.name == axis)
            && let PropValue::Float(v) = f.value
        {
            return Some(v);
        }
        if let Some(f) = fields.get(idx)
            && let PropValue::Float(v) = f.value
        {
            return Some(v);
        }
        None
    };
    let x = read_axis("X", 0)?;
    let y = read_axis("Y", 1)?;
    let z = read_axis("Z", 2)?;
    is_finite_vec3([x, y, z]).then_some([x, y, z])
}

fn extract_trigger_extents(pkg: &Package, entries: &[PropEntry]) -> Option<[f32; 3]> {
    if let Some(comp_ref) = find_object_prop(entries, "CollisionComponent")
        && comp_ref > 0
        && let Some(comp_entries) = read_kismet_props(pkg, comp_ref)
    {
        if let (Some(radius), Some(height)) = (
            find_float_prop(&comp_entries, "CollisionRadius"),
            find_float_prop(&comp_entries, "CollisionHeight"),
        ) && radius > 0.0
            && height > 0.0
        {
            return Some([radius, radius, height]);
        }
        if let Some(ext) = find_vec3_prop(&comp_entries, "BoxExtent")
            && ext[0] > 0.0
            && ext[1] > 0.0
            && ext[2] > 0.0
        {
            return Some(ext);
        }
    }
    if let Some(ext) = find_vec3_prop(entries, "BoxExtent")
        && ext[0] > 0.0
        && ext[1] > 0.0
        && ext[2] > 0.0
    {
        return Some(ext);
    }
    None
}

fn extract_output_links(entries: &[PropEntry], export_to_node: &DetMap<i32, NodeId>) -> Vec<KismetOutputEdge> {
    let mut out = Vec::new();
    let Some(PropValue::Array(output_links)) = find_prop(entries, "OutputLinks") else {
        return out;
    };
    for (output_idx, link_val) in output_links.iter().enumerate() {
        let PropValue::Struct { fields, .. } = link_val else {
            continue;
        };
        let out_delay = find_float_prop(fields, "ActivateDelay")
            .filter(|d| *d >= 0.0)
            .unwrap_or(0.0);
        let Some(PropValue::Array(links)) = find_prop(fields, "Links") else {
            continue;
        };
        for target_val in links {
            let PropValue::Struct { fields: tfields, .. } = target_val else {
                continue;
            };
            let Some(linked_op) = find_object_prop(tfields, "LinkedOp") else {
                continue;
            };
            let Some(&target_node) = export_to_node.get(&linked_op) else {
                continue;
            };
            let target_input = find_int_prop(tfields, "InputLinkIdx")
                .and_then(|i| usize::try_from(i).ok())
                .unwrap_or(0);
            let link_delay = find_float_prop(tfields, "ActivateDelay")
                .filter(|d| *d >= 0.0)
                .unwrap_or(0.0);
            out.push(KismetOutputEdge {
                output_idx,
                target_node,
                target_input,
                delay_sec: (out_delay + link_delay).min(MAX_STEP_DT_SEC),
            });
        }
    }
    out
}

fn extract_variable_links(pkg: &Package, entries: &[PropEntry]) -> (Vec<String>, Vec<(String, i32)>) {
    let mut labels = Vec::new();
    let mut refs = Vec::new();
    if let Some(PropValue::Array(var_links)) = find_prop(entries, "VariableLinks") {
        for link_val in var_links {
            let PropValue::Struct { fields, .. } = link_val else {
                continue;
            };
            let desc = find_text_prop(fields, "LinkDesc").unwrap_or_default();
            let Some(PropValue::Array(linked_vars)) = find_prop(fields, "LinkedVariables") else {
                continue;
            };
            for var in linked_vars {
                let PropValue::Object(var_ref) = var else {
                    continue;
                };
                if *var_ref == 0 {
                    continue;
                }
                let resolved_list = resolve_seq_var_labels(pkg, *var_ref);
                if !resolved_list.is_empty() {
                    labels.extend(resolved_list);
                } else {
                    let fallback = pkg
                        .path_of(*var_ref)
                        .unwrap_or_else(|_| format!("ref:{var_ref}"));
                    labels.push(fallback);
                }
                refs.push((desc.clone(), *var_ref));
            }
        }
    }
    if let Some(PropValue::Array(targets)) = find_prop(entries, "Targets") {
        for tgt in targets {
            let PropValue::Object(tgt_ref) = *tgt else {
                continue;
            };
            if tgt_ref == 0 {
                continue;
            }
            let resolved_list = resolve_seq_var_labels(pkg, tgt_ref);
            if !resolved_list.is_empty() {
                for lbl in resolved_list {
                    if !labels.contains(&lbl) {
                        labels.push(lbl);
                    }
                }
            } else if let Ok(path) = pkg.path_of(tgt_ref)
                && !labels.contains(&path)
            {
                labels.push(path);
            }
            refs.push(("Target".to_string(), tgt_ref));
        }
    }
    (labels, refs)
}

fn resolve_seq_var_labels(pkg: &Package, var_ref: i32) -> Vec<String> {
    if var_ref <= 0 {
        return pkg.path_of(var_ref).into_iter().collect();
    }
    let Some(entries) = read_kismet_props(pkg, var_ref) else {
        return pkg.path_of(var_ref).into_iter().collect();
    };
    if let Some(PropValue::Array(items)) = find_prop(&entries, "ObjList") {
        let mut out = Vec::new();
        for item in items {
            if let PropValue::Object(obj_ref) = *item
                && obj_ref != 0
                && let Ok(path) = pkg.path_of(obj_ref)
            {
                out.push(path);
            }
        }
        if !out.is_empty() {
            return out;
        }
    }
    resolve_seq_var_label(pkg, var_ref).into_iter().collect()
}

fn resolve_seq_var_label(pkg: &Package, var_ref: i32) -> Option<String> {
    if var_ref <= 0 {
        return pkg.path_of(var_ref).ok();
    }
    let entries = read_kismet_props(pkg, var_ref)?;
    if let Some(obj_ref) = find_object_prop(&entries, "ObjValue")
        && let Ok(path) = pkg.path_of(obj_ref)
    {
        return Some(path);
    }
    if let Some(PropValue::Array(items)) = find_prop(&entries, "ObjList") {
        for item in items {
            if let PropValue::Object(obj_ref) = *item
                && obj_ref != 0
                && let Ok(path) = pkg.path_of(obj_ref)
            {
                return Some(path);
            }
        }
    }
    if let Some(s) = find_text_prop(&entries, "StrValue") {
        return Some(s);
    }
    if let Some(s) = find_text_prop(&entries, "FindVarName") {
        return Some(s);
    }
    if let Some(s) = find_text_prop(&entries, "VarName") {
        return Some(s);
    }
    if let Some(b) = find_bool_prop(&entries, "bValue") {
        return Some(if b { "true".to_string() } else { "false".to_string() });
    }
    if let Some(i) = find_int_prop(&entries, "IntValue") {
        return Some(i.to_string());
    }
    if let Some(f) = find_float_prop(&entries, "FloatValue") {
        return Some(format!("{f:?}"));
    }
    pkg.path_of(var_ref).ok()
}

fn resolve_seq_var_bool(pkg: &Package, var_refs: &[(String, i32)]) -> Option<bool> {
    for (_, var_ref) in var_refs {
        if *var_ref <= 0 {
            continue;
        }
        if let Some(entries) = read_kismet_props(pkg, *var_ref)
            && let Some(val) = find_bool_prop(&entries, "bValue")
        {
            return Some(val);
        }
    }
    None
}

fn resolve_seq_var_int(pkg: &Package, var_refs: &[(String, i32)]) -> Option<i32> {
    for (_, var_ref) in var_refs {
        if *var_ref <= 0 {
            continue;
        }
        if let Some(entries) = read_kismet_props(pkg, *var_ref)
            && let Some(val) = find_int_prop(&entries, "IntValue")
        {
            return Some(val);
        }
    }
    None
}

fn resolve_seq_var_vec3(
    pkg: &Package,
    var_refs: &[(String, i32)],
    actor_locations: &DetMap<i32, ([f32; 3], [f32; 3], String)>,
) -> Option<[f32; 3]> {
    for (_, var_ref) in var_refs {
        if *var_ref <= 0 {
            continue;
        }
        if let Some((loc, _, _)) = actor_locations.get(var_ref) {
            return Some(*loc);
        }
        if let Some(entries) = read_kismet_props(pkg, *var_ref) {
            if let Some(vec) = find_vec3_prop(&entries, "VectValue")
                .or_else(|| find_vec3_prop(&entries, "Location"))
            {
                return Some(vec);
            }
            if let Some(obj_ref) = find_object_prop(&entries, "ObjValue") {
                if let Some((loc, _, _)) = actor_locations.get(&obj_ref) {
                    return Some(*loc);
                }
                if obj_ref > 0
                    && let Some(obj_entries) = read_actor_props(pkg, obj_ref)
                    && let Some(loc) = find_vec3_prop(&obj_entries, "Location")
                {
                    return Some(loc);
                }
            }
        }
    }
    None
}

fn infer_toggle_target_kind(leaf: &str, target_tag: &str) -> KismetToggleTargetKind {
    let leaf_lower = leaf.to_ascii_lowercase();
    let tag_lower = target_tag.to_ascii_lowercase();
    if leaf_lower.contains("door")
        || leaf_lower.contains("gate")
        || tag_lower.contains("door")
        || tag_lower.contains("gate")
        || tag_lower.contains("shutter")
        || tag_lower.contains("hatch")
        || tag_lower.contains("barrier")
        || tag_lower.contains("fence")
    {
        KismetToggleTargetKind::Door
    } else if leaf_lower.contains("portal")
        || leaf_lower.contains("travel")
        || tag_lower.contains("portal")
        || tag_lower.contains("leveltravel")
        || tag_lower.contains("travelstation")
        || tag_lower.contains("barge")
        || tag_lower.contains("ferry")
    {
        KismetToggleTargetKind::Portal
    } else {
        KismetToggleTargetKind::Flag
    }
}

#[allow(clippy::too_many_arguments)]
fn classify_extracted_node(
    pkg: &Package,
    _export_idx: i32,
    obj_path: &str,
    leaf: &str,
    entries: &[PropEntry],
    var_links: &[String],
    var_refs: &[(String, i32)],
    actor_locations: &DetMap<i32, ([f32; 3], [f32; 3], String)>,
    triggers: &mut Vec<StoryTriggerVolume>,
    matinee_tracks: &mut Vec<StoryMatineeTrack>,
    truncated: &mut bool,
) -> KismetNodeKind {
    if matches!(leaf, "SeqEvent_LevelLoaded" | "SeqEvent_LevelStartup") {
        return KismetNodeKind::LevelLoaded;
    }

    if leaf == "SeqEvent_Touch" || leaf.ends_with("_Touch") {
        let max_triggers = find_int_prop(entries, "MaxTriggerCount").unwrap_or(1);
        let once_only = max_triggers == 1;
        let (volume_id, center, half_extents) = find_object_prop(entries, "Originator")
            .and_then(|orig| actor_locations.get(&orig))
            .map(|(c, h, name)| (name.clone(), *c, *h))
            .unwrap_or_else(|| (obj_path.to_string(), [0.0, 0.0, 0.0], DEFAULT_TRIGGER_HALF_EXTENTS_UU));
        if !triggers.iter().any(|t| t.volume_id == volume_id) {
            if triggers.len() < MAX_TRIGGER_VOLUMES {
                triggers.push(StoryTriggerVolume {
                    volume_id: volume_id.clone(),
                    center,
                    half_extents,
                    once_only,
                });
            } else {
                *truncated = true;
            }
        }
        return KismetNodeKind::TriggerVolumeTouch {
            volume_id,
            center,
            half_extents,
            once_only,
        };
    }

    if leaf == "SeqEvent_Used" || leaf.ends_with("SeqEvent_Used") {
        let max_triggers = find_int_prop(entries, "MaxTriggerCount").unwrap_or(0);
        let once_only = max_triggers == 1;
        let originator = find_object_prop(entries, "Originator")
            .and_then(|orig| pkg.path_of(orig).ok())
            .unwrap_or_else(|| obj_path.to_string());
        return KismetNodeKind::RemoteEvent {
            event_name: format!("used:{originator}"),
            once_only,
        };
    }

    if leaf == "SeqAct_Gate" || leaf.ends_with("_Gate") {
        let open = find_bool_prop(entries, "bOpen").unwrap_or(true);
        let auto_close = find_int_prop(entries, "AutoCloseCount").unwrap_or(0) > 0;
        return KismetNodeKind::Gate { open, auto_close };
    }

    if leaf == "SeqAct_Delay" || leaf.ends_with("_Delay") {
        let duration_sec = find_float_prop(entries, "Duration")
            .map(sanitize_duration)
            .unwrap_or(1.0);
        return KismetNodeKind::Delay { duration_sec };
    }

    if leaf == "SeqAct_Interp" || leaf.ends_with("_Interp") {
        let track = extract_matinee_track(pkg, obj_path, var_links, var_refs);
        if matinee_tracks.len() < MAX_MATINEE_TRACKS {
            matinee_tracks.push(track.clone());
        } else {
            *truncated = true;
        }
        return KismetNodeKind::MatineeInterp {
            track_id: track.track_id,
            actor_tag: track.actor_tag,
            keyframes: track.keyframes,
            duration_sec: track.duration_sec,
        };
    }

    if leaf == "SeqAct_ToggleHidden" {
        let target_tag = var_links.first().cloned().unwrap_or_else(|| obj_path.to_string());
        let hidden = find_bool_prop(entries, "bHide").unwrap_or(false);
        return KismetNodeKind::ToggleHidden { target_tag, hidden };
    }

    if leaf == "SeqAct_Teleport" {
        let target_tag = var_links.first().cloned().unwrap_or_else(|| obj_path.to_string());
        let destination_tag = var_links.get(1).cloned().unwrap_or_default();
        return KismetNodeKind::Teleport {
            target_tag,
            destination_tag,
        };
    }

    if leaf.contains("RemoteEvent") {
        let event_name = find_text_prop(entries, "EventName").unwrap_or_else(|| obj_path.to_string());
        if leaf.contains("Activate") {
            return KismetNodeKind::ActivateRemoteEvent { event_name };
        }
        let once_only = find_int_prop(entries, "MaxTriggerCount").unwrap_or(0) == 1;
        return KismetNodeKind::RemoteEvent {
            event_name,
            once_only,
        };
    }

    if leaf.contains("UnlockDoor") || (leaf.contains("Door") && leaf.contains("Unlock")) {
        let tag = find_text_prop(entries, "DoorTag")
            .or_else(|| find_text_prop(entries, "TargetTag"))
            .or_else(|| find_text_prop(entries, "Tag"))
            .or_else(|| var_links.first().cloned())
            .unwrap_or_else(|| obj_path.to_string());
        return KismetNodeKind::EmitCommand(StoryKismetCommand::UnlockDoor { tag });
    }

    if leaf.contains("OpenDoor") {
        let tag = find_text_prop(entries, "DoorTag")
            .or_else(|| find_text_prop(entries, "TargetTag"))
            .or_else(|| find_text_prop(entries, "Tag"))
            .or_else(|| var_links.first().cloned())
            .unwrap_or_else(|| obj_path.to_string());
        return KismetNodeKind::EmitCommand(StoryKismetCommand::OpenDoor { tag });
    }

    if leaf.contains("CloseDoor") {
        let tag = find_text_prop(entries, "DoorTag")
            .or_else(|| find_text_prop(entries, "TargetTag"))
            .or_else(|| find_text_prop(entries, "Tag"))
            .or_else(|| var_links.first().cloned())
            .unwrap_or_else(|| obj_path.to_string());
        return KismetNodeKind::EmitCommand(StoryKismetCommand::CloseDoor { tag });
    }

    if leaf.contains("SetDoorOpen") {
        let tag = find_text_prop(entries, "DoorTag")
            .or_else(|| find_text_prop(entries, "TargetTag"))
            .or_else(|| find_text_prop(entries, "Tag"))
            .or_else(|| var_links.first().cloned())
            .unwrap_or_else(|| obj_path.to_string());
        let open = find_bool_prop(entries, "bOpen")
            .or_else(|| find_bool_prop(entries, "bDoorOpen"))
            .or_else(|| resolve_seq_var_bool(pkg, var_refs))
            .unwrap_or(true);
        return KismetNodeKind::EmitCommand(StoryKismetCommand::SetDoorOpen { tag, open });
    }

    if leaf == "SeqAct_Toggle" || leaf.ends_with("_Toggle") || leaf.contains("ToggleDoor") {
        let target_tag = find_text_prop(entries, "TargetTag")
            .or_else(|| find_text_prop(entries, "DoorTag"))
            .or_else(|| find_text_prop(entries, "PortalTag"))
            .or_else(|| find_text_prop(entries, "Tag"))
            .or_else(|| var_links.first().cloned())
            .unwrap_or_else(|| obj_path.to_string());
        let target_kind = infer_toggle_target_kind(leaf, &target_tag);
        let initial_state = find_bool_prop(entries, "bTurnOn")
            .or_else(|| find_bool_prop(entries, "bOpen"))
            .or_else(|| find_bool_prop(entries, "bEnabled"))
            .unwrap_or(false);
        return KismetNodeKind::ToggleAction {
            target_tag,
            target_kind,
            initial_state,
        };
    }

    if leaf.contains("EnablePortal")
        || ((leaf.contains("Portal")
            || leaf.contains("LevelTravel")
            || leaf.contains("TravelStation"))
            && leaf.contains("SeqAct_"))
    {
        let portal_tag = find_text_prop(entries, "PortalTag")
            .or_else(|| find_text_prop(entries, "TravelStationTag"))
            .or_else(|| find_text_prop(entries, "TargetTag"))
            .or_else(|| find_text_prop(entries, "Tag"))
            .or_else(|| var_links.first().cloned())
            .unwrap_or_else(|| obj_path.to_string());
        let enabled = find_bool_prop(entries, "bEnabled")
            .or_else(|| find_bool_prop(entries, "bEnable"))
            .or_else(|| resolve_seq_var_bool(pkg, var_refs))
            .unwrap_or(true);
        return KismetNodeKind::EmitCommand(StoryKismetCommand::EnablePortal {
            portal_tag,
            enabled,
        });
    }

    if leaf.contains("SetFlag")
        || leaf.contains("SetStoryFlag")
        || leaf == "SeqAct_SetBool"
        || leaf.ends_with("_SetBool")
    {
        let flag = find_text_prop(entries, "FlagName")
            .or_else(|| find_text_prop(entries, "StoryFlag"))
            .or_else(|| find_text_prop(entries, "VarName"))
            .or_else(|| var_links.first().cloned())
            .unwrap_or_else(|| obj_path.to_string());
        let value = find_bool_prop(entries, "DefaultValue")
            .or_else(|| find_bool_prop(entries, "bValue"))
            .or_else(|| find_bool_prop(entries, "Value"))
            .or_else(|| resolve_seq_var_bool(pkg, var_refs))
            .unwrap_or(true);
        return KismetNodeKind::EmitCommand(StoryKismetCommand::SetFlag { flag, value });
    }

    if leaf.contains("AdvanceObjective")
        || leaf.contains("CompleteObjective")
        || leaf.contains("UpdateObjective")
    {
        let mission_id = find_object_prop(entries, "Mission")
            .or_else(|| find_object_prop(entries, "AssociatedMissionDefinition"))
            .and_then(|r| pkg.path_of(r).ok())
            .or_else(|| find_text_prop(entries, "MissionName"))
            .or_else(|| var_links.first().cloned())
            .unwrap_or_else(|| obj_path.to_string());
        let objective_id = find_object_prop(entries, "MissionObjective")
            .and_then(|r| pkg.path_of(r).ok())
            .or_else(|| find_text_prop(entries, "ObjectiveName"))
            .or_else(|| find_text_prop(entries, "ObjectiveId"))
            .unwrap_or_else(|| leaf.to_string());
        return KismetNodeKind::EmitCommand(StoryKismetCommand::AdvanceObjective {
            mission_id,
            objective_id,
        });
    }

    if leaf.contains("UpdateMission") || (leaf.contains("Mission") && leaf.contains("SeqAct_")) {
        let mission_id = find_object_prop(entries, "Mission")
            .or_else(|| find_object_prop(entries, "AssociatedMissionDefinition"))
            .and_then(|r| pkg.path_of(r).ok())
            .or_else(|| find_text_prop(entries, "MissionName"))
            .or_else(|| var_links.first().cloned())
            .unwrap_or_else(|| obj_path.to_string());
        let objective_id = find_object_prop(entries, "MissionObjective")
            .and_then(|r| pkg.path_of(r).ok())
            .or_else(|| find_text_prop(entries, "ObjectiveName"))
            .unwrap_or_else(|| leaf.to_string());
        return KismetNodeKind::EmitCommand(StoryKismetCommand::AdvanceMission {
            mission_id,
            objective_id,
        });
    }

    if leaf.contains("SpawnWave")
        || leaf.contains("SpawnEncounter")
        || leaf.contains("ActorFactory")
        || (leaf.contains("Population") && leaf.contains("SeqAct_"))
        || (leaf.contains("Spawn") && leaf.contains("SeqAct_"))
    {
        let wave_tag = find_text_prop(entries, "WaveTag")
            .or_else(|| find_text_prop(entries, "EncounterTag"))
            .or_else(|| find_text_prop(entries, "Tag"))
            .or_else(|| var_links.first().cloned())
            .unwrap_or_else(|| obj_path.to_string());
        let enemy_kind = find_text_prop(entries, "EnemyKind")
            .or_else(|| {
                find_object_prop(entries, "Factory")
                    .and_then(|r| pkg.path_of(r).ok())
            })
            .or_else(|| var_links.get(1).cloned())
            .unwrap_or_else(|| "EncounterEnemy".to_string());
        let raw_count = find_int_prop(entries, "SpawnCount")
            .or_else(|| find_int_prop(entries, "MaxCount"))
            .or_else(|| find_int_prop(entries, "Count"))
            .or_else(|| resolve_seq_var_int(pkg, var_refs))
            .unwrap_or(1);
        let count = u32::try_from(raw_count).unwrap_or(1).clamp(1, 64);
        let origin = find_vec3_prop(entries, "SpawnOrigin")
            .or_else(|| find_vec3_prop(entries, "Location"))
            .or_else(|| resolve_seq_var_vec3(pkg, var_refs, actor_locations))
            .unwrap_or([0.0, 0.0, 0.0]);
        return KismetNodeKind::EmitCommand(StoryKismetCommand::SpawnEncounterWave {
            wave_tag,
            enemy_kind,
            count,
            origin,
        });
    }

    if leaf.contains("BossIntro") || leaf.contains("TitleCard") {
        let boss_name = find_text_prop(entries, "BossName")
            .or_else(|| find_text_prop(entries, "Title"))
            .or_else(|| var_links.first().cloned())
            .unwrap_or_else(|| obj_path.to_string());
        let subtitle_tag = find_text_prop(entries, "SubtitleTag")
            .or_else(|| find_text_prop(entries, "Subtitle"))
            .unwrap_or_default();
        return KismetNodeKind::EmitCommand(StoryKismetCommand::ShowBossIntro {
            boss_name,
            subtitle_tag,
        });
    }

    if leaf.contains("Discovery") || leaf.contains("DiscoverArea") {
        let area_name = find_text_prop(entries, "AreaName")
            .or_else(|| find_text_prop(entries, "DiscoveryName"))
            .or_else(|| var_links.first().cloned())
            .unwrap_or_else(|| obj_path.to_string());
        let is_first = find_bool_prop(entries, "bIsFirst").unwrap_or(true);
        return KismetNodeKind::EmitCommand(StoryKismetCommand::ShowWorldDiscovery {
            area_name,
            is_first,
        });
    }

    if leaf.contains("PlayDialog") || (leaf.contains("Dialog") && leaf.contains("SeqAct_")) {
        let speaker = find_text_prop(entries, "Speaker")
            .or_else(|| var_links.first().cloned())
            .unwrap_or_else(|| "Narrator".to_string());
        let line_key = find_object_prop(entries, "DialogEvent")
            .and_then(|r| pkg.path_of(r).ok())
            .or_else(|| find_text_prop(entries, "EventName"))
            .or_else(|| find_text_prop(entries, "LineKey"))
            .unwrap_or_else(|| obj_path.to_string());
        let subtitle = find_text_prop(entries, "Subtitle").unwrap_or_default();
        let portrait_hint = find_text_prop(entries, "PortraitHint").unwrap_or_default();
        let is_echo = find_bool_prop(entries, "bIsEcho").unwrap_or(true);
        return KismetNodeKind::EmitCommand(StoryKismetCommand::PlayDialog {
            speaker,
            line_key,
            subtitle,
            portrait_hint,
            is_echo,
        });
    }

    KismetNodeKind::PassThrough
}

fn extract_matinee_track(
    pkg: &Package,
    op_path: &str,
    var_links: &[String],
    var_refs: &[(String, i32)],
) -> StoryMatineeTrack {
    let mut duration_sec: f32 = 0.0;
    let mut keyframes: Vec<MatineeKeyframe> = Vec::new();
    let mut actor_tag = String::new();

    for (desc, var_ref) in var_refs {
        if *var_ref <= 0 {
            continue;
        }
        let class_leaf_name = pkg
            .object(*var_ref)
            .ok()
            .and_then(|e| (e.class != 0).then(|| pkg.path_of(e.class).ok()).flatten())
            .map(|p| class_leaf(&p).to_string())
            .unwrap_or_default();

        if class_leaf_name == "InterpData" || desc.eq_ignore_ascii_case("Data") {
            if let Some(data_entries) = read_kismet_props(pkg, *var_ref) {
                if let Some(len) = find_float_prop(&data_entries, "InterpLength")
                    && len > 0.0
                {
                    duration_sec = sanitize_duration(len);
                }
                if keyframes.is_empty() {
                    extract_move_keyframes_from_interp_data(pkg, &data_entries, &mut keyframes);
                }
            }
        } else if actor_tag.is_empty()
            && !desc.eq_ignore_ascii_case("Data")
            && let Some(label) = resolve_seq_var_label(pkg, *var_ref)
        {
            actor_tag = label;
        }
    }

    if actor_tag.is_empty() {
        actor_tag = var_links
            .iter()
            .find(|l| !l.contains("InterpData"))
            .cloned()
            .unwrap_or_else(|| op_path.to_string());
    }

    keyframes.sort_by(|a, b| a.time_sec.total_cmp(&b.time_sec));
    if duration_sec <= 0.0
        && let Some(max_t) = keyframes
            .iter()
            .filter_map(|k| k.time_sec.is_finite().then_some(k.time_sec))
            .fold(None, |acc: Option<f32>, t| Some(acc.map_or(t, |m| m.max(t))))
    {
        duration_sec = sanitize_duration(max_t);
    }

    StoryMatineeTrack {
        track_id: op_path.to_string(),
        actor_tag,
        keyframes,
        duration_sec,
    }
}

fn extract_move_keyframes_from_interp_data(
    pkg: &Package,
    data_entries: &[PropEntry],
    out_keys: &mut Vec<MatineeKeyframe>,
) {
    let Some(PropValue::Array(groups)) = find_prop(data_entries, "InterpGroups") else {
        return;
    };
    let mut visited_groups: DetSet<i32> = DetSet::new();
    let mut visited_tracks: DetSet<i32> = DetSet::new();
    for grp_val in groups {
        let PropValue::Object(grp_ref) = grp_val else {
            continue;
        };
        if *grp_ref <= 0 || !visited_groups.insert(*grp_ref) {
            continue;
        }
        let Some(grp_entries) = read_kismet_props(pkg, *grp_ref) else {
            continue;
        };
        let Some(PropValue::Array(tracks)) = find_prop(&grp_entries, "InterpTracks") else {
            continue;
        };
        for trk_val in tracks {
            let PropValue::Object(trk_ref) = trk_val else {
                continue;
            };
            if *trk_ref <= 0 || !visited_tracks.insert(*trk_ref) {
                continue;
            }
            let Some(trk_entries) = read_kismet_props(pkg, *trk_ref) else {
                continue;
            };
            let pos_points = extract_curve_points(&trk_entries, "PosTrack");
            if pos_points.is_empty() {
                continue;
            }
            let euler_points = extract_curve_points(&trk_entries, "EulerTrack");
            for (idx, (t, pos)) in pos_points.into_iter().take(MAX_MATINEE_KEYFRAMES).enumerate() {
                let yaw_deg = euler_points
                    .get(idx)
                    .map(|(_, e)| e[2])
                    .filter(|y| y.is_finite())
                    .unwrap_or(0.0);
                out_keys.push(MatineeKeyframe {
                    time_sec: sanitize_duration(t),
                    pos,
                    yaw_deg,
                });
            }
            if !out_keys.is_empty() {
                return;
            }
        }
    }
}

fn extract_curve_points(entries: &[PropEntry], prop_name: &str) -> Vec<(f32, [f32; 3])> {
    let mut out = Vec::new();
    let Some(PropValue::Struct { fields, .. }) = find_prop(entries, prop_name) else {
        return out;
    };
    let Some(PropValue::Array(points)) = find_prop(fields, "Points") else {
        return out;
    };
    for pt in points {
        let PropValue::Struct { fields: pfields, .. } = pt else {
            continue;
        };
        let Some(time) = find_float_prop(pfields, "InVal") else {
            continue;
        };
        let Some(val) = find_vec3_prop(pfields, "OutVal") else {
            continue;
        };
        out.push((time, val));
    }
    out
}

fn strip_upk_suffix_ignore_case(s: &str) -> Option<&str> {
    let bytes = s.as_bytes();
    if bytes.len() >= 4 && bytes[bytes.len() - 4..].eq_ignore_ascii_case(b".upk") {
        // Safe UTF-8 boundary: `.upk` is 4 ASCII bytes.
        Some(&s[..s.len() - 4])
    } else {
        None
    }
}

fn canonical_level_stem(raw: &str) -> String {
    let trimmed = raw.trim();
    let no_ext = strip_upk_suffix_ignore_case(trimmed).unwrap_or(trimmed);
    match no_ext.to_ascii_lowercase().as_str() {
        "glacialintro_p" | "glacialintro" | "glacial" | "windshearwaste" => "Glacial_P".to_string(),
        "southernshelf" | "liarsberg" => "SouthernShelf_P".to_string(),
        "ice" | "threehornsdivide_p" | "threehornsdivide" => "Ice_P".to_string(),
        "sanctuary_p" | "sanctuary" | "sanctuary_hub" => "Sanctuary_P".to_string(),
        _ => no_ext.to_string(),
    }
}

fn resolve_level_upk(cooked: &Path, stem: &str) -> Option<PathBuf> {
    let trimmed = stem.trim();
    if trimmed.is_empty() {
        return None;
    }
    let base = strip_upk_suffix_ignore_case(trimmed).unwrap_or(trimmed);
    let filename = format!("{base}.upk");
    let candidate = ow_core::install::resolve_or_join(cooked, &filename).ok()?;
    if candidate.is_file() {
        return Some(candidate);
    }
    let aliased = canonical_level_stem(trimmed);
    if !aliased.eq_ignore_ascii_case(base) {
        let alias_file = format!("{aliased}.upk");
        let alias_path = ow_core::install::resolve_or_join(cooked, &alias_file).ok()?;
        if alias_path.is_file() {
            return Some(alias_path);
        }
    }
    None
}

fn discover_streaming_sublevels(pkg: &Package) -> Vec<String> {
    let mut sublevels = Vec::new();
    for idx in 1..=pkg.exports.len() as i32 {
        let Ok(exp) = pkg.object(idx) else {
            continue;
        };
        if exp.class == 0 {
            continue;
        }
        let Ok(class_path) = pkg.path_of(exp.class) else {
            continue;
        };
        if !class_leaf(&class_path).starts_with("LevelStreaming") {
            continue;
        }
        if let Ok(stream) = props::read_tagged(pkg, idx, PropertyPrefix::Ordinary.bytes(), &NoArrayTypes)
            && let Some(name) = find_text_prop(&stream.entries, "PackageName")
        {
            sublevels.push(name);
        }
    }
    sublevels
}

// ------------------------------------------------------------------------------------------------
// Live Story Sequence Execution Engine (StoryKismetRunner)
// ------------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq)]
struct MatineePlayState {
    active: bool,
    elapsed_sec: f32,
    reverse: bool,
    duration_sec: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct PendingDelayedEdge {
    due_sec: f64,
    order: u64,
    target_node: NodeId,
    target_input: usize,
}

/// Deterministic, bounded Kismet / Matinee story sequence runner for `ow-host --play`.
#[derive(Debug, Clone)]
pub struct StoryKismetRunner {
    graph: MapKismetGraph,
    node_index: DetMap<NodeId, usize>,
    level_loaded_fired: bool,
    gate_open: DetMap<NodeId, bool>,
    delay_remaining: DetMap<NodeId, f32>,
    counter_state: DetMap<NodeId, (u32, bool)>,
    trigger_state: DetMap<NodeId, (bool, bool)>,
    signal_fired: DetSet<NodeId>,
    one_shot_action_fired: DetSet<NodeId>,
    toggle_state: DetMap<NodeId, bool>,
    toggle_hidden_state: DetMap<NodeId, bool>,
    story_flags: DetMap<String, bool>,
    portal_enabled: DetMap<String, bool>,
    matinee_state: DetMap<NodeId, MatineePlayState>,
    delayed_edges: Vec<PendingDelayedEdge>,
    elapsed_total_sec: f64,
    edge_order_seq: u64,
    total_steps_executed: u64,
    step_budget_exceeded_count: u64,
    chain_depth_exceeded_count: u64,
    duplicate_events_dropped_count: u64,
    missing_actor_refs_dropped_count: u64,
    non_finite_timers_sanitized_count: u64,
    max_steps_per_tick: usize,
    max_chain_depth: usize,
    known_actors: Option<DetSet<String>>,
}

impl StoryKismetRunner {
    /// Constructs a live runner from `graph`, initializing deterministic per-node state.
    pub fn new(graph: MapKismetGraph) -> Self {
        let mut runner = Self {
            graph,
            node_index: DetMap::new(),
            level_loaded_fired: false,
            gate_open: DetMap::new(),
            delay_remaining: DetMap::new(),
            counter_state: DetMap::new(),
            trigger_state: DetMap::new(),
            signal_fired: DetSet::new(),
            one_shot_action_fired: DetSet::new(),
            toggle_state: DetMap::new(),
            toggle_hidden_state: DetMap::new(),
            story_flags: DetMap::new(),
            portal_enabled: DetMap::new(),
            matinee_state: DetMap::new(),
            delayed_edges: Vec::new(),
            elapsed_total_sec: 0.0,
            edge_order_seq: 0,
            total_steps_executed: 0,
            step_budget_exceeded_count: 0,
            chain_depth_exceeded_count: 0,
            duplicate_events_dropped_count: 0,
            missing_actor_refs_dropped_count: 0,
            non_finite_timers_sanitized_count: 0,
            max_steps_per_tick: MAX_KISMET_STEPS_PER_TICK,
            max_chain_depth: MAX_KISMET_STEPS_PER_TICK,
            known_actors: None,
        };
        runner.reindex_graph_nodes();
        runner.reset_runtime_state();
        runner
    }

    fn reindex_graph_nodes(&mut self) {
        self.node_index.clear();
        for (idx, node) in self.graph.nodes.iter().enumerate() {
            self.node_index.insert(node.id, idx);
        }
    }

    /// Flushes all stale fired-trigger latches, delayed edges, active Matinee cursors, gate /
    /// counter / toggle / flag / portal states, and step counters for the currently loaded
    /// [`MapKismetGraph`], re-arming `LevelLoaded`, one-shot triggers, and initial node states
    /// cleanly (`UNVERIFIED`; lane WD-9).
    ///
    /// Preserves the configured `max_steps_per_tick` cycle-protection cap.
    pub fn reset_runtime_state(&mut self) {
        self.level_loaded_fired = false;
        self.gate_open.clear();
        self.delay_remaining.clear();
        self.counter_state.clear();
        self.trigger_state.clear();
        self.signal_fired.clear();
        self.one_shot_action_fired.clear();
        self.toggle_state.clear();
        self.toggle_hidden_state.clear();
        self.story_flags.clear();
        self.portal_enabled.clear();
        self.matinee_state.clear();
        self.delayed_edges.clear();
        self.elapsed_total_sec = 0.0;
        self.edge_order_seq = 0;
        self.total_steps_executed = 0;
        self.step_budget_exceeded_count = 0;
        self.chain_depth_exceeded_count = 0;
        self.duplicate_events_dropped_count = 0;
        self.missing_actor_refs_dropped_count = 0;
        self.non_finite_timers_sanitized_count = 0;

        for node in &self.graph.nodes {
            match &node.kind {
                KismetNodeKind::Gate { open, .. } => {
                    self.gate_open.insert(node.id, *open);
                }
                KismetNodeKind::Counter { current, .. } => {
                    self.counter_state.insert(node.id, (*current, false));
                }
                KismetNodeKind::TriggerVolumeTouch { .. } => {
                    self.trigger_state.insert(node.id, (false, false));
                }
                KismetNodeKind::ToggleAction { initial_state, .. } => {
                    self.toggle_state.insert(node.id, *initial_state);
                }
                KismetNodeKind::ToggleHidden { hidden, .. } => {
                    self.toggle_hidden_state.insert(node.id, *hidden);
                }
                KismetNodeKind::MatineeInterp { duration_sec, .. } => {
                    self.matinee_state.insert(
                        node.id,
                        MatineePlayState {
                            active: false,
                            elapsed_sec: 0.0,
                            reverse: false,
                            duration_sec: sanitize_duration(*duration_sec),
                        },
                    );
                }
                _ => {}
            }
        }
    }

    /// Replaces the active [`MapKismetGraph`], rebuilds node indices, and flushes all stale
    /// runtime trigger/gate/timer/Matinee latches via [`Self::reset_runtime_state`] (`UNVERIFIED`;
    /// lane WD-9).
    pub fn rebuild_for_graph(&mut self, graph: MapKismetGraph) {
        self.graph = graph;
        self.reindex_graph_nodes();
        self.reset_runtime_state();
    }

    /// Clean map-transition rebuild for `Glacial_P` <-> `SouthernShelf_P` <-> `Ice_P` <->
    /// `Sanctuary_P` (and any unknown/synthetic map): flushes stale fired-trigger latches and
    /// rebinds all Kismet anchors cleanly for `map_stem` (`UNVERIFIED`; lane WD-9).
    ///
    /// Superseded at runtime by `crate::world::kismet_runtime::KismetRuntime` whenever live
    /// VM-native Kismet authority is active (`Phase 4A`).
    pub fn rebuild_for_map(&mut self, map_stem: &str, anchors: Option<&MapKismetAnchors>) {
        let graph = match anchors {
            Some(a) => build_early_game_kismet_graph_with_anchors(map_stem, a),
            None => build_early_game_kismet_graph(map_stem),
        };
        self.rebuild_for_graph(graph);
    }

    /// Convenience constructor loading the early-game stand-in story graph for `map_stem` (`UNVERIFIED`).
    pub fn for_early_game_map(map_stem: &str) -> Self {
        Self::new(build_early_game_kismet_graph(map_stem))
    }

    /// Convenience constructor loading the `Glacial_P` stand-in graph driven by runtime-supplied
    /// world anchors (`UNVERIFIED`; lane WD-9).
    pub fn for_glacial_with_anchors(anchors: &GlacialKismetAnchors) -> Self {
        Self::new(build_glacial_kismet_graph_with_anchors(anchors))
    }

    /// Convenience constructor loading the `SouthernShelf_P` stand-in graph driven by runtime-supplied
    /// world anchors (`UNVERIFIED`; non-finite coordinates sanitize to neutral synthetic defaults).
    pub fn for_southern_shelf_with_anchors(anchors: &SouthernShelfKismetAnchors) -> Self {
        Self::new(build_southern_shelf_kismet_graph_with_anchors(anchors))
    }

    /// Convenience constructor loading the `Sanctuary_P` stand-in graph driven by runtime-supplied
    /// world anchors (`UNVERIFIED`; non-finite coordinates sanitize to neutral synthetic defaults).
    pub fn for_sanctuary_with_anchors(anchors: &SanctuaryKismetAnchors) -> Self {
        Self::new(build_sanctuary_kismet_graph_with_anchors(anchors))
    }

    /// Borrows the underlying [`MapKismetGraph`].
    pub fn graph(&self) -> &MapKismetGraph {
        &self.graph
    }

    /// Canonical map stem currently bound to this runner (`UNVERIFIED`; lane WD-9).
    pub fn map_stem(&self) -> &str {
        &self.graph.map_stem
    }

    /// True once `LevelLoaded` has fired for the currently loaded map (`UNVERIFIED`; lane WD-9).
    pub const fn has_level_loaded_fired(&self) -> bool {
        self.level_loaded_fired
    }

    /// Number of trigger volume nodes that have fired on the currently loaded map (`UNVERIFIED`;
    /// lane WD-9).
    pub fn fired_trigger_count(&self) -> usize {
        self.trigger_state
            .values()
            .filter(|(_, has_fired)| *has_fired)
            .count()
    }

    /// Read-only view of Kismet flags set by executed `SetFlag` / `ToggleAction` nodes on the
    /// currently loaded map (`UNVERIFIED`; lane WD-9).
    pub fn active_flags(&self) -> &DetMap<String, bool> {
        &self.story_flags
    }

    /// Looks up the latest boolean value recorded for `flag` (case-insensitive; `UNVERIFIED`;
    /// lane WD-9).
    pub fn flag_value(&self, flag: &str) -> Option<bool> {
        let trimmed = flag.trim();
        if trimmed.is_empty() {
            return None;
        }
        self.story_flags
            .get(&trimmed.to_ascii_lowercase())
            .copied()
    }

    /// Looks up the latest enabled state recorded for `portal_tag` (case-insensitive;
    /// `UNVERIFIED`; lane WD-9).
    pub fn is_portal_enabled(&self, portal_tag: &str) -> Option<bool> {
        let trimmed = portal_tag.trim();
        if trimmed.is_empty() {
            return None;
        }
        self.portal_enabled
            .get(&trimmed.to_ascii_lowercase())
            .copied()
    }

    /// Total Kismet impulse steps executed across all calls to [`Self::step`].
    pub fn total_steps_executed(&self) -> u64 {
        self.total_steps_executed
    }

    /// Number of ticks on which [`MAX_KISMET_STEPS_PER_TICK`] halted runaway/cyclic execution.
    pub fn step_budget_exceeded_count(&self) -> u64 {
        self.step_budget_exceeded_count
    }

    /// Overrides the per-tick step cap (clamped to `1..=MAX_KISMET_STEPS_PER_TICK`).
    pub fn set_max_steps_per_tick(&mut self, cap: usize) {
        self.max_steps_per_tick = cap.clamp(1, MAX_KISMET_STEPS_PER_TICK);
    }

    /// Configures the per-impulse causal chain depth cap (clamped to `1..=MAX_KISMET_STEPS_PER_TICK`;
    /// `UNVERIFIED` cycle-protection guard).
    pub fn set_max_chain_depth(&mut self, cap: usize) {
        self.max_chain_depth = cap.clamp(1, MAX_KISMET_STEPS_PER_TICK);
    }

    /// Returns the active causal chain depth cap (`UNVERIFIED`).
    pub const fn max_chain_depth(&self) -> usize {
        self.max_chain_depth
    }

    /// Builder enabling the default [`MAX_KISMET_CHAIN_DEPTH`] causal chain depth cap (`UNVERIFIED`).
    pub fn with_default_chain_depth_cap(mut self) -> Self {
        self.max_chain_depth = MAX_KISMET_CHAIN_DEPTH;
        self
    }

    /// Number of outgoing impulses dropped because their causal chain exceeded `max_chain_depth`.
    pub const fn chain_depth_exceeded_count(&self) -> u64 {
        self.chain_depth_exceeded_count
    }

    /// Number of duplicate one-shot / `LevelLoaded` / trigger events ignored.
    pub const fn duplicate_events_dropped_count(&self) -> u64 {
        self.duplicate_events_dropped_count
    }

    /// Number of actor/door/portal commands dropped because their target reference was empty or
    /// absent from the installed `known_actors` table (`UNVERIFIED`).
    pub const fn missing_actor_refs_dropped_count(&self) -> u64 {
        self.missing_actor_refs_dropped_count
    }

    /// Number of non-finite (`NaN`/`Inf`) delta, delay, or Matinee timer values sanitized.
    pub const fn non_finite_timers_sanitized_count(&self) -> u64 {
        self.non_finite_timers_sanitized_count
    }

    /// Installs an optional case-insensitive whitelist of live actor/door/portal tags. Commands
    /// referencing an empty tag or a tag absent from this set are dropped safely and counted in
    /// [`Self::missing_actor_refs_dropped_count`] (`UNVERIFIED`).
    pub fn set_known_actors<I, S>(&mut self, actors: I)
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        let mut set = DetSet::new();
        for a in actors {
            let trimmed = a.into().trim().to_ascii_lowercase();
            if !trimmed.is_empty() {
                set.insert(trimmed);
            }
        }
        self.known_actors = Some(set);
    }

    /// Clears any installed `known_actors` whitelist (empty tags remain rejected).
    pub fn clear_known_actors(&mut self) {
        self.known_actors = None;
    }

    /// Current open state of a `Gate` node, if present.
    pub fn is_gate_open(&self, node_id: NodeId) -> Option<bool> {
        self.gate_open.get(&node_id).copied()
    }

    /// Current count of a `Counter` node, if present.
    pub fn counter_value(&self, node_id: NodeId) -> Option<u32> {
        self.counter_state.get(&node_id).map(|(count, _)| *count)
    }

    /// True if a `MatineeInterp` node is currently playing.
    pub fn is_matinee_active(&self, node_id: NodeId) -> bool {
        self.matinee_state.get(&node_id).is_some_and(|s| s.active)
    }

    /// Advances the Kismet runner by `dt_sec` seconds given `player_pos` (world uu) and any
    /// `external_signals` raised since the previous tick.
    ///
    /// Strictly deterministic, NaN/Inf-safe, and bounded to [`MAX_KISMET_STEPS_PER_TICK`] node
    /// executions per call.
    pub fn step(
        &mut self,
        dt_sec: f32,
        player_pos: [f32; 3],
        external_signals: &[StoryKismetSignal],
    ) -> Vec<StoryKismetCommand> {
        if !dt_sec.is_finite() {
            self.non_finite_timers_sanitized_count =
                self.non_finite_timers_sanitized_count.saturating_add(1);
        }
        let dt = sanitize_dt(dt_sec);
        if !self.elapsed_total_sec.is_finite() {
            self.elapsed_total_sec = 0.0;
            self.non_finite_timers_sanitized_count =
                self.non_finite_timers_sanitized_count.saturating_add(1);
        }
        self.elapsed_total_sec += f64::from(dt);

        let mut commands: Vec<StoryKismetCommand> = Vec::new();
        let mut queue: VecDeque<(NodeId, usize, usize)> = VecDeque::new();

        // 1. LevelLoaded fires once on the first step after map load.
        if !self.level_loaded_fired {
            self.level_loaded_fired = true;
            for (&node_id, &idx) in &self.node_index {
                if matches!(self.graph.nodes[idx].kind, KismetNodeKind::LevelLoaded) {
                    queue.push_back((node_id, 0, 0));
                }
            }
        }

        // 2. Advance active Delay nodes in deterministic NodeId order (guarding against non-finite state).
        if !self.delay_remaining.is_empty() {
            let mut finished_delays = Vec::new();
            let mut sanitized_here = 0u64;
            for (&node_id, remaining) in self.delay_remaining.iter_mut() {
                if !remaining.is_finite() {
                    *remaining = 0.0;
                    sanitized_here = sanitized_here.saturating_add(1);
                }
                *remaining -= dt;
                if *remaining <= 0.0 {
                    finished_delays.push(node_id);
                }
            }
            self.non_finite_timers_sanitized_count =
                self.non_finite_timers_sanitized_count.saturating_add(sanitized_here);
            for node_id in finished_delays {
                self.delay_remaining.remove(&node_id);
                self.enqueue_output_edges(node_id, 0, 0, &mut queue);
            }
        }

        // 3. Flush any pending link-level delayed edges whose due time has arrived (dropping non-finite due_sec).
        if !self.delayed_edges.is_empty() {
            let now = self.elapsed_total_sec;
            let mut ready = Vec::new();
            let mut still_pending = Vec::new();
            for edge in self.delayed_edges.drain(..) {
                if !edge.due_sec.is_finite() {
                    self.non_finite_timers_sanitized_count =
                        self.non_finite_timers_sanitized_count.saturating_add(1);
                    continue;
                }
                if edge.due_sec <= now {
                    ready.push(edge);
                } else {
                    still_pending.push(edge);
                }
            }
            self.delayed_edges = still_pending;
            ready.sort_by(|a, b| {
                a.due_sec
                    .total_cmp(&b.due_sec)
                    .then_with(|| a.order.cmp(&b.order))
            });
            for edge in ready {
                queue.push_back((edge.target_node, edge.target_input, 0));
            }
        }

        // 4. Advance active MatineeInterp tracks in deterministic NodeId order.
        if dt > 0.0 {
            let active_ids: Vec<NodeId> = self
                .matinee_state
                .iter()
                .filter_map(|(&id, st)| st.active.then_some(id))
                .collect();
            for node_id in active_ids {
                let Some(&idx) = self.node_index.get(&node_id) else {
                    continue;
                };
                let (actor_tag, keyframes) = match &self.graph.nodes[idx].kind {
                    KismetNodeKind::MatineeInterp {
                        actor_tag,
                        keyframes,
                        ..
                    } => (actor_tag.clone(), keyframes.clone()),
                    _ => continue,
                };
                let Some(state) = self.matinee_state.get_mut(&node_id) else {
                    continue;
                };
                let mut sanitized_here = 0u64;
                if !state.duration_sec.is_finite() || state.duration_sec < 0.0 {
                    state.duration_sec = sanitize_duration(state.duration_sec);
                    sanitized_here = sanitized_here.saturating_add(1);
                }
                if !state.elapsed_sec.is_finite() || state.elapsed_sec < 0.0 {
                    state.elapsed_sec = 0.0;
                    sanitized_here = sanitized_here.saturating_add(1);
                }
                let mut completed_output: Option<usize> = None;
                if state.reverse {
                    state.elapsed_sec = (state.elapsed_sec - dt).max(0.0);
                    if state.elapsed_sec <= 0.0 {
                        state.active = false;
                        completed_output = Some(1);
                    }
                } else {
                    state.elapsed_sec = (state.elapsed_sec + dt).min(state.duration_sec);
                    if state.elapsed_sec >= state.duration_sec {
                        state.active = false;
                        completed_output = Some(0);
                    }
                }
                let sample_time = state.elapsed_sec;
                self.non_finite_timers_sanitized_count =
                    self.non_finite_timers_sanitized_count.saturating_add(sanitized_here);
                if let Some((pos, yaw_deg)) = sample_matinee_keyframes(&keyframes, sample_time) {
                    let cmd = StoryKismetCommand::MoveStoryActor {
                        actor_tag,
                        pos,
                        yaw_deg,
                    };
                    if self.validate_command_actor_ref(&cmd) {
                        commands.push(cmd);
                    }
                }
                if let Some(out_pin) = completed_output {
                    self.enqueue_output_edges(node_id, out_pin, 0, &mut queue);
                }
            }
        }

        // 5. Evaluate TriggerVolumeTouch nodes against player_pos (strictly NaN/Inf-guarded).
        if is_finite_vec3(player_pos) {
            let trigger_ids: Vec<NodeId> = self.trigger_state.keys().copied().collect();
            for node_id in trigger_ids {
                let Some(&idx) = self.node_index.get(&node_id) else {
                    continue;
                };
                let KismetNodeKind::TriggerVolumeTouch {
                    center,
                    half_extents,
                    once_only,
                    ..
                } = self.graph.nodes[idx].kind
                else {
                    continue;
                };
                let vol = StoryTriggerVolume {
                    volume_id: String::new(),
                    center,
                    half_extents,
                    once_only,
                };
                let inside = vol.contains_point(player_pos);
                let Some((was_inside, has_fired)) = self.trigger_state.get_mut(&node_id) else {
                    continue;
                };
                if inside && !*was_inside && (!once_only || !*has_fired) {
                    *has_fired = true;
                    queue.push_back((node_id, 0, 0));
                }
                *was_inside = inside;
            }
        }

        // 6. Dispatch external gameplay signals in arrival order.
        for signal in external_signals {
            match signal {
                StoryKismetSignal::PulseNode { node_id, input_idx } => {
                    if let Some(&idx) = self.node_index.get(node_id) {
                        let allowed = match &self.graph.nodes[idx].kind {
                            KismetNodeKind::LevelLoaded => {
                                self.duplicate_events_dropped_count =
                                    self.duplicate_events_dropped_count.saturating_add(1);
                                false
                            }
                            KismetNodeKind::RemoteEvent { once_only: true, .. } => {
                                let fresh = self.signal_fired.insert(*node_id);
                                if !fresh {
                                    self.duplicate_events_dropped_count =
                                        self.duplicate_events_dropped_count.saturating_add(1);
                                }
                                fresh
                            }
                            KismetNodeKind::TriggerVolumeTouch { once_only: true, .. } => {
                                if let Some((_, has_fired)) = self.trigger_state.get_mut(node_id) {
                                    if *has_fired {
                                        self.duplicate_events_dropped_count =
                                            self.duplicate_events_dropped_count.saturating_add(1);
                                        false
                                    } else {
                                        *has_fired = true;
                                        true
                                    }
                                } else {
                                    true
                                }
                            }
                            _ => true,
                        };
                        if allowed && queue.len() < MAX_KISMET_QUEUE_PER_TICK {
                            queue.push_back((*node_id, *input_idx, 0));
                        }
                    }
                }
                _ => {
                    self.enqueue_matching_remote_events(signal, 0, &mut queue);
                }
            }
        }

        // 7. Bounded impulse propagation loop.
        let mut steps_this_tick = 0usize;
        while let Some((node_id, input_idx, depth)) = queue.pop_front() {
            if steps_this_tick >= self.max_steps_per_tick {
                self.step_budget_exceeded_count = self.step_budget_exceeded_count.saturating_add(1);
                break;
            }
            let Some(&idx) = self.node_index.get(&node_id) else {
                continue;
            };
            steps_this_tick += 1;
            self.total_steps_executed = self.total_steps_executed.saturating_add(1);

            let kind = self.graph.nodes[idx].kind.clone();
            match kind {
                KismetNodeKind::LevelLoaded
                | KismetNodeKind::TriggerVolumeTouch { .. }
                | KismetNodeKind::RemoteEvent { .. }
                | KismetNodeKind::PassThrough => {
                    self.enqueue_output_edges(node_id, 0, depth, &mut queue);
                }
                KismetNodeKind::ToggleHidden { target_tag, hidden } => {
                    let cur = self.toggle_hidden_state.entry(node_id).or_insert(hidden);
                    let next_hidden = match input_idx {
                        TOGGLE_HIDDEN_INPUT_HIDE => hidden,
                        TOGGLE_HIDDEN_INPUT_UNHIDE => false,
                        TOGGLE_HIDDEN_INPUT_TOGGLE => !*cur,
                        _ => *cur,
                    };
                    *cur = next_hidden;
                    let cmd = StoryKismetCommand::SetActorHidden {
                        target_tag,
                        hidden: next_hidden,
                    };
                    if self.validate_command_actor_ref(&cmd) {
                        commands.push(cmd);
                    }
                    self.enqueue_output_edges(node_id, 0, depth, &mut queue);
                }
                KismetNodeKind::Teleport {
                    target_tag,
                    destination_tag,
                } => {
                    let cmd = StoryKismetCommand::TeleportActor {
                        target_tag,
                        destination_tag,
                    };
                    if self.validate_command_actor_ref(&cmd) {
                        commands.push(cmd);
                    }
                    self.enqueue_output_edges(node_id, 0, depth, &mut queue);
                }
                KismetNodeKind::ToggleAction {
                    target_tag,
                    target_kind,
                    initial_state,
                } => {
                    let cur = self.toggle_state.entry(node_id).or_insert(initial_state);
                    let next_state = match input_idx {
                        TOGGLE_INPUT_ON => true,
                        TOGGLE_INPUT_OFF => false,
                        TOGGLE_INPUT_TOGGLE => !*cur,
                        _ => *cur,
                    };
                    *cur = next_state;
                    let cmd = match target_kind {
                        KismetToggleTargetKind::Door => {
                            if next_state {
                                StoryKismetCommand::OpenDoor { tag: target_tag }
                            } else {
                                StoryKismetCommand::CloseDoor { tag: target_tag }
                            }
                        }
                        KismetToggleTargetKind::Portal => StoryKismetCommand::EnablePortal {
                            portal_tag: target_tag,
                            enabled: next_state,
                        },
                        KismetToggleTargetKind::Flag => StoryKismetCommand::SetFlag {
                            flag: target_tag,
                            value: next_state,
                        },
                    };
                    if self.validate_command_actor_ref(&cmd) {
                        self.record_command_side_effects(&cmd);
                        commands.push(cmd);
                    }
                    self.enqueue_output_edges(node_id, 0, depth, &mut queue);
                }
                KismetNodeKind::Gate { auto_close, .. } => {
                    let open = self.gate_open.entry(node_id).or_insert(false);
                    match input_idx {
                        GATE_INPUT_IN => {
                            if *open {
                                if auto_close {
                                    *open = false;
                                }
                                self.enqueue_output_edges(node_id, 0, depth, &mut queue);
                            }
                        }
                        GATE_INPUT_OPEN => *open = true,
                        GATE_INPUT_CLOSE => *open = false,
                        GATE_INPUT_TOGGLE => *open = !*open,
                        _ => {}
                    }
                }
                KismetNodeKind::Delay { duration_sec } => match input_idx {
                    DELAY_INPUT_START => {
                        if !duration_sec.is_finite() {
                            self.non_finite_timers_sanitized_count =
                                self.non_finite_timers_sanitized_count.saturating_add(1);
                        }
                        let dur = sanitize_duration(duration_sec);
                        if dur <= 0.0 {
                            self.delay_remaining.remove(&node_id);
                            self.enqueue_output_edges(node_id, 0, depth, &mut queue);
                        } else {
                            self.delay_remaining.insert(node_id, dur);
                        }
                    }
                    DELAY_INPUT_STOP => {
                        if self.delay_remaining.remove(&node_id).is_some() {
                            self.enqueue_output_edges(node_id, 1, depth, &mut queue);
                        }
                    }
                    _ => {}
                },
                KismetNodeKind::Counter { target_count, .. } => {
                    let entry = self.counter_state.entry(node_id).or_insert((0, false));
                    match input_idx {
                        COUNTER_INPUT_INCREMENT => {
                            entry.0 = entry.0.saturating_add(1);
                            if !entry.1 && entry.0 >= target_count {
                                entry.1 = true;
                                self.enqueue_output_edges(node_id, 0, depth, &mut queue);
                            }
                        }
                        COUNTER_INPUT_RESET => {
                            entry.0 = 0;
                            entry.1 = false;
                        }
                        _ => {}
                    }
                }
                KismetNodeKind::MatineeInterp {
                    track_id,
                    actor_tag,
                    keyframes,
                    duration_sec,
                } => {
                    if !duration_sec.is_finite() {
                        self.non_finite_timers_sanitized_count =
                            self.non_finite_timers_sanitized_count.saturating_add(1);
                    }
                    let dur = sanitize_duration(duration_sec);
                    match input_idx {
                        MATINEE_INPUT_PLAY => {
                            let start_cmd = if let Some((pos, yaw_deg)) = sample_matinee_keyframes(&keyframes, 0.0) {
                                StoryKismetCommand::MoveStoryActor {
                                    actor_tag: actor_tag.clone(),
                                    pos,
                                    yaw_deg,
                                }
                            } else {
                                StoryKismetCommand::PlayMatinee {
                                    track_id: track_id.clone(),
                                    actor_tag: actor_tag.clone(),
                                    duration_sec: dur,
                                    reverse: false,
                                }
                            };
                            if self.validate_command_actor_ref(&start_cmd) {
                                commands.push(start_cmd);
                            }
                            if dur <= 0.0 {
                                let max_finite_t = keyframes
                                    .iter()
                                    .filter_map(|k| k.time_sec.is_finite().then_some(k.time_sec))
                                    .fold(None, |acc: Option<f32>, t| Some(acc.map_or(t, |m| m.max(t))));
                                if let Some(max_t) = max_finite_t
                                    && max_t > 0.0
                                    && let Some((pos, yaw_deg)) =
                                        sample_matinee_keyframes(&keyframes, max_t)
                                {
                                    let end_cmd = StoryKismetCommand::MoveStoryActor {
                                        actor_tag,
                                        pos,
                                        yaw_deg,
                                    };
                                    if self.validate_command_actor_ref(&end_cmd) {
                                        commands.push(end_cmd);
                                    }
                                }
                                self.matinee_state.insert(
                                    node_id,
                                    MatineePlayState {
                                        active: false,
                                        elapsed_sec: 0.0,
                                        reverse: false,
                                        duration_sec: 0.0,
                                    },
                                );
                                self.enqueue_output_edges(node_id, 0, depth, &mut queue);
                            } else {
                                self.matinee_state.insert(
                                    node_id,
                                    MatineePlayState {
                                        active: true,
                                        elapsed_sec: 0.0,
                                        reverse: false,
                                        duration_sec: dur,
                                    },
                                );
                            }
                        }
                        MATINEE_INPUT_REVERSE => {
                            let start_time = self
                                .matinee_state
                                .get(&node_id)
                                .map(|s| if s.elapsed_sec.is_finite() && s.elapsed_sec > 0.0 { s.elapsed_sec } else { dur })
                                .unwrap_or(dur);
                            let rev_cmd = if let Some((pos, yaw_deg)) = sample_matinee_keyframes(&keyframes, start_time) {
                                StoryKismetCommand::MoveStoryActor {
                                    actor_tag,
                                    pos,
                                    yaw_deg,
                                }
                            } else {
                                StoryKismetCommand::PlayMatinee {
                                    track_id,
                                    actor_tag,
                                    duration_sec: dur,
                                    reverse: true,
                                }
                            };
                            if self.validate_command_actor_ref(&rev_cmd) {
                                commands.push(rev_cmd);
                            }
                            if dur <= 0.0 || start_time <= 0.0 {
                                self.matinee_state.insert(
                                    node_id,
                                    MatineePlayState {
                                        active: false,
                                        elapsed_sec: 0.0,
                                        reverse: true,
                                        duration_sec: dur,
                                    },
                                );
                                self.enqueue_output_edges(node_id, 1, depth, &mut queue);
                            } else {
                                self.matinee_state.insert(
                                    node_id,
                                    MatineePlayState {
                                        active: true,
                                        elapsed_sec: start_time,
                                        reverse: true,
                                        duration_sec: dur,
                                    },
                                );
                            }
                        }
                        MATINEE_INPUT_STOP => {
                            if let Some(st) = self.matinee_state.get_mut(&node_id) {
                                st.active = false;
                            }
                        }
                        _ => {}
                    }
                }
                KismetNodeKind::EmitCommand(cmd) => {
                    if self.validate_command_actor_ref(&cmd) {
                        self.record_command_side_effects(&cmd);
                        commands.push(cmd);
                    }
                    self.enqueue_output_edges(node_id, 0, depth, &mut queue);
                }
                KismetNodeKind::OneShotCommand(cmd) => {
                    if self.one_shot_action_fired.insert(node_id) {
                        if self.validate_command_actor_ref(&cmd) {
                            self.record_command_side_effects(&cmd);
                            commands.push(cmd);
                        }
                        self.enqueue_output_edges(node_id, 0, depth, &mut queue);
                    } else {
                        self.duplicate_events_dropped_count =
                            self.duplicate_events_dropped_count.saturating_add(1);
                    }
                }
                KismetNodeKind::ActivateRemoteEvent { event_name } => {
                    let sig = StoryKismetSignal::RemoteEvent(event_name);
                    self.enqueue_matching_remote_events(&sig, depth, &mut queue);
                    self.enqueue_output_edges(node_id, 0, depth, &mut queue);
                }
            }
        }

        commands
    }

    fn validate_command_actor_ref(&mut self, cmd: &StoryKismetCommand) -> bool {
        let check_tag = |tag: &str, known: Option<&DetSet<String>>| -> bool {
            let trimmed = tag.trim();
            if trimmed.is_empty() {
                return false;
            }
            match known {
                Some(set) => set.contains(&trimmed.to_ascii_lowercase()),
                None => true,
            }
        };
        let known = self.known_actors.as_ref();
        let ok = match cmd {
            StoryKismetCommand::UnlockDoor { tag }
            | StoryKismetCommand::OpenDoor { tag }
            | StoryKismetCommand::CloseDoor { tag }
            | StoryKismetCommand::SetDoorOpen { tag, .. } => check_tag(tag, known),
            StoryKismetCommand::EnablePortal { portal_tag, .. } => check_tag(portal_tag, known),
            StoryKismetCommand::SetActorHidden { target_tag, .. } => check_tag(target_tag, known),
            StoryKismetCommand::TeleportActor {
                target_tag,
                destination_tag,
            } => {
                let target_ok = check_tag(target_tag, known);
                let dest_ok = match known {
                    Some(_) => check_tag(destination_tag, known),
                    None => true,
                };
                target_ok && dest_ok
            }
            StoryKismetCommand::MoveStoryActor { actor_tag, pos, yaw_deg } => {
                check_tag(actor_tag, known) && is_finite_vec3(*pos) && yaw_deg.is_finite()
            }
            StoryKismetCommand::PlayMatinee { actor_tag, .. } => {
                // Allow empty actor_tag on generic Matinee playback handoffs only when no whitelist is active.
                if actor_tag.trim().is_empty() {
                    known.is_none()
                } else {
                    check_tag(actor_tag, known)
                }
            }
            _ => true,
        };
        if !ok {
            self.missing_actor_refs_dropped_count =
                self.missing_actor_refs_dropped_count.saturating_add(1);
        }
        ok
    }

    fn record_command_side_effects(&mut self, cmd: &StoryKismetCommand) {
        match cmd {
            StoryKismetCommand::SetFlag { flag, value } => {
                let key = flag.trim().to_ascii_lowercase();
                if !key.is_empty() {
                    self.story_flags.insert(key, *value);
                }
            }
            StoryKismetCommand::EnablePortal {
                portal_tag,
                enabled,
            } => {
                let key = portal_tag.trim().to_ascii_lowercase();
                if !key.is_empty() {
                    self.portal_enabled.insert(key, *enabled);
                }
            }
            _ => {}
        }
    }

    fn enqueue_output_edges(
        &mut self,
        node_id: NodeId,
        output_idx: usize,
        parent_depth: usize,
        queue: &mut VecDeque<(NodeId, usize, usize)>,
    ) {
        let Some(&idx) = self.node_index.get(&node_id) else {
            return;
        };
        let next_depth = parent_depth.saturating_add(1);
        let edges = self.graph.nodes[idx].outputs.clone();
        for edge in edges {
            if edge.output_idx != output_idx {
                continue;
            }
            if !self.node_index.contains_key(&edge.target_node) {
                continue;
            }
            if !edge.delay_sec.is_finite() {
                self.non_finite_timers_sanitized_count =
                    self.non_finite_timers_sanitized_count.saturating_add(1);
            }
            let delay = sanitize_duration(edge.delay_sec);
            if delay > 0.0 {
                if self.delayed_edges.len() < MAX_KISMET_NODES.saturating_mul(4) {
                    self.edge_order_seq = self.edge_order_seq.saturating_add(1);
                    self.delayed_edges.push(PendingDelayedEdge {
                        due_sec: self.elapsed_total_sec + f64::from(delay),
                        order: self.edge_order_seq,
                        target_node: edge.target_node,
                        target_input: edge.target_input,
                    });
                }
            } else if next_depth > self.max_chain_depth {
                self.chain_depth_exceeded_count =
                    self.chain_depth_exceeded_count.saturating_add(1);
            } else if queue.len() < MAX_KISMET_QUEUE_PER_TICK {
                queue.push_back((edge.target_node, edge.target_input, next_depth));
            }
        }
    }

    fn enqueue_matching_remote_events(
        &mut self,
        signal: &StoryKismetSignal,
        parent_depth: usize,
        queue: &mut VecDeque<(NodeId, usize, usize)>,
    ) {
        let next_depth = parent_depth.saturating_add(1);
        let matching_ids: Vec<(NodeId, bool)> = self
            .node_index
            .iter()
            .filter_map(|(&node_id, &idx)| {
                let KismetNodeKind::RemoteEvent {
                    event_name,
                    once_only,
                } = &self.graph.nodes[idx].kind
                else {
                    return None;
                };
                signal_matches_event_name(signal, event_name).then_some((node_id, *once_only))
            })
            .collect();

        for (node_id, once_only) in matching_ids {
            if once_only && !self.signal_fired.insert(node_id) {
                self.duplicate_events_dropped_count =
                    self.duplicate_events_dropped_count.saturating_add(1);
                continue;
            }
            if next_depth > self.max_chain_depth {
                self.chain_depth_exceeded_count =
                    self.chain_depth_exceeded_count.saturating_add(1);
                continue;
            }
            if queue.len() < MAX_KISMET_QUEUE_PER_TICK {
                queue.push_back((node_id, 0, next_depth));
            }
        }
    }
}

fn signal_matches_event_name(signal: &StoryKismetSignal, event_name: &str) -> bool {
    match signal {
        StoryKismetSignal::RemoteEvent(name) => event_name.eq_ignore_ascii_case(name),
        StoryKismetSignal::InteractableActivated { tag } => {
            event_name.eq_ignore_ascii_case(tag)
                || event_name
                    .strip_prefix("interact:")
                    .is_some_and(|rest| rest.eq_ignore_ascii_case(tag))
        }
        StoryKismetSignal::EnemyDefeated { wave_tag } => event_name
            .strip_prefix("enemy_defeated:")
            .is_some_and(|rest| rest.eq_ignore_ascii_case(wave_tag)),
        StoryKismetSignal::MissionObjectiveCompleted {
            mission_id,
            objective_id,
        } => {
            let expected = format!("objective:{mission_id}:{objective_id}");
            event_name.eq_ignore_ascii_case(&expected)
        }
        StoryKismetSignal::PulseNode { .. } => false,
    }
}

// ------------------------------------------------------------------------------------------------
// Math & interpolation helpers (deterministic, NaN/Inf-safe, N2/N3-compliant)
// ------------------------------------------------------------------------------------------------

fn is_finite_vec3(v: [f32; 3]) -> bool {
    v[0].is_finite() && v[1].is_finite() && v[2].is_finite()
}

fn sanitize_dt(dt_sec: f32) -> f32 {
    if !dt_sec.is_finite() || dt_sec <= 0.0 {
        0.0
    } else {
        dt_sec.min(MAX_STEP_DT_SEC)
    }
}

fn sanitize_duration(duration_sec: f32) -> f32 {
    if !duration_sec.is_finite() || duration_sec <= 0.0 {
        0.0
    } else {
        duration_sec.min(3600.0)
    }
}

/// Shortest-arc linear interpolation between two angles in degrees, returning a value in `[0.0, 360.0)`.
pub fn lerp_yaw_deg(a: f32, b: f32, t: f32) -> f32 {
    if !a.is_finite() || !b.is_finite() || !t.is_finite() {
        return 0.0;
    }
    let a = f64::from(a) % 360.0;
    let b = f64::from(b) % 360.0;
    let t = f64::from(t.clamp(0.0, 1.0));
    let mut delta = (b - a) % 360.0;
    if delta > 180.0 {
        delta -= 360.0;
    } else if delta < -180.0 {
        delta += 360.0;
    }
    let mut out = ((a + delta * t) % 360.0) as f32;
    if out < 0.0 {
        out += 360.0;
    }
    if !out.is_finite() || out == 360.0 || out == 0.0 {
        out = 0.0;
    }
    out
}

/// Evaluates `[pos, yaw_deg]` along a sorted or unsorted slice of [`MatineeKeyframe`]s at `time_sec`.
pub fn sample_matinee_keyframes(keyframes: &[MatineeKeyframe], time_sec: f32) -> Option<([f32; 3], f32)> {
    let mut valid: Vec<MatineeKeyframe> = keyframes
        .iter()
        .copied()
        .filter(|k| k.time_sec.is_finite() && is_finite_vec3(k.pos) && k.yaw_deg.is_finite())
        .collect();
    if valid.is_empty() {
        return None;
    }
    valid.sort_by(|a, b| a.time_sec.total_cmp(&b.time_sec));
    let t = if time_sec.is_finite() { time_sec } else { 0.0 };
    if valid.len() == 1 || t <= valid[0].time_sec {
        let first = valid[0];
        return Some((first.pos, lerp_yaw_deg(first.yaw_deg, first.yaw_deg, 0.0)));
    }
    let last = valid[valid.len() - 1];
    if t >= last.time_sec {
        return Some((last.pos, lerp_yaw_deg(last.yaw_deg, last.yaw_deg, 0.0)));
    }
    let next_idx = valid
        .iter()
        .position(|k| t < k.time_sec)
        .unwrap_or(valid.len() - 1);
    let a = valid[next_idx.saturating_sub(1)];
    let b = valid[next_idx];
    let span = f64::from(b.time_sec) - f64::from(a.time_sec);
    if !span.is_finite() || span <= 0.0 {
        return Some((a.pos, lerp_yaw_deg(a.yaw_deg, a.yaw_deg, 0.0)));
    }
    let frac = ((f64::from(t) - f64::from(a.time_sec)) / span).clamp(0.0, 1.0);
    let pos = [
        (f64::from(a.pos[0]) + (f64::from(b.pos[0]) - f64::from(a.pos[0])) * frac) as f32,
        (f64::from(a.pos[1]) + (f64::from(b.pos[1]) - f64::from(a.pos[1])) * frac) as f32,
        (f64::from(a.pos[2]) + (f64::from(b.pos[2]) - f64::from(a.pos[2])) * frac) as f32,
    ];
    let yaw = lerp_yaw_deg(a.yaw_deg, b.yaw_deg, frac as f32);
    Some((pos, yaw))
}

// ------------------------------------------------------------------------------------------------
// Early-Game Story Graph Builder (UNVERIFIED host stand-in graphs)
// ------------------------------------------------------------------------------------------------

/// Runtime-supplied world anchor coordinates for the `Glacial_P` (`Windshear Waste`) stand-in
/// Kismet graph (`UNVERIFIED`; default values are neutral synthetic offsets containing zero real
/// map coordinates; lane WD-9).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct GlacialKismetAnchors {
    pub claptrap_start: [f32; 3],
    pub claptrap_place_entry: [f32; 3],
    pub windshear_exit_gate: [f32; 3],
    pub knuckle_dragger_arena: [f32; 3],
}

impl Default for GlacialKismetAnchors {
    fn default() -> Self {
        Self {
            claptrap_start: [200.0, 0.0, 0.0],
            claptrap_place_entry: [1600.0, 0.0, 0.0],
            windshear_exit_gate: [2900.0, -80.0, 0.0],
            knuckle_dragger_arena: [4200.0, 0.0, 0.0],
        }
    }
}

impl GlacialKismetAnchors {
    /// Returns a NaN/Inf-safe copy where any non-finite anchor falls back to its neutral synthetic default.
    pub fn sanitized(&self) -> Self {
        let d = Self::default();
        Self {
            claptrap_start: sanitize_anchor_vec3(self.claptrap_start, d.claptrap_start),
            claptrap_place_entry: sanitize_anchor_vec3(self.claptrap_place_entry, d.claptrap_place_entry),
            windshear_exit_gate: sanitize_anchor_vec3(self.windshear_exit_gate, d.windshear_exit_gate),
            knuckle_dragger_arena: sanitize_anchor_vec3(self.knuckle_dragger_arena, d.knuckle_dragger_arena),
        }
    }
}

/// Runtime-supplied world anchor coordinates for the `Ice_P` (`Three Horns - Divide`) stand-in
/// Kismet graph (`UNVERIFIED`; default values are neutral synthetic offsets containing zero real
/// map coordinates; lane WD-9).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct ThreeHornsKismetAnchors {
    pub catch_a_ride_station: [f32; 3],
    pub reiss_ambush_site: [f32; 3],
    pub sanctuary_main_gate: [f32; 3],
}

impl Default for ThreeHornsKismetAnchors {
    fn default() -> Self {
        Self {
            catch_a_ride_station: [1000.0, 150.0, 0.0],
            reiss_ambush_site: [2300.0, -400.0, 0.0],
            sanctuary_main_gate: [3800.0, 250.0, 0.0],
        }
    }
}

impl ThreeHornsKismetAnchors {
    /// Returns a NaN/Inf-safe copy where any non-finite anchor falls back to its neutral synthetic default.
    pub fn sanitized(&self) -> Self {
        let d = Self::default();
        Self {
            catch_a_ride_station: sanitize_anchor_vec3(self.catch_a_ride_station, d.catch_a_ride_station),
            reiss_ambush_site: sanitize_anchor_vec3(self.reiss_ambush_site, d.reiss_ambush_site),
            sanctuary_main_gate: sanitize_anchor_vec3(self.sanctuary_main_gate, d.sanctuary_main_gate),
        }
    }
}

/// Unified runtime anchor bundle passed to [`StoryKismetRunner::rebuild_for_map`] when
/// transitioning between `Glacial_P`, `SouthernShelf_P`, `Ice_P`, and `Sanctuary_P`
/// (`UNVERIFIED`; lane WD-9).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Default)]
pub enum MapKismetAnchors {
    /// Uses the target map's neutral synthetic default anchors.
    #[default]
    Default,
    Glacial(GlacialKismetAnchors),
    SouthernShelf(SouthernShelfKismetAnchors),
    ThreeHornsDivide(ThreeHornsKismetAnchors),
    Sanctuary(SanctuaryKismetAnchors),
}

/// Runtime-supplied world anchor coordinates for the `SouthernShelf_P` stand-in Kismet graph
/// (`UNVERIFIED`; default values are neutral synthetic offsets containing zero real map coordinates).
///
/// Any non-finite (`NaN` / `Inf`) coordinate supplied at runtime sanitizes cleanly to its neutral
/// synthetic default via [`Self::sanitized`].
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct SouthernShelfKismetAnchors {
    pub liars_berg_gate: [f32; 3],
    pub hammerlock_talk_zone: [f32; 3],
    pub boom_bewm_courtyard: [f32; 3],
    pub flynt_ship_lift: [f32; 3],
    pub flynt_ship_deck: [f32; 3],
    pub claptrap_ferry_dock: [f32; 3],
    pub claptrap_ferry_exit: [f32; 3],
}

impl Default for SouthernShelfKismetAnchors {
    fn default() -> Self {
        Self {
            liars_berg_gate: [2400.0, -300.0, 0.0],
            hammerlock_talk_zone: [2650.0, -250.0, 0.0],
            boom_bewm_courtyard: [4800.0, -200.0, 0.0],
            flynt_ship_lift: [6200.0, 150.0, 0.0],
            flynt_ship_deck: [6400.0, 150.0, 720.0],
            claptrap_ferry_dock: [7600.0, 200.0, 0.0],
            claptrap_ferry_exit: [8800.0, 200.0, 0.0],
        }
    }
}

impl SouthernShelfKismetAnchors {
    /// Returns a NaN/Inf-safe copy where any non-finite anchor falls back to its neutral synthetic default.
    pub fn sanitized(&self) -> Self {
        let d = Self::default();
        Self {
            liars_berg_gate: sanitize_anchor_vec3(self.liars_berg_gate, d.liars_berg_gate),
            hammerlock_talk_zone: sanitize_anchor_vec3(self.hammerlock_talk_zone, d.hammerlock_talk_zone),
            boom_bewm_courtyard: sanitize_anchor_vec3(self.boom_bewm_courtyard, d.boom_bewm_courtyard),
            flynt_ship_lift: sanitize_anchor_vec3(self.flynt_ship_lift, d.flynt_ship_lift),
            flynt_ship_deck: sanitize_anchor_vec3(self.flynt_ship_deck, d.flynt_ship_deck),
            claptrap_ferry_dock: sanitize_anchor_vec3(self.claptrap_ferry_dock, d.claptrap_ferry_dock),
            claptrap_ferry_exit: sanitize_anchor_vec3(self.claptrap_ferry_exit, d.claptrap_ferry_exit),
        }
    }
}

/// Runtime-supplied world anchor coordinates and trigger extents for the `Sanctuary_P` stand-in
/// Kismet graph (`UNVERIFIED`; default values are neutral synthetic offsets containing zero real map
/// coordinates).
///
/// Any non-finite (`NaN` / `Inf`) coordinate or non-positive extent sanitizes cleanly via
/// [`Self::sanitized`].
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct SanctuaryKismetAnchors {
    pub firing_range_entry: [f32; 3],
    pub firing_range_half_extents: [f32; 3],
    pub fast_travel_plaza: [f32; 3],
    pub fast_travel_half_extents: [f32; 3],
    pub moxxi_plaza: [f32; 3],
    pub zed_plaza: [f32; 3],
    pub crazy_earl_plaza: [f32; 3],
    pub npc_plaza_half_extents: [f32; 3],
}

impl Default for SanctuaryKismetAnchors {
    fn default() -> Self {
        Self {
            firing_range_entry: [1200.0, 0.0, 0.0],
            firing_range_half_extents: [250.0, 250.0, 180.0],
            fast_travel_plaza: [0.0, 1200.0, 0.0],
            fast_travel_half_extents: [300.0, 300.0, 200.0],
            moxxi_plaza: [-1200.0, 600.0, 0.0],
            zed_plaza: [1200.0, 1200.0, 0.0],
            crazy_earl_plaza: [-1200.0, -1200.0, 0.0],
            npc_plaza_half_extents: [260.0, 260.0, 180.0],
        }
    }
}

impl SanctuaryKismetAnchors {
    /// Returns a NaN/Inf-safe copy where non-finite anchors fall back to neutral synthetic defaults
    /// and trigger half-extents clamp to `[10.0, 2000.0]` uu.
    pub fn sanitized(&self) -> Self {
        let d = Self::default();
        Self {
            firing_range_entry: sanitize_anchor_vec3(self.firing_range_entry, d.firing_range_entry),
            firing_range_half_extents: sanitize_half_extents(
                self.firing_range_half_extents,
                d.firing_range_half_extents,
            ),
            fast_travel_plaza: sanitize_anchor_vec3(self.fast_travel_plaza, d.fast_travel_plaza),
            fast_travel_half_extents: sanitize_half_extents(
                self.fast_travel_half_extents,
                d.fast_travel_half_extents,
            ),
            moxxi_plaza: sanitize_anchor_vec3(self.moxxi_plaza, d.moxxi_plaza),
            zed_plaza: sanitize_anchor_vec3(self.zed_plaza, d.zed_plaza),
            crazy_earl_plaza: sanitize_anchor_vec3(self.crazy_earl_plaza, d.crazy_earl_plaza),
            npc_plaza_half_extents: sanitize_half_extents(
                self.npc_plaza_half_extents,
                d.npc_plaza_half_extents,
            ),
        }
    }
}

fn sanitize_anchor_vec3(v: [f32; 3], fallback: [f32; 3]) -> [f32; 3] {
    if is_finite_vec3(v) {
        [
            v[0].clamp(-1_000_000.0, 1_000_000.0),
            v[1].clamp(-1_000_000.0, 1_000_000.0),
            v[2].clamp(-1_000_000.0, 1_000_000.0),
        ]
    } else {
        fallback
    }
}

fn sanitize_half_extents(ext: [f32; 3], fallback: [f32; 3]) -> [f32; 3] {
    if is_finite_vec3(ext) && ext[0] > 0.0 && ext[1] > 0.0 && ext[2] > 0.0 {
        [
            ext[0].clamp(10.0, 2000.0),
            ext[1].clamp(10.0, 2000.0),
            ext[2].clamp(10.0, 2000.0),
        ]
    } else {
        fallback
    }
}

/// Builds a clean-room early-game or Sanctuary hub Kismet story graph for `map_stem` (`UNVERIFIED`
/// host stand-in).
///
/// Supported maps:
/// - **`GlacialIntro_P` / `Glacial_P`** (Windshear Waste): wake-up -> HUD bootup -> Claptrap escort
///   -> pistol cabinet -> exit gate unlock -> Knuckle Dragger ambush -> eye recovery.
/// - **`SouthernShelf_P`** (Southern Shelf / Liar's Berg): Liar's Berg discovery -> Hammerlock intro &
///   raider clear -> electric fence fuse box -> Boom & Bewm gate breach -> Captain Flynt ship lift &
///   deck defeat -> Claptrap ferry exit to `Ice_P`.
/// - **`Ice_P`** (Three Horns Divide): discovery -> Catch-A-Ride station -> Reiss power core ambush
///   -> Sanctuary gate power-up & lift.
/// - **`Sanctuary_P`** (Sanctuary hub): discovery -> Firing Range entry & Marcus range intro gate ->
///   Fast Travel plaza proximity -> Moxxi / Dr. Zed / Crazy Earl plaza event signals.
///
/// Unknown map stems yield a minimal stand-in graph containing a single `LevelLoaded` node.
/// Every default coordinate, trigger volume, duration, and own-words subtitle here is an
/// **UNVERIFIED** host stand-in until full cooked Kismet property bindings are verified against the
/// running game.
pub fn build_early_game_kismet_graph(map_stem: &str) -> MapKismetGraph {
    build_early_game_kismet_graph_with_anchors(map_stem, &MapKismetAnchors::Default)
}

/// Builds a clean-room early-game or Sanctuary hub Kismet story graph for `map_stem`, rebinding
/// trigger and Matinee world anchors from `anchors` when the variant matches `map_stem`
/// (`UNVERIFIED`; lane WD-9).
pub fn build_early_game_kismet_graph_with_anchors(
    map_stem: &str,
    anchors: &MapKismetAnchors,
) -> MapKismetGraph {
    let canonical = canonical_level_stem(map_stem);
    match canonical.to_ascii_lowercase().as_str() {
        "glacial_p" => match anchors {
            MapKismetAnchors::Glacial(a) => build_glacial_kismet_graph_with_anchors(a),
            _ => build_glacial_story_graph(),
        },
        "southernshelf_p" => match anchors {
            MapKismetAnchors::SouthernShelf(a) => build_southern_shelf_kismet_graph_with_anchors(a),
            _ => build_southern_shelf_story_graph(),
        },
        "ice_p" => match anchors {
            MapKismetAnchors::ThreeHornsDivide(a) => build_three_horns_kismet_graph_with_anchors(a),
            _ => build_three_horns_divide_story_graph(),
        },
        "sanctuary_p" => match anchors {
            MapKismetAnchors::Sanctuary(a) => build_sanctuary_kismet_graph_with_anchors(a),
            _ => build_sanctuary_kismet_graph_with_anchors(&SanctuaryKismetAnchors::default()),
        },
        _ => MapKismetGraph {
            map_stem: canonical,
            nodes: vec![KismetNode::new(
                1,
                "StandIn_LevelLoaded",
                "Engine.SeqEvent_LevelLoaded",
                KismetNodeKind::LevelLoaded,
            )],
            triggers: Vec::new(),
            matinee_tracks: Vec::new(),
            is_stand_in: true,
            truncated: false,
        },
    }
}

struct StandInBuilder {
    graph: MapKismetGraph,
}

impl StandInBuilder {
    fn new(map_stem: &str) -> Self {
        Self {
            graph: MapKismetGraph {
                map_stem: map_stem.to_string(),
                nodes: Vec::new(),
                triggers: Vec::new(),
                matinee_tracks: Vec::new(),
                is_stand_in: true,
                truncated: false,
            },
        }
    }

    fn node(&mut self, id: NodeId, name: &str, cls: &str, kind: KismetNodeKind, next: Option<NodeId>) {
        let outputs = next.map(|t| vec![KismetOutputEdge::to(t)]).unwrap_or_default();
        self.graph
            .nodes
            .push(KismetNode::new(id, name, cls, kind).with_outputs(outputs));
    }

    fn node_with_edges(
        &mut self,
        id: NodeId,
        name: &str,
        cls: &str,
        kind: KismetNodeKind,
        outputs: Vec<KismetOutputEdge>,
    ) {
        self.graph
            .nodes
            .push(KismetNode::new(id, name, cls, kind).with_outputs(outputs));
    }

    fn trigger_with_edges(
        &mut self,
        id: NodeId,
        name: &str,
        volume_id: &str,
        center: [f32; 3],
        half_extents: [f32; 3],
        once_only: bool,
        outputs: Vec<KismetOutputEdge>,
    ) {
        self.graph
            .triggers
            .push(StoryTriggerVolume::new(volume_id, center, half_extents, once_only));
        self.node_with_edges(
            id,
            name,
            "Engine.SeqEvent_Touch",
            KismetNodeKind::TriggerVolumeTouch {
                volume_id: volume_id.to_string(),
                center,
                half_extents,
                once_only,
            },
            outputs,
        );
    }

    fn trigger(
        &mut self,
        id: NodeId,
        name: &str,
        volume_id: &str,
        center: [f32; 3],
        half_extents: [f32; 3],
        once_only: bool,
        next: Option<NodeId>,
    ) {
        self.graph
            .triggers
            .push(StoryTriggerVolume::new(volume_id, center, half_extents, once_only));
        self.node(
            id,
            name,
            "Engine.SeqEvent_Touch",
            KismetNodeKind::TriggerVolumeTouch {
                volume_id: volume_id.to_string(),
                center,
                half_extents,
                once_only,
            },
            next,
        );
    }

    fn matinee(
        &mut self,
        id: NodeId,
        name: &str,
        track_id: &str,
        actor_tag: &str,
        keyframes: Vec<MatineeKeyframe>,
        duration_sec: f32,
        next: Option<NodeId>,
    ) {
        self.graph.matinee_tracks.push(StoryMatineeTrack::new(
            track_id,
            actor_tag,
            keyframes.clone(),
            duration_sec,
        ));
        self.node(
            id,
            name,
            "Engine.SeqAct_Interp",
            KismetNodeKind::MatineeInterp {
                track_id: track_id.to_string(),
                actor_tag: actor_tag.to_string(),
                keyframes,
                duration_sec,
            },
            next,
        );
    }

    fn remote_event(&mut self, id: NodeId, name: &str, event_name: &str, next: Option<NodeId>) {
        self.node(
            id,
            name,
            "Engine.SeqEvent_RemoteEvent",
            KismetNodeKind::RemoteEvent {
                event_name: event_name.to_string(),
                once_only: false,
            },
            next,
        );
    }

    fn unlock_and_open_door(
        &mut self,
        unlock_id: NodeId,
        open_id: NodeId,
        prefix: &str,
        door_tag: &str,
        next: Option<NodeId>,
    ) {
        self.node(
            unlock_id,
            &format!("{prefix}_Unlock"),
            "WillowGame.WillowSeqAct_UnlockDoor",
            KismetNodeKind::EmitCommand(StoryKismetCommand::UnlockDoor {
                tag: door_tag.to_string(),
            }),
            Some(open_id),
        );
        self.node(
            open_id,
            &format!("{prefix}_Open"),
            "WillowGame.WillowSeqAct_SetDoorOpen",
            KismetNodeKind::EmitCommand(StoryKismetCommand::SetDoorOpen {
                tag: door_tag.to_string(),
                open: true,
            }),
            next,
        );
    }

    fn finish(self) -> MapKismetGraph {
        self.graph
    }
}

/// Chapter 1 (`GlacialIntro_P` / `Glacial_P` — Windshear Waste; **UNVERIFIED** host stand-in).
fn build_glacial_story_graph() -> MapKismetGraph {
    build_glacial_kismet_graph_with_anchors(&GlacialKismetAnchors::default())
}

/// Builds the Chapter 1 (`Glacial_P` / Windshear Waste) clean-room stand-in Kismet graph driven
/// by runtime-supplied [`GlacialKismetAnchors`] (`UNVERIFIED`; non-finite anchors sanitize cleanly
/// to neutral synthetic defaults; lane WD-9).
pub fn build_glacial_kismet_graph_with_anchors(anchors: &GlacialKismetAnchors) -> MapKismetGraph {
    let a = anchors.sanitized();
    let mid_escort = [
        0.5 * (a.claptrap_start[0] + a.claptrap_place_entry[0]),
        0.5 * (a.claptrap_start[1] + a.claptrap_place_entry[1]) + 120.0,
        0.5 * (a.claptrap_start[2] + a.claptrap_place_entry[2]),
    ];
    let mut b = StandInBuilder::new("Glacial_P");

    // Beat 1: Map load -> Windshear Waste discovery -> Claptrap wake-up -> Mission start -> Delay -> HUD bootup -> Escort
    b.node(1, "Glacial_LevelLoaded", "Engine.SeqEvent_LevelLoaded", KismetNodeKind::LevelLoaded, Some(2));
    b.node(
        2,
        "Glacial_WorldDiscovery",
        "WillowGame.WillowSeqAct_Discovery",
        KismetNodeKind::EmitCommand(StoryKismetCommand::ShowWorldDiscovery {
            area_name: "Windshear Waste".to_string(),
            is_first: true,
        }),
        Some(3),
    );
    b.node(
        3,
        "Glacial_ClaptrapWakeupDialog",
        "WillowGame.WillowSeqAct_PlayDialog",
        KismetNodeKind::EmitCommand(StoryKismetCommand::PlayDialog {
            speaker: "Claptrap".to_string(),
            line_key: "story_glacial_wakeup".to_string(),
            subtitle: "[Stand-in] Claptrap wakes the Vault Hunter in Windshear Waste.".to_string(),
            portrait_hint: "claptrap".to_string(),
            is_echo: false,
        }),
        Some(4),
    );
    b.node(
        4,
        "Glacial_MissionStart",
        "WillowGame.WillowSeqAct_UpdateMission",
        KismetNodeKind::EmitCommand(StoryKismetCommand::AdvanceMission {
            mission_id: "my_first_gun".to_string(),
            objective_id: "follow_claptrap_bootup".to_string(),
        }),
        Some(5),
    );
    b.node(5, "Glacial_HudBootupDelay", "Engine.SeqAct_Delay", KismetNodeKind::Delay { duration_sec: 1.5 }, Some(6));
    b.node(
        6,
        "Glacial_TriggerHudBootup",
        "WillowGame.WillowSeqAct_HudBootup",
        KismetNodeKind::EmitCommand(StoryKismetCommand::TriggerHudBootup),
        Some(7),
    );
    b.node(
        7,
        "Glacial_HudOnlineDialog",
        "WillowGame.WillowSeqAct_PlayDialog",
        KismetNodeKind::EmitCommand(StoryKismetCommand::PlayDialog {
            speaker: "Claptrap".to_string(),
            line_key: "story_glacial_hud_online".to_string(),
            subtitle: "[Stand-in] ECHO HUD calibration complete; follow Claptrap to his shelter.".to_string(),
            portrait_hint: "claptrap".to_string(),
            is_echo: true,
        }),
        Some(8),
    );
    b.matinee(
        8,
        "Glacial_ClaptrapEscortToShelter",
        "matinee_claptrap_escort_shelter",
        "claptrap_escort",
        vec![
            MatineeKeyframe::new(0.0, a.claptrap_start, 0.0),
            MatineeKeyframe::new(2.0, mid_escort, 15.0),
            MatineeKeyframe::new(4.0, a.claptrap_place_entry, 0.0),
        ],
        4.0,
        None,
    );

    // Beat 2: Enter Claptrap's Place -> unlock pistol cabinet -> update objective
    b.trigger(9, "Glacial_TouchClaptrapPlace", "claptrap_place_entry", a.claptrap_place_entry, [300.0, 300.0, 200.0], true, Some(10));
    b.node(
        10,
        "Glacial_UnlockCabinet",
        "WillowGame.WillowSeqAct_UnlockDoor",
        KismetNodeKind::EmitCommand(StoryKismetCommand::UnlockDoor {
            tag: "claptrap_pistol_cabinet".to_string(),
        }),
        Some(11),
    );
    b.node(
        11,
        "Glacial_MissionLootCabinet",
        "WillowGame.WillowSeqAct_UpdateMission",
        KismetNodeKind::EmitCommand(StoryKismetCommand::AdvanceMission {
            mission_id: "my_first_gun".to_string(),
            objective_id: "loot_pistol_cabinet".to_string(),
        }),
        None,
    );

    // Beat 3: Player opens pistol cabinet -> open cabinet & unlock Windshear exit gate -> escort to arena
    b.node(
        12,
        "Glacial_OnCabinetInteract",
        "Engine.SeqEvent_RemoteEvent",
        KismetNodeKind::RemoteEvent {
            event_name: "interact:claptrap_pistol_cabinet".to_string(),
            once_only: true,
        },
        Some(13),
    );
    b.node(
        13,
        "Glacial_OpenCabinet",
        "WillowGame.WillowSeqAct_SetDoorOpen",
        KismetNodeKind::EmitCommand(StoryKismetCommand::SetDoorOpen {
            tag: "claptrap_pistol_cabinet".to_string(),
            open: true,
        }),
        Some(14),
    );
    b.node(
        14,
        "Glacial_UnlockExitGate",
        "WillowGame.WillowSeqAct_UnlockDoor",
        KismetNodeKind::EmitCommand(StoryKismetCommand::UnlockDoor {
            tag: "windshear_exit_gate".to_string(),
        }),
        Some(15),
    );
    b.node(
        15,
        "Glacial_OpenExitGate",
        "WillowGame.WillowSeqAct_SetDoorOpen",
        KismetNodeKind::EmitCommand(StoryKismetCommand::SetDoorOpen {
            tag: "windshear_exit_gate".to_string(),
            open: true,
        }),
        Some(16),
    );
    b.node(
        16,
        "Glacial_MissionAdvanceToAmbush",
        "WillowGame.WillowSeqAct_UpdateMission",
        KismetNodeKind::EmitCommand(StoryKismetCommand::AdvanceMission {
            mission_id: "my_first_gun".to_string(),
            objective_id: "confront_knuckle_dragger".to_string(),
        }),
        Some(17),
    );
    b.matinee(
        17,
        "Glacial_ClaptrapEscortToGate",
        "matinee_claptrap_escort_gate",
        "claptrap_escort",
        vec![
            MatineeKeyframe::new(0.0, a.claptrap_place_entry, 0.0),
            MatineeKeyframe::new(2.0, a.windshear_exit_gate, 350.0),
        ],
        2.0,
        None,
    );

    // Beat 4: Knuckle Dragger arena trigger -> boss intro -> spawn Knuckle Dragger
    b.trigger(18, "Glacial_TouchKnuckleDraggerArena", "knuckle_dragger_arena", a.knuckle_dragger_arena, [600.0, 600.0, 300.0], true, Some(19));
    b.node(
        19,
        "Glacial_BossIntroKnuckleDragger",
        "WillowGame.WillowSeqAct_BossIntro",
        KismetNodeKind::EmitCommand(StoryKismetCommand::ShowBossIntro {
            boss_name: "Knuckle Dragger".to_string(),
            subtitle_tag: "bullymong_alpha_standin".to_string(),
        }),
        Some(20),
    );
    b.node(
        20,
        "Glacial_SpawnKnuckleDragger",
        "WillowGame.WillowSeqAct_SpawnWave",
        KismetNodeKind::EmitCommand(StoryKismetCommand::SpawnEncounterWave {
            wave_tag: "knuckle_dragger_ambush".to_string(),
            enemy_kind: "BossKnuckleDragger".to_string(),
            count: 1,
            origin: a.knuckle_dragger_arena,
        }),
        None,
    );

    // Beat 5: Defeat Knuckle Dragger -> Counter(1) -> Eye recovery objective & dialog
    b.node(
        21,
        "Glacial_OnKnuckleDraggerDefeated",
        "Engine.SeqEvent_RemoteEvent",
        KismetNodeKind::RemoteEvent {
            event_name: "enemy_defeated:knuckle_dragger_ambush".to_string(),
            once_only: false,
        },
        Some(22),
    );
    b.node(22, "Glacial_KnuckleDraggerCounter", "Engine.SeqAct_Counter", KismetNodeKind::Counter { target_count: 1, current: 0 }, Some(23));
    b.node(
        23,
        "Glacial_EyeRecoveryDialog",
        "WillowGame.WillowSeqAct_PlayDialog",
        KismetNodeKind::EmitCommand(StoryKismetCommand::PlayDialog {
            speaker: "Claptrap".to_string(),
            line_key: "story_glacial_recover_eye".to_string(),
            subtitle: "[Stand-in] Knuckle Dragger is down; retrieve Claptrap's optical unit.".to_string(),
            portrait_hint: "claptrap".to_string(),
            is_echo: true,
        }),
        Some(24),
    );
    b.node(
        24,
        "Glacial_MissionRecoverEye",
        "WillowGame.WillowSeqAct_UpdateMission",
        KismetNodeKind::EmitCommand(StoryKismetCommand::AdvanceMission {
            mission_id: "my_first_gun".to_string(),
            objective_id: "recover_claptrap_eye".to_string(),
        }),
        None,
    );

    // Beat 6: Recover Claptrap's eye -> unlock transition gate to Southern Shelf
    b.node(
        25,
        "Glacial_OnEyeRecovered",
        "Engine.SeqEvent_RemoteEvent",
        KismetNodeKind::RemoteEvent {
            event_name: "interact:claptrap_eye_pickup".to_string(),
            once_only: true,
        },
        Some(26),
    );
    b.node(
        26,
        "Glacial_UnlockSouthernShelfGate",
        "WillowGame.WillowSeqAct_UnlockDoor",
        KismetNodeKind::EmitCommand(StoryKismetCommand::UnlockDoor {
            tag: "southern_shelf_transition_gate".to_string(),
        }),
        Some(27),
    );
    b.node(
        27,
        "Glacial_OpenSouthernShelfGate",
        "WillowGame.WillowSeqAct_SetDoorOpen",
        KismetNodeKind::EmitCommand(StoryKismetCommand::SetDoorOpen {
            tag: "southern_shelf_transition_gate".to_string(),
            open: true,
        }),
        Some(28),
    );
    b.node(
        28,
        "Glacial_MissionToSouthernShelf",
        "WillowGame.WillowSeqAct_UpdateMission",
        KismetNodeKind::EmitCommand(StoryKismetCommand::AdvanceMission {
            mission_id: "my_first_gun".to_string(),
            objective_id: "travel_to_southern_shelf".to_string(),
        }),
        None,
    );

    // Beat 7 (W6-13 4-map scripted door audit): bind every real Glacial_Dynamic Kismet door tag
    // cleanly to its real remote-event trigger without unlocking early on `Ep1_OpenIgloo`,
    // `Ep1_AddedSecurity`, or `interact:pistol_cabinet`.
    b.remote_event(29, "Glacial_OnFrontDoorOpen", "glacial_front_door_open", Some(30));
    b.unlock_and_open_door(30, 31, "Glacial_FrontDoor", "glacial_front_door", Some(32));
    b.unlock_and_open_door(32, 33, "Glacial_SideDoor", "glacial_side_door", None);
    b.remote_event(34, "Glacial_OnEp1ActiveLoad", "Ep1_ActiveLoad", Some(30));

    // Power Switch (`GenericButton` -> `BugBuildingsDoor` / `glacial_gate`).
    b.remote_event(35, "Glacial_OnPowerSwitchGateOpen", "glacial_gate_open", Some(36));
    b.unlock_and_open_door(36, 37, "Glacial_PowerSwitchDoor", "glacial_gate", None);

    // Blind Claptrap shelter exit gates (`DoggyDoor`, `FlyntMainGate`, `BanditDoorVar2Door` rear).
    b.remote_event(38, "Glacial_OnBackExitOpen", "glacial_back_exit_open", Some(39));
    b.unlock_and_open_door(39, 40, "Glacial_DoggyDoor", "glacial_doggy_door", Some(41));
    b.unlock_and_open_door(41, 42, "Glacial_CourtyardGate", "glacial_courtyard_gate", Some(43));
    b.unlock_and_open_door(43, 44, "Glacial_BackExit", "glacial_back_exit", None);
    b.remote_event(45, "Glacial_OnEp2OpenBackDoorLoad", "Ep2_OpenBackDoor_Load", Some(39));

    // BLINDSIDED Frostbite Crevasse `HyperionContainerDoor` (`SeqAct_Interp_16`, `Ep2_Defend3_Load`)
    // and canyon boulder blockade (`SlateBoulder*`).
    b.remote_event(46, "Glacial_OnCrevasseContainerOpen", "glacial_crevasse_container_open", Some(47));
    b.unlock_and_open_door(47, 48, "Glacial_CrevasseBoulder", "glacial_crevasse_boulder", Some(49));
    b.unlock_and_open_door(49, 50, "Glacial_CrevasseContainer", "glacial_crevasse_container", None);
    b.remote_event(51, "Glacial_OnEp2Defend3Load", "Ep2_Defend3_Load", Some(47));

    // Barge exit gate (`DropshipDoorFront` -> `Ep2_OpenBarge1_Load` / `windshear_exit_gate_open`).
    b.remote_event(52, "Glacial_OnEp2OpenBarge1Load", "Ep2_OpenBarge1_Load", Some(53));
    b.unlock_and_open_door(53, 54, "Glacial_WindshearBargeExit", "windshear_exit_gate", None);
    b.remote_event(55, "Glacial_OnWindshearExitGateOpen", "windshear_exit_gate_open", Some(53));

    b.finish()
}

/// Chapter 2 (`SouthernShelf_P` — Liar's Berg -> Hammerlock intro -> Boom & Bewm gate breach ->
/// Captain Flynt ship deck -> Claptrap ferry exit to `Ice_P`; **UNVERIFIED** host stand-in).
fn build_southern_shelf_story_graph() -> MapKismetGraph {
    build_southern_shelf_kismet_graph_with_anchors(&SouthernShelfKismetAnchors::default())
}

/// Builds the full Chapter 2 (`SouthernShelf_P`) clean-room stand-in Kismet graph driven by
/// runtime-supplied [`SouthernShelfKismetAnchors`] (`UNVERIFIED` host stand-in; non-finite anchors
/// fall back cleanly to neutral synthetic defaults).
///
/// Event chain:
/// 1. Level load -> Liar's Berg discovery -> Hammerlock intro dialog -> clear Liar's Berg objective.
/// 2. Liar's Berg gate trigger -> spawn 3 raiders -> defeat counter -> disable electric fence objective.
/// 3. Hammerlock intro interactable (`interact:hammerlock_liars_berg`) -> ferry & Boom/Bewm briefing.
/// 4. Electric fence fuse box -> unlock/open electric fence gate -> Boom & Bewm objective.
/// 5. Boom & Bewm courtyard trigger -> boss intro & spawn -> defeat counter + gate breach
///    (`interact:boom_bewm_gate_breach`) -> unlock/open Flynt ship gate.
/// 6. Captain Flynt ship lift pad -> Matinee ascent -> Captain Flynt boss intro & deck spawn.
/// 7. Captain Flynt defeat counter -> unlock/open ship deck exit -> board Claptrap ferry objective.
/// 8. Claptrap ferry dock trigger + helm activation (`interact:claptrap_ferry_helm`) -> ferry voyage
///    Matinee -> unlock/open `Ice_P` transition gate (`three_horns_transition_gate`).
pub fn build_southern_shelf_kismet_graph_with_anchors(
    anchors: &SouthernShelfKismetAnchors,
) -> MapKismetGraph {
    let a = anchors.sanitized();
    let lift_top_z = if a.flynt_ship_deck[2] > a.flynt_ship_lift[2] {
        a.flynt_ship_deck[2]
    } else {
        a.flynt_ship_lift[2] + 720.0
    };
    let lift_top_pos = [a.flynt_ship_lift[0], a.flynt_ship_lift[1], lift_top_z];

    let mut b = StandInBuilder::new("SouthernShelf_P");

    // Beat 1: Arrival -> Liar's Berg discovery + Hammerlock intro mission
    b.node(1, "Shelf_LevelLoaded", "Engine.SeqEvent_LevelLoaded", KismetNodeKind::LevelLoaded, Some(2));
    b.node(2, "Shelf_WorldDiscovery", "WillowGame.WillowSeqAct_Discovery", KismetNodeKind::EmitCommand(StoryKismetCommand::ShowWorldDiscovery {
        area_name: "Liar's Berg".to_string(),
        is_first: true,
    }), Some(3));
    b.node(3, "Shelf_HammerlockIntroDialog", "WillowGame.WillowSeqAct_PlayDialog", KismetNodeKind::EmitCommand(StoryKismetCommand::PlayDialog {
        speaker: "Sir Hammerlock".to_string(),
        line_key: "story_shelf_hammerlock_intro".to_string(),
        subtitle: "[Stand-in] Sir Hammerlock requests help clearing raiders from Liar's Berg.".to_string(),
        portrait_hint: "hammerlock".to_string(),
        is_echo: true,
    }), Some(4));
    b.node(4, "Shelf_MissionReachBerg", "WillowGame.WillowSeqAct_UpdateMission", KismetNodeKind::EmitCommand(StoryKismetCommand::AdvanceMission {
        mission_id: "cleaning_up_the_berg".to_string(),
        objective_id: "clear_liars_berg".to_string(),
    }), None);

    // Beat 2: Enter Liar's Berg -> spawn raider wave
    b.trigger(5, "Shelf_TouchLiarsBerg", "liars_berg_town_gate", a.liars_berg_gate, [500.0, 500.0, 300.0], true, Some(6));
    b.node(6, "Shelf_SpawnBergRaiders", "WillowGame.WillowSeqAct_SpawnWave", KismetNodeKind::EmitCommand(StoryKismetCommand::SpawnEncounterWave {
        wave_tag: "liars_berg_raiders".to_string(),
        enemy_kind: "MarauderRanged".to_string(),
        count: 3,
        origin: a.liars_berg_gate,
    }), None);

    // Beat 3: Defeat 3 raiders -> Hammerlock objective to disable electric fence fuse box
    b.node(7, "Shelf_OnBergRaiderDefeated", "Engine.SeqEvent_RemoteEvent", KismetNodeKind::RemoteEvent {
        event_name: "enemy_defeated:liars_berg_raiders".to_string(),
        once_only: false,
    }, Some(8));
    b.node(8, "Shelf_BergRaiderCounter", "Engine.SeqAct_Counter", KismetNodeKind::Counter { target_count: 3, current: 0 }, Some(9));
    b.node(9, "Shelf_MissionDisableFence", "WillowGame.WillowSeqAct_UpdateMission", KismetNodeKind::EmitCommand(StoryKismetCommand::AdvanceMission {
        mission_id: "best_minion_ever".to_string(),
        objective_id: "disable_electric_fence".to_string(),
    }), None);

    // Beat 4: Electric fence fuse box -> unlock & open electric fence gate -> proceed to Boom Bewm
    b.node(10, "Shelf_OnFuseBoxDisabled", "Engine.SeqEvent_RemoteEvent", KismetNodeKind::RemoteEvent {
        event_name: "interact:southern_shelf_fuse_box".to_string(),
        once_only: true,
    }, Some(11));
    b.node(11, "Shelf_UnlockElectricFence", "WillowGame.WillowSeqAct_UnlockDoor", KismetNodeKind::EmitCommand(StoryKismetCommand::UnlockDoor {
        tag: "electric_fence_gate".to_string(),
    }), Some(12));
    b.node(12, "Shelf_OpenElectricFence", "WillowGame.WillowSeqAct_SetDoorOpen", KismetNodeKind::EmitCommand(StoryKismetCommand::SetDoorOpen {
        tag: "electric_fence_gate".to_string(),
        open: true,
    }), Some(13));
    b.node(13, "Shelf_MissionBoomBewm", "WillowGame.WillowSeqAct_UpdateMission", KismetNodeKind::EmitCommand(StoryKismetCommand::AdvanceMission {
        mission_id: "best_minion_ever".to_string(),
        objective_id: "defeat_boom_bewm".to_string(),
    }), None);

    // Beat 5: Boom Bewm courtyard trigger -> boss intro -> spawn Boom Bewm
    b.trigger(14, "Shelf_TouchBoomBewmCourtyard", "boom_bewm_courtyard", a.boom_bewm_courtyard, [550.0, 550.0, 300.0], true, Some(15));
    b.node(15, "Shelf_BossIntroBoomBewm", "WillowGame.WillowSeqAct_BossIntro", KismetNodeKind::EmitCommand(StoryKismetCommand::ShowBossIntro {
        boss_name: "Boom Bewm".to_string(),
        subtitle_tag: "bandit_artillery_standin".to_string(),
    }), Some(16));
    b.node(16, "Shelf_SpawnBoomBewm", "WillowGame.WillowSeqAct_SpawnWave", KismetNodeKind::EmitCommand(StoryKismetCommand::SpawnEncounterWave {
        wave_tag: "boom_bewm_encounter".to_string(),
        enemy_kind: "BossBoomBewm".to_string(),
        count: 1,
        origin: a.boom_bewm_courtyard,
    }), None);

    // Beat 6: Defeat Boom Bewm -> unlock Flynt ship gate
    b.node(17, "Shelf_OnBoomBewmDefeated", "Engine.SeqEvent_RemoteEvent", KismetNodeKind::RemoteEvent {
        event_name: "enemy_defeated:boom_bewm_encounter".to_string(),
        once_only: false,
    }, Some(18));
    b.node(18, "Shelf_BoomBewmCounter", "Engine.SeqAct_Counter", KismetNodeKind::Counter { target_count: 1, current: 0 }, Some(19));
    b.node(19, "Shelf_UnlockFlyntGate", "WillowGame.WillowSeqAct_UnlockDoor", KismetNodeKind::EmitCommand(StoryKismetCommand::UnlockDoor {
        tag: "flynt_ship_gate".to_string(),
    }), Some(20));
    b.node(20, "Shelf_OpenFlyntGate", "WillowGame.WillowSeqAct_SetDoorOpen", KismetNodeKind::EmitCommand(StoryKismetCommand::SetDoorOpen {
        tag: "flynt_ship_gate".to_string(),
        open: true,
    }), Some(21));
    b.node(21, "Shelf_MissionBoardShip", "WillowGame.WillowSeqAct_UpdateMission", KismetNodeKind::EmitCommand(StoryKismetCommand::AdvanceMission {
        mission_id: "best_minion_ever".to_string(),
        objective_id: "ride_flynt_ship_lift".to_string(),
    }), None);

    // Beat 7: Captain Flynt ship lift pad -> Matinee vertical lift -> Captain Flynt intro & spawn
    b.trigger(22, "Shelf_TouchFlyntLift", "flynt_ship_lift_pad", a.flynt_ship_lift, [300.0, 300.0, 200.0], true, Some(23));
    let lift_keys = vec![
        MatineeKeyframe::new(0.0, a.flynt_ship_lift, 0.0),
        MatineeKeyframe::new(3.0, lift_top_pos, 0.0),
    ];
    b.matinee(23, "Shelf_FlyntShipLiftMatinee", "matinee_flynt_ship_lift", "flynt_ship_lift", lift_keys, 3.0, Some(24));
    b.node(24, "Shelf_BossIntroCaptainFlynt", "WillowGame.WillowSeqAct_BossIntro", KismetNodeKind::EmitCommand(StoryKismetCommand::ShowBossIntro {
        boss_name: "Captain Flynt".to_string(),
        subtitle_tag: "bandit_captain_standin".to_string(),
    }), Some(25));
    b.node(25, "Shelf_SpawnCaptainFlynt", "WillowGame.WillowSeqAct_SpawnWave", KismetNodeKind::EmitCommand(StoryKismetCommand::SpawnEncounterWave {
        wave_tag: "captain_flynt_encounter".to_string(),
        enemy_kind: "BossCaptainFlynt".to_string(),
        count: 1,
        origin: a.flynt_ship_deck,
    }), Some(26));
    b.node(26, "Shelf_MissionDefeatFlynt", "WillowGame.WillowSeqAct_UpdateMission", KismetNodeKind::EmitCommand(StoryKismetCommand::AdvanceMission {
        mission_id: "best_minion_ever".to_string(),
        objective_id: "defeat_captain_flynt".to_string(),
    }), None);

    // Beat 3b: Hammerlock intro briefing in Liar's Berg -> Claptrap ferry & Boom/Bewm gate briefing
    b.node(27, "Shelf_OnHammerlockIntro", "Engine.SeqEvent_RemoteEvent", KismetNodeKind::RemoteEvent {
        event_name: "interact:hammerlock_liars_berg".to_string(),
        once_only: true,
    }, Some(28));
    b.node(28, "Shelf_HammerlockBriefDialog", "WillowGame.WillowSeqAct_PlayDialog", KismetNodeKind::EmitCommand(StoryKismetCommand::PlayDialog {
        speaker: "Sir Hammerlock".to_string(),
        line_key: "story_shelf_hammerlock_ferry_brief".to_string(),
        subtitle: "[Stand-in] Sir Hammerlock points toward Claptrap's ferry past Boom and Bewm's gate.".to_string(),
        portrait_hint: "hammerlock".to_string(),
        is_echo: false,
    }), Some(29));
    b.node(29, "Shelf_MissionBreachGate", "WillowGame.WillowSeqAct_UpdateMission", KismetNodeKind::EmitCommand(StoryKismetCommand::AdvanceMission {
        mission_id: "best_minion_ever".to_string(),
        objective_id: "breach_boom_bewm_gate".to_string(),
    }), None);

    // Beat 5b: Boom & Bewm gate breach charge/switch -> open breach gate toward Flynt's ship
    b.node(30, "Shelf_OnBoomBewmGateBreach", "Engine.SeqEvent_RemoteEvent", KismetNodeKind::RemoteEvent {
        event_name: "interact:boom_bewm_gate_breach".to_string(),
        once_only: true,
    }, Some(31));
    b.node(31, "Shelf_UnlockBoomBewmBreachGate", "WillowGame.WillowSeqAct_UnlockDoor", KismetNodeKind::EmitCommand(StoryKismetCommand::UnlockDoor {
        tag: "boom_bewm_breach_gate".to_string(),
    }), Some(32));
    b.node(32, "Shelf_OpenBoomBewmBreachGate", "WillowGame.WillowSeqAct_SetDoorOpen", KismetNodeKind::EmitCommand(StoryKismetCommand::SetDoorOpen {
        tag: "boom_bewm_breach_gate".to_string(),
        open: true,
    }), Some(33));
    b.node(33, "Shelf_GateBreachClaptrapDialog", "WillowGame.WillowSeqAct_PlayDialog", KismetNodeKind::EmitCommand(StoryKismetCommand::PlayDialog {
        speaker: "Claptrap".to_string(),
        line_key: "story_shelf_gate_breached".to_string(),
        subtitle: "[Stand-in] Boom and Bewm's gate is breached; push onward to Captain Flynt's ship.".to_string(),
        portrait_hint: "claptrap".to_string(),
        is_echo: true,
    }), None);

    // Beat 8: Defeat Captain Flynt on ship deck -> unlock deck exit -> board Claptrap's ferry
    b.node(34, "Shelf_OnCaptainFlyntDefeated", "Engine.SeqEvent_RemoteEvent", KismetNodeKind::RemoteEvent {
        event_name: "enemy_defeated:captain_flynt_encounter".to_string(),
        once_only: false,
    }, Some(35));
    b.node(35, "Shelf_CaptainFlyntCounter", "Engine.SeqAct_Counter", KismetNodeKind::Counter { target_count: 1, current: 0 }, Some(36));
    b.node(36, "Shelf_UnlockFlyntDeckExit", "WillowGame.WillowSeqAct_UnlockDoor", KismetNodeKind::EmitCommand(StoryKismetCommand::UnlockDoor {
        tag: "flynt_deck_exit_gate".to_string(),
    }), Some(37));
    b.node(37, "Shelf_OpenFlyntDeckExit", "WillowGame.WillowSeqAct_SetDoorOpen", KismetNodeKind::EmitCommand(StoryKismetCommand::SetDoorOpen {
        tag: "flynt_deck_exit_gate".to_string(),
        open: true,
    }), Some(38));
    b.node(38, "Shelf_FlyntDefeatedDialog", "WillowGame.WillowSeqAct_PlayDialog", KismetNodeKind::EmitCommand(StoryKismetCommand::PlayDialog {
        speaker: "Claptrap".to_string(),
        line_key: "story_shelf_flynt_defeated".to_string(),
        subtitle: "[Stand-in] Captain Flynt is defeated; head down to Claptrap's ferry dock.".to_string(),
        portrait_hint: "claptrap".to_string(),
        is_echo: true,
    }), Some(39));
    b.node(39, "Shelf_MissionBoardFerry", "WillowGame.WillowSeqAct_UpdateMission", KismetNodeKind::EmitCommand(StoryKismetCommand::AdvanceMission {
        mission_id: "best_minion_ever".to_string(),
        objective_id: "board_claptrap_ferry".to_string(),
    }), None);

    // Beat 9: Claptrap ferry dock proximity + ferry voyage Matinee -> Ice_P transition gate
    b.trigger(40, "Shelf_TouchClaptrapFerryDock", "claptrap_ferry_dock", a.claptrap_ferry_dock, [360.0, 360.0, 220.0], true, Some(41));
    b.node(41, "Shelf_ClaptrapFerryReadyDialog", "WillowGame.WillowSeqAct_PlayDialog", KismetNodeKind::EmitCommand(StoryKismetCommand::PlayDialog {
        speaker: "Claptrap".to_string(),
        line_key: "story_shelf_ferry_ready".to_string(),
        subtitle: "[Stand-in] Claptrap signals the ferry is ready to depart for Three Horns.".to_string(),
        portrait_hint: "claptrap".to_string(),
        is_echo: false,
    }), Some(42));
    b.node(42, "Shelf_UnlockFerryHelm", "WillowGame.WillowSeqAct_UnlockDoor", KismetNodeKind::EmitCommand(StoryKismetCommand::UnlockDoor {
        tag: "claptrap_ferry_helm".to_string(),
    }), None);
    b.node(43, "Shelf_OnFerryDepart", "Engine.SeqEvent_RemoteEvent", KismetNodeKind::RemoteEvent {
        event_name: "interact:claptrap_ferry_helm".to_string(),
        once_only: true,
    }, Some(44));
    let ferry_keys = vec![
        MatineeKeyframe::new(0.0, a.claptrap_ferry_dock, 0.0),
        MatineeKeyframe::new(3.5, a.claptrap_ferry_exit, 0.0),
    ];
    b.matinee(44, "Shelf_ClaptrapFerryMatinee", "matinee_claptrap_ferry_voyage", "claptrap_ferry", ferry_keys, 3.5, Some(45));
    b.node(45, "Shelf_UnlockIceTransitionGate", "WillowGame.WillowSeqAct_UnlockDoor", KismetNodeKind::EmitCommand(StoryKismetCommand::UnlockDoor {
        tag: "three_horns_transition_gate".to_string(),
    }), Some(46));
    b.node(46, "Shelf_OpenIceTransitionGate", "WillowGame.WillowSeqAct_SetDoorOpen", KismetNodeKind::EmitCommand(StoryKismetCommand::SetDoorOpen {
        tag: "three_horns_transition_gate".to_string(),
        open: true,
    }), Some(47));
    b.node(47, "Shelf_MissionDepartToIce", "WillowGame.WillowSeqAct_UpdateMission", KismetNodeKind::EmitCommand(StoryKismetCommand::AdvanceMission {
        mission_id: "the_road_to_sanctuary".to_string(),
        objective_id: "travel_to_three_horns_divide".to_string(),
    }), None);

    // Beat 10 (W6-13 4-map scripted door audit): bind real SouthernShelf_Dynamic door tags
    // (`liars_berg_barrier`, `boom_bewm_gate`, `flynt_ship_elevator`, `flynt_deck_exit_gate`) to
    // their exact cooked/host trigger events.
    b.node(48, "Shelf_OnLiarsBergFuseBox", "Engine.SeqEvent_RemoteEvent", KismetNodeKind::RemoteEvent {
        event_name: "interact:liars_berg_fuse_box".to_string(),
        once_only: false,
    }, Some(49));
    b.node(49, "Shelf_UnlockLiarsBergBarrier", "WillowGame.WillowSeqAct_UnlockDoor", KismetNodeKind::EmitCommand(StoryKismetCommand::UnlockDoor {
        tag: "liars_berg_barrier".to_string(),
    }), Some(50));
    b.node(50, "Shelf_OpenLiarsBergBarrier", "WillowGame.WillowSeqAct_SetDoorOpen", KismetNodeKind::EmitCommand(StoryKismetCommand::SetDoorOpen {
        tag: "liars_berg_barrier".to_string(),
        open: true,
    }), None);
    b.node(51, "Shelf_OnLiarsBergBarrierRemote", "Engine.SeqEvent_RemoteEvent", KismetNodeKind::RemoteEvent {
        event_name: "liars_berg_barrier_open".to_string(),
        once_only: false,
    }, Some(49));

    b.node(52, "Shelf_OnEp2cCannonFired", "Engine.SeqEvent_RemoteEvent", KismetNodeKind::RemoteEvent {
        event_name: "Ep2c_CannonFired".to_string(),
        once_only: false,
    }, Some(53));
    b.node(53, "Shelf_UnlockBoomBewmMainGate", "WillowGame.WillowSeqAct_UnlockDoor", KismetNodeKind::EmitCommand(StoryKismetCommand::UnlockDoor {
        tag: "boom_bewm_gate".to_string(),
    }), Some(54));
    b.node(54, "Shelf_OpenBoomBewmMainGate", "WillowGame.WillowSeqAct_SetDoorOpen", KismetNodeKind::EmitCommand(StoryKismetCommand::SetDoorOpen {
        tag: "boom_bewm_gate".to_string(),
        open: true,
    }), None);
    b.node_with_edges(55, "Shelf_OnBoomBewmWaveDefeated", "Engine.SeqEvent_RemoteEvent", KismetNodeKind::RemoteEvent {
        event_name: "enemy_defeated:boom_bewm_wave".to_string(),
        once_only: false,
    }, vec![KismetOutputEdge::to(53), KismetOutputEdge::to(18)]);
    b.node(56, "Shelf_OnBoomBewmGateRemote", "Engine.SeqEvent_RemoteEvent", KismetNodeKind::RemoteEvent {
        event_name: "boom_bewm_gate_open".to_string(),
        once_only: false,
    }, Some(53));

    b.node(57, "Shelf_OnFlyntElevatorActivated", "Engine.SeqEvent_RemoteEvent", KismetNodeKind::RemoteEvent {
        event_name: "flynt_elevator_activated".to_string(),
        once_only: false,
    }, Some(58));
    b.node(58, "Shelf_UnlockFlyntElevator", "WillowGame.WillowSeqAct_UnlockDoor", KismetNodeKind::EmitCommand(StoryKismetCommand::UnlockDoor {
        tag: "flynt_ship_elevator".to_string(),
    }), Some(59));
    b.node(59, "Shelf_OpenFlyntElevator", "WillowGame.WillowSeqAct_SetDoorOpen", KismetNodeKind::EmitCommand(StoryKismetCommand::SetDoorOpen {
        tag: "flynt_ship_elevator".to_string(),
        open: true,
    }), None);
    b.node(60, "Shelf_OnFlyntElevatorLeverInteract", "Engine.SeqEvent_RemoteEvent", KismetNodeKind::RemoteEvent {
        event_name: "interact:flynt_elevator_lever".to_string(),
        once_only: false,
    }, Some(58));

    b.node(61, "Shelf_OnEp2cOpenBackFlyntDoor", "Engine.SeqEvent_RemoteEvent", KismetNodeKind::RemoteEvent {
        event_name: "Ep2c_OpenBackFlyntDoor".to_string(),
        once_only: false,
    }, Some(36));
    b.node(62, "Shelf_OnCaptainFlyntWaveDefeated", "Engine.SeqEvent_RemoteEvent", KismetNodeKind::RemoteEvent {
        event_name: "enemy_defeated:captain_flynt_wave".to_string(),
        once_only: false,
    }, Some(35));
    // Live combat/interact tag aliases aligned with `southern_shelf.rs` / `controller.rs`
    // while keeping legacy stand-in event names above wired (`UNVERIFIED`).
    b.node(63, "Shelf_OnBergRaiderWaveDefeated", "Engine.SeqEvent_RemoteEvent", KismetNodeKind::RemoteEvent {
        event_name: "enemy_defeated:liars_berg_wave".to_string(),
        once_only: false,
    }, Some(8));
    b.node(64, "Shelf_OnFuseBoxMissionChain", "Engine.SeqEvent_RemoteEvent", KismetNodeKind::RemoteEvent {
        event_name: "interact:liars_berg_fuse_box".to_string(),
        once_only: true,
    }, Some(11));

    b.finish()
}

/// Builds the `Sanctuary_P` clean-room stand-in Kismet graph driven by runtime-supplied
/// [`SanctuaryKismetAnchors`] (`UNVERIFIED` host stand-in; zero hardcoded real-map coordinates;
/// non-finite anchors sanitize cleanly to neutral synthetic defaults).
///
/// Sequences included:
/// 1. Level load -> Sanctuary discovery -> hub exploration objective.
/// 2. Firing Range entry trigger -> Marcus range intro `SeqAct_Gate` (auto-close, re-openable via
///    `marcus_range_gate_open` / `interact:marcus_range_counter`, closable via
///    `marcus_range_gate_close`) -> Marcus intro dialog -> unlock/open firing range gate ->
///    elemental trials mission objective.
/// 3. Fast Travel plaza proximity trigger -> Sanctuary Plaza discovery -> Fast Travel station unlock
///    -> Roland ECHO confirmation.
/// 4. Moxxi / Dr. Zed / Crazy Earl plaza proximity triggers and interactable/plaza remote event
///    signals (`interact:moxxi_bar_counter` / `sanctuary:moxxi_tip_jar`,
///    `interact:zed_clinic_door` / `sanctuary:zed_clinic_event`,
///    `interact:crazy_earl_shutter` / `sanctuary:crazy_earl_black_market`).
pub fn build_sanctuary_kismet_graph_with_anchors(anchors: &SanctuaryKismetAnchors) -> MapKismetGraph {
    let a = anchors.sanitized();
    let mut b = StandInBuilder::new("Sanctuary_P");

    // Beat 1: Map load -> Sanctuary discovery + hub intro objective
    b.node(1, "Sanctuary_LevelLoaded", "Engine.SeqEvent_LevelLoaded", KismetNodeKind::LevelLoaded, Some(2));
    b.node(2, "Sanctuary_WorldDiscovery", "WillowGame.WillowSeqAct_Discovery", KismetNodeKind::EmitCommand(StoryKismetCommand::ShowWorldDiscovery {
        area_name: "Sanctuary".to_string(),
        is_first: true,
    }), Some(3));
    b.node(3, "Sanctuary_HubIntroMission", "WillowGame.WillowSeqAct_UpdateMission", KismetNodeKind::EmitCommand(StoryKismetCommand::AdvanceMission {
        mission_id: "sanctuary_hub_intro".to_string(),
        objective_id: "explore_sanctuary_plaza".to_string(),
    }), None);

    // Beat 2: Firing Range entry trigger -> Marcus range intro gate -> unlock range gate & elemental trial mission
    b.trigger_with_edges(4, "Sanctuary_TouchFiringRangeEntry", "sanctuary_firing_range_entry", a.firing_range_entry, a.firing_range_half_extents, false, vec![KismetOutputEdge::to_input(5, GATE_INPUT_IN)]);
    b.node(5, "Sanctuary_MarcusRangeIntroGate", "Engine.SeqAct_Gate", KismetNodeKind::Gate { open: true, auto_close: true }, Some(8));
    b.node_with_edges(6, "Sanctuary_OnMarcusRangeGateOpen", "Engine.SeqEvent_RemoteEvent", KismetNodeKind::RemoteEvent {
        event_name: "marcus_range_gate_open".to_string(),
        once_only: false,
    }, vec![KismetOutputEdge::to_input(5, GATE_INPUT_OPEN)]);
    b.node_with_edges(7, "Sanctuary_OnMarcusRangeGateClose", "Engine.SeqEvent_RemoteEvent", KismetNodeKind::RemoteEvent {
        event_name: "marcus_range_gate_close".to_string(),
        once_only: false,
    }, vec![KismetOutputEdge::to_input(5, GATE_INPUT_CLOSE)]);
    b.node(8, "Sanctuary_MarcusRangeIntroDialog", "WillowGame.WillowSeqAct_PlayDialog", KismetNodeKind::EmitCommand(StoryKismetCommand::PlayDialog {
        speaker: "Marcus".to_string(),
        line_key: "story_sanctuary_marcus_range_intro".to_string(),
        subtitle: "[Stand-in] Marcus welcomes the Vault Hunter to the elemental firing range.".to_string(),
        portrait_hint: "marcus".to_string(),
        is_echo: false,
    }), Some(9));
    b.node(9, "Sanctuary_UnlockFiringRangeGate", "WillowGame.WillowSeqAct_UnlockDoor", KismetNodeKind::EmitCommand(StoryKismetCommand::UnlockDoor {
        tag: "sanctuary_firing_range_gate".to_string(),
    }), Some(10));
    b.node(10, "Sanctuary_OpenFiringRangeGate", "WillowGame.WillowSeqAct_SetDoorOpen", KismetNodeKind::EmitCommand(StoryKismetCommand::SetDoorOpen {
        tag: "sanctuary_firing_range_gate".to_string(),
        open: true,
    }), Some(11));
    b.node(11, "Sanctuary_MissionRangeTrials", "WillowGame.WillowSeqAct_UpdateMission", KismetNodeKind::EmitCommand(StoryKismetCommand::AdvanceMission {
        mission_id: "rock_paper_genocide".to_string(),
        objective_id: "test_elemental_weapons".to_string(),
    }), None);
    b.node(12, "Sanctuary_OnMarcusCounterInteract", "Engine.SeqEvent_RemoteEvent", KismetNodeKind::RemoteEvent {
        event_name: "interact:marcus_range_counter".to_string(),
        once_only: false,
    }, Some(13));
    b.node(13, "Sanctuary_ReopenRangeGate", "Engine.SeqAct_ActivateRemoteEvent", KismetNodeKind::ActivateRemoteEvent {
        event_name: "marcus_range_gate_open".to_string(),
    }, Some(14));
    b.node(14, "Sanctuary_MissionStartTrials", "WillowGame.WillowSeqAct_UpdateMission", KismetNodeKind::EmitCommand(StoryKismetCommand::AdvanceMission {
        mission_id: "rock_paper_genocide".to_string(),
        objective_id: "start_elemental_trials".to_string(),
    }), None);

    // Beat 3: Fast Travel plaza proximity trigger
    b.trigger(15, "Sanctuary_TouchFastTravelPlaza", "sanctuary_fast_travel_plaza", a.fast_travel_plaza, a.fast_travel_half_extents, true, Some(16));
    b.node(16, "Sanctuary_PlazaDiscovery", "WillowGame.WillowSeqAct_Discovery", KismetNodeKind::EmitCommand(StoryKismetCommand::ShowWorldDiscovery {
        area_name: "Sanctuary Plaza".to_string(),
        is_first: false,
    }), Some(17));
    b.node(17, "Sanctuary_UnlockFastTravel", "WillowGame.WillowSeqAct_UnlockDoor", KismetNodeKind::EmitCommand(StoryKismetCommand::UnlockDoor {
        tag: "sanctuary_fast_travel_station".to_string(),
    }), Some(18));
    b.node(18, "Sanctuary_FastTravelDialog", "WillowGame.WillowSeqAct_PlayDialog", KismetNodeKind::EmitCommand(StoryKismetCommand::PlayDialog {
        speaker: "Roland".to_string(),
        line_key: "story_sanctuary_fast_travel_online".to_string(),
        subtitle: "[Stand-in] Sanctuary central plaza Fast Travel station is online.".to_string(),
        portrait_hint: "roland".to_string(),
        is_echo: true,
    }), None);

    // Beat 4: Moxxi plaza proximity & bar/tip-jar event signals
    b.trigger(19, "Sanctuary_TouchMoxxiPlaza", "sanctuary_moxxi_plaza", a.moxxi_plaza, a.npc_plaza_half_extents, true, Some(20));
    b.node(20, "Sanctuary_MoxxiPlazaDialog", "WillowGame.WillowSeqAct_PlayDialog", KismetNodeKind::EmitCommand(StoryKismetCommand::PlayDialog {
        speaker: "Moxxi".to_string(),
        line_key: "story_sanctuary_moxxi_plaza".to_string(),
        subtitle: "[Stand-in] Entering Moxxi's lounge off the Sanctuary plaza.".to_string(),
        portrait_hint: "moxxi".to_string(),
        is_echo: true,
    }), None);
    b.node(21, "Sanctuary_OnMoxxiBarInteract", "Engine.SeqEvent_RemoteEvent", KismetNodeKind::RemoteEvent {
        event_name: "interact:moxxi_bar_counter".to_string(),
        once_only: false,
    }, Some(22));
    b.node(22, "Sanctuary_MoxxiGreetingDialog", "WillowGame.WillowSeqAct_PlayDialog", KismetNodeKind::EmitCommand(StoryKismetCommand::PlayDialog {
        speaker: "Moxxi".to_string(),
        line_key: "story_sanctuary_moxxi_greeting".to_string(),
        subtitle: "[Stand-in] Moxxi greets the Vault Hunter at the lounge bar.".to_string(),
        portrait_hint: "moxxi".to_string(),
        is_echo: false,
    }), Some(23));
    b.node(23, "Sanctuary_UnlockMoxxiTipJarChest", "WillowGame.WillowSeqAct_UnlockDoor", KismetNodeKind::EmitCommand(StoryKismetCommand::UnlockDoor {
        tag: "moxxi_tip_jar_chest".to_string(),
    }), Some(24));
    b.node(24, "Sanctuary_MissionVisitMoxxi", "WillowGame.WillowSeqAct_UpdateMission", KismetNodeKind::EmitCommand(StoryKismetCommand::AdvanceMission {
        mission_id: "sanctuary_plaza_tour".to_string(),
        objective_id: "visit_moxxi_bar".to_string(),
    }), None);
    b.node(25, "Sanctuary_OnMoxxiTipJarSignal", "Engine.SeqEvent_RemoteEvent", KismetNodeKind::RemoteEvent {
        event_name: "sanctuary:moxxi_tip_jar".to_string(),
        once_only: false,
    }, Some(22));

    // Beat 5: Dr. Zed plaza proximity & clinic event signals
    b.trigger(26, "Sanctuary_TouchZedPlaza", "sanctuary_zed_plaza", a.zed_plaza, a.npc_plaza_half_extents, true, Some(27));
    b.node(27, "Sanctuary_ZedPlazaDialog", "WillowGame.WillowSeqAct_PlayDialog", KismetNodeKind::EmitCommand(StoryKismetCommand::PlayDialog {
        speaker: "Dr. Zed".to_string(),
        line_key: "story_sanctuary_zed_plaza".to_string(),
        subtitle: "[Stand-in] Approaching Dr. Zed's medical clinic on the Sanctuary plaza.".to_string(),
        portrait_hint: "zed".to_string(),
        is_echo: true,
    }), None);
    b.node(28, "Sanctuary_OnZedClinicInteract", "Engine.SeqEvent_RemoteEvent", KismetNodeKind::RemoteEvent {
        event_name: "interact:zed_clinic_door".to_string(),
        once_only: false,
    }, Some(29));
    b.node(29, "Sanctuary_UnlockZedClinicDoor", "WillowGame.WillowSeqAct_UnlockDoor", KismetNodeKind::EmitCommand(StoryKismetCommand::UnlockDoor {
        tag: "zed_clinic_door".to_string(),
    }), Some(30));
    b.node(30, "Sanctuary_OpenZedClinicDoor", "WillowGame.WillowSeqAct_SetDoorOpen", KismetNodeKind::EmitCommand(StoryKismetCommand::SetDoorOpen {
        tag: "zed_clinic_door".to_string(),
        open: true,
    }), Some(31));
    b.node(31, "Sanctuary_ZedGreetingDialog", "WillowGame.WillowSeqAct_PlayDialog", KismetNodeKind::EmitCommand(StoryKismetCommand::PlayDialog {
        speaker: "Dr. Zed".to_string(),
        line_key: "story_sanctuary_zed_greeting".to_string(),
        subtitle: "[Stand-in] Dr. Zed welcomes the Vault Hunter into the medical clinic.".to_string(),
        portrait_hint: "zed".to_string(),
        is_echo: false,
    }), Some(32));
    b.node(32, "Sanctuary_MissionVisitZed", "WillowGame.WillowSeqAct_UpdateMission", KismetNodeKind::EmitCommand(StoryKismetCommand::AdvanceMission {
        mission_id: "sanctuary_plaza_tour".to_string(),
        objective_id: "visit_zed_clinic".to_string(),
    }), None);
    b.node(33, "Sanctuary_OnZedClinicSignal", "Engine.SeqEvent_RemoteEvent", KismetNodeKind::RemoteEvent {
        event_name: "sanctuary:zed_clinic_event".to_string(),
        once_only: false,
    }, Some(29));

    // Beat 6: Crazy Earl plaza proximity & black market shutter event signals
    b.trigger(34, "Sanctuary_TouchCrazyEarlPlaza", "sanctuary_crazy_earl_plaza", a.crazy_earl_plaza, a.npc_plaza_half_extents, true, Some(35));
    b.node(35, "Sanctuary_CrazyEarlPlazaDialog", "WillowGame.WillowSeqAct_PlayDialog", KismetNodeKind::EmitCommand(StoryKismetCommand::PlayDialog {
        speaker: "Crazy Earl".to_string(),
        line_key: "story_sanctuary_earl_plaza".to_string(),
        subtitle: "[Stand-in] Approaching Crazy Earl's black market door.".to_string(),
        portrait_hint: "crazy_earl".to_string(),
        is_echo: true,
    }), None);
    b.node(36, "Sanctuary_OnCrazyEarlShutterInteract", "Engine.SeqEvent_RemoteEvent", KismetNodeKind::RemoteEvent {
        event_name: "interact:crazy_earl_shutter".to_string(),
        once_only: false,
    }, Some(37));
    b.node(37, "Sanctuary_UnlockCrazyEarlShutter", "WillowGame.WillowSeqAct_UnlockDoor", KismetNodeKind::EmitCommand(StoryKismetCommand::UnlockDoor {
        tag: "crazy_earl_black_market_shutter".to_string(),
    }), Some(38));
    b.node(38, "Sanctuary_OpenCrazyEarlShutter", "WillowGame.WillowSeqAct_SetDoorOpen", KismetNodeKind::EmitCommand(StoryKismetCommand::SetDoorOpen {
        tag: "crazy_earl_black_market_shutter".to_string(),
        open: true,
    }), Some(39));
    b.node(39, "Sanctuary_CrazyEarlGreetingDialog", "WillowGame.WillowSeqAct_PlayDialog", KismetNodeKind::EmitCommand(StoryKismetCommand::PlayDialog {
        speaker: "Crazy Earl".to_string(),
        line_key: "story_sanctuary_earl_greeting".to_string(),
        subtitle: "[Stand-in] Crazy Earl opens the black market shutter for Eridium SDU trades.".to_string(),
        portrait_hint: "crazy_earl".to_string(),
        is_echo: false,
    }), Some(40));
    b.node(40, "Sanctuary_MissionVisitCrazyEarl", "WillowGame.WillowSeqAct_UpdateMission", KismetNodeKind::EmitCommand(StoryKismetCommand::AdvanceMission {
        mission_id: "sanctuary_plaza_tour".to_string(),
        objective_id: "visit_crazy_earl".to_string(),
    }), None);
    b.node(41, "Sanctuary_OnCrazyEarlSignal", "Engine.SeqEvent_RemoteEvent", KismetNodeKind::RemoteEvent {
        event_name: "sanctuary:crazy_earl_black_market".to_string(),
        once_only: false,
    }, Some(37));

    // Beat 7 (W6-13 4-map scripted door audit): real Sanctuary_Dynamic remote-event triggers for
    // SanctuaryGate (`OpenSanctuaryGate` / `Ep8_GateOpen` / `CloseGate`), Marcus's door
    // (`RE_Ep14_OpenMarcusDoor` / `RE_Ep14_CloseMarcusDoor`), Scooter's garage (`SetGarageLastFrame`),
    // Roland's HQ door (`SetDoortoLastFrame`), and Scooter's quest door (`PoeticLicense_GavePoem`).
    b.node(42, "Sanctuary_OnOpenSanctuaryGate", "Engine.SeqEvent_RemoteEvent", KismetNodeKind::RemoteEvent {
        event_name: "OpenSanctuaryGate".to_string(),
        once_only: false,
    }, Some(43));
    b.node(43, "Sanctuary_UnlockMainGate", "WillowGame.WillowSeqAct_UnlockDoor", KismetNodeKind::EmitCommand(StoryKismetCommand::UnlockDoor {
        tag: "sanctuary_main_gate".to_string(),
    }), Some(44));
    b.node(44, "Sanctuary_OpenMainGate", "WillowGame.WillowSeqAct_SetDoorOpen", KismetNodeKind::EmitCommand(StoryKismetCommand::SetDoorOpen {
        tag: "sanctuary_main_gate".to_string(),
        open: true,
    }), None);
    b.node(45, "Sanctuary_OnEp8GateOpen", "Engine.SeqEvent_RemoteEvent", KismetNodeKind::RemoteEvent {
        event_name: "Ep8_GateOpen".to_string(),
        once_only: false,
    }, Some(43));
    b.node(46, "Sanctuary_OnCloseGate", "Engine.SeqEvent_RemoteEvent", KismetNodeKind::RemoteEvent {
        event_name: "CloseGate".to_string(),
        once_only: false,
    }, Some(47));
    b.node(47, "Sanctuary_CloseMainGate", "WillowGame.WillowSeqAct_SetDoorOpen", KismetNodeKind::EmitCommand(StoryKismetCommand::SetDoorOpen {
        tag: "sanctuary_main_gate".to_string(),
        open: false,
    }), None);

    b.node(48, "Sanctuary_OnEp14OpenMarcusDoor", "Engine.SeqEvent_RemoteEvent", KismetNodeKind::RemoteEvent {
        event_name: "RE_Ep14_OpenMarcusDoor".to_string(),
        once_only: false,
    }, Some(9));
    b.node(49, "Sanctuary_OnEp14CloseMarcusDoor", "Engine.SeqEvent_RemoteEvent", KismetNodeKind::RemoteEvent {
        event_name: "RE_Ep14_CloseMarcusDoor".to_string(),
        once_only: false,
    }, Some(50));
    b.node(50, "Sanctuary_CloseFiringRangeGate", "WillowGame.WillowSeqAct_SetDoorOpen", KismetNodeKind::EmitCommand(StoryKismetCommand::SetDoorOpen {
        tag: "sanctuary_firing_range_gate".to_string(),
        open: false,
    }), None);

    b.node(51, "Sanctuary_OnSetGarageLastFrame", "Engine.SeqEvent_RemoteEvent", KismetNodeKind::RemoteEvent {
        event_name: "SetGarageLastFrame".to_string(),
        once_only: false,
    }, Some(52));
    b.node(52, "Sanctuary_UnlockScootersGarage", "WillowGame.WillowSeqAct_UnlockDoor", KismetNodeKind::EmitCommand(StoryKismetCommand::UnlockDoor {
        tag: "scooters_garage_door".to_string(),
    }), Some(53));
    b.node(53, "Sanctuary_OpenScootersGarage", "WillowGame.WillowSeqAct_SetDoorOpen", KismetNodeKind::EmitCommand(StoryKismetCommand::SetDoorOpen {
        tag: "scooters_garage_door".to_string(),
        open: true,
    }), None);
    b.node(54, "Sanctuary_OnScootersGarageRemote", "Engine.SeqEvent_RemoteEvent", KismetNodeKind::RemoteEvent {
        event_name: "sanctuary:scooters_garage_open".to_string(),
        once_only: false,
    }, Some(52));

    b.node(55, "Sanctuary_OnSetDoorToLastFrame", "Engine.SeqEvent_RemoteEvent", KismetNodeKind::RemoteEvent {
        event_name: "SetDoortoLastFrame".to_string(),
        once_only: false,
    }, Some(56));
    b.node(56, "Sanctuary_UnlockRolandHqDoor", "WillowGame.WillowSeqAct_UnlockDoor", KismetNodeKind::EmitCommand(StoryKismetCommand::UnlockDoor {
        tag: "roland_hq_door".to_string(),
    }), Some(57));
    b.node(57, "Sanctuary_OpenRolandHqDoor", "WillowGame.WillowSeqAct_SetDoorOpen", KismetNodeKind::EmitCommand(StoryKismetCommand::SetDoorOpen {
        tag: "roland_hq_door".to_string(),
        open: true,
    }), None);
    b.node(58, "Sanctuary_OnRolandHqRemote", "Engine.SeqEvent_RemoteEvent", KismetNodeKind::RemoteEvent {
        event_name: "sanctuary:roland_hq_door_open".to_string(),
        once_only: false,
    }, Some(56));

    b.node(59, "Sanctuary_OnPoeticLicenseGavePoem", "Engine.SeqEvent_RemoteEvent", KismetNodeKind::RemoteEvent {
        event_name: "PoeticLicense_GavePoem".to_string(),
        once_only: false,
    }, Some(60));
    b.node(60, "Sanctuary_UnlockPoeticDoor", "WillowGame.WillowSeqAct_UnlockDoor", KismetNodeKind::EmitCommand(StoryKismetCommand::UnlockDoor {
        tag: "scooters_poetic_door".to_string(),
    }), Some(61));
    b.node(61, "Sanctuary_OpenPoeticDoor", "WillowGame.WillowSeqAct_SetDoorOpen", KismetNodeKind::EmitCommand(StoryKismetCommand::SetDoorOpen {
        tag: "scooters_poetic_door".to_string(),
        open: true,
    }), None);

    b.finish()
}

/// Chapter 3 (`Ice_P` — Three Horns Divide -> Catch-A-Ride -> Reiss power core -> Sanctuary gate;
/// **UNVERIFIED** host stand-in).
fn build_three_horns_divide_story_graph() -> MapKismetGraph {
    build_three_horns_kismet_graph_with_anchors(&ThreeHornsKismetAnchors::default())
}

/// Builds the Chapter 3 (`Ice_P` / Three Horns - Divide) clean-room stand-in Kismet graph driven
/// by runtime-supplied [`ThreeHornsKismetAnchors`] (`UNVERIFIED`; non-finite anchors sanitize
/// cleanly to neutral synthetic defaults; lane WD-9).
pub fn build_three_horns_kismet_graph_with_anchors(
    anchors: &ThreeHornsKismetAnchors,
) -> MapKismetGraph {
    let a = anchors.sanitized();
    let gate_lifted = [
        a.sanctuary_main_gate[0],
        a.sanctuary_main_gate[1],
        a.sanctuary_main_gate[2] + 420.0,
    ];
    let mut b = StandInBuilder::new("Ice_P");

    // Beat 1: Map load -> Three Horns discovery + Road to Sanctuary mission
    b.node(1, "Ice_LevelLoaded", "Engine.SeqEvent_LevelLoaded", KismetNodeKind::LevelLoaded, Some(2));
    b.node(
        2,
        "Ice_WorldDiscovery",
        "WillowGame.WillowSeqAct_Discovery",
        KismetNodeKind::EmitCommand(StoryKismetCommand::ShowWorldDiscovery {
            area_name: "Three Horns - Divide".to_string(),
            is_first: true,
        }),
        Some(3),
    );
    b.node(
        3,
        "Ice_MissionRoadToSanctuary",
        "WillowGame.WillowSeqAct_UpdateMission",
        KismetNodeKind::EmitCommand(StoryKismetCommand::AdvanceMission {
            mission_id: "the_road_to_sanctuary".to_string(),
            objective_id: "reach_catch_a_ride".to_string(),
        }),
        None,
    );

    // Beat 2: Catch-A-Ride station trigger -> Scooter ECHO + find Power Core objective
    // (keep `catch_a_ride_console` locked until `ep3_catch_a_ride_power_core_socketed`,
    // matching `sync_chapter3_catch_a_ride_lock`; UNVERIFIED host rule).
    b.trigger(4, "Ice_TouchCatchARide", "catch_a_ride_station", a.catch_a_ride_station, [400.0, 400.0, 250.0], true, Some(5));
    b.node(
        5,
        "Ice_ScooterDialog",
        "WillowGame.WillowSeqAct_PlayDialog",
        KismetNodeKind::EmitCommand(StoryKismetCommand::PlayDialog {
            speaker: "Scooter".to_string(),
            line_key: "story_ice_catch_a_ride".to_string(),
            subtitle: "[Stand-in] Scooter notes the Catch-A-Ride station needs a power core.".to_string(),
            portrait_hint: "scooter".to_string(),
            is_echo: true,
        }),
        Some(7),
    );
    b.node(
        6,
        "Ice_UnlockCatchARide",
        "WillowGame.WillowSeqAct_UnlockDoor",
        KismetNodeKind::EmitCommand(StoryKismetCommand::UnlockDoor {
            tag: "catch_a_ride_console".to_string(),
        }),
        None,
    );
    b.node(
        7,
        "Ice_MissionFindPowerCore",
        "WillowGame.WillowSeqAct_UpdateMission",
        KismetNodeKind::EmitCommand(StoryKismetCommand::AdvanceMission {
            mission_id: "the_road_to_sanctuary".to_string(),
            objective_id: "locate_reiss_power_core".to_string(),
        }),
        None,
    );

    // Beat 3: Reiss ambush -> clear 2 bandits -> collect power core
    b.trigger(8, "Ice_TouchReissSite", "reiss_ambush_site", a.reiss_ambush_site, [450.0, 450.0, 250.0], true, Some(9));
    b.node(
        9,
        "Ice_SpawnReissBandits",
        "WillowGame.WillowSeqAct_SpawnWave",
        KismetNodeKind::EmitCommand(StoryKismetCommand::SpawnEncounterWave {
            wave_tag: "reiss_bandit_wave".to_string(),
            enemy_kind: "PsychoMelee".to_string(),
            count: 2,
            origin: a.reiss_ambush_site,
        }),
        None,
    );
    b.node(
        10,
        "Ice_OnReissBanditDefeated",
        "Engine.SeqEvent_RemoteEvent",
        KismetNodeKind::RemoteEvent {
            event_name: "enemy_defeated:reiss_bandit_wave".to_string(),
            once_only: false,
        },
        Some(11),
    );
    b.node(11, "Ice_ReissBanditCounter", "Engine.SeqAct_Counter", KismetNodeKind::Counter { target_count: 2, current: 0 }, Some(12));
    b.node(
        12,
        "Ice_MissionCollectPowerCore",
        "WillowGame.WillowSeqAct_UpdateMission",
        KismetNodeKind::EmitCommand(StoryKismetCommand::AdvanceMission {
            mission_id: "the_road_to_sanctuary".to_string(),
            objective_id: "collect_reiss_power_core".to_string(),
        }),
        None,
    );

    // Beat 4: Install power core at Sanctuary gate -> unlock, open & animate gate
    b.node(
        13,
        "Ice_OnPowerCoreInstalled",
        "Engine.SeqEvent_RemoteEvent",
        KismetNodeKind::RemoteEvent {
            event_name: "interact:sanctuary_gate_power_socket".to_string(),
            once_only: true,
        },
        Some(14),
    );
    b.node(
        14,
        "Ice_UnlockSanctuaryGate",
        "WillowGame.WillowSeqAct_UnlockDoor",
        KismetNodeKind::EmitCommand(StoryKismetCommand::UnlockDoor {
            tag: "sanctuary_main_gate".to_string(),
        }),
        Some(15),
    );
    b.node(
        15,
        "Ice_OpenSanctuaryGate",
        "WillowGame.WillowSeqAct_SetDoorOpen",
        KismetNodeKind::EmitCommand(StoryKismetCommand::SetDoorOpen {
            tag: "sanctuary_main_gate".to_string(),
            open: true,
        }),
        Some(16),
    );
    b.matinee(
        16,
        "Ice_SanctuaryGateLiftMatinee",
        "matinee_sanctuary_gate",
        "sanctuary_main_gate",
        vec![
            MatineeKeyframe::new(0.0, a.sanctuary_main_gate, 0.0),
            MatineeKeyframe::new(2.5, gate_lifted, 0.0),
        ],
        2.5,
        Some(17),
    );
    b.node(
        17,
        "Ice_MissionEnterSanctuary",
        "WillowGame.WillowSeqAct_UpdateMission",
        KismetNodeKind::EmitCommand(StoryKismetCommand::AdvanceMission {
            mission_id: "the_road_to_sanctuary".to_string(),
            objective_id: "enter_sanctuary".to_string(),
        }),
        None,
    );

    // Beat 5 (W6-13 4-map scripted door audit): cooked `Ep3_OpenSanctuaryGate` & host
    // `sanctuary_outer_gate_open` trigger `sanctuary_outer_gate` + `sanctuary_main_gate`.
    b.remote_event(18, "Ice_OnSanctuaryOuterGateOpen", "sanctuary_outer_gate_open", Some(19));
    b.unlock_and_open_door(19, 20, "Ice_SanctuaryOuterGate", "sanctuary_outer_gate", Some(14));
    b.remote_event(21, "Ice_OnEp3OpenSanctuaryGate", "Ep3_OpenSanctuaryGate", Some(19));

    // Backwards-compatible legacy Reiss tag alias, live power socket tag alias, and gated
    // Catch-A-Ride unlock after Power Core socketing (`UNVERIFIED` host wiring).
    b.node(
        22,
        "Ice_OnReissBanditDefeatedLegacy",
        "Engine.SeqEvent_RemoteEvent",
        KismetNodeKind::RemoteEvent {
            event_name: "enemy_defeated:reiss_bandits".to_string(),
            once_only: false,
        },
        Some(11),
    );
    b.node(
        23,
        "Ice_OnSanctuaryPowerSocket",
        "Engine.SeqEvent_RemoteEvent",
        KismetNodeKind::RemoteEvent {
            event_name: "interact:sanctuary_power_socket".to_string(),
            once_only: true,
        },
        Some(14),
    );
    b.node(
        24,
        "Ice_OnCatchARidePowerCoreSocketed",
        "Engine.SeqEvent_RemoteEvent",
        KismetNodeKind::RemoteEvent {
            event_name: "ep3_catch_a_ride_power_core_socketed".to_string(),
            once_only: true,
        },
        Some(6),
    );

    b.finish()
}

// Compile-time Send guarantees for snapshot / worker-thread handoff.
const _: fn() = || {
    fn is_send<T: Send>() {}
    is_send::<MapKismetGraph>();
    is_send::<StoryKismetRunner>();
    is_send::<GlacialKismetAnchors>();
    is_send::<SouthernShelfKismetAnchors>();
    is_send::<ThreeHornsKismetAnchors>();
    is_send::<SanctuaryKismetAnchors>();
    is_send::<MapKismetAnchors>();
};

// ------------------------------------------------------------------------------------------------
// Unit & Local-Install Tests
// ------------------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use ow_package::testkit::{Export, PackageBuilder, ints};

    #[test]
    fn level_loaded_delay_gate_counter_and_matinee_pipeline() {
        // Synthetic graph exercising:
        //   1: LevelLoaded -> 2: Delay(1.0s) -> 3: Gate(initially closed, auto_close=false)
        //   4: RemoteEvent("open_gate") -> 3 (input Open)
        //   5: RemoteEvent("close_gate") -> 3 (input Close)
        //   6: RemoteEvent("toggle_gate") -> 3 (input Toggle)
        //   7: RemoteEvent("pulse_gate") -> 3 (input In)
        //   3 (Out) -> 8: Counter(target=2) -> 9: MatineeInterp(duration=2.0s, 350deg -> 10deg) -> 10: UnlockDoor
        let graph = MapKismetGraph {
            map_stem: "SynthTest_P".to_string(),
            nodes: vec![
                KismetNode::new(1, "LevelLoaded", "Engine.SeqEvent_LevelLoaded", KismetNodeKind::LevelLoaded)
                    .with_outputs(vec![KismetOutputEdge::to(2)]),
                KismetNode::new(
                    2,
                    "IntroDelay",
                    "Engine.SeqAct_Delay",
                    KismetNodeKind::Delay { duration_sec: 1.0 },
                )
                .with_outputs(vec![KismetOutputEdge::to_input(3, GATE_INPUT_IN)]),
                KismetNode::new(
                    3,
                    "MainGate",
                    "Engine.SeqAct_Gate",
                    KismetNodeKind::Gate {
                        open: false,
                        auto_close: false,
                    },
                )
                .with_outputs(vec![KismetOutputEdge::to(8)]),
                KismetNode::new(
                    4,
                    "OpenEv",
                    "Engine.SeqEvent_RemoteEvent",
                    KismetNodeKind::RemoteEvent {
                        event_name: "open_gate".to_string(),
                        once_only: false,
                    },
                )
                .with_outputs(vec![KismetOutputEdge::to_input(3, GATE_INPUT_OPEN)]),
                KismetNode::new(
                    5,
                    "CloseEv",
                    "Engine.SeqEvent_RemoteEvent",
                    KismetNodeKind::RemoteEvent {
                        event_name: "close_gate".to_string(),
                        once_only: false,
                    },
                )
                .with_outputs(vec![KismetOutputEdge::to_input(3, GATE_INPUT_CLOSE)]),
                KismetNode::new(
                    6,
                    "ToggleEv",
                    "Engine.SeqEvent_RemoteEvent",
                    KismetNodeKind::RemoteEvent {
                        event_name: "toggle_gate".to_string(),
                        once_only: false,
                    },
                )
                .with_outputs(vec![KismetOutputEdge::to_input(3, GATE_INPUT_TOGGLE)]),
                KismetNode::new(
                    7,
                    "PulseEv",
                    "Engine.SeqEvent_RemoteEvent",
                    KismetNodeKind::RemoteEvent {
                        event_name: "pulse_gate".to_string(),
                        once_only: false,
                    },
                )
                .with_outputs(vec![KismetOutputEdge::to_input(3, GATE_INPUT_IN)]),
                KismetNode::new(
                    8,
                    "WaveCounter",
                    "Engine.SeqAct_Counter",
                    KismetNodeKind::Counter {
                        target_count: 2,
                        current: 0,
                    },
                )
                .with_outputs(vec![KismetOutputEdge::to(9)]),
                KismetNode::new(
                    9,
                    "LiftMatinee",
                    "Engine.SeqAct_Interp",
                    KismetNodeKind::MatineeInterp {
                        track_id: "track_lift".to_string(),
                        actor_tag: "test_lift".to_string(),
                        keyframes: vec![
                            MatineeKeyframe::new(0.0, [0.0, 0.0, 0.0], 350.0),
                            MatineeKeyframe::new(2.0, [100.0, 200.0, 400.0], 10.0),
                        ],
                        duration_sec: 2.0,
                    },
                )
                .with_outputs(vec![KismetOutputEdge::to(10)]),
                KismetNode::new(
                    10,
                    "UnlockExit",
                    "WillowGame.WillowSeqAct_UnlockDoor",
                    KismetNodeKind::EmitCommand(StoryKismetCommand::UnlockDoor {
                        tag: "exit_door".to_string(),
                    }),
                ),
            ],
            triggers: Vec::new(),
            matinee_tracks: Vec::new(),
            is_stand_in: true,
            truncated: false,
        };

        let mut runner = StoryKismetRunner::new(graph);

        // Tick 1: LevelLoaded arms Delay(1.0s), Gate starts closed.
        assert!(runner.step(0.0, [0.0, 0.0, 0.0], &[]).is_empty());
        assert_eq!(runner.is_gate_open(3), Some(false));

        // Tick 2 (dt=0.5): Delay halfway; Open gate now so Delay completion passes through.
        assert!(
            runner
                .step(0.5, [0.0, 0.0, 0.0], &[StoryKismetSignal::RemoteEvent("open_gate".to_string())])
                .is_empty()
        );
        assert_eq!(runner.is_gate_open(3), Some(true));

        // Tick 3 (dt=0.5): Delay finishes -> passes open Gate -> Counter becomes 1 (not yet 2).
        assert!(runner.step(0.5, [0.0, 0.0, 0.0], &[]).is_empty());
        assert_eq!(runner.counter_value(8), Some(1));

        // Close gate and pulse -> blocked (Counter remains 1).
        assert!(
            runner
                .step(
                    0.1,
                    [0.0, 0.0, 0.0],
                    &[
                        StoryKismetSignal::RemoteEvent("close_gate".to_string()),
                        StoryKismetSignal::RemoteEvent("pulse_gate".to_string()),
                    ],
                )
                .is_empty()
        );
        assert_eq!(runner.is_gate_open(3), Some(false));
        assert_eq!(runner.counter_value(8), Some(1));

        // Toggle gate open and pulse -> Counter reaches 2 -> Matinee starts and emits t=0 pose!
        let start_cmds = runner.step(
            0.1,
            [0.0, 0.0, 0.0],
            &[
                StoryKismetSignal::RemoteEvent("toggle_gate".to_string()),
                StoryKismetSignal::RemoteEvent("pulse_gate".to_string()),
            ],
        );
        assert_eq!(runner.is_gate_open(3), Some(true));
        assert_eq!(runner.counter_value(8), Some(2));
        assert!(runner.is_matinee_active(9));
        assert_eq!(
            start_cmds,
            vec![StoryKismetCommand::MoveStoryActor {
                actor_tag: "test_lift".to_string(),
                pos: [0.0, 0.0, 0.0],
                yaw_deg: 350.0,
            }]
        );

        // Advance Matinee halfway (dt=1.0 -> t=1.0): pos=[50, 100, 200], shortest-arc yaw 350->10 = 0 deg!
        let mid_cmds = runner.step(1.0, [0.0, 0.0, 0.0], &[]);
        assert!(runner.is_matinee_active(9));
        assert_eq!(mid_cmds.len(), 1);
        match &mid_cmds[0] {
            StoryKismetCommand::MoveStoryActor {
                actor_tag,
                pos,
                yaw_deg,
            } => {
                assert_eq!(actor_tag, "test_lift");
                assert!((pos[0] - 50.0).abs() < 1e-4);
                assert!((pos[1] - 100.0).abs() < 1e-4);
                assert!((pos[2] - 200.0).abs() < 1e-4);
                assert!(yaw_deg.abs() < 1e-4 || (360.0 - yaw_deg).abs() < 1e-4, "yaw={yaw_deg}");
            }
            other => panic!("expected MoveStoryActor, got {other:?}"),
        }

        // Advance Matinee to completion (dt=1.0 -> t=2.0): emits end pose AND fires UnlockDoor("exit_door").
        let end_cmds = runner.step(1.0, [0.0, 0.0, 0.0], &[]);
        assert!(!runner.is_matinee_active(9));
        assert_eq!(
            end_cmds,
            vec![
                StoryKismetCommand::MoveStoryActor {
                    actor_tag: "test_lift".to_string(),
                    pos: [100.0, 200.0, 400.0],
                    yaw_deg: 10.0,
                },
                StoryKismetCommand::UnlockDoor {
                    tag: "exit_door".to_string(),
                },
            ]
        );
    }

    #[test]
    fn trigger_volume_once_only_reentry_and_nan_inf_rejection() {
        let graph = MapKismetGraph {
            map_stem: "TriggerTest_P".to_string(),
            nodes: vec![
                KismetNode::new(
                    1,
                    "OnceTrigger",
                    "Engine.SeqEvent_Touch",
                    KismetNodeKind::TriggerVolumeTouch {
                        volume_id: "vol_once".to_string(),
                        center: [100.0, 0.0, 0.0],
                        half_extents: [50.0, 50.0, 50.0],
                        once_only: true,
                    },
                )
                .with_outputs(vec![KismetOutputEdge::to(2)]),
                KismetNode::new(
                    2,
                    "OnceAction",
                    "WillowGame.WillowSeqAct_Discovery",
                    KismetNodeKind::EmitCommand(StoryKismetCommand::ShowWorldDiscovery {
                        area_name: "Zone Once".to_string(),
                        is_first: true,
                    }),
                ),
                KismetNode::new(
                    3,
                    "RepeatTrigger",
                    "Engine.SeqEvent_Touch",
                    KismetNodeKind::TriggerVolumeTouch {
                        volume_id: "vol_repeat".to_string(),
                        center: [500.0, 0.0, 0.0],
                        half_extents: [50.0, 50.0, 50.0],
                        once_only: false,
                    },
                )
                .with_outputs(vec![KismetOutputEdge::to(4)]),
                KismetNode::new(
                    4,
                    "RepeatAction",
                    "WillowGame.WillowSeqAct_UnlockDoor",
                    KismetNodeKind::EmitCommand(StoryKismetCommand::UnlockDoor {
                        tag: "repeat_gate".to_string(),
                    }),
                ),
            ],
            triggers: Vec::new(),
            matinee_tracks: Vec::new(),
            is_stand_in: true,
            truncated: false,
        };

        let mut runner = StoryKismetRunner::new(graph);

        // NaN and Inf player positions must never trigger volumes or panic.
        assert!(runner.step(0.016, [f32::NAN, 0.0, 0.0], &[]).is_empty());
        assert!(runner.step(0.016, [100.0, f32::INFINITY, 0.0], &[]).is_empty());
        assert!(runner.step(0.016, [100.0, 0.0, f32::NEG_INFINITY], &[]).is_empty());
        assert!(runner.step(f32::NAN, [0.0, 0.0, 0.0], &[]).is_empty());

        // Enter once_only volume -> fires once.
        let cmds = runner.step(0.016, [100.0, 0.0, 0.0], &[]);
        assert_eq!(
            cmds,
            vec![StoryKismetCommand::ShowWorldDiscovery {
                area_name: "Zone Once".to_string(),
                is_first: true,
            }]
        );

        // Staying inside, leaving, and re-entering must NOT fire once_only again.
        assert!(runner.step(0.016, [110.0, 0.0, 0.0], &[]).is_empty());
        assert!(runner.step(0.016, [0.0, 0.0, 0.0], &[]).is_empty());
        assert!(runner.step(0.016, [100.0, 0.0, 0.0], &[]).is_empty());

        // Repeatable trigger fires on entry, not while staying inside, and fires again after exit+reentry.
        assert_eq!(
            runner.step(0.016, [500.0, 0.0, 0.0], &[]),
            vec![StoryKismetCommand::UnlockDoor {
                tag: "repeat_gate".to_string(),
            }]
        );
        assert!(runner.step(0.016, [510.0, 0.0, 0.0], &[]).is_empty());
        assert!(runner.step(0.016, [0.0, 0.0, 0.0], &[]).is_empty());
        assert_eq!(
            runner.step(0.016, [500.0, 0.0, 0.0], &[]),
            vec![StoryKismetCommand::UnlockDoor {
                tag: "repeat_gate".to_string(),
            }]
        );
    }

    #[test]
    fn cyclic_kismet_graph_terminates_cleanly_at_step_budget() {
        // 1 (LevelLoaded) -> 2 (PassThrough) -> 3 (PassThrough) -> 2 (cycle!)
        let graph = MapKismetGraph {
            map_stem: "CycleTest_P".to_string(),
            nodes: vec![
                KismetNode::new(1, "Start", "Engine.SeqEvent_LevelLoaded", KismetNodeKind::LevelLoaded)
                    .with_outputs(vec![KismetOutputEdge::to(2)]),
                KismetNode::new(2, "LoopA", "Engine.Sequence", KismetNodeKind::PassThrough)
                    .with_outputs(vec![KismetOutputEdge::to(3)]),
                KismetNode::new(3, "LoopB", "Engine.Sequence", KismetNodeKind::PassThrough)
                    .with_outputs(vec![KismetOutputEdge::to(2)]),
            ],
            triggers: Vec::new(),
            matinee_tracks: Vec::new(),
            is_stand_in: true,
            truncated: false,
        };

        let mut runner = StoryKismetRunner::new(graph);
        let cmds = runner.step(0.016, [0.0, 0.0, 0.0], &[]);
        assert!(cmds.is_empty());
        assert_eq!(runner.total_steps_executed(), MAX_KISMET_STEPS_PER_TICK as u64);
        assert_eq!(runner.step_budget_exceeded_count(), 1);
    }

    #[test]
    fn chapter_1_glacial_intro_story_beats_progress_in_exact_order() {
        let mut runner = StoryKismetRunner::for_early_game_map("GlacialIntro_P");
        assert!(runner.graph().is_stand_in);
        assert_eq!(runner.graph().map_stem, "Glacial_P");

        // Beat 1a (map load): WorldDiscovery -> Claptrap wake-up dialog -> AdvanceMission("follow_claptrap_bootup")
        let b1 = runner.step(0.0, [0.0, 0.0, 0.0], &[]);
        assert_eq!(b1.len(), 3);
        assert_eq!(
            b1[0],
            StoryKismetCommand::ShowWorldDiscovery {
                area_name: "Windshear Waste".to_string(),
                is_first: true,
            }
        );
        assert!(matches!(
            &b1[1],
            StoryKismetCommand::PlayDialog { speaker, line_key, is_echo: false, .. }
            if speaker == "Claptrap" && line_key == "story_glacial_wakeup"
        ));
        assert_eq!(
            b1[2],
            StoryKismetCommand::AdvanceMission {
                mission_id: "my_first_gun".to_string(),
                objective_id: "follow_claptrap_bootup".to_string(),
            }
        );

        // Beat 1b (after 1.5s delay): TriggerHudBootup -> HUD online dialog -> Claptrap escort Matinee t=0
        let b2 = runner.step(1.5, [0.0, 0.0, 0.0], &[]);
        assert_eq!(b2.len(), 3);
        assert_eq!(b2[0], StoryKismetCommand::TriggerHudBootup);
        assert!(matches!(
            &b2[1],
            StoryKismetCommand::PlayDialog { line_key, is_echo: true, .. }
            if line_key == "story_glacial_hud_online"
        ));
        assert!(matches!(
            &b2[2],
            StoryKismetCommand::MoveStoryActor { actor_tag, pos, .. }
            if actor_tag == "claptrap_escort" && *pos == [200.0, 0.0, 0.0]
        ));

        // Beat 2: Enter Claptrap's Place trigger -> unlock pistol cabinet + mission update
        let b3 = runner.step(2.0, [1600.0, 0.0, 0.0], &[]);
        assert!(b3.iter().any(|c| matches!(
            c,
            StoryKismetCommand::MoveStoryActor { actor_tag, .. } if actor_tag == "claptrap_escort"
        )));
        let non_move_b3: Vec<_> = b3
            .into_iter()
            .filter(|c| !matches!(c, StoryKismetCommand::MoveStoryActor { .. }))
            .collect();
        assert_eq!(
            non_move_b3,
            vec![
                StoryKismetCommand::UnlockDoor {
                    tag: "claptrap_pistol_cabinet".to_string(),
                },
                StoryKismetCommand::AdvanceMission {
                    mission_id: "my_first_gun".to_string(),
                    objective_id: "loot_pistol_cabinet".to_string(),
                },
            ]
        );

        // Beat 3: Activate pistol cabinet -> open cabinet -> unlock & open exit gate -> mission advance -> escort move
        let b4 = runner.step(
            2.0,
            [1600.0, 0.0, 0.0],
            &[StoryKismetSignal::InteractableActivated {
                tag: "claptrap_pistol_cabinet".to_string(),
            }],
        );
        let non_move_b4: Vec<_> = b4
            .into_iter()
            .filter(|c| !matches!(c, StoryKismetCommand::MoveStoryActor { .. }))
            .collect();
        assert_eq!(
            non_move_b4,
            vec![
                StoryKismetCommand::SetDoorOpen {
                    tag: "claptrap_pistol_cabinet".to_string(),
                    open: true,
                },
                StoryKismetCommand::UnlockDoor {
                    tag: "windshear_exit_gate".to_string(),
                },
                StoryKismetCommand::SetDoorOpen {
                    tag: "windshear_exit_gate".to_string(),
                    open: true,
                },
                StoryKismetCommand::AdvanceMission {
                    mission_id: "my_first_gun".to_string(),
                    objective_id: "confront_knuckle_dragger".to_string(),
                },
            ]
        );

        // Beat 4: Enter Knuckle Dragger arena -> BossIntro + SpawnEncounterWave
        let b5 = runner.step(2.0, [4200.0, 0.0, 0.0], &[]);
        let non_move_b5: Vec<_> = b5
            .into_iter()
            .filter(|c| !matches!(c, StoryKismetCommand::MoveStoryActor { .. }))
            .collect();
        assert_eq!(
            non_move_b5,
            vec![
                StoryKismetCommand::ShowBossIntro {
                    boss_name: "Knuckle Dragger".to_string(),
                    subtitle_tag: "bullymong_alpha_standin".to_string(),
                },
                StoryKismetCommand::SpawnEncounterWave {
                    wave_tag: "knuckle_dragger_ambush".to_string(),
                    enemy_kind: "BossKnuckleDragger".to_string(),
                    count: 1,
                    origin: [4200.0, 0.0, 0.0],
                },
            ]
        );

        // Beat 5: Defeat Knuckle Dragger -> eye recovery dialog + mission advance
        let b6 = runner.step(
            0.1,
            [4200.0, 0.0, 0.0],
            &[StoryKismetSignal::EnemyDefeated {
                wave_tag: "knuckle_dragger_ambush".to_string(),
            }],
        );
        assert_eq!(b6.len(), 2);
        assert!(matches!(
            &b6[0],
            StoryKismetCommand::PlayDialog { line_key, .. } if line_key == "story_glacial_recover_eye"
        ));
        assert_eq!(
            b6[1],
            StoryKismetCommand::AdvanceMission {
                mission_id: "my_first_gun".to_string(),
                objective_id: "recover_claptrap_eye".to_string(),
            }
        );

        // Beat 6: Recover Claptrap's eye -> unlock & open Southern Shelf transition gate
        let b7 = runner.step(
            0.1,
            [4200.0, 0.0, 0.0],
            &[StoryKismetSignal::InteractableActivated {
                tag: "claptrap_eye_pickup".to_string(),
            }],
        );
        assert_eq!(
            b7,
            vec![
                StoryKismetCommand::UnlockDoor {
                    tag: "southern_shelf_transition_gate".to_string(),
                },
                StoryKismetCommand::SetDoorOpen {
                    tag: "southern_shelf_transition_gate".to_string(),
                    open: true,
                },
                StoryKismetCommand::AdvanceMission {
                    mission_id: "my_first_gun".to_string(),
                    objective_id: "travel_to_southern_shelf".to_string(),
                },
            ]
        );
    }

    #[test]
    fn chapter_2_southern_shelf_story_beats_progress_in_exact_order() {
        let mut runner = StoryKismetRunner::for_early_game_map("SouthernShelf_P");

        // Beat 1: Liar's Berg discovery -> Hammerlock dialog -> mission start
        let b1 = runner.step(0.0, [0.0, 0.0, 0.0], &[]);
        assert_eq!(b1.len(), 3);
        assert_eq!(
            b1[0],
            StoryKismetCommand::ShowWorldDiscovery {
                area_name: "Liar's Berg".to_string(),
                is_first: true,
            }
        );
        assert!(matches!(
            &b1[1],
            StoryKismetCommand::PlayDialog { speaker, .. } if speaker == "Sir Hammerlock"
        ));
        assert_eq!(
            b1[2],
            StoryKismetCommand::AdvanceMission {
                mission_id: "cleaning_up_the_berg".to_string(),
                objective_id: "clear_liars_berg".to_string(),
            }
        );

        // Beat 2: Enter Liar's Berg -> spawn 3 raiders
        let b2 = runner.step(0.1, [2400.0, -300.0, 0.0], &[]);
        assert_eq!(
            b2,
            vec![StoryKismetCommand::SpawnEncounterWave {
                wave_tag: "liars_berg_raiders".to_string(),
                enemy_kind: "MarauderRanged".to_string(),
                count: 3,
                origin: [2400.0, -300.0, 0.0],
            }]
        );

        // Beat 3: Kill 2 raiders (not done yet), then 3rd completes wave -> disable electric fence objective
        assert!(
            runner
                .step(
                    0.1,
                    [2400.0, -300.0, 0.0],
                    &[
                        StoryKismetSignal::EnemyDefeated {
                            wave_tag: "liars_berg_raiders".to_string(),
                        },
                        StoryKismetSignal::EnemyDefeated {
                            wave_tag: "liars_berg_raiders".to_string(),
                        },
                    ],
                )
                .is_empty()
        );
        let b3 = runner.step(
            0.1,
            [2400.0, -300.0, 0.0],
            &[StoryKismetSignal::EnemyDefeated {
                wave_tag: "liars_berg_raiders".to_string(),
            }],
        );
        assert_eq!(
            b3,
            vec![StoryKismetCommand::AdvanceMission {
                mission_id: "best_minion_ever".to_string(),
                objective_id: "disable_electric_fence".to_string(),
            }]
        );

        // Beat 4: Fuse box -> unlock & open electric fence gate
        let b4 = runner.step(
            0.1,
            [2800.0, -250.0, 0.0],
            &[StoryKismetSignal::InteractableActivated {
                tag: "southern_shelf_fuse_box".to_string(),
            }],
        );
        assert_eq!(
            b4,
            vec![
                StoryKismetCommand::UnlockDoor {
                    tag: "electric_fence_gate".to_string(),
                },
                StoryKismetCommand::SetDoorOpen {
                    tag: "electric_fence_gate".to_string(),
                    open: true,
                },
                StoryKismetCommand::AdvanceMission {
                    mission_id: "best_minion_ever".to_string(),
                    objective_id: "defeat_boom_bewm".to_string(),
                },
            ]
        );

        // Beat 5: Boom Bewm courtyard -> BossIntro + SpawnEncounterWave
        let b5 = runner.step(0.1, [4800.0, -200.0, 0.0], &[]);
        assert_eq!(
            b5,
            vec![
                StoryKismetCommand::ShowBossIntro {
                    boss_name: "Boom Bewm".to_string(),
                    subtitle_tag: "bandit_artillery_standin".to_string(),
                },
                StoryKismetCommand::SpawnEncounterWave {
                    wave_tag: "boom_bewm_encounter".to_string(),
                    enemy_kind: "BossBoomBewm".to_string(),
                    count: 1,
                    origin: [4800.0, -200.0, 0.0],
                },
            ]
        );

        // Beat 6: Defeat Boom Bewm -> unlock & open Flynt ship gate
        let b6 = runner.step(
            0.1,
            [4800.0, -200.0, 0.0],
            &[StoryKismetSignal::EnemyDefeated {
                wave_tag: "boom_bewm_encounter".to_string(),
            }],
        );
        assert_eq!(
            b6,
            vec![
                StoryKismetCommand::UnlockDoor {
                    tag: "flynt_ship_gate".to_string(),
                },
                StoryKismetCommand::SetDoorOpen {
                    tag: "flynt_ship_gate".to_string(),
                    open: true,
                },
                StoryKismetCommand::AdvanceMission {
                    mission_id: "best_minion_ever".to_string(),
                    objective_id: "ride_flynt_ship_lift".to_string(),
                },
            ]
        );

        // Beat 7: Step onto Flynt ship lift -> Matinee ascends over 3.0s -> Captain Flynt intro & spawn
        let b7_start = runner.step(0.1, [6200.0, 150.0, 0.0], &[]);
        assert_eq!(
            b7_start,
            vec![StoryKismetCommand::MoveStoryActor {
                actor_tag: "flynt_ship_lift".to_string(),
                pos: [6200.0, 150.0, 0.0],
                yaw_deg: 0.0,
            }]
        );
        let b7_end = runner.step(3.0, [6200.0, 150.0, 0.0], &[]);
        assert_eq!(
            b7_end,
            vec![
                StoryKismetCommand::MoveStoryActor {
                    actor_tag: "flynt_ship_lift".to_string(),
                    pos: [6200.0, 150.0, 720.0],
                    yaw_deg: 0.0,
                },
                StoryKismetCommand::ShowBossIntro {
                    boss_name: "Captain Flynt".to_string(),
                    subtitle_tag: "bandit_captain_standin".to_string(),
                },
                StoryKismetCommand::SpawnEncounterWave {
                    wave_tag: "captain_flynt_encounter".to_string(),
                    enemy_kind: "BossCaptainFlynt".to_string(),
                    count: 1,
                    origin: [6400.0, 150.0, 720.0],
                },
                StoryKismetCommand::AdvanceMission {
                    mission_id: "best_minion_ever".to_string(),
                    objective_id: "defeat_captain_flynt".to_string(),
                },
            ]
        );
    }

    #[test]
    fn chapter_3_three_horns_divide_story_graph_opens_sanctuary_gate() {
        let mut runner = StoryKismetRunner::for_early_game_map("Ice_P");
        let b1 = runner.step(0.0, [0.0, 0.0, 0.0], &[]);
        assert!(matches!(
            &b1[0],
            StoryKismetCommand::ShowWorldDiscovery { area_name, is_first: true }
            if area_name == "Three Horns - Divide"
        ));
        let b2 = runner.step(
            0.1,
            [1000.0, 150.0, 0.0],
            &[StoryKismetSignal::InteractableActivated {
                tag: "sanctuary_gate_power_socket".to_string(),
            }],
        );
        assert!(b2.iter().any(|c| matches!(
            c,
            StoryKismetCommand::UnlockDoor { tag } if tag == "sanctuary_main_gate"
        )));
        let b3 = runner.step(2.5, [1000.0, 150.0, 0.0], &[]);
        assert!(b3.iter().any(|c| matches!(
            c,
            StoryKismetCommand::AdvanceMission { objective_id, .. } if objective_id == "enter_sanctuary"
        )));
    }

    #[test]
    fn synthetic_package_extract_map_kismet_graph_decodes_ops_and_links() {
        // Synthetic UPK with LevelLoaded -> Delay(Duration=2.5) -> Gate(bOpen=false, AutoCloseCount=1)
        let mut b = PackageBuilder::new_empty();
        let engine = b.add_import("Core", "Package", 0, "Engine");
        let cls_loaded = b.add_import("Core", "Class", engine, "SeqEvent_LevelLoaded");
        let cls_delay = b.add_import("Core", "Class", engine, "SeqAct_Delay");
        let cls_gate = b.add_import("Core", "Class", engine, "SeqAct_Gate");

        // Export 1 (Gate): bOpen=false, AutoCloseCount=1
        let mut gate_payload = ints(&[0]);
        gate_payload.extend(b.bool_tag("bOpen", false));
        gate_payload.extend(b.int_tag("AutoCloseCount", 1));
        gate_payload.extend(b.none());

        let gate_ref = b.add_export_with(Export::new(cls_gate, "SeqAct_Gate_0", gate_payload));

        let mut link_to_gate = Vec::new();
        link_to_gate.extend(b.object_tag("LinkedOp", gate_ref));
        link_to_gate.extend(b.int_tag("InputLinkIdx", 0));
        link_to_gate.extend(b.none());
        let mut out_link_delay = Vec::new();
        out_link_delay.extend(b.array_tag("Links", 1, &link_to_gate));
        out_link_delay.extend(b.none());

        let mut delay_payload = ints(&[0]);
        delay_payload.extend(b.float_tag("Duration", 2.5));
        delay_payload.extend(b.array_tag("OutputLinks", 1, &out_link_delay));
        delay_payload.extend(b.none());
        let delay_ref = b.add_export_with(Export::new(cls_delay, "SeqAct_Delay_0", delay_payload));

        let mut link_to_delay = Vec::new();
        link_to_delay.extend(b.object_tag("LinkedOp", delay_ref));
        link_to_delay.extend(b.int_tag("InputLinkIdx", 0));
        link_to_delay.extend(b.none());
        let mut out_link_loaded = Vec::new();
        out_link_loaded.extend(b.array_tag("Links", 1, &link_to_delay));
        out_link_loaded.extend(b.none());

        let mut loaded_payload = ints(&[0]);
        loaded_payload.extend(b.array_tag("OutputLinks", 1, &out_link_loaded));
        loaded_payload.extend(b.none());
        let _loaded_ref = b.add_export_with(Export::new(cls_loaded, "SeqEvent_LevelLoaded_0", loaded_payload));

        let bytes = b.build();
        let pkg = Package::from_decoded(PathBuf::new(), "SynthKismet_P".to_string(), bytes).expect("decode synthetic package");

        let graph = extract_map_kismet_graph(&pkg);
        assert!(!graph.is_stand_in);
        assert!(!graph.truncated);
        assert_eq!(graph.nodes.len(), 3);
        assert_eq!(graph.level_loaded_count(), 1);

        let loaded = graph
            .nodes
            .iter()
            .find(|n| matches!(n.kind, KismetNodeKind::LevelLoaded))
            .expect("LevelLoaded node");
        let delay = graph
            .nodes
            .iter()
            .find(|n| matches!(n.kind, KismetNodeKind::Delay { duration_sec } if (duration_sec - 2.5).abs() < 1e-4))
            .expect("Delay(2.5) node");
        let gate = graph
            .nodes
            .iter()
            .find(|n| matches!(n.kind, KismetNodeKind::Gate { open: false, auto_close: true }))
            .expect("Gate(closed, auto_close) node");

        assert_eq!(loaded.outputs.len(), 1);
        assert_eq!(loaded.outputs[0].target_node, delay.id);
        assert_eq!(delay.outputs.len(), 1);
        assert_eq!(delay.outputs[0].target_node, gate.id);
    }

    #[test]
    fn gate_auto_close_delay_stop_counter_reset_and_matinee_reverse() {
        let graph = MapKismetGraph {
            map_stem: "ControlsTest_P".to_string(),
            nodes: vec![
                KismetNode::new(
                    1,
                    "AutoGate",
                    "Engine.SeqAct_Gate",
                    KismetNodeKind::Gate {
                        open: true,
                        auto_close: true,
                    },
                )
                .with_outputs(vec![KismetOutputEdge::to(2)]),
                KismetNode::new(
                    2,
                    "CancelDelay",
                    "Engine.SeqAct_Delay",
                    KismetNodeKind::Delay { duration_sec: 2.0 },
                )
                .with_outputs(vec![
                    KismetOutputEdge::new(0, 3, COUNTER_INPUT_INCREMENT, 0.0),
                    KismetOutputEdge::new(1, 4, 0, 0.0),
                ]),
                KismetNode::new(
                    3,
                    "ResettableCounter",
                    "Engine.SeqAct_Counter",
                    KismetNodeKind::Counter {
                        target_count: 1,
                        current: 0,
                    },
                )
                .with_outputs(vec![KismetOutputEdge::to(5)]),
                KismetNode::new(
                    4,
                    "DelayAbortedCmd",
                    "WillowGame.WillowSeqAct_UnlockDoor",
                    KismetNodeKind::EmitCommand(StoryKismetCommand::UnlockDoor {
                        tag: "aborted_door".to_string(),
                    }),
                ),
                KismetNode::new(
                    5,
                    "ReversibleLift",
                    "Engine.SeqAct_Interp",
                    KismetNodeKind::MatineeInterp {
                        track_id: "rev_track".to_string(),
                        actor_tag: "rev_lift".to_string(),
                        keyframes: vec![
                            MatineeKeyframe::new(0.0, [0.0, 0.0, 0.0], 0.0),
                            MatineeKeyframe::new(2.0, [0.0, 0.0, 200.0], 90.0),
                        ],
                        duration_sec: 2.0,
                    },
                )
                .with_outputs(vec![
                    KismetOutputEdge::new(0, 6, 0, 0.0),
                    KismetOutputEdge::new(1, 7, 0, 0.0),
                ]),
                KismetNode::new(
                    6,
                    "ForwardDone",
                    "WillowGame.WillowSeqAct_SetDoorOpen",
                    KismetNodeKind::EmitCommand(StoryKismetCommand::SetDoorOpen {
                        tag: "lift_top".to_string(),
                        open: true,
                    }),
                ),
                KismetNode::new(
                    7,
                    "ReverseDone",
                    "WillowGame.WillowSeqAct_SetDoorOpen",
                    KismetNodeKind::EmitCommand(StoryKismetCommand::SetDoorOpen {
                        tag: "lift_bottom".to_string(),
                        open: false,
                    }),
                ),
            ],
            triggers: Vec::new(),
            matinee_tracks: Vec::new(),
            is_stand_in: true,
            truncated: false,
        };

        let mut runner = StoryKismetRunner::new(graph);
        // Pulse auto-close gate -> starts Delay(2.0) and closes gate automatically.
        assert!(
            runner
                .step(
                    0.0,
                    [0.0, 0.0, 0.0],
                    &[StoryKismetSignal::PulseNode {
                        node_id: 1,
                        input_idx: GATE_INPUT_IN,
                    }],
                )
                .is_empty()
        );
        assert_eq!(runner.is_gate_open(1), Some(false));

        // Stop Delay after 0.5s -> fires Aborted output (pin 1) and does not increment Counter.
        let abort_cmds = runner.step(
            0.5,
            [0.0, 0.0, 0.0],
            &[StoryKismetSignal::PulseNode {
                node_id: 2,
                input_idx: DELAY_INPUT_STOP,
            }],
        );
        assert_eq!(
            abort_cmds,
            vec![StoryKismetCommand::UnlockDoor {
                tag: "aborted_door".to_string(),
            }]
        );
        assert_eq!(runner.counter_value(3), Some(0));

        // Directly increment Counter -> starts Matinee forward, advance 1.0s (midpoint z=100), then Reverse!
        let play_cmds = runner.step(
            0.0,
            [0.0, 0.0, 0.0],
            &[StoryKismetSignal::PulseNode {
                node_id: 3,
                input_idx: COUNTER_INPUT_INCREMENT,
            }],
        );
        assert_eq!(play_cmds.len(), 1);
        let mid_cmds = runner.step(
            1.0,
            [0.0, 0.0, 0.0],
            &[StoryKismetSignal::PulseNode {
                node_id: 5,
                input_idx: MATINEE_INPUT_REVERSE,
            }],
        );
        assert!(mid_cmds.iter().any(|c| matches!(
            c,
            StoryKismetCommand::MoveStoryActor { pos, .. } if (pos[2] - 100.0).abs() < 1e-4
        )));
        let rev_done = runner.step(1.0, [0.0, 0.0, 0.0], &[]);
        assert_eq!(
            rev_done,
            vec![
                StoryKismetCommand::MoveStoryActor {
                    actor_tag: "rev_lift".to_string(),
                    pos: [0.0, 0.0, 0.0],
                    yaw_deg: 0.0,
                },
                StoryKismetCommand::SetDoorOpen {
                    tag: "lift_bottom".to_string(),
                    open: false,
                },
            ]
        );

        // Reset Counter and verify it re-arms cleanly.
        assert!(
            runner
                .step(
                    0.0,
                    [0.0, 0.0, 0.0],
                    &[StoryKismetSignal::PulseNode {
                        node_id: 3,
                        input_idx: COUNTER_INPUT_RESET,
                    }],
                )
                .is_empty()
        );
        assert_eq!(runner.counter_value(3), Some(0));
    }

    #[test]
    fn synthetic_package_extracts_trigger_matinee_toggle_teleport_mission_and_dialog() {
        let mut b = PackageBuilder::new_empty();
        let engine = b.add_import("Core", "Package", 0, "Engine");
        let willow = b.add_import("Core", "Package", 0, "WillowGame");
        let cls_trigger_vol = b.add_import("Core", "Class", engine, "TriggerVolume");
        let cls_touch = b.add_import("Core", "Class", engine, "SeqEvent_Touch");
        let cls_interp = b.add_import("Core", "Class", engine, "SeqAct_Interp");
        let cls_interp_data = b.add_import("Core", "Class", engine, "InterpData");
        let cls_interp_grp = b.add_import("Core", "Class", engine, "InterpGroup");
        let cls_interp_move = b.add_import("Core", "Class", engine, "InterpTrackMove");
        let cls_var_obj = b.add_import("Core", "Class", engine, "SeqVar_Object");
        let cls_toggle = b.add_import("Core", "Class", engine, "SeqAct_ToggleHidden");
        let cls_teleport = b.add_import("Core", "Class", engine, "SeqAct_Teleport");
        let cls_mission = b.add_import("Core", "Class", willow, "WillowSeqAct_UpdateMission");
        let cls_dialog = b.add_import("Core", "Class", willow, "WillowSeqAct_PlayDialog");

        // 1. Placed TriggerVolume actor (26-byte PlacedActor prefix + Location + BoxExtent).
        let mut trig_payload = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
        let mut loc_vec = Vec::new();
        for c in [120.0f32, -40.0, 15.0] {
            loc_vec.extend_from_slice(&c.to_le_bytes());
        }
        let mut ext_vec = Vec::new();
        for c in [200.0f32, 150.0, 100.0] {
            ext_vec.extend_from_slice(&c.to_le_bytes());
        }
        trig_payload.extend(b.struct_tag("Location", "Vector", &loc_vec));
        trig_payload.extend(b.struct_tag("BoxExtent", "Vector", &ext_vec));
        trig_payload.extend(b.none());
        let trig_ref = b.add_export_with(Export::new(cls_trigger_vol, "TriggerVolume_0", trig_payload));

        // 2. SeqEvent_Touch referencing TriggerVolume_0 via Originator.
        let mut touch_payload = ints(&[0]);
        touch_payload.extend(b.object_tag("Originator", trig_ref));
        touch_payload.extend(b.int_tag("MaxTriggerCount", 1));
        touch_payload.extend(b.none());
        b.add_export_with(Export::new(cls_touch, "SeqEvent_Touch_0", touch_payload));

        // 3. InterpTrackMove -> InterpGroup -> InterpData -> SeqAct_Interp with VariableLinks.
        let mut pt0 = Vec::new();
        pt0.extend(b.float_tag("InVal", 0.0));
        let p0_bytes: Vec<u8> = [0.0f32, 0.0, 0.0].iter().flat_map(|v| v.to_le_bytes()).collect();
        pt0.extend(b.struct_tag("OutVal", "Vector", &p0_bytes));
        pt0.extend(b.none());

        let mut pt1 = Vec::new();
        pt1.extend(b.float_tag("InVal", 3.0));
        let p1_bytes: Vec<u8> = [300.0f32, 0.0, 50.0].iter().flat_map(|v| v.to_le_bytes()).collect();
        pt1.extend(b.struct_tag("OutVal", "Vector", &p1_bytes));
        pt1.extend(b.none());

        let mut pts_body = pt0;
        pts_body.extend(pt1);
        let mut pos_track_body = Vec::new();
        pos_track_body.extend(b.array_tag("Points", 2, &pts_body));
        pos_track_body.extend(b.none());

        let mut move_payload = ints(&[0]);
        move_payload.extend(b.struct_tag("PosTrack", "InterpCurveVector", &pos_track_body));
        move_payload.extend(b.none());
        let move_ref = b.add_export_with(Export::new(cls_interp_move, "InterpTrackMove_0", move_payload));

        let mut grp_payload = ints(&[0]);
        grp_payload.extend(b.array_tag("InterpTracks", 1, &move_ref.to_le_bytes()));
        grp_payload.extend(b.none());
        let grp_ref = b.add_export_with(Export::new(cls_interp_grp, "InterpGroup_0", grp_payload));

        let mut data_payload = ints(&[0]);
        data_payload.extend(b.float_tag("InterpLength", 3.0));
        data_payload.extend(b.array_tag("InterpGroups", 1, &grp_ref.to_le_bytes()));
        data_payload.extend(b.none());
        let data_ref = b.add_export_with(Export::new(cls_interp_data, "InterpData_0", data_payload));

        let mut var_payload = ints(&[0]);
        var_payload.extend(b.object_tag("ObjValue", trig_ref));
        var_payload.extend(b.none());
        let var_ref = b.add_export_with(Export::new(cls_var_obj, "SeqVar_Object_0", var_payload));

        let mut vlink_data = Vec::new();
        vlink_data.extend(b.str_tag("LinkDesc", "Data"));
        vlink_data.extend(b.array_tag("LinkedVariables", 1, &data_ref.to_le_bytes()));
        vlink_data.extend(b.none());

        let mut vlink_actor = Vec::new();
        vlink_actor.extend(b.str_tag("LinkDesc", "Mover"));
        vlink_actor.extend(b.array_tag("LinkedVariables", 1, &var_ref.to_le_bytes()));
        vlink_actor.extend(b.none());

        let mut vlinks_body = vlink_data;
        vlinks_body.extend(vlink_actor);
        let mut interp_payload = ints(&[0]);
        interp_payload.extend(b.array_tag("VariableLinks", 2, &vlinks_body));
        interp_payload.extend(b.none());
        b.add_export_with(Export::new(cls_interp, "SeqAct_Interp_0", interp_payload));

        // 4. ToggleHidden, Teleport, UpdateMission, PlayDialog.
        let mut toggle_payload = ints(&[0]);
        toggle_payload.extend(b.bool_tag("bHide", true));
        toggle_payload.extend(b.none());
        b.add_export_with(Export::new(cls_toggle, "SeqAct_ToggleHidden_0", toggle_payload));

        let mut teleport_payload = ints(&[0]);
        teleport_payload.extend(b.none());
        b.add_export_with(Export::new(cls_teleport, "SeqAct_Teleport_0", teleport_payload));

        let mut mission_payload = ints(&[0]);
        mission_payload.extend(b.str_tag("ObjectiveName", "SynthObjective"));
        mission_payload.extend(b.none());
        b.add_export_with(Export::new(cls_mission, "WillowSeqAct_UpdateMission_0", mission_payload));

        let mut dialog_payload = ints(&[0]);
        dialog_payload.extend(b.name_tag("EventName", "SynthDialogLine"));
        dialog_payload.extend(b.none());
        b.add_export_with(Export::new(cls_dialog, "WillowSeqAct_PlayDialog_0", dialog_payload));

        let pkg = Package::from_decoded(PathBuf::new(), "SynthFull_P".to_string(), b.build())
            .expect("decode synthetic package");
        let graph = extract_map_kismet_graph(&pkg);

        assert_eq!(graph.nodes.len(), 6);
        assert_eq!(graph.matinee_tracks.len(), 1);
        assert_eq!(graph.matinee_tracks[0].actor_tag, "TriggerVolume_0");
        assert_eq!(graph.matinee_tracks[0].keyframes.len(), 2);
        assert!((graph.matinee_tracks[0].duration_sec - 3.0).abs() < 1e-4);

        assert!(graph.nodes.iter().any(|n| matches!(
            &n.kind,
            KismetNodeKind::TriggerVolumeTouch { volume_id, center, half_extents, once_only: true }
            if volume_id == "TriggerVolume_0" && *center == [120.0, -40.0, 15.0] && *half_extents == [200.0, 150.0, 100.0]
        )));
        assert!(graph.nodes.iter().any(|n| matches!(
            &n.kind,
            KismetNodeKind::ToggleHidden { hidden: true, .. }
        )));
        assert!(graph.nodes.iter().any(|n| matches!(
            &n.kind,
            KismetNodeKind::Teleport { .. }
        )));
        assert!(graph.nodes.iter().any(|n| matches!(
            &n.kind,
            KismetNodeKind::EmitCommand(StoryKismetCommand::AdvanceMission { objective_id, .. })
            if objective_id == "SynthObjective"
        )));
        assert!(graph.nodes.iter().any(|n| matches!(
            &n.kind,
            KismetNodeKind::EmitCommand(StoryKismetCommand::PlayDialog { line_key, .. })
            if line_key == "SynthDialogLine"
        )));
    }

    #[test]
    fn matinee_unsorted_keyframes_extreme_f32_and_mixed_case_upk_stems_are_safe() {
        // Unsorted keyframes interpolate in chronological order.
        let unsorted = [
            MatineeKeyframe::new(2.0, [200.0, 0.0, 0.0], 180.0),
            MatineeKeyframe::new(0.0, [0.0, 0.0, 0.0], 0.0),
            MatineeKeyframe::new(1.0, [100.0, 0.0, 0.0], 90.0),
        ];
        let (p_half, yaw_half) = sample_matinee_keyframes(&unsorted, 0.5).unwrap();
        assert!((p_half[0] - 50.0).abs() < 1e-3);
        assert!((yaw_half - 45.0).abs() < 1e-3);
        let (p_late, yaw_late) = sample_matinee_keyframes(&unsorted, 1.5).unwrap();
        assert!((p_late[0] - 150.0).abs() < 1e-3);
        assert!((yaw_late - 135.0).abs() < 1e-3);

        // Extreme finite f32 inputs never overflow to NaN in lerp_yaw_deg or sample_matinee_keyframes.
        let extreme_yaw = lerp_yaw_deg(-f32::MAX, f32::MAX, 0.5);
        assert!(extreme_yaw.is_finite() && (0.0..360.0).contains(&extreme_yaw));
        let extreme_kf = [
            MatineeKeyframe::new(-f32::MAX, [-f32::MAX, 0.0, 0.0], -f32::MAX),
            MatineeKeyframe::new(f32::MAX, [f32::MAX, 0.0, 0.0], f32::MAX),
        ];
        let (ep, ey) = sample_matinee_keyframes(&extreme_kf, 0.0).unwrap();
        assert!(is_finite_vec3(ep) && ey.is_finite());

        // Mixed-case .Upk extension & whitespace trim cleanly.
        assert_eq!(canonical_level_stem("  GlacialIntro_P.Upk "), "Glacial_P");
        assert_eq!(canonical_level_stem("SouthernShelf_P.uPk"), "SouthernShelf_P");
        assert_eq!(canonical_level_stem("Sanctuary_P.UPK"), "Sanctuary_P");
        assert_eq!(canonical_level_stem("sanctuary"), "Sanctuary_P");
        assert_eq!(canonical_level_stem("€Map.Upk"), "€Map");
    }

    #[test]
    fn sanctuary_kismet_graph_handles_firing_range_gate_fast_travel_and_plaza_npcs_with_runtime_anchors() {
        let anchors = SanctuaryKismetAnchors {
            firing_range_entry: [400.0, 100.0, 0.0],
            firing_range_half_extents: [120.0, 120.0, 100.0],
            fast_travel_plaza: [-400.0, 200.0, 0.0],
            fast_travel_half_extents: [150.0, 150.0, 100.0],
            moxxi_plaza: [0.0, 600.0, 0.0],
            zed_plaza: [800.0, 600.0, 0.0],
            crazy_earl_plaza: [-800.0, -400.0, 0.0],
            npc_plaza_half_extents: [140.0, 140.0, 100.0],
        };
        let mut runner = StoryKismetRunner::for_sanctuary_with_anchors(&anchors);
        assert!(runner.graph().is_stand_in);
        assert_eq!(runner.graph().map_stem, "Sanctuary_P");

        // Tick 1 at origin: only LevelLoaded fires (neutral origin is outside all trigger anchors).
        let boot = runner.step(0.0, [0.0, 0.0, 0.0], &[]);
        assert_eq!(
            boot,
            vec![
                StoryKismetCommand::ShowWorldDiscovery {
                    area_name: "Sanctuary".to_string(),
                    is_first: true,
                },
                StoryKismetCommand::AdvanceMission {
                    mission_id: "sanctuary_hub_intro".to_string(),
                    objective_id: "explore_sanctuary_plaza".to_string(),
                },
            ]
        );

        // Enter Firing Range anchor -> Marcus range intro gate fires and auto-closes.
        let range1 = runner.step(0.1, [400.0, 100.0, 0.0], &[]);
        assert!(range1.iter().any(|c| matches!(
            c,
            StoryKismetCommand::PlayDialog { speaker, line_key, .. }
            if speaker == "Marcus" && line_key == "story_sanctuary_marcus_range_intro"
        )));
        assert!(range1.iter().any(|c| matches!(
            c,
            StoryKismetCommand::UnlockDoor { tag } if tag == "sanctuary_firing_range_gate"
        )));
        assert!(range1.iter().any(|c| matches!(
            c,
            StoryKismetCommand::AdvanceMission { mission_id, objective_id }
            if mission_id == "rock_paper_genocide" && objective_id == "test_elemental_weapons"
        )));

        // Leaving and re-entering while Marcus gate is auto-closed does not re-fire intro.
        assert!(runner.step(0.1, [0.0, 0.0, 0.0], &[]).is_empty());
        assert!(runner.step(0.1, [400.0, 100.0, 0.0], &[]).is_empty());

        // Interacting with Marcus counter re-opens gate and advances trial start; next entry re-fires.
        let counter_cmds = runner.step(0.1, [0.0, 0.0, 0.0], &[StoryKismetSignal::InteractableActivated {
            tag: "marcus_range_counter".to_string(),
        }]);
        assert_eq!(
            counter_cmds,
            vec![StoryKismetCommand::AdvanceMission {
                mission_id: "rock_paper_genocide".to_string(),
                objective_id: "start_elemental_trials".to_string(),
            }]
        );
        let range2 = runner.step(0.1, [400.0, 100.0, 0.0], &[]);
        assert!(range2.iter().any(|c| matches!(
            c,
            StoryKismetCommand::PlayDialog { line_key, .. } if line_key == "story_sanctuary_marcus_range_intro"
        )));

        // Fast Travel plaza proximity trigger fires once.
        let ft = runner.step(0.1, [-400.0, 200.0, 0.0], &[]);
        assert!(ft.iter().any(|c| matches!(
            c,
            StoryKismetCommand::UnlockDoor { tag } if tag == "sanctuary_fast_travel_station"
        )));
        assert!(runner.step(0.1, [0.0, 0.0, 0.0], &[]).is_empty());
        assert!(runner.step(0.1, [-400.0, 200.0, 0.0], &[]).is_empty());

        // Moxxi, Dr. Zed, and Crazy Earl proximity + remote plaza signals all fire cleanly.
        let moxxi_prox = runner.step(0.1, [0.0, 600.0, 0.0], &[]);
        assert!(moxxi_prox.iter().any(|c| matches!(
            c,
            StoryKismetCommand::PlayDialog { speaker, .. } if speaker == "Moxxi"
        )));
        let zed_prox = runner.step(0.1, [800.0, 600.0, 0.0], &[]);
        assert!(zed_prox.iter().any(|c| matches!(
            c,
            StoryKismetCommand::PlayDialog { speaker, .. } if speaker == "Dr. Zed"
        )));
        let earl_prox = runner.step(0.1, [-800.0, -400.0, 0.0], &[]);
        assert!(earl_prox.iter().any(|c| matches!(
            c,
            StoryKismetCommand::PlayDialog { speaker, .. } if speaker == "Crazy Earl"
        )));

        let plaza_signals = runner.step(0.1, [0.0, 0.0, 0.0], &[
            StoryKismetSignal::RemoteEvent("sanctuary:moxxi_tip_jar".to_string()),
            StoryKismetSignal::RemoteEvent("sanctuary:zed_clinic_event".to_string()),
            StoryKismetSignal::RemoteEvent("sanctuary:crazy_earl_black_market".to_string()),
        ]);
        assert!(plaza_signals.iter().any(|c| matches!(
            c,
            StoryKismetCommand::UnlockDoor { tag } if tag == "moxxi_tip_jar_chest"
        )));
        assert!(plaza_signals.iter().any(|c| matches!(
            c,
            StoryKismetCommand::SetDoorOpen { tag, open: true } if tag == "zed_clinic_door"
        )));
        assert!(plaza_signals.iter().any(|c| matches!(
            c,
            StoryKismetCommand::SetDoorOpen { tag, open: true } if tag == "crazy_earl_black_market_shutter"
        )));
        assert_eq!(runner.step_budget_exceeded_count(), 0);
    }

    #[test]
    fn southern_shelf_full_chain_to_claptrap_ferry_exit_and_nan_anchor_sanitization() {
        // Non-finite anchors sanitize cleanly back to neutral synthetic defaults.
        let bad_sanctuary = SanctuaryKismetAnchors {
            firing_range_entry: [f32::NAN, 0.0, 0.0],
            firing_range_half_extents: [-50.0, f32::INFINITY, 0.0],
            ..SanctuaryKismetAnchors::default()
        };
        let sanitized_sanc = bad_sanctuary.sanitized();
        assert_eq!(sanitized_sanc.firing_range_entry, SanctuaryKismetAnchors::default().firing_range_entry);
        assert_eq!(
            sanitized_sanc.firing_range_half_extents,
            SanctuaryKismetAnchors::default().firing_range_half_extents
        );

        let custom_shelf = SouthernShelfKismetAnchors {
            liars_berg_gate: [1000.0, 0.0, 0.0],
            hammerlock_talk_zone: [1100.0, 50.0, 0.0],
            boom_bewm_courtyard: [2000.0, 0.0, 0.0],
            flynt_ship_lift: [3000.0, 0.0, 0.0],
            flynt_ship_deck: [3200.0, 0.0, 500.0],
            claptrap_ferry_dock: [4000.0, 0.0, 0.0],
            claptrap_ferry_exit: [5000.0, 0.0, 0.0],
        };
        let mut runner = StoryKismetRunner::for_southern_shelf_with_anchors(&custom_shelf);

        // Hammerlock intro + Boom & Bewm gate breach signals.
        let _ = runner.step(0.0, [0.0, 0.0, 0.0], &[]);
        let hl = runner.step(0.1, [1100.0, 50.0, 0.0], &[
            StoryKismetSignal::InteractableActivated { tag: "hammerlock_liars_berg".to_string() },
            StoryKismetSignal::InteractableActivated { tag: "boom_bewm_gate_breach".to_string() },
        ]);
        assert!(hl.iter().any(|c| matches!(
            c,
            StoryKismetCommand::AdvanceMission { objective_id, .. } if objective_id == "breach_boom_bewm_gate"
        )));
        assert!(hl.iter().any(|c| matches!(
            c,
            StoryKismetCommand::SetDoorOpen { tag, open: true } if tag == "boom_bewm_breach_gate"
        )));

        // Captain Flynt lift -> deck spawn -> defeat -> ferry dock -> ferry voyage Matinee -> Ice_P gate!
        let lift_start = runner.step(0.1, [3000.0, 0.0, 0.0], &[]);
        assert!(lift_start.iter().any(|c| matches!(
            c,
            StoryKismetCommand::MoveStoryActor { actor_tag, pos, .. }
            if actor_tag == "flynt_ship_lift" && *pos == [3000.0, 0.0, 0.0]
        )));
        let lift_end = runner.step(3.0, [3000.0, 0.0, 0.0], &[]);
        assert!(lift_end.iter().any(|c| matches!(
            c,
            StoryKismetCommand::SpawnEncounterWave { wave_tag, origin, .. }
            if wave_tag == "captain_flynt_encounter" && *origin == [3200.0, 0.0, 500.0]
        )));

        let flynt_down = runner.step(0.1, [3200.0, 0.0, 500.0], &[StoryKismetSignal::EnemyDefeated {
            wave_tag: "captain_flynt_encounter".to_string(),
        }]);
        assert!(flynt_down.iter().any(|c| matches!(
            c,
            StoryKismetCommand::SetDoorOpen { tag, open: true } if tag == "flynt_deck_exit_gate"
        )));
        assert!(flynt_down.iter().any(|c| matches!(
            c,
            StoryKismetCommand::AdvanceMission { objective_id, .. } if objective_id == "board_claptrap_ferry"
        )));

        let dock = runner.step(0.1, [4000.0, 0.0, 0.0], &[]);
        assert!(dock.iter().any(|c| matches!(
            c,
            StoryKismetCommand::UnlockDoor { tag } if tag == "claptrap_ferry_helm"
        )));

        let depart = runner.step(0.1, [4000.0, 0.0, 0.0], &[StoryKismetSignal::InteractableActivated {
            tag: "claptrap_ferry_helm".to_string(),
        }]);
        assert!(depart.iter().any(|c| matches!(
            c,
            StoryKismetCommand::MoveStoryActor { actor_tag, pos, .. }
            if actor_tag == "claptrap_ferry" && *pos == [4000.0, 0.0, 0.0]
        )));

        let arrive_ice = runner.step(3.5, [4000.0, 0.0, 0.0], &[]);
        assert!(arrive_ice.iter().any(|c| matches!(
            c,
            StoryKismetCommand::MoveStoryActor { actor_tag, pos, .. }
            if actor_tag == "claptrap_ferry" && *pos == [5000.0, 0.0, 0.0]
        )));
        assert!(arrive_ice.iter().any(|c| matches!(
            c,
            StoryKismetCommand::SetDoorOpen { tag, open: true } if tag == "three_horns_transition_gate"
        )));
        assert!(arrive_ice.iter().any(|c| matches!(
            c,
            StoryKismetCommand::AdvanceMission { mission_id, objective_id }
            if mission_id == "the_road_to_sanctuary" && objective_id == "travel_to_three_horns_divide"
        )));
        assert_eq!(runner.step_budget_exceeded_count(), 0);
    }

    #[test]
    #[ignore = "needs installed Borderlands 2 CookedPCConsole"]
    fn real_install_extracts_early_game_kismet_graphs() {
        let root = std::env::var_os("BL2_DIR")
            .or_else(|| std::env::var_os("OW_BL2_ROOT"))
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2"));
        let Ok(install) = crate::find_install(&root) else {
            eprintln!(
                "skipping real_install_extracts_early_game_kismet_graphs: no BL2 install at {}",
                root.display()
            );
            return;
        };

        for stem in ["Glacial_P", "SouthernShelf_P", "Sanctuary_P"] {
            // Exercise direct single-package extraction without panicking.
            let pkg_path = resolve_level_upk(&install.cooked, stem)
                .unwrap_or_else(|| panic!("expected installed map file for {stem}"));
            let pkg = Package::load(&pkg_path).expect("load map package");
            let single = extract_map_kismet_graph(&pkg);
            assert_eq!(single.map_stem, pkg.name);

            // Exercise persistent + streaming sublevel extraction.
            let graph = extract_map_kismet_graph_from_cooked(&install.cooked, stem)
                .unwrap_or_else(|| panic!("expected installed map package for {stem}"));
            let edges: usize = graph.nodes.iter().map(|n| n.outputs.len()).sum();
            println!(
                "{stem}: persistent_nodes={}, total_nodes={}, edges={}, triggers={}, matinee_tracks={}, truncated={}",
                single.nodes.len(),
                graph.nodes.len(),
                edges,
                graph.triggers.len(),
                graph.matinee_tracks.len(),
                graph.truncated,
            );
            assert!(
                !graph.nodes.is_empty(),
                "{stem} should extract real SeqEvent_* / SeqAct_* Kismet nodes"
            );
            // Stepping the extracted graph with synthetic coordinates must never panic or hang.
            let mut runner = StoryKismetRunner::new(graph);
            let _ = runner.step(0.016, [0.0, 0.0, 0.0], &[]);
            let _ = runner.step(1.0, [100.0, 0.0, 0.0], &[]);
        }
    }

    #[test]
    fn wd9_map_transition_rebuild_flushes_stale_latches_and_rebinds_anchors() {
        // 1. Start on Glacial_P with custom runtime anchors and advance triggers + latches.
        let glacial_anchors = GlacialKismetAnchors {
            claptrap_start: [50.0, 0.0, 0.0],
            claptrap_place_entry: [500.0, 100.0, 0.0],
            windshear_exit_gate: [900.0, 100.0, 0.0],
            knuckle_dragger_arena: [1500.0, 200.0, 0.0],
        };
        let mut runner = StoryKismetRunner::for_glacial_with_anchors(&glacial_anchors);
        assert_eq!(runner.map_stem(), "Glacial_P");
        assert!(!runner.has_level_loaded_fired());

        let g_boot = runner.step(0.0, [0.0, 0.0, 0.0], &[]);
        assert!(runner.has_level_loaded_fired());
        assert!(g_boot.iter().any(|c| matches!(
            c,
            StoryKismetCommand::ShowWorldDiscovery { area_name, .. } if area_name == "Windshear Waste"
        )));

        // Enter custom Claptrap Place anchor -> fires trigger once.
        let g_trig = runner.step(0.1, [500.0, 100.0, 0.0], &[]);
        assert!(g_trig.iter().any(|c| matches!(
            c,
            StoryKismetCommand::UnlockDoor { tag } if tag == "claptrap_pistol_cabinet"
        )));
        assert_eq!(runner.fired_trigger_count(), 1);
        assert!(runner.total_steps_executed() > 0);

        // 2. Rebuild cleanly for SouthernShelf_P with custom anchors.
        let shelf_anchors = SouthernShelfKismetAnchors {
            liars_berg_gate: [2000.0, -50.0, 0.0],
            hammerlock_talk_zone: [2150.0, -50.0, 0.0],
            boom_bewm_courtyard: [3500.0, 0.0, 0.0],
            flynt_ship_lift: [4500.0, 0.0, 0.0],
            flynt_ship_deck: [4700.0, 0.0, 600.0],
            claptrap_ferry_dock: [5500.0, 0.0, 0.0],
            claptrap_ferry_exit: [6500.0, 0.0, 0.0],
        };
        runner.rebuild_for_map(
            "SouthernShelf_P",
            Some(&MapKismetAnchors::SouthernShelf(shelf_anchors)),
        );
        assert_eq!(runner.map_stem(), "SouthernShelf_P");
        assert!(!runner.has_level_loaded_fired());
        assert_eq!(runner.fired_trigger_count(), 0);
        assert_eq!(runner.total_steps_executed(), 0);
        assert!(runner.active_flags().is_empty());

        // Standing at the old Glacial anchor must NOT fire anything except SouthernShelf LevelLoaded.
        let s_boot = runner.step(0.0, [500.0, 100.0, 0.0], &[]);
        assert!(s_boot.iter().any(|c| matches!(
            c,
            StoryKismetCommand::ShowWorldDiscovery { area_name, .. } if area_name == "Liar's Berg"
        )));
        assert!(!s_boot.iter().any(|c| matches!(
            c,
            StoryKismetCommand::UnlockDoor { tag } if tag == "claptrap_pistol_cabinet"
        )));

        // New SouthernShelf anchor fires cleanly!
        let s_raiders = runner.step(0.1, [2000.0, -50.0, 0.0], &[]);
        assert!(s_raiders.iter().any(|c| matches!(
            c,
            StoryKismetCommand::SpawnEncounterWave { wave_tag, origin, .. }
            if wave_tag == "liars_berg_raiders" && *origin == [2000.0, -50.0, 0.0]
        )));

        // 3. Rebuild cleanly for Ice_P (Three Horns - Divide) with custom anchors.
        let ice_anchors = ThreeHornsKismetAnchors {
            catch_a_ride_station: [800.0, 40.0, 0.0],
            reiss_ambush_site: [1600.0, -200.0, 0.0],
            sanctuary_main_gate: [2600.0, 120.0, 0.0],
        };
        runner.rebuild_for_map(
            "Ice_P",
            Some(&MapKismetAnchors::ThreeHornsDivide(ice_anchors)),
        );
        assert_eq!(runner.map_stem(), "Ice_P");
        assert!(!runner.has_level_loaded_fired());
        let i_boot = runner.step(0.0, [800.0, 40.0, 0.0], &[]);
        assert!(i_boot.iter().any(|c| matches!(
            c,
            StoryKismetCommand::ShowWorldDiscovery { area_name, .. } if area_name == "Three Horns - Divide"
        )));
        assert!(
            !i_boot.iter().any(|c| matches!(
                c,
                StoryKismetCommand::UnlockDoor { tag } if tag == "catch_a_ride_console"
            )),
            "Catch-A-Ride console must stay locked until Power Core is socketed: {i_boot:?}"
        );
        assert!(i_boot.iter().any(|c| matches!(
            c,
            StoryKismetCommand::AdvanceMission { objective_id, .. }
            if objective_id == "locate_reiss_power_core"
        )));
        let i_car_unlock = runner.step(
            0.1,
            [800.0, 40.0, 0.0],
            &[StoryKismetSignal::RemoteEvent(
                "ep3_catch_a_ride_power_core_socketed".to_string(),
            )],
        );
        assert!(i_car_unlock.iter().any(|c| matches!(
            c,
            StoryKismetCommand::UnlockDoor { tag } if tag == "catch_a_ride_console"
        )));

        // 4. Rebuild cleanly for Sanctuary_P and then back to Glacial_P -> stale latches are flushed
        //    and one-shot triggers + LevelLoaded re-arm cleanly on return!
        runner.rebuild_for_map("Sanctuary_P", None);
        assert_eq!(runner.map_stem(), "Sanctuary_P");
        let sanc_boot = runner.step(0.0, [0.0, 0.0, 0.0], &[]);
        assert!(sanc_boot.iter().any(|c| matches!(
            c,
            StoryKismetCommand::ShowWorldDiscovery { area_name, .. } if area_name == "Sanctuary"
        )));

        runner.rebuild_for_map(
            "Glacial_P",
            Some(&MapKismetAnchors::Glacial(glacial_anchors)),
        );
        assert_eq!(runner.map_stem(), "Glacial_P");
        assert!(!runner.has_level_loaded_fired());
        assert_eq!(runner.fired_trigger_count(), 0);
        let g_reenter = runner.step(0.0, [500.0, 100.0, 0.0], &[]);
        assert!(g_reenter.iter().any(|c| matches!(
            c,
            StoryKismetCommand::ShowWorldDiscovery { area_name, .. } if area_name == "Windshear Waste"
        )));
        assert!(g_reenter.iter().any(|c| matches!(
            c,
            StoryKismetCommand::UnlockDoor { tag } if tag == "claptrap_pistol_cabinet"
        )));

        // Direct `reset_runtime_state()` re-arms the same graph cleanly without reloading.
        runner.reset_runtime_state();
        assert!(!runner.has_level_loaded_fired());
        assert_eq!(runner.fired_trigger_count(), 0);
        let g_reset = runner.step(0.0, [0.0, 0.0, 0.0], &[]);
        assert!(g_reset.iter().any(|c| matches!(
            c,
            StoryKismetCommand::ShowWorldDiscovery { area_name, .. } if area_name == "Windshear Waste"
        )));
    }

    #[test]
    fn wd9_extended_story_commands_toggle_matinee_oneshot_and_cooked_extraction() {
        let mut b = PackageBuilder::new_empty();
        let engine = b.add_import("Core", "Package", 0, "Engine");
        let willow = b.add_import("Core", "Package", 0, "WillowGame");
        let cls_loaded = b.add_import("Core", "Class", engine, "SeqEvent_LevelLoaded");
        let cls_unlock = b.add_import("Core", "Class", willow, "WillowSeqAct_UnlockDoor");
        let cls_open = b.add_import("Core", "Class", willow, "WillowSeqAct_OpenDoor");
        let cls_close = b.add_import("Core", "Class", willow, "WillowSeqAct_CloseDoor");
        let cls_interp = b.add_import("Core", "Class", engine, "SeqAct_Interp");
        let cls_dialog = b.add_import("Core", "Class", willow, "WillowSeqAct_PlayDialog");
        let cls_adv_obj = b.add_import("Core", "Class", willow, "WillowSeqAct_AdvanceObjective");
        let cls_spawn = b.add_import("Core", "Class", willow, "WillowSeqAct_SpawnWave");
        let cls_set_bool = b.add_import("Core", "Class", engine, "SeqAct_SetBool");
        let cls_portal = b.add_import("Core", "Class", willow, "WillowSeqAct_EnablePortal");
        let cls_toggle = b.add_import("Core", "Class", engine, "SeqAct_Toggle");
        let cls_toggle_hidden = b.add_import("Core", "Class", engine, "SeqAct_ToggleHidden");
        let cls_teleport = b.add_import("Core", "Class", engine, "SeqAct_Teleport");
        let cls_var_bool = b.add_import("Core", "Class", engine, "SeqVar_Bool");
        let cls_var_int = b.add_import("Core", "Class", engine, "SeqVar_Int");
        let cls_var_vec = b.add_import("Core", "Class", engine, "SeqVar_Vector");

        let mk_link = |b: &mut PackageBuilder, target_ref: i32, input_idx: i32| -> Vec<u8> {
            let mut target = Vec::new();
            target.extend(b.object_tag("LinkedOp", target_ref));
            target.extend(b.int_tag("InputLinkIdx", input_idx));
            target.extend(b.none());
            let mut out_link = Vec::new();
            out_link.extend(b.array_tag("Links", 1, &target));
            out_link.extend(b.none());
            b.array_tag("OutputLinks", 1, &out_link)
        };

        // SeqVar_Bool(bValue=true), SeqVar_Int(IntValue=4), SeqVar_Vector([250, -50, 12]).
        let mut vb_payload = ints(&[0]);
        vb_payload.extend(b.bool_tag("bValue", true));
        vb_payload.extend(b.none());
        let vb_ref = b.add_export_with(Export::new(cls_var_bool, "SeqVar_Bool_0", vb_payload));

        let mut vi_payload = ints(&[0]);
        vi_payload.extend(b.int_tag("IntValue", 4));
        vi_payload.extend(b.none());
        let vi_ref = b.add_export_with(Export::new(cls_var_int, "SeqVar_Int_0", vi_payload));

        let mut vv_payload = ints(&[0]);
        let vv_bytes: Vec<u8> = [250.0f32, -50.0, 12.0].iter().flat_map(|v| v.to_le_bytes()).collect();
        vv_payload.extend(b.struct_tag("VectValue", "Vector", &vv_bytes));
        vv_payload.extend(b.none());
        let vv_ref = b.add_export_with(Export::new(cls_var_vec, "SeqVar_Vector_0", vv_payload));

        // Build chain backwards so each node links cleanly to the next!
        let mut tp_payload = ints(&[0]);
        tp_payload.extend(b.none());
        let tp_ref = b.add_export_with(Export::new(cls_teleport, "SeqAct_Teleport_0", tp_payload));

        let mut th_payload = ints(&[0]);
        th_payload.extend(b.bool_tag("bHide", true));
        th_payload.extend(mk_link(&mut b, tp_ref, 0));
        th_payload.extend(b.none());
        let th_ref = b.add_export_with(Export::new(cls_toggle_hidden, "SeqAct_ToggleHidden_0", th_payload));

        let mut tog_payload = ints(&[0]);
        tog_payload.extend(b.str_tag("TargetTag", "synth_portal_gate"));
        tog_payload.extend(mk_link(&mut b, th_ref, 0));
        tog_payload.extend(b.none());
        let tog_ref = b.add_export_with(Export::new(cls_toggle, "SeqAct_Toggle_0", tog_payload));

        let mut portal_payload = ints(&[0]);
        portal_payload.extend(b.str_tag("PortalTag", "barge_to_shelf"));
        portal_payload.extend(b.bool_tag("bEnabled", true));
        portal_payload.extend(mk_link(&mut b, tog_ref, TOGGLE_INPUT_ON as i32));
        portal_payload.extend(b.none());
        let portal_ref = b.add_export_with(Export::new(cls_portal, "WillowSeqAct_EnablePortal_0", portal_payload));

        let mut vlink_bool = Vec::new();
        vlink_bool.extend(b.str_tag("LinkDesc", "Value"));
        vlink_bool.extend(b.array_tag("LinkedVariables", 1, &vb_ref.to_le_bytes()));
        vlink_bool.extend(b.none());
        let mut flag_payload = ints(&[0]);
        flag_payload.extend(b.str_tag("FlagName", "synth_power_online"));
        flag_payload.extend(b.array_tag("VariableLinks", 1, &vlink_bool));
        flag_payload.extend(mk_link(&mut b, portal_ref, 0));
        flag_payload.extend(b.none());
        let flag_ref = b.add_export_with(Export::new(cls_set_bool, "SeqAct_SetBool_0", flag_payload));

        let mut vlink_spawn_cnt = Vec::new();
        vlink_spawn_cnt.extend(b.str_tag("LinkDesc", "Count"));
        vlink_spawn_cnt.extend(b.array_tag("LinkedVariables", 1, &vi_ref.to_le_bytes()));
        vlink_spawn_cnt.extend(b.none());
        let mut vlink_spawn_loc = Vec::new();
        vlink_spawn_loc.extend(b.str_tag("LinkDesc", "Origin"));
        vlink_spawn_loc.extend(b.array_tag("LinkedVariables", 1, &vv_ref.to_le_bytes()));
        vlink_spawn_loc.extend(b.none());
        let mut spawn_vlinks = vlink_spawn_cnt;
        spawn_vlinks.extend(vlink_spawn_loc);
        let mut spawn_payload = ints(&[0]);
        spawn_payload.extend(b.str_tag("WaveTag", "synth_wave_alpha"));
        spawn_payload.extend(b.str_tag("EnemyKind", "SynthRaider"));
        spawn_payload.extend(b.array_tag("VariableLinks", 2, &spawn_vlinks));
        spawn_payload.extend(mk_link(&mut b, flag_ref, 0));
        spawn_payload.extend(b.none());
        let spawn_ref = b.add_export_with(Export::new(cls_spawn, "WillowSeqAct_SpawnWave_0", spawn_payload));

        let mut obj_payload = ints(&[0]);
        obj_payload.extend(b.str_tag("MissionName", "synth_mission"));
        obj_payload.extend(b.str_tag("ObjectiveName", "synth_obj_1"));
        obj_payload.extend(mk_link(&mut b, spawn_ref, 0));
        obj_payload.extend(b.none());
        let obj_ref = b.add_export_with(Export::new(cls_adv_obj, "WillowSeqAct_AdvanceObjective_0", obj_payload));

        let mut dlg_payload = ints(&[0]);
        dlg_payload.extend(b.str_tag("Speaker", "SynthGuide"));
        dlg_payload.extend(b.name_tag("EventName", "synth_line_key"));
        dlg_payload.extend(b.str_tag("Subtitle", "[Synth] Story beat fired."));
        dlg_payload.extend(b.str_tag("PortraitHint", "guide"));
        dlg_payload.extend(b.bool_tag("bIsEcho", false));
        dlg_payload.extend(mk_link(&mut b, obj_ref, 0));
        dlg_payload.extend(b.none());
        let dlg_ref = b.add_export_with(Export::new(cls_dialog, "WillowSeqAct_PlayDialog_0", dlg_payload));

        // Cooked Matinee without PosTrack keyframes -> emits PlayMatinee cleanly!
        let mut mat_payload = ints(&[0]);
        mat_payload.extend(mk_link(&mut b, dlg_ref, 0));
        mat_payload.extend(b.none());
        let mat_ref = b.add_export_with(Export::new(cls_interp, "SeqAct_Interp_DoorCutscene", mat_payload));

        let mut close_payload = ints(&[0]);
        close_payload.extend(b.str_tag("DoorTag", "airlock_back"));
        close_payload.extend(mk_link(&mut b, mat_ref, 0));
        close_payload.extend(b.none());
        let close_ref = b.add_export_with(Export::new(cls_close, "WillowSeqAct_CloseDoor_0", close_payload));

        let mut open_payload = ints(&[0]);
        open_payload.extend(b.str_tag("DoorTag", "airlock_front"));
        open_payload.extend(mk_link(&mut b, close_ref, 0));
        open_payload.extend(b.none());
        let open_ref = b.add_export_with(Export::new(cls_open, "WillowSeqAct_OpenDoor_0", open_payload));

        let mut unlock_payload = ints(&[0]);
        unlock_payload.extend(b.str_tag("DoorTag", "airlock_front"));
        unlock_payload.extend(mk_link(&mut b, open_ref, 0));
        unlock_payload.extend(b.none());
        let unlock_ref = b.add_export_with(Export::new(cls_unlock, "WillowSeqAct_UnlockDoor_0", unlock_payload));

        let mut loaded_payload = ints(&[0]);
        loaded_payload.extend(mk_link(&mut b, unlock_ref, 0));
        loaded_payload.extend(b.none());
        b.add_export_with(Export::new(cls_loaded, "SeqEvent_LevelLoaded_0", loaded_payload));

        let pkg = Package::from_decoded(PathBuf::new(), "SynthExtended_P".to_string(), b.build())
            .expect("decode synthetic extended kismet package");
        let graph = extract_map_kismet_graph(&pkg);
        let mut runner = StoryKismetRunner::new(graph);
        let cmds = runner.step(0.0, [0.0, 0.0, 0.0], &[]);

        assert_eq!(cmds.len(), 12, "all 12 cooked Kismet commands must emit deterministically: {cmds:?}");
        assert_eq!(cmds[0], StoryKismetCommand::UnlockDoor { tag: "airlock_front".to_string() });
        assert_eq!(cmds[1], StoryKismetCommand::OpenDoor { tag: "airlock_front".to_string() });
        assert_eq!(cmds[1].door_open_state(), Some(("airlock_front", true)));
        assert_eq!(cmds[2], StoryKismetCommand::CloseDoor { tag: "airlock_back".to_string() });
        assert_eq!(cmds[2].door_open_state(), Some(("airlock_back", false)));
        assert!(matches!(
            &cmds[3],
            StoryKismetCommand::PlayMatinee { track_id, reverse: false, .. }
            if track_id == "SeqAct_Interp_DoorCutscene"
        ));
        assert_eq!(
            cmds[4],
            StoryKismetCommand::PlayDialog {
                speaker: "SynthGuide".to_string(),
                line_key: "synth_line_key".to_string(),
                subtitle: "[Synth] Story beat fired.".to_string(),
                portrait_hint: "guide".to_string(),
                is_echo: false,
            }
        );
        assert_eq!(
            cmds[5],
            StoryKismetCommand::AdvanceObjective {
                mission_id: "synth_mission".to_string(),
                objective_id: "synth_obj_1".to_string(),
            }
        );
        assert_eq!(cmds[5].objective_advance(), Some(("synth_mission", "synth_obj_1")));
        assert_eq!(
            cmds[6],
            StoryKismetCommand::SpawnEncounterWave {
                wave_tag: "synth_wave_alpha".to_string(),
                enemy_kind: "SynthRaider".to_string(),
                count: 4,
                origin: [250.0, -50.0, 12.0],
            }
        );
        assert_eq!(
            cmds[7],
            StoryKismetCommand::SetFlag {
                flag: "synth_power_online".to_string(),
                value: true,
            }
        );
        assert_eq!(
            cmds[8],
            StoryKismetCommand::EnablePortal {
                portal_tag: "barge_to_shelf".to_string(),
                enabled: true,
            }
        );
        // `SeqAct_Toggle` targeting `"synth_portal_gate"` (door heuristic) with TOGGLE_INPUT_ON emits OpenDoor.
        assert_eq!(cmds[9], StoryKismetCommand::OpenDoor { tag: "synth_portal_gate".to_string() });
        assert!(matches!(
            &cmds[10],
            StoryKismetCommand::SetActorHidden { hidden: true, .. }
        ));
        assert!(matches!(
            &cmds[11],
            StoryKismetCommand::TeleportActor { .. }
        ));
        assert_eq!(runner.flag_value("synth_power_online"), Some(true));
        assert_eq!(runner.is_portal_enabled("barge_to_shelf"), Some(true));
        assert_eq!(runner.step_budget_exceeded_count(), 0);
    }

    #[test]
    fn wd9_circular_remote_event_fanout_and_oneshot_guards_stay_bounded() {
        // Cyclic graph combining:
        //  - 1: LevelLoaded -> 2 (OneShotCommand UnlockDoor) -> 3 (ActivateRemoteEvent "loop_ev")
        //  - 4: RemoteEvent("loop_ev", once_only=false) -> fan-out to [3, 2, 5]
        //  - 5: Delay(0.0) -> 3 (zero-delay cycle!)
        //  - 6: RemoteEvent("single_ev", once_only=true) -> 7 (SetFlag)
        let graph = MapKismetGraph {
            map_stem: "CycleGuard_P".to_string(),
            nodes: vec![
                KismetNode::new(1, "Start", "Engine.SeqEvent_LevelLoaded", KismetNodeKind::LevelLoaded)
                    .with_outputs(vec![KismetOutputEdge::to(2)]),
                KismetNode::new(
                    2,
                    "OneShotUnlock",
                    "WillowGame.WillowSeqAct_UnlockDoor",
                    KismetNodeKind::OneShotCommand(StoryKismetCommand::UnlockDoor {
                        tag: "guarded_gate".to_string(),
                    }),
                )
                .with_outputs(vec![KismetOutputEdge::to(3)]),
                KismetNode::new(
                    3,
                    "FireLoop",
                    "Engine.SeqAct_ActivateRemoteEvent",
                    KismetNodeKind::ActivateRemoteEvent {
                        event_name: "loop_ev".to_string(),
                    },
                ),
                KismetNode::new(
                    4,
                    "CatchLoop",
                    "Engine.SeqEvent_RemoteEvent",
                    KismetNodeKind::RemoteEvent {
                        event_name: "loop_ev".to_string(),
                        once_only: false,
                    },
                )
                .with_outputs(vec![
                    KismetOutputEdge::to(3),
                    KismetOutputEdge::to(2),
                    KismetOutputEdge::to(5),
                ]),
                KismetNode::new(
                    5,
                    "ZeroDelay",
                    "Engine.SeqAct_Delay",
                    KismetNodeKind::Delay { duration_sec: 0.0 },
                )
                .with_outputs(vec![KismetOutputEdge::to(3)]),
                KismetNode::new(
                    6,
                    "SingleEv",
                    "Engine.SeqEvent_RemoteEvent",
                    KismetNodeKind::RemoteEvent {
                        event_name: "single_ev".to_string(),
                        once_only: true,
                    },
                )
                .with_outputs(vec![KismetOutputEdge::to(7)]),
                KismetNode::new(
                    7,
                    "SetSingleFlag",
                    "Engine.SeqAct_SetBool",
                    KismetNodeKind::EmitCommand(StoryKismetCommand::SetFlag {
                        flag: "single_fired".to_string(),
                        value: true,
                    }),
                ),
            ],
            triggers: Vec::new(),
            matinee_tracks: Vec::new(),
            is_stand_in: true,
            truncated: false,
        };

        let mut runner = StoryKismetRunner::new(graph);
        runner.set_max_steps_per_tick(64);
        let cmds = runner.step(0.016, [0.0, 0.0, 0.0], &[]);
        // Cycle must halt deterministically at 64 steps, and OneShotCommand must fire ONLY ONCE!
        assert_eq!(runner.total_steps_executed(), 64);
        assert_eq!(runner.step_budget_exceeded_count(), 1);
        let unlock_count = cmds
            .iter()
            .filter(|c| matches!(c, StoryKismetCommand::UnlockDoor { tag } if tag == "guarded_gate"))
            .count();
        assert_eq!(unlock_count, 1, "OneShotCommand must fire at most once even inside a cycle");

        // Direct PulseNode on `RemoteEvent(once_only=true)` is idempotent across repeated pulses.
        let pulse1 = runner.step(
            0.016,
            [0.0, 0.0, 0.0],
            &[StoryKismetSignal::PulseNode {
                node_id: 6,
                input_idx: 0,
            }],
        );
        assert_eq!(
            pulse1,
            vec![StoryKismetCommand::SetFlag {
                flag: "single_fired".to_string(),
                value: true,
            }]
        );
        let pulse2 = runner.step(
            0.016,
            [0.0, 0.0, 0.0],
            &[StoryKismetSignal::PulseNode {
                node_id: 6,
                input_idx: 0,
            }],
        );
        assert!(pulse2.is_empty(), "once_only RemoteEvent must not re-fire on repeated PulseNode");

        // `reset_runtime_state()` re-arms both `OneShotCommand` and `once_only` RemoteEvent cleanly.
        runner.reset_runtime_state();
        let after_reset = runner.step(
            0.016,
            [0.0, 0.0, 0.0],
            &[StoryKismetSignal::PulseNode {
                node_id: 6,
                input_idx: 0,
            }],
        );
        assert!(after_reset.iter().any(|c| matches!(
            c,
            StoryKismetCommand::UnlockDoor { tag } if tag == "guarded_gate"
        )));
    }

    #[test]
    fn w6_13_cooked_extractor_decodes_object_list_targets_used_event_and_transitive_sublevels() {
        // Synthetic 3-tier streaming chain (`Root_P` -> `SubA` -> `SubB`) exercising:
        //  1. `SeqVar_ObjectList.ObjList` multi-target decoding into `variable_links`.
        //  2. `SeqAct_Toggle` targeting an actor via `Targets` array (without `VariableLinks`).
        //  3. `SeqEvent_Used` classified as `RemoteEvent("used:<Originator>")`.
        //  4. Transitive BFS `LevelStreamingKismet` loading from `Root_P` -> `SubA` -> `SubB`.
        let tmp_dir = std::env::temp_dir().join(format!(
            "ow_host_w6_13_kismet_bfs_{:?}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&tmp_dir);
        std::fs::create_dir_all(&tmp_dir).expect("create temp dir");

        // Root_P -> LevelStreamingKismet -> SubA
        {
            let mut b = PackageBuilder::new_empty();
            let eng = b.add_import("Core", "Package", 0, "Engine");
            let cls_ls = b.add_import("Core", "Class", eng, "LevelStreamingKismet");
            let cls_loaded = b.add_import("Core", "Class", eng, "SeqEvent_LevelLoaded");

            let mut ls = ints(&[0]);
            ls.extend(b.name_tag("PackageName", "SubA"));
            ls.extend(b.none());
            b.add_export_with(Export::new(cls_ls, "LevelStreamingKismet_0", ls));

            let mut ld = ints(&[0]);
            ld.extend(b.none());
            b.add_export_with(Export::new(cls_loaded, "SeqEvent_LevelLoaded_0", ld));

            std::fs::write(tmp_dir.join("Root_P.upk"), b.build()).expect("write Root_P");
        }

        // SubA -> LevelStreamingKismet -> SubB + SeqVar_ObjectList + SeqEvent_Used + SeqAct_Toggle(Targets)
        {
            let mut b = PackageBuilder::new_empty();
            let eng = b.add_import("Core", "Package", 0, "Engine");
            let cls_ls = b.add_import("Core", "Class", eng, "LevelStreamingKismet");
            let cls_ia = b.add_import("Core", "Class", eng, "InterpActor");
            let cls_svol = b.add_import("Core", "Class", eng, "SeqVar_ObjectList");
            let cls_toggle = b.add_import("Core", "Class", eng, "SeqAct_Toggle");
            let cls_used = b.add_import("Core", "Class", eng, "SeqEvent_Used");

            let mut ls = ints(&[0]);
            ls.extend(b.name_tag("PackageName", "SubB"));
            ls.extend(b.none());
            b.add_export_with(Export::new(cls_ls, "LevelStreamingKismet_0", ls));

            let mut ia_body = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
            ia_body.extend(b.none());
            let gate_a = b.add_export_with(Export::new(cls_ia, "SynthGate_A", ia_body.clone()));
            let gate_b = b.add_export_with(Export::new(cls_ia, "SynthGate_B", ia_body));

            let mut list_bytes = Vec::new();
            list_bytes.extend(gate_a.to_le_bytes());
            list_bytes.extend(gate_b.to_le_bytes());
            let mut svol = ints(&[0]);
            svol.extend(b.array_tag("ObjList", 2, &list_bytes));
            svol.extend(b.none());
            let svol_ref = b.add_export_with(Export::new(cls_svol, "SeqVar_ObjectList_0", svol));

            let mut vlink = Vec::new();
            vlink.extend(b.str_tag("LinkDesc", "Gates"));
            vlink.extend(b.array_tag("LinkedVariables", 1, &svol_ref.to_le_bytes()));
            vlink.extend(b.none());

            let mut tog = ints(&[0]);
            tog.extend(b.array_tag("Targets", 1, &gate_a.to_le_bytes()));
            tog.extend(b.array_tag("VariableLinks", 1, &vlink));
            tog.extend(b.none());
            let tog_ref = b.add_export_with(Export::new(cls_toggle, "SeqAct_Toggle_Gate", tog));

            let mut out_target = Vec::new();
            out_target.extend(b.object_tag("LinkedOp", tog_ref));
            out_target.extend(b.int_tag("InputLinkIdx", TOGGLE_INPUT_ON as i32));
            out_target.extend(b.none());
            let mut out_link = Vec::new();
            out_link.extend(b.array_tag("Links", 1, &out_target));
            out_link.extend(b.none());

            let mut used = ints(&[0]);
            used.extend(b.object_tag("Originator", gate_a));
            used.extend(b.int_tag("MaxTriggerCount", 1));
            used.extend(b.array_tag("OutputLinks", 1, &out_link));
            used.extend(b.none());
            b.add_export_with(Export::new(cls_used, "SeqEvent_Used_0", used));

            std::fs::write(tmp_dir.join("SubA.upk"), b.build()).expect("write SubA");
        }

        // SubB (2 hops away from Root_P!) -> SeqEvent_RemoteEvent("TransitiveLeaf")
        {
            let mut b = PackageBuilder::new_empty();
            let eng = b.add_import("Core", "Package", 0, "Engine");
            let cls_re = b.add_import("Core", "Class", eng, "SeqEvent_RemoteEvent");
            let mut re = ints(&[0]);
            re.extend(b.name_tag("EventName", "TransitiveLeaf"));
            re.extend(b.none());
            b.add_export_with(Export::new(cls_re, "SeqEvent_RemoteEvent_Leaf", re));

            std::fs::write(tmp_dir.join("SubB.upk"), b.build()).expect("write SubB");
        }

        let graph = extract_map_kismet_graph_from_cooked(&tmp_dir, "Root_P")
            .expect("extract transitive graph");
        let _ = std::fs::remove_dir_all(&tmp_dir);

        // 1. Transitive 2-hop sublevel `SubB` node must be extracted via BFS.
        assert!(
            graph.nodes.iter().any(|n| matches!(
                &n.kind,
                KismetNodeKind::RemoteEvent { event_name, .. } if event_name == "TransitiveLeaf"
            )),
            "BFS must load 2-hop streaming sublevel SubB"
        );

        // 2. `SeqVar_ObjectList` decoded BOTH `SynthGate_A` and `SynthGate_B` onto Toggle node.
        let toggle_node = graph
            .nodes
            .iter()
            .find(|n| n.name == "SeqAct_Toggle_Gate")
            .expect("toggle node extracted");
        assert!(toggle_node.variable_links.iter().any(|l| l.contains("SynthGate_A")));
        assert!(toggle_node.variable_links.iter().any(|l| l.contains("SynthGate_B")));
        assert!(matches!(
            &toggle_node.kind,
            KismetNodeKind::ToggleAction {
                target_kind: KismetToggleTargetKind::Door,
                ..
            }
        ));

        // 3. `SeqEvent_Used` classified as executable `RemoteEvent("used:SynthGate_A")` and fires toggle!
        let origin = [0.0f32; 3];
        let mut runner = StoryKismetRunner::new(graph);
        let _ = runner.step(0.0, origin, &[]);
        let cmds = runner.step(0.016, origin, &[StoryKismetSignal::RemoteEvent("used:SynthGate_A".to_string())]);
        assert!(
            cmds.iter().any(|c| matches!(
                c,
                StoryKismetCommand::OpenDoor { tag } if tag.contains("SynthGate_A")
            )),
            "SeqEvent_Used must fire linked SeqAct_Toggle door command, got {cmds:?}"
        );
    }

    #[test]
    fn w6_13_four_map_scripted_door_triggers_map_cleanly_without_premature_unlocks() {
        let origin = [0.0f32; 3];
        // 1. Glacial_P: `Ep1_OpenIgloo`, `Ep1_AddedSecurity`, and `interact:pistol_cabinet` must
        //    NOT unlock any doors prematurely; real triggers (`glacial_front_door_open`,
        //    `glacial_gate_open`, `Ep2_OpenBackDoor_Load`, `Ep2_Defend3_Load`,
        //    `Ep2_OpenBarge1_Load`) unlock & open their exact doors!
        let mut glacial = StoryKismetRunner::for_early_game_map("Glacial_P");
        let _ = glacial.step(0.0, origin, &[]);
        let early_sigs = [
            StoryKismetSignal::RemoteEvent("Ep1_OpenIgloo".to_string()),
            StoryKismetSignal::RemoteEvent("Ep1_AddedSecurity".to_string()),
            StoryKismetSignal::InteractableActivated {
                tag: "pistol_cabinet".to_string(),
            },
        ];
        let early = glacial.step(0.1, origin, &early_sigs);
        assert!(
            !early
                .iter()
                .any(|c| matches!(c, StoryKismetCommand::UnlockDoor { .. } | StoryKismetCommand::SetDoorOpen { .. })),
            "early Ep1 signals must NEVER prematurely unlock/open doors: {early:?}"
        );

        let crevasse = glacial.step(0.1, origin, &[StoryKismetSignal::RemoteEvent("Ep2_Defend3_Load".to_string())]);
        assert!(crevasse.iter().any(|c| matches!(
            c,
            StoryKismetCommand::SetDoorOpen { tag, open: true } if tag == "glacial_crevasse_container"
        )));

        let sw = glacial.step(0.1, origin, &[StoryKismetSignal::RemoteEvent("glacial_gate_open".to_string())]);
        assert!(sw.iter().any(|c| matches!(
            c,
            StoryKismetCommand::SetDoorOpen { tag, open: true } if tag == "glacial_gate"
        )));

        let barge = glacial.step(0.1, origin, &[StoryKismetSignal::RemoteEvent("Ep2_OpenBarge1_Load".to_string())]);
        assert!(barge.iter().any(|c| matches!(
            c,
            StoryKismetCommand::SetDoorOpen { tag, open: true } if tag == "windshear_exit_gate"
        )));

        // 2. SouthernShelf_P: fuse box, Boom Bewm cannon gate, Flynt elevator, back door.
        let mut shelf = StoryKismetRunner::for_early_game_map("SouthernShelf_P");
        let _ = shelf.step(0.0, origin, &[]);
        let shelf_sigs = [
            StoryKismetSignal::InteractableActivated {
                tag: "liars_berg_fuse_box".to_string(),
            },
            StoryKismetSignal::RemoteEvent("Ep2c_CannonFired".to_string()),
            StoryKismetSignal::RemoteEvent("flynt_elevator_activated".to_string()),
            StoryKismetSignal::RemoteEvent("Ep2c_OpenBackFlyntDoor".to_string()),
        ];
        let shelf_cmds = shelf.step(0.1, origin, &shelf_sigs);
        for expected_tag in [
            "liars_berg_barrier",
            "boom_bewm_gate",
            "flynt_ship_elevator",
            "flynt_deck_exit_gate",
        ] {
            assert!(
                shelf_cmds.iter().any(|c| matches!(
                    c,
                    StoryKismetCommand::SetDoorOpen { tag, open: true } if tag == expected_tag
                )),
                "SouthernShelf_P must open {expected_tag}, got {shelf_cmds:?}"
            );
        }

        // 3. Ice_P: `Ep3_OpenSanctuaryGate` & `sanctuary_outer_gate_open`.
        let mut ice = StoryKismetRunner::for_early_game_map("Ice_P");
        let _ = ice.step(0.0, origin, &[]);
        let ice_cmds = ice.step(0.1, origin, &[StoryKismetSignal::RemoteEvent("Ep3_OpenSanctuaryGate".to_string())]);
        assert!(ice_cmds.iter().any(|c| matches!(
            c,
            StoryKismetCommand::SetDoorOpen { tag, open: true } if tag == "sanctuary_outer_gate"
        )));

        // 4. Sanctuary_P: main gate, Marcus firing range door, Scooter garage, Roland HQ, poetic door.
        let mut sanc = StoryKismetRunner::for_early_game_map("Sanctuary_P");
        let _ = sanc.step(0.0, origin, &[]);
        let sanc_sigs = [
            StoryKismetSignal::RemoteEvent("OpenSanctuaryGate".to_string()),
            StoryKismetSignal::RemoteEvent("RE_Ep14_OpenMarcusDoor".to_string()),
            StoryKismetSignal::RemoteEvent("SetGarageLastFrame".to_string()),
            StoryKismetSignal::RemoteEvent("SetDoortoLastFrame".to_string()),
            StoryKismetSignal::RemoteEvent("PoeticLicense_GavePoem".to_string()),
        ];
        let sanc_cmds = sanc.step(0.1, origin, &sanc_sigs);
        for expected_tag in [
            "sanctuary_main_gate",
            "sanctuary_firing_range_gate",
            "scooters_garage_door",
            "roland_hq_door",
            "scooters_poetic_door",
        ] {
            assert!(
                sanc_cmds.iter().any(|c| matches!(
                    c,
                    StoryKismetCommand::SetDoorOpen { tag, open: true } if tag == expected_tag
                )),
                "Sanctuary_P must open {expected_tag}, got {sanc_cmds:?}"
            );
        }
    }
}
