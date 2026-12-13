//! Owner: lane H-PAWNS (part 1). Third-person skinned pawns in the host: a pawn archetype's mesh, AnimSets and
//! AnimTree read through the definition store, the mesh and clips from UModel's ActorX exports under `local/` (as
//! H6 stage 1), posed by H7's AnimTree idle, skinned by H6-SKIN's GPU path, and drawn as world objects: lit by the
//! scene's `Lighting` and depth-tested inside the scene pass (`crate::render::SceneRenderer::encode_with`).
//!
//! AI-assisted (Claude Code; enemy combat clip selection and crossfading extended by Antigravity / Gemini).
//! Decision: `docs/decisions/2026-11/2026-11-16-77-*`.
//!
//! **What is read** (all from the archetype, class defaults applied by the store): the pawn's `Mesh` component; from
//! it `SkeletalMesh`, `AnimSets`, `AnimTreeTemplate`, and its `Translation`, `Rotation`, `Scale` and `Scale3D`, which
//! place the mesh relative to the pawn ([`PawnDef`]).
//!
//! **Placement and dynamic sync.** The caller gives the pawn's location and yaw (`--pawn`), or the loaded world gives
//! placed pawns' `Location` and `Rotation` after each tick (lane H-WORLD, [`PawnLayer::place_world`]; dynamic spawn,
//! despawn, role/pose/visibility updates and deterministic `world_path` ordering go through [`PawnLayer::sync_world`]
//! and [`PawnLayer::sync_snapshots`]; the look is read from the placed actor's archetype, [`load_archetype`]: that the
//! placed actor does not override its archetype's mesh component is UNVERIFIED). The mesh's world transform is the
//! component's, then the actor's (`crate::frame::component_to_world`, H3's composition, the one confirmed against the
//! running engine for static components). Applying it to a pawn's skeletal component is UNVERIFIED.
//!
//! **Pose and visibility.** Alive pawns drive the tree with `physics = 1` and `injured = 0` (as H7's report drives
//! Maya's body tree); downed pawns ([`PawnPoseState::Downed`]) set `injured = 1` for `WillowAnimNodeBlendInjured`
//! (**UNVERIFIED**); dead pawns ([`PawnPoseState::Dead`]) freeze their last evaluated pose and are hidden or kept
//! frozen according to [`DeadVisibility`] (**UNVERIFIED**). Every `NotYet` node is passed to its first child and
//! counted ([`PawnCensus`]). The clock is H6-SKIN's: step-sized chunks of the host's frame-time clock
//! (`super::arms::whole_steps`), shared by all pawns.
//!
//! **Look.** A flat colour per pawn (a host choice; H8 owns materials), the scene's sun and sky by the scene
//! shader's rule, no light map (UE3 lights dynamic actors with light environments, not read). Depth-tested and
//! depth-writing with the scene's opaque batches, before its blended ones.

use std::path::PathBuf;
use std::time::Duration;

use ow_assets::animation::read_psa_file;
use ow_assets::skeletal::{
    Bone, BoneTransform, Influence, SkeletalMesh, SkinSection, SkinVertex, read_psk_file,
};
use ow_core::units::Rotator;
use ow_core::{DetMap, ObjectPath, OrderedMap};
use ow_defs::DefStore;
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{ObjRef, PropAddr};
use ow_object::value::Value;

use super::arms::whole_steps;
use super::gpu::{SkinnedMesh, bind_normals};
use super::math::nlerp;
use super::pose::{Local, Pose, Skeleton, Wrap};
use super::skin::skin_matrices;
use super::tree::eval::DriverState;
use super::tree::report::{library, locate};
use super::tree::{
    ClipLibrary, Driver, EvalError, Inputs, Kind, Node, TreeDef, Unsupported, load_tree,
};
use crate::frame::{Affine, Mat4, Placement, ToEngine};
use crate::render::Lighting;

/// A pawn this host knows how to draw: its archetype and the flat colour it is drawn in.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PawnKind {
    pub name: &'static str,
    pub archetype: &'static str,
    /// Linear RGB (a host choice).
    pub color: [f32; 3],
}

/// The kind of a pawn the loaded world placed (lane H-WORLD): its look is its archetype's, its colour a host choice.
pub const WORLD_KIND: PawnKind = PawnKind { name: "world", archetype: "", color: [0.46, 0.44, 0.38] };

/// Flat colour for a dynamically spawned enemy pawn (linear RGB, host choice, UNVERIFIED).
pub const ENEMY_KIND: PawnKind = PawnKind { name: "enemy", archetype: "", color: [0.62, 0.34, 0.24] };

/// Flat colour for a downed pawn (linear RGB, host choice, UNVERIFIED).
pub const DOWNED_KIND: PawnKind = PawnKind { name: "downed", archetype: "", color: [0.78, 0.30, 0.24] };

/// Flat colour for a loot-drop / pickup marker (linear RGB, host choice, UNVERIFIED).
pub const LOOT_MARKER_KIND: PawnKind = PawnKind { name: "loot_marker", archetype: "", color: [0.92, 0.76, 0.22] };

/// High-level role of a world pawn or pickup marker tracked by [`PawnLayer`].
///
/// Classification from class/archetype names is a labelled host heuristic (**UNVERIFIED** in the running game).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub enum PawnRole {
    /// Generic or player third-person pawn.
    #[default]
    Pawn,
    /// Hostile AI pawn (for example `WillowAIPawn` or enemy archetypes).
    Enemy,
    /// Downed / Fight For Your Life pawn.
    Downed,
    /// Loot-drop or world pickup marker (for example `WillowPickup`).
    LootMarker,
}

impl PawnRole {
    /// Classifies a world actor from its class and optional archetype path (host heuristic, **UNVERIFIED**).
    pub fn classify(class: &str, archetype: Option<&str>) -> PawnRole {
        let lower_class = class.to_ascii_lowercase();
        let lower_arch = archetype.unwrap_or("").to_ascii_lowercase();
        if lower_class.contains("pickup")
            || lower_class.contains("loot")
            || lower_arch.contains("pickup")
            || lower_arch.contains("loot")
        {
            PawnRole::LootMarker
        } else if lower_class.contains("aipawn")
            || lower_class.contains("enemy")
            || lower_arch.contains("aipawn")
            || lower_arch.contains("primalbeast")
        {
            PawnRole::Enemy
        } else {
            PawnRole::Pawn
        }
    }
}

/// Default crossfade duration in seconds when blending between enemy combat `AnimSequence` clips
/// (**UNVERIFIED** host stand-in).
pub const DEFAULT_ENEMY_CLIP_CROSSFADE_S: f32 = 0.15;

/// High-level skeletal combat clip category for enemy pawns (**UNVERIFIED** host mapping).
///
/// AI-assisted (Antigravity / Gemini). Maps enemy encounter combat phases onto real `.upk` / `.psa`
/// `AnimSequence` clips across Bullymong/PrimalBeast, Bandit/Psycho, and Loader naming conventions.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum EnemyAnimClipKind {
    #[default]
    Idle,
    Run,
    MeleeWindup,
    MeleeStrike,
    Leap,
    ThrowRock,
    HitStagger,
    PhaselockLifted,
    Death,
}

impl EnemyAnimClipKind {
    /// Whether this combat clip loops continuously (`Wrap::Loop`) or clamps at its final frame
    /// (`Wrap::Clamp`, notably [`Self::Death`]; **UNVERIFIED** host mapping).
    pub const fn is_looping(self) -> bool {
        matches!(self, Self::Idle | Self::Run | Self::PhaselockLifted)
    }

    /// Default crossfade duration in seconds when transitioning into this clip (**UNVERIFIED** host stand-in).
    pub const fn default_crossfade_s(self) -> f32 {
        match self {
            Self::HitStagger => 0.06,
            Self::MeleeStrike => 0.08,
            Self::Death => 0.10,
            Self::MeleeWindup | Self::Leap | Self::ThrowRock => 0.12,
            Self::Idle | Self::Run | Self::PhaselockLifted => DEFAULT_ENEMY_CLIP_CROSSFADE_S,
        }
    }
}

fn match_clip_patterns(
    lower_clips: &[String],
    patterns: &[&str],
    excludes: &[&str],
) -> Option<usize> {
    for pat in patterns {
        for (idx, name) in lower_clips.iter().enumerate() {
            if name.contains(pat) && !excludes.iter().any(|ex| name.contains(ex)) {
                return Some(idx);
            }
        }
    }
    None
}

fn select_enemy_clip_direct(kind: EnemyAnimClipKind, lower_clips: &[String]) -> Option<usize> {
    match kind {
        EnemyAnimClipKind::Idle => {
            let ex = [
                "leap_idle",
                "phaselock",
                "phase_lock",
                "downed",
                "death",
                "dead",
                "stagger",
                "flinch",
                "hit_react",
            ];
            match_clip_patterns(
                lower_clips,
                &[
                    "idle_combat",
                    "combat_idle",
                    "idle_alert",
                    "idle_unarmed",
                    "idle_stand",
                    "stand_idle",
                    "idle_var",
                    "idle_0",
                ],
                &ex,
            )
            .or_else(|| match_clip_patterns(lower_clips, &["idle", "stand", "alert", "ready"], &ex))
            .or_else(|| match_clip_patterns(lower_clips, &["idle"], &[]))
        }
        EnemyAnimClipKind::Run => {
            let ex = ["death", "dead", "phaselock", "phase_lock", "idle"];
            match_clip_patterns(
                lower_clips,
                &[
                    "run_f",
                    "run_fwd",
                    "run_forward",
                    "sprint_f",
                    "sprint",
                    "charge",
                    "gallop",
                    "lope",
                ],
                &ex,
            )
            .or_else(|| {
                match_clip_patterns(
                    lower_clips,
                    &["run", "chase", "jog", "move_f", "walk_f", "walk"],
                    &ex,
                )
            })
        }
        EnemyAnimClipKind::MeleeWindup => {
            let ex = ["leap", "throw", "rock", "death", "dead", "phaselock", "end"];
            match_clip_patterns(
                lower_clips,
                &[
                    "melee_windup",
                    "attack_windup",
                    "axe_windup",
                    "windup",
                    "melee_start",
                    "melee_prep",
                    "attack_start",
                    "swing_start",
                    "roar",
                ],
                &ex,
            )
            .or_else(|| {
                match_clip_patterns(
                    lower_clips,
                    &[
                        "attack_melee",
                        "melee",
                        "claw",
                        "swipe",
                        "punch",
                        "bash",
                        "axe",
                        "swing",
                        "grab",
                    ],
                    &ex,
                )
            })
        }
        EnemyAnimClipKind::MeleeStrike => {
            let ex = [
                "leap",
                "throw",
                "rock",
                "windup",
                "death",
                "dead",
                "phaselock",
                "phase_lock",
            ];
            match_clip_patterns(
                lower_clips,
                &[
                    "melee_strike",
                    "attack_melee",
                    "melee_hit",
                    "melee_swing",
                    "melee_bash",
                    "axe_swing",
                    "attack_swing",
                    "attack_claw",
                    "attack_swipe",
                    "attack_punch",
                    "attack_axe",
                    "attack_bash",
                    "attack_grab",
                    "melee_var",
                    "melee_r",
                    "melee_l",
                    "melee_a",
                    "melee_b",
                ],
                &ex,
            )
            .or_else(|| {
                match_clip_patterns(
                    lower_clips,
                    &[
                        "melee",
                        "strike",
                        "swipe",
                        "claw",
                        "punch",
                        "bash",
                        "slash",
                        "axe",
                        "grab",
                        "attack",
                    ],
                    &ex,
                )
            })
        }
        EnemyAnimClipKind::Leap => {
            let ex = ["death", "dead", "phaselock", "phase_lock"];
            match_clip_patterns(
                lower_clips,
                &[
                    "attack_leap",
                    "leap_start",
                    "leap_idle",
                    "leap_end",
                    "leap_attack",
                    "pounce",
                    "jump_attack",
                ],
                &ex,
            )
            .or_else(|| match_clip_patterns(lower_clips, &["leap", "lunge", "jump", "vault"], &ex))
        }
        EnemyAnimClipKind::ThrowRock => {
            let ex = ["death", "dead", "phaselock", "phase_lock", "hit_react"];
            match_clip_patterns(
                lower_clips,
                &[
                    "throwrock",
                    "throw_rock",
                    "attack_throw",
                    "rock_throw",
                    "throw_ice",
                    "throw_boulder",
                    "throw_grenade",
                    "hurl",
                ],
                &ex,
            )
            .or_else(|| {
                match_clip_patterns(
                    lower_clips,
                    &["throw", "toss", "lob", "ranged", "shoot", "fire"],
                    &ex,
                )
            })
        }
        EnemyAnimClipKind::HitStagger => {
            let ex = ["death", "dead", "melee_hit", "attack_hit"];
            match_clip_patterns(
                lower_clips,
                &[
                    "hit_stagger",
                    "hitstagger",
                    "hit_react",
                    "hitreact",
                    "flinch",
                    "stagger",
                    "recoil_hit",
                    "pain",
                ],
                &ex,
            )
            .or_else(|| {
                match_clip_patterns(
                    lower_clips,
                    &[
                        "hit_f",
                        "hit_head",
                        "hit_chest",
                        "hit_body",
                        "hit_heavy",
                        "hit_light",
                        "knockback",
                        "stun",
                        "hit",
                    ],
                    &ex,
                )
            })
        }
        EnemyAnimClipKind::PhaselockLifted => {
            let ex = ["death", "dead"];
            match_clip_patterns(
                lower_clips,
                &[
                    "phaselock",
                    "phase_lock",
                    "phased",
                    "siren_lift",
                    "levitate",
                    "suspended",
                ],
                &ex,
            )
            .or_else(|| {
                match_clip_patterns(
                    lower_clips,
                    &["lift", "float", "air_idle", "flail", "struggle", "hover"],
                    &ex,
                )
            })
        }
        EnemyAnimClipKind::Death => match_clip_patterns(
            lower_clips,
            &[
                "death_front",
                "death_back",
                "death_head",
                "death_crit",
                "death_shield",
                "death_var",
                "death_a",
                "death_b",
                "death_ragdoll",
                "death_collapse",
                "die_",
            ],
            &[],
        )
        .or_else(|| {
            match_clip_patterns(
                lower_clips,
                &["death", "die", "dead", "kill", "collapse", "fall_dead"],
                &[],
            )
        }),
    }
}

/// Deterministically selects the best matching `AnimSequence` clip index from `available_clips` for
/// `kind` across Bullymong/PrimalBeast, Bandit/Psycho, and Loader naming conventions (**UNVERIFIED**
/// host mapping).
///
/// Uses case-insensitive prioritized substring matching. When no clip matches `kind` directly, falls
/// back cleanly to an Idle clip if available, or returns `None` (bind-pose fallback) when neither
/// matches or `available_clips` is empty.
///
/// AI-assisted (Antigravity / Gemini).
pub fn select_enemy_clip_name(kind: EnemyAnimClipKind, available_clips: &[&str]) -> Option<usize> {
    if available_clips.is_empty() {
        return None;
    }
    let lower: Vec<String> = available_clips
        .iter()
        .map(|s| s.to_ascii_lowercase())
        .collect();
    select_enemy_clip_direct(kind, &lower).or_else(|| {
        if kind != EnemyAnimClipKind::Idle {
            select_enemy_clip_direct(EnemyAnimClipKind::Idle, &lower)
        } else {
            None
        }
    })
}

/// Canonical enemy clip names probed against [`ClipLibrary::find`] when a [`Pawn`] is assembled
/// via [`Pawn::from_parts`] without an explicit `.psa` clip list (**UNVERIFIED** host list).
const CANONICAL_ENEMY_CLIP_PROBES: &[&str] = &[
    "Idle",
    "Idle_Unarmed",
    "Idle_Combat",
    "Combat_Idle",
    "Run",
    "Run_F",
    "Run_Fwd",
    "Walk_F",
    "Attack_Melee",
    "Attack_Melee_Var1",
    "Melee_Windup",
    "Melee_Strike",
    "Attack_Leap_Start",
    "Attack_Leap_Idle",
    "Attack_Leap_End",
    "Leap_Start",
    "Leap_Idle",
    "Leap_End",
    "Attack_ThrowRock_var1",
    "Attack_ThrowRock_var4",
    "Hit_React",
    "Hit_Stagger",
    "Flinch",
    "PhaseLock_Loop",
    "Phase_Lock_Lift",
    "Death",
    "Death_Front",
    "Death_Shield",
    "Death_Var1",
];

fn sanitize_clip_time_s(t: f32) -> f32 {
    if t.is_finite() && t > 0.0 { t } else { 0.0 }
}

/// Pose and visibility state of a tracked pawn (**UNVERIFIED** host mapping for third-person AnimTree inputs
/// and direct enemy combat `AnimSequence` playback).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum PawnPoseState {
    /// Alive and active: AnimTree ticks normally (`physics = 1`, `injured = 0`), drawn.
    #[default]
    Alive,
    /// Downed / Fight For Your Life: AnimTree ticks with `injured = 1` (`WillowAnimNodeBlendInjured`), drawn.
    Downed,
    /// Dead: AnimTree playback freezes on the last evaluated pose (or bind pose if never ticked). Visibility is
    /// controlled by [`Pawn::visible`] / [`DeadVisibility`].
    Dead,
    /// Driven by a resolved enemy combat `AnimSequence` clip with deterministic playback time and smooth
    /// crossfade weighting (`clip_time_bits` holds sanitized non-negative finite `f32::to_bits`;
    /// **UNVERIFIED** host mapping).
    EnemyClip {
        enemy_clip: Option<EnemyAnimClipKind>,
        clip_time_bits: u32,
    },
}

impl PawnPoseState {
    /// Builds an enemy combat-clip pose state with sanitized non-negative finite `clip_time_s`
    /// (**UNVERIFIED** host mapping).
    pub fn from_enemy_clip(enemy_clip: Option<EnemyAnimClipKind>, clip_time_s: f32) -> Self {
        Self::EnemyClip {
            enemy_clip,
            clip_time_bits: sanitize_clip_time_s(clip_time_s).to_bits(),
        }
    }

    /// Returns a [`PawnPoseState::EnemyClip`] tracking `clip` at `clip_time_s` seconds
    /// (**UNVERIFIED** host mapping).
    pub fn with_enemy_clip(self, clip: EnemyAnimClipKind, clip_time_s: f32) -> Self {
        Self::from_enemy_clip(Some(clip), clip_time_s)
    }

    /// Active enemy combat clip override carried by this pose state, if any.
    pub const fn enemy_clip(self) -> Option<EnemyAnimClipKind> {
        match self {
            Self::EnemyClip { enemy_clip, .. } => enemy_clip,
            Self::Alive | Self::Downed | Self::Dead => None,
        }
    }

    /// Playback time in seconds carried by this pose state (`0.0` for non-clip states).
    pub fn clip_time_s(self) -> f32 {
        match self {
            Self::EnemyClip { clip_time_bits, .. } => sanitize_clip_time_s(f32::from_bits(clip_time_bits)),
            Self::Alive | Self::Downed | Self::Dead => 0.0,
        }
    }

    /// True when this pose state represents a dead or death-clip pawn.
    pub const fn is_dead(self) -> bool {
        matches!(
            self,
            Self::Dead
                | Self::EnemyClip {
                    enemy_clip: Some(EnemyAnimClipKind::Death),
                    ..
                }
        )
    }
}

/// Whether a pawn transitioning to [`PawnPoseState::Dead`] is hidden or kept visible in its frozen last pose.
/// Host choice (**UNVERIFIED**; ragdoll physics and corpse decay timers are not ported).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DeadVisibility {
    /// Hide dead pawns (skipped during skinning and drawing).
    #[default]
    Hide,
    /// Keep dead pawns visible in their frozen last pose.
    KeepFrozen,
}

/// One per-frame world actor snapshot fed into [`PawnLayer::sync_snapshots`].
///
/// Wraps [`crate::world::PawnActor`] with optional host-side role, pose state, and visibility override without
/// changing `crate::world::PawnActor`.
#[derive(Debug, Clone, PartialEq)]
pub struct WorldPawnSnapshot {
    pub actor: crate::world::PawnActor,
    pub role: PawnRole,
    pub pose_state: PawnPoseState,
    /// Explicit visibility override (`None` derives visibility from `pose_state` and the layer's [`DeadVisibility`]).
    pub visible: Option<bool>,
}

impl WorldPawnSnapshot {
    /// Builds a snapshot from a world [`crate::world::PawnActor`] with heuristic [`PawnRole`] and [`PawnPoseState::Alive`].
    pub fn from_actor(actor: crate::world::PawnActor) -> Self {
        let role = PawnRole::classify(&actor.class, actor.archetype.as_deref());
        WorldPawnSnapshot {
            actor,
            role,
            pose_state: PawnPoseState::Alive,
            visible: None,
        }
    }

    pub fn with_role(mut self, role: PawnRole) -> Self {
        self.role = role;
        self
    }

    pub fn with_pose_state(mut self, pose_state: PawnPoseState) -> Self {
        self.pose_state = pose_state;
        self
    }

    pub fn with_visible(mut self, visible: bool) -> Self {
        self.visible = Some(visible);
        self
    }

    /// Drives this snapshot with a resolved enemy combat `AnimSequence` clip and playback time
    /// (**UNVERIFIED** host mapping).
    pub fn with_enemy_clip(mut self, clip: EnemyAnimClipKind, clip_time_s: f32) -> Self {
        self.pose_state = PawnPoseState::from_enemy_clip(Some(clip), clip_time_s);
        self
    }

    /// Active enemy combat clip carried by [`Self::pose_state`], if any.
    pub fn enemy_clip(&self) -> Option<EnemyAnimClipKind> {
        self.pose_state.enemy_clip()
    }

    /// Playback time in seconds carried by [`Self::pose_state`].
    pub fn clip_time_s(&self) -> f32 {
        self.pose_state.clip_time_s()
    }
}

impl From<crate::world::PawnActor> for WorldPawnSnapshot {
    fn from(actor: crate::world::PawnActor) -> Self {
        WorldPawnSnapshot::from_actor(actor)
    }
}

/// Summary of one [`PawnLayer::sync_world`] / [`PawnLayer::sync_snapshots`] pass, all path lists in sorted order.
#[non_exhaustive]
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SyncReport {
    /// Paths of newly spawned world pawns added in this frame.
    pub spawned: Vec<String>,
    /// Paths of existing world pawns updated in this frame.
    pub updated: Vec<String>,
    /// Paths of world pawns removed because they were absent from the snapshot.
    pub despawned: Vec<String>,
    /// Paths skipped or kept at last placement because their snapshot location was not finite.
    pub invalid_placement: Vec<String>,
    /// Paths whose spawn callback returned an error: `(path, error)`.
    pub spawn_failed: Vec<(String, String)>,
    /// Duplicate snapshot entries ignored (first-wins per path).
    pub duplicates_ignored: usize,
}

/// The pawns `--pawn` names: the stock adult bullymong (the archetype the Phaselock work read: its balance names it)
/// and Maya's third-person body.
pub const KINDS: [PawnKind; 2] = [
    PawnKind {
        name: "bullymong",
        archetype: "GD_PrimalBeastAdult.Character.Pawn_PrimalBeastAdult",
        color: [0.50, 0.38, 0.26],
    },
    PawnKind {
        name: "maya",
        archetype: "GD_Siren_Streaming.Pawn_Siren",
        color: [0.42, 0.40, 0.46],
    },
];

/// The kind called `name`.
pub fn kind(name: &str) -> Option<PawnKind> {
    KINDS
        .iter()
        .copied()
        .find(|k| k.name.eq_ignore_ascii_case(name))
}

/// What a pawn archetype names for its look (module notes).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct PawnDef {
    pub archetype: String,
    pub component: String,
    pub mesh: String,
    pub anim_sets: Vec<String>,
    pub tree: String,
    /// The component's placement relative to the pawn.
    pub component_placement: Placement,
}

fn bad(what: &str, why: impl std::fmt::Display) -> String {
    format!("{what}: {why}")
}

/// Property `name` of `o`, or `None` where the class declares none.
fn read(space: &ObjectSpace, o: ObjRef, name: &str) -> Option<Value> {
    let class = space.heap.get(o).ok()?.class;
    let p = space.prop(class, name)?;
    space.read(o, PropAddr::scalar(p)).ok().cloned()
}

fn field<'v>(space: &ObjectSpace, v: &'v Value, name: &str) -> Option<&'v Value> {
    let s = v.as_struct()?;
    let layout = space.classes.struct_layout(s.ty)?;
    let (entry, _) = layout.field(space.names.find(name)?)?;
    s.fields.get(usize::try_from(entry).ok()?)
}

/// The object path of a loaded or referenced object (its export's path in its file).
fn path_of(defs: &DefStore, space: &ObjectSpace, o: ObjRef) -> Option<String> {
    match space.heap.get(o).ok()?.origin {
        Origin::Export { package, index } | Origin::Resource { package, index } => {
            defs.packages().get(package).path_of(index).ok()
        }
        _ => None,
    }
}

fn object(
    defs: &mut DefStore,
    space: &mut ObjectSpace,
    o: ObjRef,
    name: &str,
) -> Result<ObjRef, String> {
    match read(space, o, name) {
        Some(Value::Object(Some(r))) => {
            defs.ensure_loaded(space, r).map_err(|e| bad(name, e))?;
            Ok(r)
        }
        Some(Value::Object(None)) => Err(format!("{name} is None")),
        other => Err(format!(
            "{name} is {:?}, not an object",
            other.map(|v| v.kind_name())
        )),
    }
}

fn vector(
    space: &ObjectSpace,
    o: ObjRef,
    name: &str,
    default: [f32; 3],
) -> Result<[f32; 3], String> {
    let Some(v) = read(space, o, name) else {
        return Ok(default);
    };
    let mut out = [0.0f32; 3];
    for (slot, axis) in out.iter_mut().zip(["X", "Y", "Z"]) {
        *slot = match field(space, &v, axis) {
            Some(Value::Float(f)) if f.is_finite() => *f,
            _ => return Err(format!("{name}.{axis} is not a finite float")),
        };
    }
    Ok(out)
}

/// Reads `archetype`'s look through `defs` (module notes).
pub fn read_pawn(
    defs: &mut DefStore,
    space: &mut ObjectSpace,
    archetype: &str,
) -> Result<PawnDef, String> {
    let path =
        ObjectPath::parse(archetype).map_err(|_| format!("{archetype} is not an object path"))?;
    let pawn = defs
        .find(space, &path)
        .map_err(|e| bad(archetype, e))?
        .ok_or_else(|| format!("no package holds {archetype}"))?;
    let component = object(defs, space, pawn, "Mesh")?;
    let mesh = object(defs, space, component, "SkeletalMesh")?;
    let tree = object(defs, space, component, "AnimTreeTemplate")?;
    let mut anim_sets = Vec::new();
    if let Some(Value::Array(items)) = read(space, component, "AnimSets") {
        for item in items.iter() {
            if let Value::Object(Some(r)) = item {
                anim_sets.push(path_of(defs, space, *r).ok_or("an AnimSet has no export path")?);
            }
        }
    }
    let rotation = match read(space, component, "Rotation") {
        Some(v) => {
            let axis = |n: &str| match field(space, &v, n) {
                Some(Value::Int(i)) => Ok(*i),
                _ => Err(format!("Rotation.{n} is not an int")),
            };
            Rotator::new(axis("Pitch")?, axis("Yaw")?, axis("Roll")?)
        }
        None => Rotator::default(),
    };
    let scale = match read(space, component, "Scale") {
        Some(Value::Float(f)) if f.is_finite() => f,
        None => 1.0,
        _ => return Err("Scale is not a finite float".into()),
    };
    let component_placement = Placement::new(
        vector(space, component, "Translation", [0.0; 3])?,
        rotation,
        scale,
        vector(space, component, "Scale3D", [1.0; 3])?,
    );
    let name = |o| path_of(defs, space, o).unwrap_or_default();
    Ok(PawnDef {
        archetype: archetype.to_string(),
        component: name(component),
        mesh: name(mesh),
        anim_sets,
        tree: name(tree),
        component_placement,
    })
}

/// The tree's classes: evaluated nodes and `NotYet` ones (passed to their first child), by class.
#[non_exhaustive]
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PawnCensus {
    pub nodes: usize,
    pub evaluated: usize,
    pub not_yet: DetMap<String, usize>,
}

pub fn census(tree: &TreeDef) -> PawnCensus {
    let mut c = PawnCensus {
        nodes: tree.nodes.len(),
        ..PawnCensus::default()
    };
    for n in tree.nodes.values() {
        if matches!(n.kind, Kind::NotYet { .. }) {
            *c.not_yet.entry(n.class.clone()).or_insert(0) += 1;
        } else {
            c.evaluated += 1;
        }
    }
    c
}

/// One pawn, loaded: its look, its tree and clips, its role/pose/visibility state, and its driver state.
pub struct Pawn {
    pub kind: PawnKind,
    pub def: PawnDef,
    pub mesh: SkeletalMesh,
    pub skeleton: Skeleton,
    pub tree: TreeDef,
    pub clips: ClipLibrary,
    pub normals: Vec<[f32; 3]>,
    pub census: PawnCensus,
    /// Where the caller put it: location (uu) and rotation.
    pub actor: Placement,
    /// The world actor it stands for (its object path), when the loaded world placed it (lane H-WORLD).
    pub world_path: Option<String>,
    /// High-level role of this pawn or marker (host classification, UNVERIFIED).
    pub role: PawnRole,
    /// Current alive / downed / dead pose state (host mapping, UNVERIFIED).
    pub pose_state: PawnPoseState,
    /// Whether this pawn is skinned and drawn.
    pub visible: bool,
    state: Option<DriverState>,
    last_pose: Option<Pose>,
    /// `NotYet` nodes passed through, summed over the evaluations so far.
    pub passed_through: u64,
    available_clips: Vec<String>,
    enemy_clip: Option<EnemyAnimClipKind>,
    clip_time_s: f32,
    crossfade_from_pose: Option<Pose>,
    crossfade_elapsed_s: f32,
    crossfade_duration_s: f32,
    resolved_clip_name: Option<String>,
}

/// The driver's inputs for a pawn (module notes).
pub fn inputs() -> Inputs {
    let mut inputs = Inputs::default();
    inputs.select.insert("physics".into(), 1);
    inputs
}

/// The mesh's short name: the last part of its path (`Char_PrimalBeast.Mesh.Skel_PrimalBeast` -> `Skel_PrimalBeast`).
fn short(path: &str) -> &str {
    path.rsplit('.').next().unwrap_or(path)
}

/// Loads pawn `kind` at `actor` from the exports under `roots` and the store.
pub fn load(
    defs: &mut DefStore,
    space: &mut ObjectSpace,
    kind: PawnKind,
    roots: &[PathBuf],
    actor: Placement,
) -> Result<Pawn, String> {
    let def = read_pawn(defs, space, kind.archetype)?;
    load_def(defs, space, kind, def, roots, actor)
}

/// Loads the pawn the loaded world placed at `path` with archetype `archetype`, at `actor` (lane H-WORLD).
pub fn load_archetype(
    defs: &mut DefStore,
    space: &mut ObjectSpace,
    path: &str,
    archetype: &str,
    roots: &[PathBuf],
    actor: Placement,
) -> Result<Pawn, String> {
    let def = read_pawn(defs, space, archetype)?;
    let mut pawn = load_def(defs, space, WORLD_KIND, def, roots, actor)?;
    pawn.world_path = Some(path.to_string());
    Ok(pawn)
}

/// [`load`] from a look already read.
fn load_def(
    defs: &mut DefStore,
    space: &mut ObjectSpace,
    kind: PawnKind,
    def: PawnDef,
    roots: &[PathBuf],
    actor: Placement,
) -> Result<Pawn, String> {
    let mesh_file = locate(roots, &format!("SkeletalMesh3/{}.psk", short(&def.mesh)))
        .map_err(|e| e.to_string())?;
    let mesh = read_psk_file(&mesh_file).map_err(|e| bad(&def.mesh, e))?;
    let skeleton = Skeleton::new(&mesh).map_err(|e| bad(&def.mesh, e))?;
    let tree = load_tree(defs, space, &def.tree).map_err(|e| bad(&def.tree, e))?;
    let sets: Vec<&str> = def.anim_sets.iter().map(String::as_str).collect();
    let clips = library(defs, space, &mesh, &sets, roots).map_err(|e| e.to_string())?;
    let mut psa_clip_names = Vec::new();
    for path in &sets {
        let short_name = short(path);
        if let Ok(psa_path) = locate(roots, &format!("AnimSet/{short_name}.psa"))
            && let Ok(psa) = read_psa_file(&psa_path)
        {
            for seq in &psa.sequences {
                if !psa_clip_names.contains(&seq.name) {
                    psa_clip_names.push(seq.name.clone());
                }
            }
        }
    }
    let normals = bind_normals(&mesh);
    let mut pawn = Pawn::from_parts(kind, def, mesh, skeleton, tree, clips, normals, actor, None)?;
    if !psa_clip_names.is_empty() {
        pawn.set_available_clips(psa_clip_names);
    }
    Ok(pawn)
}

/// Builds a synthetic single-bone diamond marker [`Pawn`] for a loot drop or world pickup at `actor` (host stand-in,
/// **UNVERIFIED**; requires no UModel exports).
pub fn loot_marker_pawn(path: &str, actor: Placement) -> Result<Pawn, String> {
    let bones = vec![Bone::new(
        "Root",
        None,
        BoneTransform::new([0.0, 0.0, 0.0, 1.0], [0.0; 3]),
    )];
    let v = |p: [f32; 3], i: usize| SkinVertex::new(p, [0.0, 0.0], i, vec![Influence::new(0, 1.0)]);
    // 18 uu radius, 36 uu tall diamond marker centred above z = 0.
    let vertices = vec![
        v([0.0, 0.0, 36.0], 0),
        v([18.0, 0.0, 18.0], 1),
        v([0.0, 18.0, 18.0], 2),
        v([-18.0, 0.0, 18.0], 3),
        v([0.0, -18.0, 18.0], 4),
        v([0.0, 0.0, 0.0], 5),
    ];
    let indices = vec![
        0, 2, 1, 0, 3, 2, 0, 4, 3, 0, 1, 4, // upper pyramid
        5, 1, 2, 5, 2, 3, 5, 3, 4, 5, 4, 1, // lower pyramid
    ];
    let mesh = SkeletalMesh::new(
        bones,
        vertices,
        indices,
        vec![SkinSection::new(0, 0, 8)],
        vec!["LootMarkerMat".into()],
    );
    let skeleton = Skeleton::new(&mesh).map_err(|e| e.to_string())?;
    let mut nodes = OrderedMap::new();
    nodes.insert(1, Node::new("LootMarker.Root", "Engine.AnimTree", Kind::Root, Vec::new()));
    let tree = TreeDef::new("LootMarker.Tree", 1, nodes);
    let normals = bind_normals(&mesh);
    let def = PawnDef {
        archetype: "Host.LootMarker".into(),
        component: "Host.LootMarkerMesh".into(),
        mesh: "Host.LootMarkerMesh".into(),
        anim_sets: Vec::new(),
        tree: tree.path.clone(),
        component_placement: Placement::new([0.0; 3], Rotator::default(), 1.0, [1.0; 3]),
    };
    let mut pawn = Pawn::from_parts(
        LOOT_MARKER_KIND,
        def,
        mesh,
        skeleton,
        tree,
        ClipLibrary::new(),
        normals,
        actor,
        Some(path.to_string()),
    )?;
    pawn.role = PawnRole::LootMarker;
    Ok(pawn)
}

impl Pawn {
    /// Builds a [`Pawn`] directly from in-memory parts (used by [`load`], [`loot_marker_pawn`], and synthetic tests).
    /// Evaluates the tree once at load so a broken setup fails immediately.
    #[allow(clippy::too_many_arguments)]
    pub fn from_parts(
        kind: PawnKind,
        def: PawnDef,
        mesh: SkeletalMesh,
        skeleton: Skeleton,
        tree: TreeDef,
        clips: ClipLibrary,
        normals: Vec<[f32; 3]>,
        actor: Placement,
        world_path: Option<String>,
    ) -> Result<Pawn, String> {
        if normals.len() != mesh.vertices.len() {
            return Err("not one bind normal per vertex".into());
        }
        let census = census(&tree);
        let available_clips = discover_available_clips(&tree, &clips);
        let mut pawn = Pawn {
            kind,
            def,
            mesh,
            skeleton,
            tree,
            clips,
            normals,
            census,
            actor,
            world_path,
            role: PawnRole::Pawn,
            pose_state: PawnPoseState::Alive,
            visible: true,
            state: None,
            last_pose: None,
            passed_through: 0,
            available_clips,
            enemy_clip: None,
            clip_time_s: 0.0,
            crossfade_from_pose: None,
            crossfade_elapsed_s: 0.0,
            crossfade_duration_s: DEFAULT_ENEMY_CLIP_CROSSFADE_S,
            resolved_clip_name: None,
        };
        // Evaluate once at load, so a broken set-up fails here and not on the first frame.
        pawn.advance_steps(0, 0.0)?;
        Ok(pawn)
    }

    /// Registers the clip names available in [`Pawn::clips`] for deterministic [`select_enemy_clip_name`]
    /// lookup (preserving insertion order and deduplicating).
    pub fn set_available_clips(&mut self, names: Vec<String>) {
        let mut deduped = Vec::with_capacity(names.len());
        for name in names {
            if !name.is_empty() && !deduped.contains(&name) {
                deduped.push(name);
            }
        }
        self.available_clips = deduped;
        self.refresh_resolved_clip();
    }

    /// Builder variant of [`Pawn::set_available_clips`].
    pub fn with_available_clips(mut self, names: Vec<String>) -> Self {
        self.set_available_clips(names);
        self
    }

    /// Clip names currently known for deterministic enemy combat clip lookup.
    pub fn available_clips(&self) -> &[String] {
        &self.available_clips
    }

    /// Active enemy combat clip override, if any.
    pub fn enemy_clip(&self) -> Option<EnemyAnimClipKind> {
        self.enemy_clip
    }

    /// Current playback time in seconds for the active enemy combat clip.
    pub fn clip_time_s(&self) -> f32 {
        self.clip_time_s
    }

    /// Current smooth crossfade weight in `0.0..=1.0` (`1.0` once crossfade finishes or when not crossfading).
    pub fn crossfade_weight(&self) -> f32 {
        if self.crossfade_from_pose.is_none() || self.crossfade_duration_s <= 0.0 {
            return 1.0;
        }
        (self.crossfade_elapsed_s / self.crossfade_duration_s).clamp(0.0, 1.0)
    }

    /// The resolved `AnimSequence` clip name matched for the active [`EnemyAnimClipKind`], if any.
    pub fn resolved_clip_name(&self) -> Option<&str> {
        self.resolved_clip_name.as_deref()
    }

    /// Sets or clears the active enemy combat clip and playback time, starting a smooth pose crossfade
    /// whenever the clip kind changes (**UNVERIFIED** host mapping).
    pub fn set_enemy_clip(&mut self, clip: Option<EnemyAnimClipKind>, clip_time_s: f32) {
        let clean_time = sanitize_clip_time_s(clip_time_s);
        if self.enemy_clip != clip {
            if let Some(next_kind) = clip {
                self.crossfade_from_pose = self.last_pose.clone();
                self.crossfade_elapsed_s = 0.0;
                self.crossfade_duration_s = next_kind.default_crossfade_s();
            } else {
                self.crossfade_from_pose = None;
                self.crossfade_elapsed_s = 0.0;
            }
            self.enemy_clip = clip;
            self.refresh_resolved_clip();
        }
        self.clip_time_s = clean_time;
    }

    fn sync_enemy_clip_from_pose_state(&mut self, state: PawnPoseState) {
        match state {
            PawnPoseState::EnemyClip { enemy_clip, .. } => {
                let incoming_time = state.clip_time_s();
                if self.enemy_clip != enemy_clip {
                    self.set_enemy_clip(enemy_clip, incoming_time);
                } else if incoming_time > 0.0 {
                    self.clip_time_s = incoming_time;
                }
            }
            PawnPoseState::Alive | PawnPoseState::Downed | PawnPoseState::Dead => {
                if self.enemy_clip.is_some() {
                    self.set_enemy_clip(None, 0.0);
                }
            }
        }
    }

    fn refresh_resolved_clip(&mut self) {
        self.resolved_clip_name = self.enemy_clip.and_then(|kind| {
            let refs: Vec<&str> = self.available_clips.iter().map(String::as_str).collect();
            let idx = select_enemy_clip_name(kind, &refs)?;
            let name = self.available_clips.get(idx)?;
            self.clips.find(name).map(|_| name.clone())
        });
    }

    /// The AnimTree driver inputs derived from this pawn's current [`PawnPoseState`] and [`PawnRole`]
    /// (**UNVERIFIED** host mapping: `physics = 1`, `injured = 1` when downed, `0` otherwise).
    pub fn effective_inputs(&self) -> Inputs {
        let mut out = inputs();
        let injured = usize::from(
            self.pose_state == PawnPoseState::Downed || self.role == PawnRole::Downed,
        );
        out.select.insert("injured".into(), injured);
        out
    }

    /// Updates this pawn's pose state and derives its visibility from `dead_visibility`.
    pub fn set_pose_state(&mut self, state: PawnPoseState, dead_visibility: DeadVisibility) {
        self.pose_state = state;
        self.sync_enemy_clip_from_pose_state(state);
        self.visible = match state {
            PawnPoseState::Dead => dead_visibility == DeadVisibility::KeepFrozen,
            PawnPoseState::Alive | PawnPoseState::Downed | PawnPoseState::EnemyClip { .. } => true,
        };
    }

    /// The last pose evaluated for this pawn, if any.
    pub fn last_pose(&self) -> Option<&Pose> {
        self.last_pose.as_ref()
    }

    /// Ticks the tree (or active enemy combat `AnimSequence` clip with smooth crossfading) `steps` times by
    /// `step` seconds and returns the pose.
    /// When [`Pawn::pose_state`] is [`PawnPoseState::Dead`] with no active enemy clip, playback freezes on the
    /// last evaluated pose (or the bind pose if never evaluated) without advancing the AnimTree driver.
    pub fn advance_steps(&mut self, steps: u32, step: f64) -> Result<Pose, String> {
        if !step.is_finite() || step < 0.0 {
            return Err(EvalError::BadStep.to_string());
        }
        if let Some(kind) = self.enemy_clip {
            let dt = (f64::from(steps) * step) as f32;
            if dt.is_finite() && dt > 0.0 {
                self.clip_time_s = sanitize_clip_time_s(self.clip_time_s + dt);
                if self.crossfade_from_pose.is_some() {
                    self.crossfade_elapsed_s += dt;
                    if self.crossfade_elapsed_s >= self.crossfade_duration_s {
                        self.crossfade_from_pose = None;
                        self.crossfade_elapsed_s = self.crossfade_duration_s;
                    }
                }
            }
            let target_pose = self.sample_enemy_clip_pose(kind)?;
            let final_pose = if let Some(prev) = &self.crossfade_from_pose {
                let w = self.crossfade_weight();
                if w < 1.0 && prev.locals.len() == target_pose.locals.len() {
                    blend_poses(&self.skeleton, prev, &target_pose, f64::from(w))
                        .map_err(|e| e.to_string())?
                } else {
                    target_pose
                }
            } else {
                target_pose
            };
            self.last_pose = Some(final_pose.clone());
            return Ok(final_pose);
        }
        if self.pose_state == PawnPoseState::Dead {
            let frozen = self
                .last_pose
                .clone()
                .unwrap_or_else(|| self.skeleton.bind_pose());
            self.last_pose = Some(frozen.clone());
            return Ok(frozen);
        }
        let driver_inputs = self.effective_inputs();
        let saved = self.state.take();
        let mut d = match saved.clone() {
            Some(s) => Driver::resume(&self.tree, &self.clips, &self.skeleton, driver_inputs, s),
            None => Driver::new(&self.tree, &self.clips, &self.skeleton, driver_inputs),
        }
        .map_err(|e| {
            self.state = saved.clone();
            e.to_string()
        })?;
        d.unsupported = Unsupported::PassFirstChild;
        for _ in 0..steps {
            if let Err(e) = d.tick(step) {
                self.state = saved;
                return Err(e.to_string());
            }
        }
        let locals = match d.locals() {
            Ok(locals) => locals,
            Err(e) => {
                self.state = saved;
                return Err(e.to_string());
            }
        };
        self.passed_through = d.log.passed_through.values().sum();
        // Notifies are reported, not applied (H7); a long session must not keep them.
        d.log.notifies.clear();
        self.state = Some(d.into_state());
        let pose = self
            .skeleton
            .pose_from_locals(locals)
            .map_err(|e| e.to_string())?;
        self.last_pose = Some(pose.clone());
        Ok(pose)
    }

    /// The mesh's world placement: the component's, then the actor's. `None` when it is not finite.
    pub fn placement(&self) -> Option<Affine> {
        crate::frame::component_to_world(&self.def.component_placement, &self.actor)
    }

    /// The palette into `out`: each bone's skin matrix in model space, in the engine's form.
    pub fn palette_into(&self, pose: &Pose, out: &mut Vec<Mat4>) {
        out.clear();
        out.extend(
            skin_matrices(&self.skeleton, pose)
                .iter()
                .map(Affine::to_engine),
        );
    }

    fn sample_enemy_clip_pose(&mut self, kind: EnemyAnimClipKind) -> Result<Pose, String> {
        if self.resolved_clip_name.is_none() {
            self.refresh_resolved_clip();
        }
        let Some(clip_name) = self.resolved_clip_name.as_deref() else {
            return Ok(self.skeleton.bind_pose());
        };
        let Some((_, info)) = self.clips.find(clip_name) else {
            return Ok(self.skeleton.bind_pose());
        };
        let wrap = if kind.is_looping() {
            Wrap::Loop
        } else {
            Wrap::Clamp
        };
        let sample_time = f64::from(sanitize_clip_time_s(self.clip_time_s));
        self.skeleton
            .sample(&info.clip, sample_time, wrap)
            .map_err(|e| e.to_string())
    }
}

fn discover_available_clips(tree: &TreeDef, clips: &ClipLibrary) -> Vec<String> {
    let mut found = Vec::new();
    for node in tree.nodes.values() {
        if let Kind::Sequence(params) = &node.kind
            && let Some(clip_name) = &params.clip
            && clips.find(clip_name).is_some()
            && !found.contains(clip_name)
        {
            found.push(clip_name.clone());
        }
    }
    for &probe in CANONICAL_ENEMY_CLIP_PROBES {
        if clips.find(probe).is_some() && !found.iter().any(|existing| existing == probe) {
            found.push(probe.to_string());
        }
    }
    found
}

fn blend_poses(
    skeleton: &Skeleton,
    from: &Pose,
    to: &Pose,
    alpha: f64,
) -> Result<Pose, super::pose::AnimError> {
    let w = alpha.clamp(0.0, 1.0);
    let mut locals = Vec::with_capacity(to.locals.len());
    for (a, b) in from.locals.iter().zip(&to.locals) {
        let rotation = nlerp(a.rotation, b.rotation, w).unwrap_or(b.rotation);
        let translation = [0, 1, 2].map(|i| a.translation[i] * (1.0 - w) + b.translation[i] * w);
        locals.push(Local {
            rotation,
            translation,
        });
    }
    skeleton.pose_from_locals(locals)
}

/// An actor placement from a world actor's `Location` (uu) and `Rotation`; `None` for a non-finite location.
pub fn world_placement(location: [f32; 3], rotation: Rotator) -> Option<Placement> {
    location.iter().all(|c| c.is_finite()).then(|| Placement::new(location, rotation, 1.0, [1.0; 3]))
}

/// An actor placement from a location (uu) and a yaw in degrees (the `--pawn` form). The yaw is rounded to the
/// nearest rotator unit; `None` for a non-finite input.
pub fn actor_placement(location: [f32; 3], yaw_degrees: f64) -> Option<Placement> {
    if !(location.iter().all(|c| c.is_finite()) && yaw_degrees.is_finite()) {
        return None;
    }
    let units = ow_core::num::round_half_even(yaw_degrees.rem_euclid(360.0) * 65536.0 / 360.0);
    let yaw = ow_core::num::trunc_i64_wrap_i32(units);
    Some(Placement::new(
        location,
        Rotator::new(0, yaw, 0),
        1.0,
        [1.0; 3],
    ))
}

/// The pawns in the play window: loaded pawns, their GPU meshes, dead-visibility policy, and the shared clock.
pub struct PawnLayer {
    pawns: Vec<(Pawn, Option<SkinnedMesh>)>,
    palette: Vec<Mat4>,
    sim_time: Duration,
    drawn_at: Duration,
    carry: f64,
    dead_visibility: DeadVisibility,
    format: Option<wgpu::TextureFormat>,
}

impl PawnLayer {
    pub fn new(pawns: Vec<Pawn>) -> PawnLayer {
        PawnLayer {
            pawns: pawns.into_iter().map(|p| (p, None)).collect(),
            palette: Vec::new(),
            sim_time: Duration::ZERO,
            drawn_at: Duration::ZERO,
            carry: 0.0,
            dead_visibility: DeadVisibility::Hide,
            format: None,
        }
    }

    pub fn len(&self) -> usize {
        self.pawns.len()
    }

    pub fn is_empty(&self) -> bool {
        self.pawns.is_empty()
    }

    /// Number of currently visible pawns in this layer.
    pub fn visible_count(&self) -> usize {
        self.pawns.iter().filter(|(p, _)| p.visible).count()
    }

    /// Current dead-pawn visibility policy.
    pub fn dead_visibility(&self) -> DeadVisibility {
        self.dead_visibility
    }

    /// Sets how [`PawnPoseState::Dead`] maps to default visibility on future updates.
    pub fn set_dead_visibility(&mut self, policy: DeadVisibility) {
        self.dead_visibility = policy;
    }

    /// Iterates over all tracked pawns in deterministic layer order (static pawns first, then world pawns by path).
    pub fn pawns(&self) -> impl Iterator<Item = &Pawn> {
        self.pawns.iter().map(|(p, _)| p)
    }

    /// Finds a world-tracked pawn by its object path.
    pub fn pawn(&self, world_path: &str) -> Option<&Pawn> {
        self.pawns
            .iter()
            .find_map(|(p, _)| (p.world_path.as_deref() == Some(world_path)).then_some(p))
    }

    /// Mutable reference to a world-tracked pawn by its object path.
    pub fn pawn_mut(&mut self, world_path: &str) -> Option<&mut Pawn> {
        self.pawns
            .iter_mut()
            .find_map(|(p, _)| (p.world_path.as_deref() == Some(world_path)).then_some(p))
    }

    /// World-tracked pawn paths in their current deterministic order.
    pub fn world_paths(&self) -> Vec<&str> {
        self.pawns
            .iter()
            .filter_map(|(p, _)| p.world_path.as_deref())
            .collect()
    }

    /// Appends a pawn, maintaining deterministic world-path ordering for world-tracked pawns.
    pub fn push(&mut self, pawn: Pawn) {
        self.pawns.push((pawn, None));
        self.sort_world_pawns();
    }

    /// Removes a world-tracked pawn by path; returns `true` if a pawn was removed.
    pub fn remove_world(&mut self, world_path: &str) -> bool {
        let before = self.pawns.len();
        self.pawns
            .retain(|(p, _)| p.world_path.as_deref() != Some(world_path));
        self.pawns.len() != before
    }

    /// Updates a world-tracked pawn's [`PawnPoseState`] and visibility; returns `false` if no such pawn exists.
    pub fn set_pose_state(&mut self, world_path: &str, state: PawnPoseState) -> bool {
        let policy = self.dead_visibility;
        if let Some(pawn) = self.pawn_mut(world_path) {
            pawn.set_pose_state(state, policy);
            true
        } else {
            false
        }
    }

    /// Updates a world-tracked pawn's active enemy combat clip and playback time with smooth crossfading;
    /// returns `false` if no such pawn exists (**UNVERIFIED** host mapping).
    pub fn set_enemy_clip(
        &mut self,
        world_path: &str,
        clip: Option<EnemyAnimClipKind>,
        clip_time_s: f32,
    ) -> bool {
        if let Some(pawn) = self.pawn_mut(world_path) {
            pawn.set_enemy_clip(clip, clip_time_s);
            if let Some(kind) = clip {
                pawn.pose_state = PawnPoseState::from_enemy_clip(Some(kind), clip_time_s);
            }
            true
        } else {
            false
        }
    }

    fn sort_world_pawns(&mut self) {
        let mut static_pawns = Vec::new();
        let mut world_pawns = Vec::new();
        for entry in std::mem::take(&mut self.pawns) {
            if entry.0.world_path.is_some() {
                world_pawns.push(entry);
            } else {
                static_pawns.push(entry);
            }
        }
        world_pawns.sort_by(|a, b| a.0.world_path.cmp(&b.0.world_path));
        static_pawns.extend(world_pawns);
        self.pawns = static_pawns;
    }

    pub fn attach(
        &mut self,
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
    ) -> Result<(), String> {
        self.format = Some(format);
        for (pawn, gpu) in &mut self.pawns {
            let mut mesh = SkinnedMesh::new(device, format, &pawn.mesh, &pawn.normals)?;
            mesh.set_color(pawn.kind.color);
            *gpu = Some(mesh);
        }
        Ok(())
    }

    /// Uploads GPU meshes for any dynamically spawned pawns not yet attached, using the format recorded by
    /// [`PawnLayer::attach`]. Returns how many pawns were newly attached.
    pub fn attach_pending(&mut self, device: &wgpu::Device) -> Result<usize, String> {
        let format = self
            .format
            .ok_or("the pawns have no target format yet; call attach first")?;
        let mut attached = 0;
        for (pawn, gpu) in &mut self.pawns {
            if gpu.is_none() {
                let mut mesh = SkinnedMesh::new(device, format, &pawn.mesh, &pawn.normals)?;
                mesh.set_color(pawn.kind.color);
                *gpu = Some(mesh);
                attached += 1;
            }
        }
        Ok(attached)
    }

    pub fn snapshot(&mut self, sim_time: Duration) {
        self.sim_time = sim_time;
    }

    /// Places each pawn the loaded world placed at its actor's transform in `actors` (matched by object path; a pawn
    /// whose actor is gone, or whose location is not finite, keeps its last placement). Lane H-WORLD.
    pub fn place_world(&mut self, actors: &[crate::world::PawnActor]) {
        for (pawn, _) in &mut self.pawns {
            let Some(path) = &pawn.world_path else { continue };
            if let Some(placement) = actors
                .iter()
                .find(|a| &a.path == path)
                .and_then(|a| world_placement(a.location, a.rotation))
            {
                pawn.actor = placement;
            }
        }
    }

    /// Synchronises world-tracked pawns directly from a per-frame [`crate::world::PawnActor`] slice:
    /// spawns newly appeared actors via `spawn`, updates transforms for surviving actors, despawns absent world
    /// actors, and keeps world pawns in deterministic `world_path` order. Static (`--pawn`) pawns are untouched.
    pub fn sync_world<F>(&mut self, actors: &[crate::world::PawnActor], spawn: F) -> SyncReport
    where
        F: FnMut(&WorldPawnSnapshot, Placement) -> Result<Pawn, String>,
    {
        let snapshots: Vec<WorldPawnSnapshot> = actors
            .iter()
            .cloned()
            .map(WorldPawnSnapshot::from_actor)
            .collect();
        self.sync_snapshots(&snapshots, spawn)
    }

    /// Synchronises world-tracked pawns from rich [`WorldPawnSnapshot`] entries (carrying role, pose state, and
    /// optional visibility):
    /// - Static pawns (`world_path == None`) stay in insertion order at the front and are never despawned.
    /// - Duplicate `actor.path` entries in `snapshots` follow first-wins and are counted in
    ///   [`SyncReport::duplicates_ignored`].
    /// - World pawns absent from `snapshots` are removed and listed in [`SyncReport::despawned`].
    /// - Surviving world pawns keep their AnimTree driver state and GPU mesh, updating role, pose state, visibility,
    ///   and transform (a non-finite location keeps the last valid transform and is logged in
    ///   [`SyncReport::invalid_placement`]).
    /// - Newly appeared world pawns with finite placements are built via `spawn` and placed in deterministic
    ///   ascending `world_path` order.
    pub fn sync_snapshots<F>(&mut self, snapshots: &[WorldPawnSnapshot], mut spawn: F) -> SyncReport
    where
        F: FnMut(&WorldPawnSnapshot, Placement) -> Result<Pawn, String>,
    {
        let mut report = SyncReport::default();
        let mut by_path: DetMap<String, (&WorldPawnSnapshot, Option<Placement>)> = DetMap::new();
        for snap in snapshots {
            if by_path.contains_key(&snap.actor.path) {
                report.duplicates_ignored += 1;
                continue;
            }
            let placement = world_placement(snap.actor.location, snap.actor.rotation);
            by_path.insert(snap.actor.path.clone(), (snap, placement));
        }

        let mut static_pawns = Vec::new();
        let mut existing_world: DetMap<String, (Pawn, Option<SkinnedMesh>)> = DetMap::new();
        for entry in std::mem::take(&mut self.pawns) {
            match entry.0.world_path.clone() {
                Some(path) => {
                    existing_world.entry(path).or_insert(entry);
                }
                None => static_pawns.push(entry),
            }
        }

        // Remove world pawns no longer present in the snapshot (deterministic sorted order via DetMap).
        let gone: Vec<String> = existing_world
            .keys()
            .filter(|path| !by_path.contains_key(*path))
            .cloned()
            .collect();
        for path in gone {
            existing_world.remove(&path);
            report.despawned.push(path);
        }

        let mut next_world = Vec::with_capacity(by_path.len());
        let policy = self.dead_visibility;
        for (path, (snap, placement_opt)) in by_path {
            let visible = snap.visible.unwrap_or(match snap.pose_state {
                PawnPoseState::Dead => policy == DeadVisibility::KeepFrozen,
                PawnPoseState::Alive | PawnPoseState::Downed | PawnPoseState::EnemyClip { .. } => true,
            });
            if let Some((mut pawn, gpu)) = existing_world.remove(&path) {
                pawn.role = snap.role;
                pawn.pose_state = snap.pose_state;
                pawn.sync_enemy_clip_from_pose_state(snap.pose_state);
                pawn.visible = visible;
                if let Some(placement) = placement_opt {
                    pawn.actor = placement;
                    report.updated.push(path);
                } else {
                    report.invalid_placement.push(path);
                }
                next_world.push((pawn, gpu));
            } else if let Some(placement) = placement_opt {
                match spawn(snap, placement) {
                    Ok(mut pawn) => {
                        pawn.world_path = Some(path.clone());
                        pawn.actor = placement;
                        pawn.role = snap.role;
                        pawn.pose_state = snap.pose_state;
                        pawn.sync_enemy_clip_from_pose_state(snap.pose_state);
                        pawn.visible = visible;
                        next_world.push((pawn, None));
                        report.spawned.push(path);
                    }
                    Err(err) => {
                        report.spawn_failed.push((path, err));
                    }
                }
            } else {
                report.invalid_placement.push(path);
            }
        }

        static_pawns.extend(next_world);
        self.pawns = static_pawns;
        report
    }

    /// Advances every visible pawn headlessly by `steps` chunks of `step` seconds; returns how many visible pawns
    /// were evaluated. Hidden pawns are skipped.
    pub fn advance_all(&mut self, steps: u32, step: f64) -> Result<usize, String> {
        if !step.is_finite() || step < 0.0 {
            return Err(EvalError::BadStep.to_string());
        }
        let mut evaluated = 0;
        for (pawn, _) in &mut self.pawns {
            if !pawn.visible {
                continue;
            }
            pawn.advance_steps(steps, step)?;
            evaluated += 1;
        }
        Ok(evaluated)
    }

    /// Attaches any newly spawned pawns on `device`, then runs [`PawnLayer::prepare`].
    pub fn prepare_with_device(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        view_proj: &Mat4,
        lighting: &Lighting,
    ) -> Result<(), String> {
        self.attach_pending(device)?;
        self.prepare(queue, encoder, view_proj, lighting)
    }

    /// Advances every visible pose, skins each visible pawn and writes its view; call before the scene pass begins,
    /// then [`PawnLayer::draw`] inside it. Hidden pawns are skipped.
    pub fn prepare(
        &mut self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        view_proj: &Mat4,
        lighting: &Lighting,
    ) -> Result<(), String> {
        let delta = self.sim_time.saturating_sub(self.drawn_at).as_secs_f64();
        self.drawn_at = self.sim_time;
        let step = crate::play::step_seconds();
        let steps = whole_steps(&mut self.carry, delta, step);
        for (pawn, gpu) in &mut self.pawns {
            if !pawn.visible {
                continue;
            }
            let pose = pawn.advance_steps(steps, step)?;
            let placement = pawn.placement().ok_or("a pawn's placement is not finite")?;
            pawn.palette_into(&pose, &mut self.palette);
            let gpu = gpu.as_ref().ok_or("the pawns are not attached")?;
            gpu.skin(queue, encoder, &self.palette, &placement.to_engine())?;
            gpu.set_view(queue, view_proj, lighting);
        }
        Ok(())
    }

    /// Draws every visible pawn into the scene pass.
    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        for (pawn, gpu) in &self.pawns {
            if pawn.visible
                && let Some(gpu) = gpu
            {
                gpu.draw_in(pass);
            }
        }
    }

    /// One line per pawn: what it is, where, and its tree's census.
    pub fn summary(&self) -> Vec<String> {
        self.pawns
            .iter()
            .map(|(p, _)| {
                let not_yet: Vec<String> = p.census.not_yet.iter().map(|(c, n)| format!("{c} x{n}")).collect();
                format!(
                    "pawn {}: {} ({} bones, {} vertices), tree {} ({} nodes, {} evaluated, NotYet passed to the first \
                     child: {})",
                    p.world_path.as_ref().map_or_else(|| p.kind.name.to_string(), |w| format!("{w} ({})", p.def.archetype)),
                    p.def.mesh,
                    p.skeleton.bone_count(),
                    p.mesh.vertices.len(),
                    p.def.tree,
                    p.census.nodes,
                    p.census.evaluated,
                    if not_yet.is_empty() { "none".to_string() } else { not_yet.join(", ") }
                )
            })
            .collect()
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod enemy_clip_tests {
    //! Synthetic unit tests for [`EnemyAnimClipKind`], [`select_enemy_clip_name`], enemy combat clip
    //! sampling, smooth crossfade blending, non-looping Death clamping, and empty/synthetic fallbacks
    //! (`AGENTS.md` rule 9: synthetic fixtures only).
    //!
    //! AI-assisted (Antigravity / Gemini).

    use ow_assets::animation::BoundClip;

    use super::*;
    use crate::anim::tree::{Child, ClipInfo, SequenceParams};

    fn synthetic_combat_pawn(include_clips: bool) -> Pawn {
        let id = [0.0, 0.0, 0.0, 1.0];
        let bones = vec![
            Bone::new("Root", None, BoneTransform::new(id, [0.0; 3])),
            Bone::new("Spine", Some(0), BoneTransform::new(id, [0.0, 0.0, 10.0])),
        ];
        let v = |p: [f32; 3], i: usize| {
            SkinVertex::new(p, [0.0, 0.0], i, vec![Influence::new(1, 1.0)])
        };
        let mesh = SkeletalMesh::new(
            bones,
            vec![
                v([0.0, -10.0, 0.0], 0),
                v([0.0, 10.0, 0.0], 1),
                v([0.0, 0.0, 20.0], 2),
            ],
            vec![0, 1, 2],
            vec![SkinSection::new(0, 0, 1)],
            vec!["EnemyMat".into()],
        );
        let skeleton = Skeleton::new(&mesh).unwrap();
        let normals = bind_normals(&mesh);

        let mut clips = ClipLibrary::new();
        let mut names = Vec::new();
        if include_clips {
            let make_clip = |name: &str, x_vals: &[f32]| -> ClipInfo {
                let n = x_vals.len();
                let root_keys = vec![BoneTransform::new(id, [0.0; 3]); n];
                let spine_keys: Vec<BoneTransform> = x_vals
                    .iter()
                    .map(|&x| BoneTransform::new(id, [x, 0.0, 10.0]))
                    .collect();
                ClipInfo::new(
                    BoundClip::new(name, 10.0, n, vec![Some(root_keys), Some(spine_keys)]),
                    1.0,
                    Vec::new(),
                )
            };
            let clip_list = vec![
                make_clip("Idle_Unarmed", &[1.0, 2.0, 3.0, 4.0]),
                make_clip("Run_Fwd", &[10.0, 12.0, 14.0, 16.0]),
                make_clip("Attack_Melee_Var1", &[30.0, 35.0, 40.0, 45.0]),
                make_clip("Attack_Leap_Start", &[60.0, 65.0, 70.0]),
                make_clip("Attack_ThrowRock_var1", &[80.0, 85.0, 90.0]),
                make_clip("Hit_React", &[100.0, 105.0]),
                make_clip("PhaseLock_Loop", &[120.0, 125.0, 130.0, 125.0]),
                make_clip("Death_Front", &[200.0, 220.0, 250.0]),
            ];
            for c in &clip_list {
                names.push(c.clip.name.clone());
            }
            clips.add_set("SyntheticEnemy", clip_list);
        }

        let nodes: OrderedMap<i32, Node> = [
            (
                1,
                Node::new(
                    "E.Root",
                    "Engine.AnimTree",
                    Kind::Root,
                    vec![Child::new("Child", Some(2))],
                ),
            ),
            (
                2,
                Node::new(
                    "E.Idle",
                    "Engine.AnimNodeSequence",
                    Kind::Sequence(SequenceParams::new(
                        Some("Idle_Unarmed".into()),
                        1.0,
                        true,
                        true,
                    )),
                    Vec::new(),
                ),
            ),
        ]
        .into_iter()
        .collect();
        let tree = TreeDef::new("E.Tree", 1, nodes);
        let def = PawnDef {
            archetype: "Synth.PrimalBeast".into(),
            component: "Synth.Mesh".into(),
            mesh: "Synth.Skel".into(),
            anim_sets: vec!["SyntheticEnemy".into()],
            tree: "E.Tree".into(),
            component_placement: Placement::new([0.0; 3], Rotator::default(), 1.0, [1.0; 3]),
        };
        let mut pawn = Pawn::from_parts(
            ENEMY_KIND,
            def,
            mesh,
            skeleton,
            tree,
            clips,
            normals,
            actor_placement([0.0; 3], 0.0).unwrap(),
            Some("Map.Enemy_0".into()),
        )
        .unwrap();
        if include_clips {
            pawn.set_available_clips(names);
        }
        pawn
    }

    #[test]
    fn select_enemy_clip_matches_bullymong_bandit_and_loader_conventions() {
        // 1. Bullymong / PrimalBeast naming conventions (mixed case).
        let bullymong = [
            "IDLE_UNARMED",
            "Run_Fwd",
            "Melee_Windup_Var1",
            "Attack_Melee_Var1",
            "Attack_Leap_Start",
            "Attack_ThrowRock_var1",
            "Hit_React_F",
            "PhaseLock_Loop",
            "Death_Var1",
        ];
        assert_eq!(select_enemy_clip_name(EnemyAnimClipKind::Idle, &bullymong), Some(0));
        assert_eq!(select_enemy_clip_name(EnemyAnimClipKind::Run, &bullymong), Some(1));
        assert_eq!(select_enemy_clip_name(EnemyAnimClipKind::MeleeWindup, &bullymong), Some(2));
        assert_eq!(select_enemy_clip_name(EnemyAnimClipKind::MeleeStrike, &bullymong), Some(3));
        assert_eq!(select_enemy_clip_name(EnemyAnimClipKind::Leap, &bullymong), Some(4));
        assert_eq!(select_enemy_clip_name(EnemyAnimClipKind::ThrowRock, &bullymong), Some(5));
        assert_eq!(select_enemy_clip_name(EnemyAnimClipKind::HitStagger, &bullymong), Some(6));
        assert_eq!(select_enemy_clip_name(EnemyAnimClipKind::PhaselockLifted, &bullymong), Some(7));
        assert_eq!(select_enemy_clip_name(EnemyAnimClipKind::Death, &bullymong), Some(8));

        // 2. Bandit / Psycho naming conventions (missing Leap falls back cleanly to Idle).
        let psycho = [
            "Psycho_Combat_Idle",
            "Bandit_Sprint_F",
            "Psycho_Axe_Windup",
            "Psycho_Axe_Swing",
            "Bandit_Throw_Grenade",
            "Bandit_Flinch_Head",
            "Bandit_Phase_Lock_Lift",
            "Death_Shield",
        ];
        assert_eq!(select_enemy_clip_name(EnemyAnimClipKind::Idle, &psycho), Some(0));
        assert_eq!(select_enemy_clip_name(EnemyAnimClipKind::Run, &psycho), Some(1));
        assert_eq!(select_enemy_clip_name(EnemyAnimClipKind::MeleeWindup, &psycho), Some(2));
        assert_eq!(select_enemy_clip_name(EnemyAnimClipKind::MeleeStrike, &psycho), Some(3));
        assert_eq!(
            select_enemy_clip_name(EnemyAnimClipKind::Leap, &psycho),
            Some(0),
            "missing Leap must fall back cleanly to Idle"
        );
        assert_eq!(select_enemy_clip_name(EnemyAnimClipKind::ThrowRock, &psycho), Some(4));
        assert_eq!(select_enemy_clip_name(EnemyAnimClipKind::HitStagger, &psycho), Some(5));
        assert_eq!(select_enemy_clip_name(EnemyAnimClipKind::PhaselockLifted, &psycho), Some(6));
        assert_eq!(select_enemy_clip_name(EnemyAnimClipKind::Death, &psycho), Some(7));

        // 3. Loader naming conventions (missing Leap / ThrowRock / Phaselock fall back to Idle).
        let loader = [
            "Loader_Stand_Idle",
            "Loader_Walk_F",
            "Loader_Melee_Windup",
            "Loader_Melee_Bash",
            "Loader_Stagger_Crit",
            "Loader_Death_Collapse",
        ];
        assert_eq!(select_enemy_clip_name(EnemyAnimClipKind::Idle, &loader), Some(0));
        assert_eq!(select_enemy_clip_name(EnemyAnimClipKind::Run, &loader), Some(1));
        assert_eq!(select_enemy_clip_name(EnemyAnimClipKind::MeleeWindup, &loader), Some(2));
        assert_eq!(select_enemy_clip_name(EnemyAnimClipKind::MeleeStrike, &loader), Some(3));
        assert_eq!(select_enemy_clip_name(EnemyAnimClipKind::Leap, &loader), Some(0));
        assert_eq!(select_enemy_clip_name(EnemyAnimClipKind::ThrowRock, &loader), Some(0));
        assert_eq!(select_enemy_clip_name(EnemyAnimClipKind::HitStagger, &loader), Some(4));
        assert_eq!(select_enemy_clip_name(EnemyAnimClipKind::PhaselockLifted, &loader), Some(0));
        assert_eq!(select_enemy_clip_name(EnemyAnimClipKind::Death, &loader), Some(5));

        // 4. Exclusions: Leap_Idle must not steal Idle from Idle_Unarmed; Melee_Hit must not steal HitStagger.
        let tricky = ["Attack_Leap_Idle", "Melee_Hit_R", "Idle_Combat", "Hit_Stagger_B"];
        assert_eq!(select_enemy_clip_name(EnemyAnimClipKind::Idle, &tricky), Some(2));
        assert_eq!(select_enemy_clip_name(EnemyAnimClipKind::HitStagger, &tricky), Some(3));
    }

    #[test]
    fn select_enemy_clip_empty_and_unmatched_fall_back_to_none() {
        let empty: [&str; 0] = [];
        for kind in [
            EnemyAnimClipKind::Idle,
            EnemyAnimClipKind::Run,
            EnemyAnimClipKind::MeleeWindup,
            EnemyAnimClipKind::MeleeStrike,
            EnemyAnimClipKind::Leap,
            EnemyAnimClipKind::ThrowRock,
            EnemyAnimClipKind::HitStagger,
            EnemyAnimClipKind::PhaselockLifted,
            EnemyAnimClipKind::Death,
        ] {
            assert_eq!(select_enemy_clip_name(kind, &empty), None);
        }

        let unrelated = ["Door_Open", "Switch_Pull"];
        assert_eq!(select_enemy_clip_name(EnemyAnimClipKind::MeleeStrike, &unrelated), None);
        assert_eq!(select_enemy_clip_name(EnemyAnimClipKind::Death, &unrelated), None);

        // Synthetic pawn with no clips evaluates safely to its bind pose without error.
        let mut pawn = synthetic_combat_pawn(false);
        pawn.set_enemy_clip(Some(EnemyAnimClipKind::Death), 2.5);
        let pose = pawn.advance_steps(3, 0.1).unwrap();
        assert_eq!(pawn.resolved_clip_name(), None);
        assert!((pose.model[1].translation[0] - 0.0).abs() < 1e-6);
        assert!((pose.model[1].translation[2] - 10.0).abs() < 1e-6);
    }

    #[test]
    fn death_clip_does_not_loop_and_clamps_at_final_frame() {
        assert!(!EnemyAnimClipKind::Death.is_looping());
        assert!(EnemyAnimClipKind::Idle.is_looping());
        assert!(EnemyAnimClipKind::Run.is_looping());
        assert!(EnemyAnimClipKind::PhaselockLifted.is_looping());

        let mut pawn = synthetic_combat_pawn(true);
        // Death_Front has 3 keys at 10 fps: x = [200, 220, 250] at t = 0.0, 0.1, 0.2 s.
        pawn.set_enemy_clip(Some(EnemyAnimClipKind::Death), 0.0);
        // Advance far past the 0.2 s clip length (5.0 s total) and finish crossfade.
        let pose_at_end = pawn.advance_steps(50, 0.1).unwrap();
        assert_eq!(pawn.resolved_clip_name(), Some("Death_Front"));
        assert!((pawn.crossfade_weight() - 1.0).abs() < 1e-6);
        assert!(
            (pose_at_end.model[1].translation[0] - 250.0).abs() < 1e-5,
            "Death clip must clamp at final frame x=250.0, got {}",
            pose_at_end.model[1].translation[0]
        );

        // Advancing further stays clamped at final frame (never wraps back to 200.0).
        let pose_later = pawn.advance_steps(20, 0.1).unwrap();
        assert!((pose_later.model[1].translation[0] - 250.0).abs() < 1e-5);
    }

    #[test]
    fn pawn_layer_drives_enemy_clips_with_smooth_crossfade_and_nan_guards() {
        let mut layer = PawnLayer::new(Vec::new());
        let spawn = |_snap: &WorldPawnSnapshot, place: Placement| -> Result<Pawn, String> {
            let mut p = synthetic_combat_pawn(true);
            p.actor = place;
            Ok(p)
        };
        let actor = crate::world::PawnActor {
            path: "Map.Bullymong_1".into(),
            class: "WillowGame.WillowAIPawn".into(),
            archetype: Some("Synth.PrimalBeast".into()),
            location: [100.0, 0.0, 0.0],
            rotation: Rotator::default(),
        };

        // Start in Idle clip via PawnPoseState::with_enemy_clip (NaN clip time sanitized to 0.0).
        let idle_state = PawnPoseState::Alive.with_enemy_clip(EnemyAnimClipKind::Idle, f32::NAN);
        assert_eq!(idle_state.enemy_clip(), Some(EnemyAnimClipKind::Idle));
        assert_eq!(idle_state.clip_time_s(), 0.0);
        assert!(!idle_state.is_dead());

        let snap_idle = WorldPawnSnapshot::from_actor(actor.clone())
            .with_enemy_clip(EnemyAnimClipKind::Idle, 0.0);
        layer.sync_snapshots(&[snap_idle], spawn);
        assert_eq!(layer.advance_all(2, 0.1).unwrap(), 1);
        let idle_x = layer
            .pawn("Map.Bullymong_1")
            .unwrap()
            .last_pose()
            .unwrap()
            .model[1]
            .translation[0];
        assert!((idle_x - 3.0).abs() < 1e-4, "idle x={idle_x}");

        // Switch to PhaselockLifted (target x ~ 120..130): halfway through crossfade (0.075 s / 0.15 s)
        // the pose must lie strictly between Idle (~3) and PhaselockLifted (~120+)!
        let snap_lift = WorldPawnSnapshot::from_actor(actor.clone())
            .with_enemy_clip(EnemyAnimClipKind::PhaselockLifted, 0.0);
        layer.sync_snapshots(&[snap_lift], spawn);
        assert_eq!(layer.advance_all(1, 0.075).unwrap(), 1);
        let p = layer.pawn("Map.Bullymong_1").unwrap();
        assert_eq!(p.resolved_clip_name(), Some("PhaseLock_Loop"));
        let w_mid = p.crossfade_weight();
        assert!(w_mid > 0.4 && w_mid < 0.6, "midpoint crossfade weight={w_mid}");
        let mid_x = p.last_pose().unwrap().model[1].translation[0];
        assert!(mid_x > 20.0 && mid_x < 110.0, "crossfaded x={mid_x}");

        // Complete crossfade -> reaches PhaselockLifted pose range cleanly.
        assert_eq!(layer.advance_all(2, 0.1).unwrap(), 1);
        let p_after = layer.pawn("Map.Bullymong_1").unwrap();
        assert!((p_after.crossfade_weight() - 1.0).abs() < 1e-6);
        let lifted_x = p_after.last_pose().unwrap().model[1].translation[0];
        assert!(lifted_x >= 119.0 && lifted_x <= 131.0, "lifted x={lifted_x}");

        // Direct PawnLayer::set_enemy_clip also drives ThrowRock & Death cleanly.
        assert!(layer.set_enemy_clip("Map.Bullymong_1", Some(EnemyAnimClipKind::ThrowRock), 0.1));
        assert_eq!(layer.advance_all(2, 0.1).unwrap(), 1);
        assert_eq!(
            layer.pawn("Map.Bullymong_1").unwrap().resolved_clip_name(),
            Some("Attack_ThrowRock_var1")
        );
        assert!(!layer.set_enemy_clip("Map.Missing", Some(EnemyAnimClipKind::Idle), 0.0));
    }
}
