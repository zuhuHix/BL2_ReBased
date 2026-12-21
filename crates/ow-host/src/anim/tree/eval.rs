//! Owner: lane H7-ANIMTREE. The driver: named inputs and requests in, a tick that advances every node's state by
//! `dt`, and a pose out. Deterministic: nodes tick in export-index order, inputs are plain values, and nothing reads
//! a clock.
//!
//! **Which rules come from where** (decision 56 lists them with their evidence):
//! - From the tree data: each node's class, children, clip names, `Rate`, `bLooping`, `bPlaying`, `CurrentTime`
//!   (the node's starting time), speed `Constraints`, blend times, `Child2Weight`, `BaseSpeed`, branch bones.
//! - From the script: `WillowAnimNodeSequence.OnInit` starts its clip when `bAutoStart` is set.
//! - From the native record (`NATIVE_PHASELOCK_PRESENTATION.md` section 2.3, read, UNVERIFIED): the special-move
//!   blend times (negative to 0; `StopOnLastFrame` and `OnAnimEnd` drop the blend-out; both dropped when the clip is
//!   shorter than their sum, unless looping; only `Loop` loops).
//! - Fitted to the tree data (four directional nodes' stored weights): forward/side weights `1 - |a| / 90 deg` and
//!   `|a| / 90 deg` for a direction `a` in the front half. The back half mirrors it, UNVERIFIED.
//! - **Clip time.** A node's time is in the clip's own seconds (`SequenceLength` units) and advances by
//!   `dt * Rate * RateScale` (times the play-rate scale of `ScaleRate` nodes above it); the export folds `RateScale`
//!   into its frame rate, so it is divided back out to sample. A one-shot advances at `rate * RateScale` clip
//!   seconds per real second; its blend times are real seconds, scaled into clip seconds when it starts.
//! - **Stand-ins, UNVERIFIED** (no record, script or C++ settles them):
//!   - weights move linearly to their target over the blend time;
//!   - a blend is the weight-normalised sum of translations and the sign-aligned, normalised sum of rotations;
//!   - an additive delta is scaled from identity by its weight and applied on the base (rotation: after the base
//!     for a child bone, before it for the root, which is one order in the export's own convention; translation:
//!     added); a missing additive clip, and every bone an additive clip does not track, is the identity delta;
//!   - a slot's one-shot ramps in and out linearly; [`Driver::stop`] ends it at once, with no blend-out;
//!   - a slot's or special move's source is its first linked child;
//!   - a selection past a list's last child takes the last child;
//!   - a `ScaleRate` node reached by two paths takes the first path's scale (depth-first from the root);
//!   - a sequence whose clip no AnimSet has gives the bind pose;
//!   - every playing sequence ticks whatever its weight (its notifies are reported only while it has weight);
//!   - a later AnimSet's clip wins over an earlier one of the same name;
//!   - sync groups are not applied.

use std::fmt;

use ow_assets::animation::BoundClip;
use ow_core::num::{acos_f64, cos_f64, sin_f64, sqrt_f64};
use ow_core::{DetMap, DetSet, NotYet, OrderedMap};
use ow_package::package::Package;
use ow_package::props::{self, ArrayScope, ArrayTyper, ElementType, PropValue};

use super::data::{Kind, LookAtAxis, NodeId, Selector, SkelControlLookAtSpec, TreeDef};
use crate::anim::math::{Quat, affine, mul, nlerp, normalize};
use crate::anim::pose::{AnimError, Local, Skeleton, Wrap};
use crate::frame::Affine;

/// Deepest evaluation recursion (the graph check bounds the tree to the same depth).
pub const MAX_EVAL_DEPTH: usize = super::graph::MAX_DEPTH;
/// Most path steps [`Driver::effective_weights`] walks (a shared node is walked once per path).
pub const MAX_WEIGHT_VISITS: usize = 100_000;

/// One notify of a clip: when, what (the notify object's class), and optional resolved Wwise event
/// & bone name (`AnimNotify_AkEvent.AkEvent` / `BoneName`).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct Notify {
    /// Seconds in the clip's own time (`SequenceLength` units).
    pub time: f32,
    pub what: String,
    /// Optional resolved event name (e.g. `"Ak_Play_CT_ServoShort_HighPerc"` for
    /// `AnimNotify_AkEvent`).
    pub event_name: Option<String>,
    /// Optional bone name (`AnimNotify_AkEvent.BoneName`).
    pub bone_name: Option<String>,
}

impl Notify {
    pub fn new(time: f32, what: impl Into<String>) -> Self {
        Notify {
            time,
            what: what.into(),
            event_name: None,
            bone_name: None,
        }
    }

    pub fn with_event_name(mut self, event_name: impl Into<String>) -> Self {
        let s = event_name.into();
        let trimmed = s.trim();
        self.event_name =
            (!trimmed.is_empty() && !trimmed.eq_ignore_ascii_case("None")).then(|| trimmed.to_string());
        self
    }

    pub fn with_bone_name(mut self, bone_name: impl Into<String>) -> Self {
        let s = bone_name.into();
        let trimmed = s.trim();
        self.bone_name =
            (!trimmed.is_empty() && !trimmed.eq_ignore_ascii_case("None")).then(|| trimmed.to_string());
        self
    }
}

/// A clip as the tree plays it.
#[non_exhaustive]
#[derive(Debug, Clone)]
pub struct ClipInfo {
    pub clip: BoundClip,
    /// The sequence's `RateScale` (the export folds it into the frame rate; the tree's time is in the clip's own
    /// seconds, so it is divided back out to sample).
    pub rate_scale: f32,
    pub notifies: Vec<Notify>,
}

impl ClipInfo {
    pub fn new(clip: BoundClip, rate_scale: f32, notifies: Vec<Notify>) -> Self {
        ClipInfo {
            clip,
            rate_scale,
            notifies,
        }
    }

    /// The clip's length in its own seconds (`SequenceLength`).
    pub fn length(&self) -> f64 {
        // usize to f64 is exact for any frame count a file holds.
        self.clip.frame_count as f64 / f64::from(self.clip.frame_rate) * f64::from(self.rate_scale)
    }
}

/// The AnimSets a mesh plays from, in the order they were added.
#[derive(Debug, Clone, Default)]
pub struct ClipLibrary {
    sets: Vec<(String, OrderedMap<String, ClipInfo>)>,
}

impl ClipLibrary {
    pub fn new() -> Self {
        ClipLibrary::default()
    }

    pub fn add_set(&mut self, name: impl Into<String>, clips: Vec<ClipInfo>) {
        let map = clips
            .into_iter()
            .map(|c| (c.clip.name.clone(), c))
            .collect();
        self.sets.push((name.into(), map));
    }

    /// The clip called `name`, searched from the last set added (stand-in order, UNVERIFIED), with its set's name.
    pub fn find(&self, name: &str) -> Option<(&str, &ClipInfo)> {
        self.sets
            .iter()
            .rev()
            .find_map(|(set, clips)| clips.get(name).map(|c| (set.as_str(), c)))
    }
}

/// How a special move ends (`NATIVE_PHASELOCK_PRESENTATION.md` section 2.3: decoded enum order 0 to 3).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ending {
    StopOnLastFrame,
    OnAnimEnd,
    OnBlendOut,
    Loop,
}

/// A one-shot clip over a slot or special-move node.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct Play {
    pub clip: String,
    pub rate: f32,
    pub blend_in: f32,
    pub blend_out: f32,
    pub ending: Ending,
}

impl Play {
    /// A one-shot that blends out at its end (`OnBlendOut`).
    pub fn once(clip: impl Into<String>, blend_in: f32, blend_out: f32) -> Self {
        Play {
            clip: clip.into(),
            rate: 1.0,
            blend_in,
            blend_out,
            ending: Ending::OnBlendOut,
        }
    }

    pub fn with_ending(mut self, ending: Ending) -> Self {
        self.ending = ending;
        self
    }
}

/// The driver's inputs. Selections are child indices by input name ([`Selector::input_name`]); a missing one is 0.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct Inputs {
    /// Horizontal speed, uu per second.
    pub speed: f32,
    /// Move direction relative to the view, radians (0 forward, positive to the right).
    pub direction: f32,
    pub select: DetMap<String, usize>,
    pub flags: DetMap<String, bool>,
    /// The blend time of a blend list whose class has no `BlendTime` (the native callers pass one; not read).
    pub default_blend_time: f32,
    /// Optional model-space look-at target `[x, y, z]` (uu) applied to `TreeDef::look_at_controls`
    /// (`WillowSkelControl_LookAtActor` / `SkelControlLookAt`; **UNVERIFIED** in game).
    pub look_at_target_model_uu: Option<[f32; 3]>,
}

impl Default for Inputs {
    fn default() -> Self {
        Inputs {
            speed: 0.0,
            direction: 0.0,
            select: DetMap::new(),
            flags: DetMap::new(),
            default_blend_time: 0.2,
            look_at_target_model_uu: None,
        }
    }
}

/// What evaluation does at a [`Kind::NotYet`] node that has weight.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unsupported {
    /// Fail with the node's `NotYet`.
    Refuse,
    /// Pass its first linked child through, and count it (a labelled stand-in, for reports).
    PassFirstChild,
}

#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub enum EvalError {
    NotYet(NotYet),
    Anim(AnimError),
    TooDeep,
    /// A request named a node the tree does not have, or one of the wrong kind.
    NoSuchNode(String),
    /// A request named a clip no AnimSet has.
    NoSuchClip(String),
    /// `dt` is negative or not finite.
    BadStep,
    /// A play request's rate is not finite and above 0, or a blend time is not finite.
    BadPlay(String),
    /// An input is not finite (the name of the input).
    BadInput(&'static str),
}

impl fmt::Display for EvalError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EvalError::NotYet(n) => write!(f, "{n}"),
            EvalError::Anim(e) => write!(f, "{e}"),
            EvalError::TooDeep => write!(f, "evaluation deeper than {MAX_EVAL_DEPTH}"),
            EvalError::NoSuchNode(n) => write!(f, "no node {n} of that kind"),
            EvalError::NoSuchClip(c) => write!(f, "no AnimSet has clip {c}"),
            EvalError::BadStep => write!(f, "the time step is negative or not finite"),
            EvalError::BadPlay(why) => write!(f, "bad play request: {why}"),
            EvalError::BadInput(name) => write!(f, "input {name} is not finite"),
        }
    }
}

impl std::error::Error for EvalError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            EvalError::NotYet(n) => Some(n),
            EvalError::Anim(e) => Some(e),
            _ => None,
        }
    }
}

impl From<AnimError> for EvalError {
    fn from(e: AnimError) -> Self {
        EvalError::Anim(e)
    }
}

/// A one-shot in progress. Every time here is in the clip's own seconds: the request's blend times (real seconds)
/// are multiplied by the clip's speed (`rate * RateScale`) when it starts.
#[derive(Debug, Clone, PartialEq)]
struct Shot {
    play: Play,
    /// Clip seconds since the start.
    time: f64,
    length: f64,
    blend_in: f64,
    blend_out: f64,
    /// Clip seconds per real second.
    speed: f64,
}

impl Shot {
    /// The one-shot's weight over its source now.
    fn weight(&self) -> f64 {
        let w_in = if self.blend_in > 0.0 {
            (self.time / self.blend_in).min(1.0)
        } else {
            1.0
        };
        if self.play.ending == Ending::Loop {
            return w_in;
        }
        let left = self.length - self.time;
        let w_out = if self.blend_out > 0.0 {
            (left / self.blend_out).clamp(0.0, 1.0)
        } else {
            1.0
        };
        w_in.min(w_out)
    }

    fn finished(&self) -> bool {
        self.play.ending != Ending::Loop && self.time >= self.length
    }
}

/// One node's state.
#[derive(Debug, Clone, PartialEq, Default)]
struct State {
    /// Sequence time in the clip's own seconds.
    time: f64,
    playing: bool,
    /// Blend weights per child (lists, speed, directional).
    weights: Vec<f64>,
    shot: Option<Shot>,
    /// Play-rate multiplier from `ScaleRate` ancestors, refreshed each tick.
    rate_scale: f64,
}

/// A notify passed by a playing clip during a tick: reported, not applied.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct NotifyEvent {
    pub node: NodeId,
    pub clip: String,
    pub notify: Notify,
    /// Resolved event name mirrored from `notify.event_name` (e.g. `AnimNotify_AkEvent`'s Wwise
    /// event leaf name), so audio bridges can dispatch directly without guessing from `notify.what`.
    pub event_name: Option<String>,
}

/// What evaluations met, accumulated over a run.
#[non_exhaustive]
#[derive(Debug, Clone, Default, PartialEq)]
pub struct EvalLog {
    /// `NotYet` nodes passed through under [`Unsupported::PassFirstChild`], with how many evaluations.
    pub passed_through: DetMap<NodeId, u64>,
    /// Clips a sequence node named that no AnimSet has (the node gave the bind pose).
    pub missing_clips: DetSet<String>,
    /// Branch bones of per-bone blends that the skeleton does not have.
    pub missing_bones: DetSet<String>,
    /// Path steps [`Driver::effective_weights`] dropped at its [`MAX_WEIGHT_VISITS`] budget, summed over ticks
    /// (0 on the installed trees). Notify relevance is then incomplete; reports show the count.
    pub weight_walk_truncated: u64,
    pub notifies: Vec<NotifyEvent>,
}

/// The driver over one tree, one skeleton and one clip library.
pub struct Driver<'a> {
    pub tree: &'a TreeDef,
    pub clips: &'a ClipLibrary,
    pub skeleton: &'a Skeleton,
    pub inputs: Inputs,
    pub unsupported: Unsupported,
    pub log: EvalLog,
    state: DetMap<NodeId, State>,
    elapsed: f64,
}

/// A driver's state without its borrows, so an owner that cannot hold a borrowing [`Driver`] (a renderer that owns
/// the tree, the clips and the skeleton) can keep it between frames: [`Driver::into_state`], then
/// [`Driver::resume`] with the same tree, clips and skeleton.
#[derive(Debug, Clone)]
pub struct DriverState {
    state: DetMap<NodeId, State>,
    elapsed: f64,
    unsupported: Unsupported,
    log: EvalLog,
}

impl<'a> Driver<'a> {
    /// The state, for [`Driver::resume`].
    pub fn into_state(self) -> DriverState {
        DriverState { state: self.state, elapsed: self.elapsed, unsupported: self.unsupported, log: self.log }
    }

    /// A driver over `tree`, `clips` and `skeleton` continuing from `saved`, which must come from a driver over the
    /// same three (a node the state does not know starts at its stored state, as in [`Driver::new`]). Refuses inputs
    /// that are not finite.
    pub fn resume(
        tree: &'a TreeDef,
        clips: &'a ClipLibrary,
        skeleton: &'a Skeleton,
        inputs: Inputs,
        saved: DriverState,
    ) -> Result<Self, EvalError> {
        let mut d = Driver::new(tree, clips, skeleton, inputs)?;
        for (id, s) in saved.state {
            if d.state.contains_key(&id) {
                d.state.insert(id, s);
            }
        }
        d.elapsed = saved.elapsed;
        d.unsupported = saved.unsupported;
        d.log = saved.log;
        Ok(d)
    }

    /// A driver with every node at its stored state: sequences at their `CurrentTime`, playing as `bPlaying` (or
    /// `bAutoStart`) says, lists on their selected child (input 0 unless set), weights at their targets. Refuses
    /// inputs that are not finite.
    pub fn new(
        tree: &'a TreeDef,
        clips: &'a ClipLibrary,
        skeleton: &'a Skeleton,
        inputs: Inputs,
    ) -> Result<Self, EvalError> {
        check_inputs(&inputs)?;
        let mut d = Driver {
            tree,
            clips,
            skeleton,
            inputs,
            unsupported: Unsupported::Refuse,
            log: EvalLog::default(),
            state: DetMap::new(),
            elapsed: 0.0,
        };
        for (id, node) in tree.nodes.iter() {
            let mut s = State {
                rate_scale: 1.0,
                ..State::default()
            };
            if let Kind::Sequence(p) = &node.kind {
                s.time = f64::from(p.start_time);
                s.playing = p.playing || p.auto_start;
            }
            let n = node.children.len();
            if n > 0 {
                let target = d.target(*id).unwrap_or(0).min(n - 1);
                s.weights = one_hot(n, target);
                if matches!(node.kind, Kind::Directional) {
                    s.weights = directional(f64::from(d.inputs.direction), n);
                }
            }
            d.state.insert(*id, s);
        }
        Ok(d)
    }

    /// A sequence node's time (its clip's own seconds), or `None` for another kind of node.
    pub fn node_time(&self, id: NodeId) -> Option<f64> {
        match self.tree.nodes.get(&id)?.kind {
            Kind::Sequence(_) => self.state.get(&id).map(|s| s.time),
            _ => None,
        }
    }

    /// Seconds ticked so far.
    pub fn elapsed(&self) -> f64 {
        self.elapsed
    }

    /// Plays `play` once over the slot or special-move node called `node_name` (its `NodeName`, or its path's last
    /// part). A special move takes the blend rules of the record; a slot takes the times as given.
    pub fn play(&mut self, node_name: &str, play: Play) -> Result<(), EvalError> {
        let (id, special) = self
            .tree
            .nodes
            .iter()
            .find_map(|(id, n)| {
                let short = n.path.rsplit('.').next().unwrap_or(&n.path);
                let named = n.name == node_name || short == node_name;
                match n.kind {
                    Kind::Slot if named => Some((*id, false)),
                    Kind::SpecialMove if named => Some((*id, true)),
                    _ => None,
                }
            })
            .ok_or_else(|| EvalError::NoSuchNode(node_name.into()))?;
        let (_, info) = self
            .clips
            .find(&play.clip)
            .ok_or_else(|| EvalError::NoSuchClip(play.clip.clone()))?;
        if !(play.rate.is_finite() && play.rate > 0.0) {
            return Err(EvalError::BadPlay(format!(
                "rate of {} must be finite and above 0",
                play.clip
            )));
        }
        if !(play.blend_in.is_finite() && play.blend_out.is_finite()) {
            return Err(EvalError::BadPlay(format!(
                "blend times of {} must be finite",
                play.clip
            )));
        }
        let length = info.length();
        // Clip seconds per real second; the blend times below are real seconds until they are scaled by it.
        let speed = f64::from(play.rate) * f64::from(info.rate_scale);
        // A stored RateScale of 0, below 0 or NaN would make a one-shot that never ends (review r2 of PR #354).
        if !(speed.is_finite() && speed > 0.0) {
            return Err(EvalError::BadPlay(format!(
                "rate of {} times its RateScale must be finite and above 0",
                play.clip
            )));
        }
        let mut blend_in = f64::from(play.blend_in).max(0.0);
        let mut blend_out = f64::from(play.blend_out).max(0.0);
        if special {
            if matches!(play.ending, Ending::StopOnLastFrame | Ending::OnAnimEnd) {
                blend_out = 0.0;
            }
            // The record's rule, on the play length in real seconds.
            if play.ending != Ending::Loop && length / speed < blend_in + blend_out {
                blend_in = 0.0;
                blend_out = 0.0;
            }
        }
        if let Some(s) = self.state.get_mut(&id) {
            s.shot = Some(Shot {
                play,
                time: 0.0,
                length,
                blend_in: blend_in * speed,
                blend_out: blend_out * speed,
                speed,
            });
        }
        Ok(())
    }

    /// Stops the one-shot on the named slot or special-move node at once (no blend-out: a stand-in), so a `Loop`
    /// shot can end. `Ok(false)` when nothing was playing there.
    pub fn stop(&mut self, node_name: &str) -> Result<bool, EvalError> {
        let id = self
            .tree
            .nodes
            .iter()
            .find_map(|(id, n)| {
                let short = n.path.rsplit('.').next().unwrap_or(&n.path);
                let named = n.name == node_name || short == node_name;
                (named && matches!(n.kind, Kind::Slot | Kind::SpecialMove)).then_some(*id)
            })
            .ok_or_else(|| EvalError::NoSuchNode(node_name.into()))?;
        Ok(self
            .state
            .get_mut(&id)
            .and_then(|s| s.shot.take())
            .is_some())
    }

    /// Whether a one-shot is playing on the named node.
    pub fn is_playing(&self, node_name: &str) -> bool {
        self.tree.nodes.iter().any(|(id, n)| {
            let short = n.path.rsplit('.').next().unwrap_or(&n.path);
            (n.name == node_name || short == node_name)
                && self.state.get(id).is_some_and(|s| s.shot.is_some())
        })
    }

    /// The clip name of the one-shot currently playing on the named slot or special-move node, if any.
    pub fn slot_clip(&self, node_name: &str) -> Option<&str> {
        let (id, _) = self.tree.find_slot_node(node_name)?;
        self.state
            .get(&id)
            .and_then(|s| s.shot.as_ref())
            .map(|shot| shot.play.clip.as_str())
    }

    /// Progress `(time, length)` in clip seconds of the one-shot currently playing on the named slot or special-move
    /// node, if any.
    pub fn slot_progress(&self, node_name: &str) -> Option<(f64, f64)> {
        let (id, _) = self.tree.find_slot_node(node_name)?;
        self.state
            .get(&id)
            .and_then(|s| s.shot.as_ref())
            .map(|shot| (shot.time, shot.length))
    }

    /// Count of slot and special-move nodes currently playing a one-shot clip.
    pub fn active_shot_count(&self) -> usize {
        self.state.values().filter(|s| s.shot.is_some()).count()
    }

    /// The child a list, speed or condition node aims at now.
    fn target(&self, id: NodeId) -> Option<usize> {
        let node = self.tree.nodes.get(&id)?;
        match &node.kind {
            Kind::List {
                selector: Selector::Flag(path),
                ..
            } => Some(usize::from(
                self.inputs.flags.get(path).copied().unwrap_or(false),
            )),
            Kind::List { selector, .. } => Some(
                self.inputs
                    .select
                    .get(selector.input_name())
                    .copied()
                    .unwrap_or(0),
            ),
            Kind::Speed { constraints, .. } => {
                let speed = self.inputs.speed;
                let bands = constraints.len().saturating_sub(1).max(1);
                let band = constraints
                    .iter()
                    .skip(1)
                    .take_while(|c| speed >= **c)
                    .count();
                Some(band.min(bands - 1))
            }
            Kind::Root
            | Kind::Slot
            | Kind::SpecialMove
            | Kind::Additive { .. }
            | Kind::PerBone { .. }
            | Kind::ScaleRate { .. }
            | Kind::NotYet { .. } => Some(0),
            _ => None,
        }
    }

    /// Advances every node by `dt` seconds (see the module notes for the rules).
    pub fn tick(&mut self, dt: f64) -> Result<(), EvalError> {
        if !dt.is_finite() || dt < 0.0 {
            return Err(EvalError::BadStep);
        }
        check_inputs(&self.inputs)?;
        self.refresh_rate_scales();
        let ids: Vec<NodeId> = self.tree.nodes.keys().copied().collect();
        // Pass 0 moves the blend weights; pass 1 advances clip times, with the notify relevance taken from the
        // weights pass 0 left.
        let mut weights = DetMap::new();
        for pass in 0..2 {
            if pass == 1 {
                let (w, dropped) = self.weights_counted();
                weights = w;
                self.log.weight_walk_truncated += dropped;
            }
            for &id in &ids {
                let Some(node) = self.tree.nodes.get(&id) else {
                    continue;
                };
                let target = self.target(id);
                let kind = node.kind.clone();
                let n = node.children.len();
                let default_blend = f64::from(self.inputs.default_blend_time);
                let direction = f64::from(self.inputs.direction);
                let clips = self.clips;
                let relevant = weights.get(&id).is_some_and(|w| *w > 0.0);
                let mut sink = Vec::new();
                let events = if relevant {
                    &mut self.log.notifies
                } else {
                    &mut sink
                };
                let Some(s) = self.state.get_mut(&id) else {
                    continue;
                };
                match &kind {
                    Kind::List { blend_time, .. } if pass == 0 => {
                        let t = blend_time.map(f64::from).unwrap_or(default_blend);
                        approach(
                            &mut s.weights,
                            target.unwrap_or(0).min(n.saturating_sub(1)),
                            t,
                            dt,
                        );
                    }
                    Kind::Speed {
                        blend_up,
                        blend_down,
                        ..
                    } if pass == 0 => {
                        let goal = target.unwrap_or(0).min(n.saturating_sub(1));
                        let current = argmax(&s.weights);
                        let t = if goal >= current {
                            *blend_up
                        } else {
                            *blend_down
                        };
                        approach(&mut s.weights, goal, f64::from(t), dt);
                    }
                    Kind::Directional if pass == 0 => s.weights = directional(direction, n),
                    Kind::Sequence(p) if pass == 1 => {
                        if s.playing
                            && let Some(name) = &p.clip
                            && let Some((_, info)) = clips.find(name)
                        {
                            let before = s.time;
                            let length = info.length();
                            // The clip's own seconds advance by Rate times its RateScale (and the play-rate
                            // scale of ScaleRate nodes above it).
                            let mut after = before
                                + dt * f64::from(p.rate)
                                    * f64::from(info.rate_scale)
                                    * s.rate_scale;
                            let mut wrapped = false;
                            if length > 0.0 {
                                if p.looping {
                                    if after >= length {
                                        wrapped = true;
                                    }
                                    after = after.rem_euclid(length);
                                } else if after >= length {
                                    after = length;
                                    s.playing = false;
                                }
                            }
                            s.time = after;
                            notifies(events, id, name, info, before, after, wrapped);
                        }
                    }
                    Kind::Slot | Kind::SpecialMove if pass == 1 => {
                        if let Some(shot) = &mut s.shot
                            && let Some((_, info)) = clips.find(&shot.play.clip)
                        {
                            let before = shot.time;
                            let mut after = before + dt * shot.speed;
                            let mut wrapped = false;
                            if shot.play.ending == Ending::Loop && shot.length > 0.0 {
                                wrapped = after >= shot.length;
                                after = after.rem_euclid(shot.length);
                            }
                            shot.time = after;
                            let clip = shot.play.clip.clone();
                            notifies(
                                events,
                                id,
                                &clip,
                                info,
                                before,
                                after.min(shot.length),
                                wrapped,
                            );
                            if shot.finished() {
                                s.shot = None;
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        self.elapsed += dt;
        Ok(())
    }

    /// Each sequence's play-rate multiplier: the product of `speed / BaseSpeed` over the `ScaleRate` nodes on the
    /// first path the depth-first walk takes from the root (a node shared by two paths takes the first).
    fn refresh_rate_scales(&mut self) {
        let speed = f64::from(self.inputs.speed);
        let mut seen: DetSet<NodeId> = DetSet::new();
        let mut stack = vec![(self.tree.root, 1.0f64)];
        while let Some((id, scale)) = stack.pop() {
            if !seen.insert(id) {
                continue;
            }
            let Some(node) = self.tree.nodes.get(&id) else {
                continue;
            };
            let here = match node.kind {
                Kind::ScaleRate { base_speed } if base_speed > 0.0 => {
                    scale * speed / f64::from(base_speed)
                }
                _ => scale,
            };
            if let Some(s) = self.state.get_mut(&id) {
                s.rate_scale = here;
            }
            for c in node.children.iter().rev().filter_map(|c| c.node) {
                stack.push((c, here));
            }
        }
    }

    /// Each node's total weight in the pose now: the sum, over the paths from the root, of the product of the
    /// child weights along the path (a `NotYet` node passes its weight to its first child, as evaluation does
    /// under [`Unsupported::PassFirstChild`]). Walks at most [`MAX_WEIGHT_VISITS`] path steps.
    pub fn effective_weights(&self) -> DetMap<NodeId, f64> {
        self.weights_counted().0
    }

    /// [`Driver::effective_weights`] and how many path steps it dropped at the budget.
    fn weights_counted(&self) -> (DetMap<NodeId, f64>, u64) {
        let mut out: DetMap<NodeId, f64> = DetMap::new();
        let mut stack = vec![(self.tree.root, 1.0f64)];
        let mut visits = 0usize;
        let mut dropped = 0u64;
        while let Some((id, w)) = stack.pop() {
            visits += 1;
            if visits > MAX_WEIGHT_VISITS {
                dropped += 1;
                continue;
            }
            if w <= 0.0 {
                continue;
            }
            *out.entry(id).or_insert(0.0) += w;
            let (Some(node), Some(s)) = (self.tree.nodes.get(&id), self.state.get(&id)) else {
                continue;
            };
            let first = node.children.iter().find_map(|c| c.node);
            let link = |k: usize| node.children.get(k).and_then(|c| c.node);
            match &node.kind {
                Kind::Root | Kind::ScaleRate { .. } | Kind::NotYet { .. } => {
                    stack.extend(first.map(|c| (c, w)))
                }
                Kind::List { .. } | Kind::Speed { .. } | Kind::Directional => {
                    let total: f64 = s.weights.iter().sum();
                    if total > 0.0 {
                        for (k, cw) in s.weights.iter().enumerate() {
                            stack.extend(link(k).map(|c| (c, w * cw / total)));
                        }
                    }
                }
                Kind::Additive { child2_weight } | Kind::PerBone { child2_weight, .. } => {
                    stack.extend(link(0).map(|c| (c, w)));
                    stack.extend(link(1).map(|c| (c, w * f64::from(*child2_weight))));
                }
                Kind::Slot | Kind::SpecialMove => {
                    let shot = s.shot.as_ref().map_or(0.0, Shot::weight);
                    stack.extend(first.map(|c| (c, w * (1.0 - shot))));
                }
                Kind::Sequence(_) => {}
            }
        }
        (out, dropped)
    }

    /// The pose now: one local transform per skeleton bone (with any configured
    /// [`TreeDef::look_at_controls`] applied when [`Inputs::look_at_target_model_uu`] is set).
    pub fn locals(&mut self) -> Result<Vec<Local>, EvalError> {
        let mut memo: Memo = DetMap::new();
        let mut locals = self.eval(self.tree.root, 0, false, &mut memo)?;
        if let Some(target_model_uu) = self.inputs.look_at_target_model_uu
            && !self.tree.look_at_controls.is_empty()
        {
            let _ = apply_skel_control_look_at(
                self.skeleton,
                &mut locals,
                &self.tree.look_at_controls,
                target_model_uu,
                1.0,
            );
        }
        Ok(locals)
    }

    /// Node `id`'s pose. `additive` is set below an additive input: there a missing clip is the identity delta, not
    /// the bind pose.
    fn eval(
        &mut self,
        id: NodeId,
        depth: usize,
        additive: bool,
        memo: &mut Memo,
    ) -> Result<Vec<Local>, EvalError> {
        if depth > MAX_EVAL_DEPTH {
            return Err(EvalError::TooDeep);
        }
        if let Some(p) = memo.get(&(id, additive)) {
            return Ok(p.clone());
        }
        let tree = self.tree;
        let node = tree
            .nodes
            .get(&id)
            .ok_or_else(|| EvalError::NoSuchNode(id.to_string()))?;
        let state = self.state.get(&id).cloned().unwrap_or_default();
        let bind = if additive {
            identity(self.skeleton.bone_count())
        } else {
            self.skeleton.bind.clone()
        };
        let first_child = node.children.iter().find_map(|c| c.node);
        let out = match &node.kind {
            Kind::Root | Kind::ScaleRate { .. } => match first_child {
                Some(c) => self.eval(c, depth + 1, additive, memo)?,
                None => bind,
            },
            Kind::Sequence(p) => {
                let base = self.sample_named(p.clip.as_deref(), state.time, p.looping, additive)?;
                match &p.add_clip {
                    Some(add) => {
                        let delta = self.sample_named(Some(add), state.time, p.looping, true)?;
                        self.apply_additive(&base, &delta, 1.0)
                    }
                    None => base,
                }
            }
            Kind::List { .. } | Kind::Speed { .. } | Kind::Directional => {
                let mut parts = Vec::new();
                for (k, child) in node.children.iter().enumerate() {
                    let w = state.weights.get(k).copied().unwrap_or(0.0);
                    if w <= 0.0 {
                        continue;
                    }
                    let pose = match child.node {
                        Some(c) => self.eval(c, depth + 1, additive, memo)?,
                        None => bind.clone(),
                    };
                    parts.push((pose, w));
                }
                if parts.is_empty() {
                    bind
                } else {
                    blend(&parts)
                }
            }
            Kind::Additive { child2_weight } => {
                let base = self.child_pose(
                    node.children.first().and_then(|c| c.node),
                    depth,
                    additive,
                    memo,
                )?;
                let w = f64::from(*child2_weight);
                if w > 0.0 {
                    let delta = self.child_pose(
                        node.children.get(1).and_then(|c| c.node),
                        depth,
                        true,
                        memo,
                    )?;
                    self.apply_additive(&base, &delta, w)
                } else {
                    base
                }
            }
            Kind::PerBone {
                branches,
                child2_weight,
            } => {
                let a = self.child_pose(
                    node.children.first().and_then(|c| c.node),
                    depth,
                    additive,
                    memo,
                )?;
                let w = f64::from(*child2_weight);
                if w > 0.0 {
                    let b = self.child_pose(
                        node.children.get(1).and_then(|c| c.node),
                        depth,
                        additive,
                        memo,
                    )?;
                    let mask = self.branch_mask(branches);
                    a.iter()
                        .zip(&b)
                        .zip(&mask)
                        .map(|((x, y), on)| {
                            if *on {
                                blend(&[(vec![*x], 1.0 - w), (vec![*y], w)])[0]
                            } else {
                                *x
                            }
                        })
                        .collect()
                } else {
                    a
                }
            }
            Kind::Slot | Kind::SpecialMove => {
                let source = self.child_pose(first_child, depth, additive, memo)?;
                match &state.shot {
                    Some(shot) => {
                        let w = shot.weight();
                        let looping = shot.play.ending == Ending::Loop;
                        let clip = self.sample_named(
                            Some(&shot.play.clip),
                            shot.time.min(shot.length),
                            looping,
                            additive,
                        )?;
                        if w >= 1.0 {
                            clip
                        } else if w <= 0.0 {
                            source
                        } else {
                            blend(&[(source, 1.0 - w), (clip, w)])
                        }
                    }
                    None => source,
                }
            }
            Kind::NotYet { reason } => match self.unsupported {
                Unsupported::Refuse => {
                    return Err(EvalError::NotYet(NotYet::not_read(
                        format!("{} ({}): {reason}", node.class, node.path),
                        "docs/decisions/2026-11/2026-11-16-56",
                    )));
                }
                Unsupported::PassFirstChild => {
                    *self.log.passed_through.entry(id).or_insert(0) += 1;
                    self.child_pose(first_child, depth, additive, memo)?
                }
            },
        };
        memo.insert((id, additive), out.clone());
        Ok(out)
    }

    fn child_pose(
        &mut self,
        child: Option<NodeId>,
        depth: usize,
        additive: bool,
        memo: &mut Memo,
    ) -> Result<Vec<Local>, EvalError> {
        match child {
            Some(c) => self.eval(c, depth + 1, additive, memo),
            None if additive => Ok(identity(self.skeleton.bone_count())),
            None => Ok(self.skeleton.bind.clone()),
        }
    }

    /// Clip `name` at `time` (its own seconds). A missing clip (logged) gives the bind pose, or the identity delta
    /// where it is `additive`.
    fn sample_named(
        &mut self,
        name: Option<&str>,
        time: f64,
        looping: bool,
        additive: bool,
    ) -> Result<Vec<Local>, EvalError> {
        let missing = |s: &Self| {
            if additive {
                identity(s.skeleton.bone_count())
            } else {
                s.skeleton.bind.clone()
            }
        };
        let Some(name) = name else {
            return Ok(missing(self));
        };
        let Some((_, info)) = self.clips.find(name) else {
            self.log.missing_clips.insert(name.to_string());
            return Ok(missing(self));
        };
        let t = time / f64::from(info.rate_scale);
        let wrap = if looping { Wrap::Loop } else { Wrap::Clamp };
        let mut locals = self.skeleton.sample(&info.clip, t, wrap)?.locals;
        if additive {
            // The sampler keeps the bind local for a bone the clip does not track; as a delta that would add the
            // bind pose again. An untracked bone of an additive clip changes nothing.
            for (local, track) in locals.iter_mut().zip(&info.clip.tracks) {
                if track.is_none() {
                    *local = Local {
                        rotation: [0.0, 0.0, 0.0, 1.0],
                        translation: [0.0; 3],
                    };
                }
            }
        }
        Ok(locals)
    }

    /// `base` with `delta` applied at weight `w` (stand-in, module notes).
    fn apply_additive(&self, base: &[Local], delta: &[Local], w: f64) -> Vec<Local> {
        base.iter()
            .zip(delta)
            .enumerate()
            .map(|(bone, (b, d))| {
                let dw = nlerp([0.0, 0.0, 0.0, 1.0], d.rotation, w).unwrap_or(b.rotation);
                let rotation = if self.skeleton.parents.get(bone).copied().flatten().is_some() {
                    mul(b.rotation, dw)
                } else {
                    mul(dw, b.rotation)
                };
                let rotation = normalize(rotation).unwrap_or(b.rotation);
                let translation = [0, 1, 2].map(|k| b.translation[k] + w * d.translation[k]);
                Local {
                    rotation,
                    translation,
                }
            })
            .collect()
    }

    /// Bones at or below any of `branches` (by name); unknown names are logged.
    fn branch_mask(&mut self, branches: &[String]) -> Vec<bool> {
        let mut mask = vec![false; self.skeleton.bone_count()];
        for name in branches {
            match self.skeleton.names.iter().position(|n| n == name) {
                Some(i) => mask[i] = true,
                None => {
                    self.log.missing_bones.insert(name.clone());
                }
            }
        }
        // Parents come before children, so one pass in index order spreads the mask down the branches.
        for i in 0..mask.len() {
            if let Some(p) = self.skeleton.parents[i]
                && mask[p]
            {
                mask[i] = true;
            }
        }
        mask
    }
}

/// Refuses inputs that would carry NaN or infinity into weights, rates or blend times.
fn check_inputs(inputs: &Inputs) -> Result<(), EvalError> {
    if !inputs.speed.is_finite() {
        return Err(EvalError::BadInput("speed"));
    }
    if !inputs.direction.is_finite() {
        return Err(EvalError::BadInput("direction"));
    }
    if !(inputs.default_blend_time.is_finite() && inputs.default_blend_time >= 0.0) {
        return Err(EvalError::BadInput("default_blend_time"));
    }
    if let Some(target) = inputs.look_at_target_model_uu
        && !target.iter().all(|c| c.is_finite())
    {
        return Err(EvalError::BadInput("look_at_target_model_uu"));
    }
    Ok(())
}

/// Memoised poses by (node, additive context).
type Memo = DetMap<(NodeId, bool), Vec<Local>>;

/// The identity delta: no rotation, no translation, for every bone.
fn identity(bones: usize) -> Vec<Local> {
    vec![
        Local {
            rotation: [0.0, 0.0, 0.0, 1.0],
            translation: [0.0; 3]
        };
        bones
    ]
}

fn one_hot(n: usize, k: usize) -> Vec<f64> {
    (0..n).map(|i| if i == k { 1.0 } else { 0.0 }).collect()
}

fn argmax(w: &[f64]) -> usize {
    let mut best = 0;
    for (i, v) in w.iter().enumerate() {
        if *v > w[best] {
            best = i;
        }
    }
    best
}

/// Moves each weight linearly toward the one-hot target `k` by `dt / blend_time` (at once when the time is 0).
fn approach(weights: &mut [f64], k: usize, blend_time: f64, dt: f64) {
    let step = if blend_time > 0.0 {
        dt / blend_time
    } else {
        f64::INFINITY
    };
    for (i, w) in weights.iter_mut().enumerate() {
        let goal = if i == k { 1.0 } else { 0.0 };
        if *w < goal {
            *w = (*w + step).min(goal);
        } else {
            *w = (*w - step).max(goal);
        }
    }
}

/// Forward, backward, left, right weights for direction `a` (radians, positive right). Front half fitted to the
/// stored weights of the installed directional nodes; back half mirrored (UNVERIFIED).
pub fn directional(a: f64, n: usize) -> Vec<f64> {
    let quarter = std::f64::consts::FRAC_PI_2;
    let a =
        (a + std::f64::consts::PI).rem_euclid(2.0 * std::f64::consts::PI) - std::f64::consts::PI;
    let mut w = vec![0.0; n.max(4)];
    let side = if a < 0.0 { 2 } else { 3 };
    let m = a.abs();
    if m <= quarter {
        w[0] = 1.0 - m / quarter;
        w[side] = m / quarter;
    } else {
        w[1] = (m - quarter) / quarter;
        w[side] = 1.0 - w[1];
    }
    w.truncate(n);
    w
}

/// The weight-normalised blend of `parts` (each a full pose): translations summed, rotations summed after aligning
/// each to the first's hemisphere, then normalised.
pub fn blend(parts: &[(Vec<Local>, f64)]) -> Vec<Local> {
    let total: f64 = parts.iter().map(|(_, w)| *w).sum();
    let Some((first, _)) = parts.first() else {
        return Vec::new();
    };
    if parts.len() == 1 || total <= 0.0 {
        return first.clone();
    }
    (0..first.len())
        .map(|bone| {
            let reference = first[bone].rotation;
            let mut q: Quat = [0.0; 4];
            let mut t = [0.0; 3];
            for (pose, w) in parts {
                let w = w / total;
                let r = pose[bone].rotation;
                let sign = if super::super::math::dot(reference, r) < 0.0 {
                    -1.0
                } else {
                    1.0
                };
                for (qk, rk) in q.iter_mut().zip(r) {
                    *qk += sign * w * rk;
                }
                for (tk, pk) in t.iter_mut().zip(pose[bone].translation) {
                    *tk += w * pk;
                }
            }
            Local {
                rotation: normalize(q).unwrap_or(reference),
                translation: t,
            }
        })
        .collect()
}

/// Reports the notifies between `before` and `after` (clip seconds; across the end when `wrapped`).
fn notifies(
    out: &mut Vec<NotifyEvent>,
    node: NodeId,
    clip: &str,
    info: &ClipInfo,
    before: f64,
    after: f64,
    wrapped: bool,
) {
    for n in &info.notifies {
        let t = f64::from(n.time);
        let hit = if wrapped {
            t > before || t <= after
        } else {
            t > before && t <= after
        };
        if hit {
            out.push(NotifyEvent {
                node,
                clip: clip.to_string(),
                event_name: n.event_name.clone(),
                notify: n.clone(),
            });
        }
    }
}

struct SkelControlListsTyper;

impl ArrayTyper for SkelControlListsTyper {
    fn element(&self, scope: &ArrayScope<'_>, property: &str) -> Option<ElementType> {
        if scope.path.is_empty() && property.eq_ignore_ascii_case("SkelControlLists") {
            Some(ElementType::Struct("SkelControlListHead".into()))
        } else {
            None
        }
    }
}

/// Extracts cooked `Engine.SkelControlLookAt` / `WillowGame.WillowSkelControl_LookAtActor`
/// skeletal controls directly from `AnimTree` exports in `pkg` (optionally filtered by an
/// `AnimTree` path or leaf substring, ASCII case-insensitively; **UNVERIFIED** in game).
pub fn extract_look_at_controls_from_package(
    pkg: &Package,
    tree_filter: Option<&str>,
) -> Vec<SkelControlLookAtSpec> {
    let filter_lower = tree_filter.map(|s| s.trim().to_ascii_lowercase());
    let mut out = Vec::new();
    for idx in 1..=pkg.exports.len() {
        let Ok(exp_i32) = i32::try_from(idx) else {
            continue;
        };
        let Ok(obj) = pkg.object(exp_i32) else {
            continue;
        };
        let Ok(cls) = pkg.path_of(obj.class) else {
            continue;
        };
        let cls_leaf = cls.rsplit('.').next().unwrap_or(&cls);
        if !cls_leaf.eq_ignore_ascii_case("AnimTree")
            && !cls_leaf.eq_ignore_ascii_case("WillowAnimTree")
        {
            continue;
        }
        let Ok(tree_path) = pkg.path_of(exp_i32) else {
            continue;
        };
        if let Some(ref f) = filter_lower
            && !f.is_empty()
            && !tree_path.to_ascii_lowercase().contains(f)
        {
            continue;
        }
        let Ok(tree_props) = props::read_tagged(pkg, exp_i32, 4, &SkelControlListsTyper) else {
            continue;
        };
        let Some(lists) = tree_props.entries.iter().find_map(|e| {
            if e.index == 0
                && e.name.eq_ignore_ascii_case("SkelControlLists")
                && let PropValue::Array(ref items) = e.value
            {
                Some(items)
            } else {
                None
            }
        }) else {
            continue;
        };
        for item in lists {
            let PropValue::Struct { fields, .. } = item else {
                continue;
            };
            let bone = fields.iter().find_map(|f| {
                if f.name.eq_ignore_ascii_case("BoneName")
                    && let PropValue::Name(ref n) = f.value
                {
                    let trimmed = n.trim();
                    (!trimmed.is_empty() && !trimmed.eq_ignore_ascii_case("None"))
                        .then(|| trimmed.to_string())
                } else {
                    None
                }
            });
            let Some(bone) = bone else {
                continue;
            };
            let mut cursor = fields.iter().find_map(|f| {
                if f.name.eq_ignore_ascii_case("ControlHead")
                    && let PropValue::Object(r) = f.value
                    && r > 0
                {
                    Some(r)
                } else {
                    None
                }
            });
            let mut hops = 0usize;
            let mut visited: DetSet<i32> = DetSet::new();
            while let Some(ctrl_ref) = cursor {
                if hops >= super::load::MAX_CONTROL_CHAIN || !visited.insert(ctrl_ref) {
                    break;
                }
                hops += 1;
                let Ok(ctrl_obj) = pkg.object(ctrl_ref) else {
                    break;
                };
                let Ok(ctrl_cls) = pkg.path_of(ctrl_obj.class) else {
                    break;
                };
                let Ok(ctrl_path) = pkg.path_of(ctrl_ref) else {
                    break;
                };
                let Ok(ctrl_props) = props::read_tagged(pkg, ctrl_ref, 4, &props::NoArrayTypes) else {
                    break;
                };
                let ctrl_leaf = ctrl_cls.rsplit('.').next().unwrap_or(&ctrl_cls);
                if ctrl_leaf.to_ascii_lowercase().contains("skelcontrollookat")
                    || ctrl_leaf.to_ascii_lowercase().contains("lookatactor")
                {
                    let mut spec = SkelControlLookAtSpec::new(bone.clone(), ctrl_cls, ctrl_path);
                    for p in &ctrl_props.entries {
                        if p.index != 0 {
                            continue;
                        }
                        if p.name.eq_ignore_ascii_case("LookAtAxis") {
                            match &p.value {
                                PropValue::Enum(value) => {
                                    if let Some(ax) = LookAtAxis::from_ue3_name(value) {
                                        spec.look_at_axis = ax;
                                    }
                                }
                                PropValue::Byte(b) => {
                                    if let Some(ax) = LookAtAxis::from_ue3_byte(*b) {
                                        spec.look_at_axis = ax;
                                    }
                                }
                                PropValue::Name(n) => {
                                    if let Some(ax) = LookAtAxis::from_ue3_name(n) {
                                        spec.look_at_axis = ax;
                                    }
                                }
                                _ => {}
                            }
                        } else if p.name.eq_ignore_ascii_case("bInvertLookAtAxis")
                            && let PropValue::Bool(b) = p.value
                        {
                            spec.invert_look_at_axis = b;
                        } else if p.name.eq_ignore_ascii_case("DeadZoneAngle")
                            && let PropValue::Float(v) = p.value
                        {
                            spec.dead_zone_angle_deg = v;
                        } else if p.name.eq_ignore_ascii_case("MaxAngle")
                            && let PropValue::Float(v) = p.value
                        {
                            spec.max_angle_deg = v;
                        } else if p.name.eq_ignore_ascii_case("OuterMaxAngle")
                            && let PropValue::Float(v) = p.value
                        {
                            spec.outer_max_angle_deg = v;
                        } else if p.name.eq_ignore_ascii_case("bEnableLimit")
                            && let PropValue::Bool(b) = p.value
                        {
                            spec.enable_limit = b;
                        } else if p.name.eq_ignore_ascii_case("bDisableBeyondLimit")
                            && let PropValue::Bool(b) = p.value
                        {
                            spec.disable_beyond_limit = b;
                        } else if p.name.eq_ignore_ascii_case("ControlStrength")
                            && let PropValue::Float(v) = p.value
                        {
                            spec.control_strength = v;
                        } else if p.name.eq_ignore_ascii_case("TargetLocationInterpSpeed")
                            && let PropValue::Float(v) = p.value
                        {
                            spec.target_interp_speed = v;
                        }
                    }
                    out.push(spec.sanitized());
                }
                cursor = ctrl_props.entries.iter().find_map(|p| {
                    if p.index == 0
                        && p.name.eq_ignore_ascii_case("NextControl")
                        && let PropValue::Object(next) = p.value
                        && next > 0
                    {
                        Some(next)
                    } else {
                        None
                    }
                });
            }
        }
    }
    out
}

/// Applies a slice of [`SkelControlLookAtSpec`] bone controls to `locals` so each matched bone
/// aims its cooked [`LookAtAxis`] (optionally inverted) toward `target_model_uu` (model space, uu)
/// within its clamped `[DeadZoneAngle, MaxAngle]` / `OuterMaxAngle` limits.
///
/// Rejects non-finite targets/weights (`0` bones modified, `locals` untouched). Returns the number
/// of bones rotated (**UNVERIFIED** in the running game).
pub fn apply_skel_control_look_at(
    skeleton: &Skeleton,
    locals: &mut [Local],
    controls: &[SkelControlLookAtSpec],
    target_model_uu: [f32; 3],
    weight_scale: f32,
) -> usize {
    let n = skeleton.bone_count();
    if n == 0
        || locals.len() != n
        || controls.is_empty()
        || !target_model_uu.iter().all(|c| c.is_finite())
        || !weight_scale.is_finite()
        || weight_scale <= 0.0
    {
        return 0;
    }
    let global_weight = f64::from(weight_scale.clamp(0.0, 1.0));
    let target = [
        f64::from(target_model_uu[0]),
        f64::from(target_model_uu[1]),
        f64::from(target_model_uu[2]),
    ];
    let mut applied = 0usize;
    for raw_ctrl in controls {
        let ctrl = raw_ctrl.clone().sanitized();
        let strength = f64::from(ctrl.control_strength) * global_weight;
        if strength <= 1e-6 || (ctrl.enable_limit && ctrl.max_angle_deg <= 1e-4) {
            continue;
        }
        let Some(bone_idx) = skeleton
            .names
            .iter()
            .position(|b| b.eq_ignore_ascii_case(&ctrl.bone))
        else {
            continue;
        };
        // Compose ancestor chain so parent-space and bone model-space bases are exact even after
        // earlier parent look-at bones (e.g. `Head` before `lEye` / `rEye`) were rotated.
        let mut ancestors = Vec::new();
        let mut cur = skeleton.parents[bone_idx];
        let mut valid_chain = true;
        while let Some(p) = cur {
            if p >= n || ancestors.len() >= n {
                valid_chain = false;
                break;
            }
            ancestors.push(p);
            cur = skeleton.parents[p];
        }
        if !valid_chain {
            continue;
        }
        ancestors.reverse();
        let mut parent_model = Affine::IDENTITY;
        for a in ancestors {
            let Some(local_aff) = affine(locals[a].rotation, locals[a].translation) else {
                valid_chain = false;
                break;
            };
            parent_model = local_aff.then(&parent_model);
        }
        if !valid_chain {
            continue;
        }
        let Some(bone_local_aff) = affine(locals[bone_idx].rotation, locals[bone_idx].translation)
        else {
            continue;
        };
        let bone_model = bone_local_aff.then(&parent_model);
        let to_target = [
            target[0] - bone_model.translation[0],
            target[1] - bone_model.translation[1],
            target[2] - bone_model.translation[2],
        ];
        let dist = sqrt_f64(
            to_target[0] * to_target[0]
                + to_target[1] * to_target[1]
                + to_target[2] * to_target[2],
        );
        if !dist.is_finite() || dist <= 1e-4 {
            continue;
        }
        let desired_dir = [to_target[0] / dist, to_target[1] / dist, to_target[2] / dist];

        // Current bone look axis expressed in model space (row-vector UE3 `v * R_bone_model`).
        let local_axis = ctrl.look_at_axis.unit_vec(ctrl.invert_look_at_axis);
        let cur_dir_raw = [
            local_axis[0] * bone_model.rows[0][0]
                + local_axis[1] * bone_model.rows[1][0]
                + local_axis[2] * bone_model.rows[2][0],
            local_axis[0] * bone_model.rows[0][1]
                + local_axis[1] * bone_model.rows[1][1]
                + local_axis[2] * bone_model.rows[2][1],
            local_axis[0] * bone_model.rows[0][2]
                + local_axis[1] * bone_model.rows[1][2]
                + local_axis[2] * bone_model.rows[2][2],
        ];
        let cur_len = sqrt_f64(
            cur_dir_raw[0] * cur_dir_raw[0]
                + cur_dir_raw[1] * cur_dir_raw[1]
                + cur_dir_raw[2] * cur_dir_raw[2],
        );
        if !cur_len.is_finite() || cur_len <= 1e-6 {
            continue;
        }
        let cur_dir = [
            cur_dir_raw[0] / cur_len,
            cur_dir_raw[1] / cur_len,
            cur_dir_raw[2] / cur_len,
        ];

        let dot = (cur_dir[0] * desired_dir[0]
            + cur_dir[1] * desired_dir[1]
            + cur_dir[2] * desired_dir[2])
            .clamp(-1.0, 1.0);
        let angle_rad = acos_f64(dot);
        if !angle_rad.is_finite() || angle_rad <= 1e-6 {
            continue;
        }
        let angle_deg = angle_rad.to_degrees();
        let dead_zone = f64::from(ctrl.dead_zone_angle_deg);
        let max_angle = f64::from(ctrl.max_angle_deg);
        let outer_max = f64::from(ctrl.outer_max_angle_deg).max(max_angle);
        if angle_deg <= dead_zone {
            continue;
        }
        if ctrl.enable_limit && ctrl.disable_beyond_limit && angle_deg > outer_max {
            continue;
        }
        let clamped_deg = if ctrl.enable_limit {
            (angle_deg - dead_zone).min(max_angle)
        } else {
            angle_deg - dead_zone
        };
        let effective_rad = (clamped_deg * strength).to_radians();
        if !effective_rad.is_finite() || effective_rad <= 1e-6 {
            continue;
        }

        // Cross product `cur_dir x desired_dir` gives the model-space axis rotating `cur_dir` -> `desired_dir`.
        let cross_model = [
            cur_dir[1] * desired_dir[2] - cur_dir[2] * desired_dir[1],
            cur_dir[2] * desired_dir[0] - cur_dir[0] * desired_dir[2],
            cur_dir[0] * desired_dir[1] - cur_dir[1] * desired_dir[0],
        ];
        let cross_len = sqrt_f64(
            cross_model[0] * cross_model[0]
                + cross_model[1] * cross_model[1]
                + cross_model[2] * cross_model[2],
        );
        if !cross_len.is_finite() || cross_len <= 1e-6 {
            continue;
        }
        let axis_model = [
            cross_model[0] / cross_len,
            cross_model[1] / cross_len,
            cross_model[2] / cross_len,
        ];
        // Map model-space rotation axis into parent's local frame (`axis_model * R_parent^T`).
        let axis_parent_raw = [
            parent_model.rows[0][0] * axis_model[0]
                + parent_model.rows[0][1] * axis_model[1]
                + parent_model.rows[0][2] * axis_model[2],
            parent_model.rows[1][0] * axis_model[0]
                + parent_model.rows[1][1] * axis_model[1]
                + parent_model.rows[1][2] * axis_model[2],
            parent_model.rows[2][0] * axis_model[0]
                + parent_model.rows[2][1] * axis_model[1]
                + parent_model.rows[2][2] * axis_model[2],
        ];
        let ap_len = sqrt_f64(
            axis_parent_raw[0] * axis_parent_raw[0]
                + axis_parent_raw[1] * axis_parent_raw[1]
                + axis_parent_raw[2] * axis_parent_raw[2],
        );
        if !ap_len.is_finite() || ap_len <= 1e-6 {
            continue;
        }
        let axis_parent = [
            axis_parent_raw[0] / ap_len,
            axis_parent_raw[1] / ap_len,
            axis_parent_raw[2] / ap_len,
        ];
        let half = effective_rad * 0.5;
        let s = sin_f64(half);
        let c = cos_f64(half);
        let q_delta = [
            axis_parent[0] * s,
            axis_parent[1] * s,
            axis_parent[2] * s,
            c,
        ];
        // In UE3 row-vector convention (`anim::math::affine` uses active transpose), rotating a bone's
        // model vector around `axis_parent` by `effective_rad` corresponds to `q_delta_row` = conjugate
        // or premultiply depending on handedness. Let's verify sign explicitly: `apply_wheel_spin_to_pose`
        // uses `quat_mul(q_spin, local.rotation)`. Wait: check whether `q_delta` moves `cur_dir` closer
        // to `desired_dir`, and pick the sign that increases dot product with `desired_dir`!
        let cand_pos = normalize(mul(q_delta, locals[bone_idx].rotation));
        let cand_neg = normalize(mul(
            [-q_delta[0], -q_delta[1], -q_delta[2], q_delta[3]],
            locals[bone_idx].rotation,
        ));
        let score = |q: Option<Quat>| -> f64 {
            let Some(q) = q else {
                return f64::NEG_INFINITY;
            };
            let Some(la) = affine(q, locals[bone_idx].translation) else {
                return f64::NEG_INFINITY;
            };
            let bm = la.then(&parent_model);
            let d = [
                local_axis[0] * bm.rows[0][0]
                    + local_axis[1] * bm.rows[1][0]
                    + local_axis[2] * bm.rows[2][0],
                local_axis[0] * bm.rows[0][1]
                    + local_axis[1] * bm.rows[1][1]
                    + local_axis[2] * bm.rows[2][1],
                local_axis[0] * bm.rows[0][2]
                    + local_axis[1] * bm.rows[1][2]
                    + local_axis[2] * bm.rows[2][2],
            ];
            let l = sqrt_f64(d[0] * d[0] + d[1] * d[1] + d[2] * d[2]);
            if !l.is_finite() || l <= 1e-6 {
                return f64::NEG_INFINITY;
            }
            (d[0] * desired_dir[0] + d[1] * desired_dir[1] + d[2] * desired_dir[2]) / l
        };
        let best = if score(cand_pos) >= score(cand_neg) {
            cand_pos
        } else {
            cand_neg
        };
        if let Some(q_rot) = best
            && q_rot.iter().all(|v| v.is_finite())
        {
            locals[bone_idx].rotation = q_rot;
            applied += 1;
        }
    }
    applied
}
