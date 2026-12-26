//! Owner: lane H7-ANIMTREE. An AnimTree as plain data: its nodes by export index, what each node does (its
//! [`Kind`], chosen from its class and the class's engine base), and the links to its children.
//!
//! **Which classes are evaluated, and why.** A node's class is matched first by name, then through its super-class
//! chain to an engine base class (the chain is read from the code packages; decision 56 lists it). A Willow or
//! Gearbox subclass whose only addition is *which* child is active (its selection rule is native and unread) is
//! evaluated by its base class's rule, with the selection given by the driver as a named input. A subclass that may
//! change *how* poses combine (its native part unread) is [`Kind::NotYet`].

use ow_core::OrderedMap;

/// A node's key: its export index in the file that holds the tree.
pub type NodeId = i32;

/// The named input a blend list's active child comes from (the native selection rules are not read).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Selector {
    /// `AnimNodeBlendByPosture`: standing, crouched, sprinting.
    Posture,
    /// `AnimNodeBlendByPhysics`: the pawn's physics mode, one child per mode.
    Physics,
    /// `WillowAnimNode_AimState`: idle, iron sights and two transitions.
    AimState,
    /// `WillowAnimNode_Falling`: pass through, start, idle, end.
    Falling,
    /// `WillowAnimNodeBlendInjured`: not injured, injured.
    Injured,
    /// `WillowAnimNodeBlendThirdPersonMenu`: not viewing, viewing the menu.
    Menu,
    /// `WillowAnimNode_Condition`: a flag object (its path); child 0 is FALSE, child 1 TRUE.
    Flag(String),
}

impl Selector {
    /// The input's name in [`super::Inputs::select`] (flags use their path in [`super::Inputs::flags`]).
    pub fn input_name(&self) -> &str {
        match self {
            Selector::Posture => "posture",
            Selector::Physics => "physics",
            Selector::AimState => "aim_state",
            Selector::Falling => "falling",
            Selector::Injured => "injured",
            Selector::Menu => "menu",
            Selector::Flag(path) => path,
        }
    }
}

/// What a node does.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub enum Kind {
    /// `AnimTree` / `WillowAnimTree`: its one child is the pose.
    Root,
    /// `AnimNodeSequence` and its subclass `WillowAnimNodeSequence`: plays one clip. `add_clip` is set for
    /// `WillowAnimNodeSequenceAdditiveBlend`, which plays a second, additive clip on top.
    Sequence(SequenceParams),
    /// An `AnimNodeBlendList` whose active child comes from a named input.
    List {
        selector: Selector,
        /// The node's own `BlendTime` where its class has one; otherwise the driver's default.
        blend_time: Option<f32>,
    },
    /// `AnimNodeBlendBySpeed`: the active child is the speed band of `constraints`.
    Speed {
        constraints: Vec<f32>,
        blend_up: f32,
        blend_down: f32,
    },
    /// `AnimNodeBlendDirectional` / `WillowAnimNodeBlendDirectional`: forward, backward, left, right by the move
    /// direction.
    Directional,
    /// `AnimNodeAdditiveBlending`: child 0 is the base, child 1 an additive delta at `Child2Weight`.
    Additive { child2_weight: f32 },
    /// `AnimNodeBlendPerBone`: child 1 replaces child 0 at `Child2Weight` on the branches starting at these bones.
    PerBone {
        branches: Vec<String>,
        child2_weight: f32,
    },
    /// `AnimNodeScaleRateBySpeed`: one child, played at `speed / base_speed`.
    ScaleRate { base_speed: f32 },
    /// `AnimNodeSlot` / `WillowAnimNodeSlot`: child 0 is the source; the other children are channels for one-shot
    /// clips the driver requests.
    Slot,
    /// `AnimNodeSpecialMoveBlend`: child 0 is the normal pose; a requested special move plays over it with the
    /// blend rules of `NATIVE_PHASELOCK_PRESENTATION.md` section 2.3.
    SpecialMove,
    /// A class whose rule is not read: named, counted, and passed through or refused at evaluation.
    NotYet { reason: &'static str },
}

impl Kind {
    pub fn is_not_yet(&self) -> bool {
        matches!(self, Kind::NotYet { .. })
    }
}

/// A sequence node's parameters, as the tree data (with the class defaults applied) gives them.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct SequenceParams {
    /// `AnimSeqName`; `None` for `None`.
    pub clip: Option<String>,
    /// `AddAnimSeqName` of `WillowAnimNodeSequenceAdditiveBlend`.
    pub add_clip: Option<String>,
    pub rate: f32,
    pub looping: bool,
    pub playing: bool,
    /// The stored `CurrentTime`: the node's time when the tree is made.
    pub start_time: f32,
    /// `WillowAnimNodeSequence.bAutoStart`: its script `OnInit` starts the clip (`PlayAnim` with the node's
    /// `bLooping` and `Rate`).
    pub auto_start: bool,
    /// `RootBoneOption` (three bytes, X Y Z) and `RootRotationOption` (three bytes): read and reported, not applied.
    pub root_bone_option: [u8; 3],
    pub root_rotation_option: [u8; 3],
}

impl SequenceParams {
    pub fn new(clip: Option<String>, rate: f32, looping: bool, playing: bool) -> Self {
        SequenceParams {
            clip,
            add_clip: None,
            rate,
            looping,
            playing,
            start_time: 0.0,
            auto_start: false,
            root_bone_option: [0; 3],
            root_rotation_option: [0; 3],
        }
    }
}

/// One child link (`AnimBlendChild`).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct Child {
    pub name: String,
    /// `None` for an empty link (a slot's free channel).
    pub node: Option<NodeId>,
    /// The stored `bIsAdditive`.
    pub additive: bool,
}

impl Child {
    pub fn new(name: impl Into<String>, node: Option<NodeId>) -> Self {
        Child {
            name: name.into(),
            node,
            additive: false,
        }
    }
}

/// One node.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct Node {
    /// Object path (the tree data's), for reports.
    pub path: String,
    /// Class path, such as `Engine.AnimNodeSequence`.
    pub class: String,
    /// `NodeName`, or empty.
    pub name: String,
    pub kind: Kind,
    pub children: Vec<Child>,
}

impl Node {
    pub fn new(
        path: impl Into<String>,
        class: impl Into<String>,
        kind: Kind,
        children: Vec<Child>,
    ) -> Self {
        Node {
            path: path.into(),
            class: class.into(),
            name: String::new(),
            kind,
            children,
        }
    }

    pub fn with_name(mut self, name: impl Into<String>) -> Self {
        self.name = name.into();
        self
    }
}

/// Local bone axis aimed at the look-at target (`Engine.Object.EAxis`: `AXIS_X = 1`, `AXIS_Y = 2`,
/// `AXIS_Z = 4`; observed on cooked `WillowSkelControl_LookAtActor`, **UNVERIFIED** in game).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LookAtAxis {
    #[default]
    X,
    Y,
    Z,
}

impl LookAtAxis {
    /// Decodes a UE3 `EAxis` byte (`1 = AXIS_X`, `2 = AXIS_Y`, `4 = AXIS_Z`).
    pub const fn from_ue3_byte(v: u8) -> Option<Self> {
        match v {
            1 => Some(Self::X),
            2 => Some(Self::Y),
            4 => Some(Self::Z),
            _ => None,
        }
    }

    /// Decodes a UE3 `EAxis` enum name (`"AXIS_X"`, `"AXIS_Y"`, `"AXIS_Z"`, ASCII case-insensitive).
    pub fn from_ue3_name(name: &str) -> Option<Self> {
        let leaf = name.rsplit(['.', ':']).next().unwrap_or(name).trim();
        if leaf.eq_ignore_ascii_case("AXIS_X") {
            Some(Self::X)
        } else if leaf.eq_ignore_ascii_case("AXIS_Y") {
            Some(Self::Y)
        } else if leaf.eq_ignore_ascii_case("AXIS_Z") {
            Some(Self::Z)
        } else {
            None
        }
    }

    /// Unit vector along this local bone axis, negated when `invert` is `true`.
    pub const fn unit_vec(self, invert: bool) -> [f64; 3] {
        let s = if invert { -1.0 } else { 1.0 };
        match self {
            Self::X => [s, 0.0, 0.0],
            Self::Y => [0.0, s, 0.0],
            Self::Z => [0.0, 0.0, s],
        }
    }
}

/// Cooked parameters of an `Engine.SkelControlLookAt` / `WillowGame.WillowSkelControl_LookAtActor`
/// skeletal control (`Neck`, `Head`, `lEye`, `rEye`, `Bone_Body`, `Bone_Lens`, etc.;
/// **UNVERIFIED** in the running game).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct SkelControlLookAtSpec {
    pub bone: String,
    pub class: String,
    pub path: String,
    pub look_at_axis: LookAtAxis,
    pub invert_look_at_axis: bool,
    /// Optional local up axis kept aligned with model `+Z` when [`Self::define_up_axis`] is `true`
    /// (`UpAxis` / `bDefineUpAxis` / `bInvertUpAxis`; observed on cooked
    /// `WillowSkelControl_LookAtActor`, **UNVERIFIED** in game).
    pub up_axis: LookAtAxis,
    pub define_up_axis: bool,
    pub invert_up_axis: bool,
    /// When `true` (`bLimitBasedOnRefPose`, UE3 default `true`), angular dead-zone and clamp cones
    /// are measured relative to the bone's reference/bind pose in parent space rather than its
    /// animated pose (**UNVERIFIED** in game).
    pub limit_based_on_ref_pose: bool,
    /// Per-axis local rotation enables (`bAllowRotationX/Y/Z`, UE3 default `true`).
    pub allow_rotation_x: bool,
    pub allow_rotation_y: bool,
    pub allow_rotation_z: bool,
    /// Dead-zone cone half-angle in degrees (`DeadZoneAngle`; no rotation inside this cone).
    pub dead_zone_angle_deg: f32,
    /// Inner maximum deflection angle in degrees (`MaxAngle`, clamped to `0.0..=180.0`).
    pub max_angle_deg: f32,
    /// Outer cutoff angle in degrees (`OuterMaxAngle`; when `disable_beyond_limit` is true, targets
    /// beyond `max(max_angle_deg, outer_max_angle_deg)` smoothly decay out instead of snapping).
    pub outer_max_angle_deg: f32,
    pub enable_limit: bool,
    pub disable_beyond_limit: bool,
    /// Control blend weight (`ControlStrength`, clamped to `0.0..=1.0`).
    pub control_strength: f32,
    /// Target smoothing rate (`TargetLocationInterpSpeed`).
    pub target_interp_speed: f32,
    /// Blend-out time (seconds) when a target exits the outer limit cone (`OutOfRangeBlendTime`).
    pub out_of_range_blend_time_sec: f32,
    /// Blend-in time (seconds) (`BlendInTime`).
    pub blend_in_time_sec: f32,
    /// Blend-out time (seconds) (`BlendOutTime`).
    pub blend_out_time_sec: f32,
}

impl SkelControlLookAtSpec {
    /// Builds a validated `SkelControlLookAtSpec` with standard UE3 `Engine.SkelControlLookAt`
    /// defaults (`LookAtAxis = AXIS_X`, `UpAxis = AXIS_Z`, `bDefineUpAxis = false`,
    /// `bLimitBasedOnRefPose = true`, `dead_zone = 0`, `max = 90`, `outer_max = 90`,
    /// `strength = 1.0`).
    pub fn new(
        bone: impl Into<String>,
        class: impl Into<String>,
        path: impl Into<String>,
    ) -> Self {
        Self {
            bone: bone.into(),
            class: class.into(),
            path: path.into(),
            look_at_axis: LookAtAxis::X,
            invert_look_at_axis: false,
            up_axis: LookAtAxis::Z,
            define_up_axis: false,
            invert_up_axis: false,
            limit_based_on_ref_pose: true,
            allow_rotation_x: true,
            allow_rotation_y: true,
            allow_rotation_z: true,
            dead_zone_angle_deg: 0.0,
            max_angle_deg: 90.0,
            outer_max_angle_deg: 90.0,
            enable_limit: true,
            disable_beyond_limit: true,
            control_strength: 1.0,
            target_interp_speed: 10.0,
            out_of_range_blend_time_sec: 0.33,
            blend_in_time_sec: 0.33,
            blend_out_time_sec: 0.33,
        }
    }

    /// Sanitizes all float limits/strengths to finite bounded ranges.
    pub fn sanitized(mut self) -> Self {
        self.dead_zone_angle_deg = if self.dead_zone_angle_deg.is_finite() {
            self.dead_zone_angle_deg.clamp(0.0, 180.0)
        } else {
            0.0
        };
        self.max_angle_deg = if self.max_angle_deg.is_finite() {
            self.max_angle_deg.clamp(0.0, 180.0)
        } else {
            90.0
        };
        self.outer_max_angle_deg = if self.outer_max_angle_deg.is_finite() {
            self.outer_max_angle_deg.clamp(0.0, 180.0)
        } else {
            self.max_angle_deg
        };
        self.control_strength = if self.control_strength.is_finite() {
            self.control_strength.clamp(0.0, 1.0)
        } else {
            1.0
        };
        self.target_interp_speed = if self.target_interp_speed.is_finite() && self.target_interp_speed >= 0.0 {
            self.target_interp_speed.min(100.0)
        } else {
            10.0
        };
        self.out_of_range_blend_time_sec = if self.out_of_range_blend_time_sec.is_finite()
            && self.out_of_range_blend_time_sec >= 0.0
        {
            self.out_of_range_blend_time_sec.min(10.0)
        } else {
            0.33
        };
        self.blend_in_time_sec =
            if self.blend_in_time_sec.is_finite() && self.blend_in_time_sec >= 0.0 {
                self.blend_in_time_sec.min(10.0)
            } else {
                0.33
            };
        self.blend_out_time_sec =
            if self.blend_out_time_sec.is_finite() && self.blend_out_time_sec >= 0.0 {
                self.blend_out_time_sec.min(10.0)
            } else {
                0.33
            };
        self
    }
}

/// A skeletal control named by the tree (`SkelControlLists`): counted and reported, not applied.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct SkelControl {
    pub bone: String,
    pub class: String,
    pub path: String,
}

/// A whole tree, nodes in export-index order.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct TreeDef {
    /// The tree's object path.
    pub path: String,
    /// The file the store took it from.
    pub file: String,
    pub root: NodeId,
    pub nodes: OrderedMap<NodeId, Node>,
    pub skel_controls: Vec<SkelControl>,
    /// Decoded `SkelControlLookAt` / `WillowSkelControl_LookAtActor` bone look-at controls
    /// evaluated after the node blend graph when [`super::Inputs::look_at_target_model_uu`] is set
    /// (**UNVERIFIED** in game).
    pub look_at_controls: Vec<SkelControlLookAtSpec>,
    /// Node classes the tree names but whose object is not a node (none expected); kept for the report.
    pub notes: Vec<String>,
}

impl TreeDef {
    pub fn new(path: impl Into<String>, root: NodeId, nodes: OrderedMap<NodeId, Node>) -> Self {
        TreeDef {
            path: path.into(),
            file: String::new(),
            root,
            nodes,
            skel_controls: Vec::new(),
            look_at_controls: Vec::new(),
            notes: Vec::new(),
        }
    }

    /// Empty placeholder tree (used when arms are driven procedurally without UModel `.psa` clips).
    pub fn empty(path: impl Into<String>) -> Self {
        TreeDef::new(path, 0, OrderedMap::new())
    }

    /// Finds the first `Kind::Slot` or `Kind::SpecialMove` node matching `name` (by `NodeName` or export path tail),
    /// in deterministic export-index order.
    pub fn find_slot_node(&self, name: &str) -> Option<(NodeId, &Node)> {
        self.nodes.iter().find_map(|(id, n)| {
            let short = n.path.rsplit('.').next().unwrap_or(&n.path);
            let named = n.name == name || short == name;
            (named && matches!(n.kind, Kind::Slot | Kind::SpecialMove)).then_some((*id, n))
        })
    }

    /// Finds the first `Kind::SpecialMove` (when `special_move` is true) or `Kind::Slot` (when false) node, in
    /// deterministic export-index order.
    pub fn first_slot_node(&self, special_move: bool) -> Option<(NodeId, &Node)> {
        self.nodes.iter().find_map(|(id, n)| {
            let matches_kind = if special_move {
                matches!(n.kind, Kind::SpecialMove)
            } else {
                matches!(n.kind, Kind::Slot)
            };
            matches_kind.then_some((*id, n))
        })
    }
}

// --- Wave 15: Boss Intro & Taunt Choreo Animation State Hooks (UNVERIFIED) ---

/// First-hour named bosses with dedicated choreography animation state hooks
/// (**UNVERIFIED** clean-room host timings and pose profiles).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum FirstHourBossKind {
    #[default]
    KnuckleDragger,
    BoomBewm,
    CaptainFlynt,
    SavageLee,
    Boll,
}

impl FirstHourBossKind {
    /// All first-hour bosses in canonical progression order.
    pub const ALL: [Self; 5] = [
        Self::KnuckleDragger,
        Self::BoomBewm,
        Self::CaptainFlynt,
        Self::SavageLee,
        Self::Boll,
    ];

    /// Human-readable boss identifier for diagnostics and telemetry.
    pub const fn display_name(self) -> &'static str {
        match self {
            Self::KnuckleDragger => "Knuckle Dragger",
            Self::BoomBewm => "Boom Bewm",
            Self::CaptainFlynt => "Captain Flynt",
            Self::SavageLee => "Savage Lee",
            Self::Boll => "Boll",
        }
    }

    /// Nominal intro roar duration in seconds (**UNVERIFIED** host tuning).
    pub const fn intro_duration_s(self) -> f32 {
        match self {
            Self::KnuckleDragger => 1.80,
            Self::BoomBewm => 1.65,
            Self::CaptainFlynt => 2.10,
            Self::SavageLee => 1.50,
            Self::Boll => 1.45,
        }
    }

    /// Nominal phase-transition taunt duration in seconds (**UNVERIFIED** host tuning).
    pub const fn taunt_duration_s(self) -> f32 {
        match self {
            Self::KnuckleDragger => 1.25,
            Self::BoomBewm => 1.35,
            Self::CaptainFlynt => 1.55,
            Self::SavageLee => 1.15,
            Self::Boll => 1.20,
        }
    }

    /// Nominal stagger-recovery duration in seconds (**UNVERIFIED** host tuning).
    pub const fn stagger_recover_duration_s(self) -> f32 {
        match self {
            Self::KnuckleDragger => 0.90,
            Self::BoomBewm => 0.85,
            Self::CaptainFlynt => 0.95,
            Self::SavageLee => 0.80,
            Self::Boll => 0.85,
        }
    }
}

/// High-level choreography pose state for first-hour bosses
/// (**UNVERIFIED** clean-room host state machine).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum BossChoreoAnimState {
    #[default]
    Idle,
    IntroRoar,
    PhaseTaunt,
    StaggerRecover,
    Defeated,
}

impl BossChoreoAnimState {
    /// All boss choreography states in fixed weight-array order.
    pub const ALL: [Self; 5] = [
        Self::Idle,
        Self::IntroRoar,
        Self::PhaseTaunt,
        Self::StaggerRecover,
        Self::Defeated,
    ];

    /// Fixed index (`0..5`) into [`BossChoreoWeights`].
    pub const fn index(self) -> usize {
        match self {
            Self::Idle => 0,
            Self::IntroRoar => 1,
            Self::PhaseTaunt => 2,
            Self::StaggerRecover => 3,
            Self::Defeated => 4,
        }
    }

    /// Whether this state loops until transitioned out.
    pub const fn is_looping(self) -> bool {
        matches!(self, Self::Idle)
    }

    /// Whether this state is terminal (ignores further transitions until `reset()`).
    pub const fn is_terminal(self) -> bool {
        matches!(self, Self::Defeated)
    }

    /// Default crossfade duration in seconds when blending into this state
    /// (**UNVERIFIED** host tuning).
    pub const fn default_crossfade_s(self) -> f32 {
        match self {
            Self::Idle => 0.20,
            Self::IntroRoar => 0.14,
            Self::PhaseTaunt => 0.16,
            Self::StaggerRecover => 0.12,
            Self::Defeated => 0.18,
        }
    }

    /// Lowercase substring hints for matching cooked boss `AnimSequence` clips
    /// (**UNVERIFIED** host mapping).
    pub const fn clip_hints(self) -> &'static [&'static str] {
        match self {
            Self::Idle => &["idle_combat", "idle"],
            Self::IntroRoar => &["roar", "intro", "chestbeat", "taunt"],
            Self::PhaseTaunt => &["taunt", "roar", "shout", "laugh"],
            Self::StaggerRecover => &["stagger_recover", "recover", "stagger", "flinch"],
            Self::Defeated => &["death", "die", "collapse", "defeat"],
        }
    }
}

/// Normalized per-state crossfade weights for [`BossChoreoAnimState`], always finite,
/// non-negative, and summing to `1.0` (**UNVERIFIED** host blending).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BossChoreoWeights {
    pub idle: f32,
    pub intro_roar: f32,
    pub phase_taunt: f32,
    pub stagger_recover: f32,
    pub defeated: f32,
}

impl Default for BossChoreoWeights {
    fn default() -> Self {
        Self::one_hot(BossChoreoAnimState::Idle)
    }
}

impl BossChoreoWeights {
    /// Returns exact one-hot weights for `state`.
    pub const fn one_hot(state: BossChoreoAnimState) -> Self {
        match state {
            BossChoreoAnimState::Idle => Self {
                idle: 1.0,
                intro_roar: 0.0,
                phase_taunt: 0.0,
                stagger_recover: 0.0,
                defeated: 0.0,
            },
            BossChoreoAnimState::IntroRoar => Self {
                idle: 0.0,
                intro_roar: 1.0,
                phase_taunt: 0.0,
                stagger_recover: 0.0,
                defeated: 0.0,
            },
            BossChoreoAnimState::PhaseTaunt => Self {
                idle: 0.0,
                intro_roar: 0.0,
                phase_taunt: 1.0,
                stagger_recover: 0.0,
                defeated: 0.0,
            },
            BossChoreoAnimState::StaggerRecover => Self {
                idle: 0.0,
                intro_roar: 0.0,
                phase_taunt: 0.0,
                stagger_recover: 1.0,
                defeated: 0.0,
            },
            BossChoreoAnimState::Defeated => Self {
                idle: 0.0,
                intro_roar: 0.0,
                phase_taunt: 0.0,
                stagger_recover: 0.0,
                defeated: 1.0,
            },
        }
    }

    /// Returns the weight for a specific [`BossChoreoAnimState`].
    pub const fn weight(self, state: BossChoreoAnimState) -> f32 {
        match state {
            BossChoreoAnimState::Idle => self.idle,
            BossChoreoAnimState::IntroRoar => self.intro_roar,
            BossChoreoAnimState::PhaseTaunt => self.phase_taunt,
            BossChoreoAnimState::StaggerRecover => self.stagger_recover,
            BossChoreoAnimState::Defeated => self.defeated,
        }
    }

    /// Returns all five weights in [`BossChoreoAnimState::ALL`] order.
    pub const fn as_array(self) -> [f32; 5] {
        [
            self.idle,
            self.intro_roar,
            self.phase_taunt,
            self.stagger_recover,
            self.defeated,
        ]
    }

    /// Returns the sum of all five weights (always ~`1.0` when produced by [`BossChoreoBlendState`]).
    pub fn sum(self) -> f32 {
        self.idle + self.intro_roar + self.phase_taunt + self.stagger_recover + self.defeated
    }

    /// Returns the state with the highest blend weight (deterministic tie-break by enum order).
    pub fn dominant(self) -> BossChoreoAnimState {
        let arr = self.as_array();
        let mut best_idx = 0usize;
        let mut best_val = arr[0];
        for (i, &w) in arr.iter().enumerate().skip(1) {
            if w > best_val {
                best_val = w;
                best_idx = i;
            }
        }
        BossChoreoAnimState::ALL[best_idx]
    }

    fn from_normalized_f64(raw: [f64; 5]) -> Self {
        let clean = |v: f64| if v.is_finite() && v > 0.0 { v } else { 0.0 };
        let c = [clean(raw[0]), clean(raw[1]), clean(raw[2]), clean(raw[3]), clean(raw[4])];
        let total = c[0] + c[1] + c[2] + c[3] + c[4];
        if !total.is_finite() || total <= 1e-12 {
            return Self::default();
        }
        Self {
            idle: (c[0] / total) as f32,
            intro_roar: (c[1] / total) as f32,
            phase_taunt: (c[2] / total) as f32,
            stagger_recover: (c[3] / total) as f32,
            defeated: (c[4] / total) as f32,
        }
    }
}

/// Frame-rate-independent boss choreography crossfade controller for first-hour bosses
/// (**UNVERIFIED** clean-room host state machine).
///
/// Guarantees finite, non-negative, unit-sum [`BossChoreoWeights`] under arbitrary `dt_sec`
/// including `0.0`, negative, `NaN`, and `Inf`.
#[derive(Debug, Clone, PartialEq)]
pub struct BossChoreoBlendState {
    boss: FirstHourBossKind,
    target: BossChoreoAnimState,
    raw_weights: [f64; 5],
    weights: BossChoreoWeights,
    crossfade_s: f32,
    time_in_state_s: f32,
}

impl BossChoreoBlendState {
    /// Creates a new boss choreography blender starting in [`BossChoreoAnimState::Idle`] with
    /// weight `1.0`.
    pub fn new(boss: FirstHourBossKind) -> Self {
        Self {
            boss,
            target: BossChoreoAnimState::Idle,
            raw_weights: [1.0, 0.0, 0.0, 0.0, 0.0],
            weights: BossChoreoWeights::one_hot(BossChoreoAnimState::Idle),
            crossfade_s: BossChoreoAnimState::Idle.default_crossfade_s(),
            time_in_state_s: 0.0,
        }
    }

    /// Requests a transition to `next` using `next.default_crossfade_s()`. Returns `false` if
    /// already in terminal [`BossChoreoAnimState::Defeated`] or already targeting `next`.
    pub fn transition_to(&mut self, next: BossChoreoAnimState) -> bool {
        self.transition_with_crossfade(next, next.default_crossfade_s())
    }

    /// Requests a transition to `next` with an explicit finite non-negative `crossfade_s`.
    /// Passing `0.0` snaps weights immediately to `next`.
    pub fn transition_with_crossfade(&mut self, next: BossChoreoAnimState, crossfade_s: f32) -> bool {
        if self.target.is_terminal() && next != BossChoreoAnimState::Defeated {
            return false;
        }
        if self.target == next {
            return false;
        }
        let fade = if crossfade_s.is_finite() && crossfade_s >= 0.0 {
            crossfade_s.min(5.0)
        } else {
            next.default_crossfade_s()
        };
        self.target = next;
        self.crossfade_s = fade;
        self.time_in_state_s = 0.0;
        if fade <= 1e-6 {
            self.raw_weights = [0.0; 5];
            self.raw_weights[next.index()] = 1.0;
            self.weights = BossChoreoWeights::one_hot(next);
        }
        true
    }

    /// Advances crossfade weights by `dt_sec` seconds (ignoring non-finite or non-positive dt;
    /// clamping hitch steps to `10.0 s`) and returns the normalized [`BossChoreoWeights`].
    pub fn tick(&mut self, dt_sec: f32) -> BossChoreoWeights {
        if !(dt_sec.is_finite() && dt_sec > 0.0) {
            return self.weights;
        }
        let dt = f64::from(dt_sec.min(10.0));
        self.time_in_state_s = (self.time_in_state_s + dt as f32).min(1.0e5);
        let target_idx = self.target.index();
        if self.crossfade_s <= 1e-6 {
            self.raw_weights = [0.0; 5];
            self.raw_weights[target_idx] = 1.0;
        } else {
            let step = (dt / f64::from(self.crossfade_s)).clamp(0.0, 1.0);
            for (i, w) in self.raw_weights.iter_mut().enumerate() {
                let goal = if i == target_idx { 1.0 } else { 0.0 };
                let prev = if w.is_finite() { (*w).clamp(0.0, 1.0) } else { 0.0 };
                *w = if prev < goal {
                    (prev + step).min(goal)
                } else {
                    (prev - step).max(goal)
                };
            }
        }
        self.weights = BossChoreoWeights::from_normalized_f64(self.raw_weights);
        self.weights
    }

    /// Returns the boss archetype this controller belongs to.
    pub const fn boss(&self) -> FirstHourBossKind {
        self.boss
    }

    /// Returns the currently targeted choreography state.
    pub const fn current_target(&self) -> BossChoreoAnimState {
        self.target
    }

    /// Returns the current normalized crossfade weights.
    pub const fn weights(&self) -> BossChoreoWeights {
        self.weights
    }

    /// Elapsed seconds spent in the current target state.
    pub const fn time_in_state_s(&self) -> f32 {
        self.time_in_state_s
    }

    /// Nominal duration in seconds for the current state (if timed).
    pub const fn nominal_state_duration_s(&self) -> Option<f32> {
        match self.target {
            BossChoreoAnimState::Idle | BossChoreoAnimState::Defeated => None,
            BossChoreoAnimState::IntroRoar => Some(self.boss.intro_duration_s()),
            BossChoreoAnimState::PhaseTaunt => Some(self.boss.taunt_duration_s()),
            BossChoreoAnimState::StaggerRecover => Some(self.boss.stagger_recover_duration_s()),
        }
    }

    /// Resets the blender back to [`BossChoreoAnimState::Idle`] with weight `1.0`.
    pub fn reset(&mut self) {
        self.target = BossChoreoAnimState::Idle;
        self.raw_weights = [1.0, 0.0, 0.0, 0.0, 0.0];
        self.weights = BossChoreoWeights::one_hot(BossChoreoAnimState::Idle);
        self.crossfade_s = BossChoreoAnimState::Idle.default_crossfade_s();
        self.time_in_state_s = 0.0;
    }
}
