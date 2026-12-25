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
