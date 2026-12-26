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
use ow_core::num::{cos_f64, exp_f64, sin_f64, sqrt_f64};
use ow_core::units::Rotator;
use ow_core::{DetMap, ObjectPath, OrderedMap};
use ow_defs::DefStore;
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{ObjRef, PropAddr};
use ow_object::value::Value;

use super::arms::whole_steps;
use super::gpu::{SkinnedMesh, bind_normals};
use super::math::{Quat, conjugate, mul, nlerp, normalize, rotate};
use super::pose::{Local, Pose, Skeleton, Wrap};
use super::skin::skin_matrices;
use super::tree::eval::DriverState;
pub use super::tree::data::{
    BossChoreoAnimState, BossChoreoBlendState, BossChoreoWeights, FirstHourBossKind,
};
pub use super::tree::eval::{AdditiveBoneDelta, apply_additive_flinch_overlay};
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
    /// All enemy combat clip categories in deterministic diagnostic order.
    pub const ALL: [Self; 9] = [
        Self::Idle,
        Self::Run,
        Self::MeleeWindup,
        Self::MeleeStrike,
        Self::Leap,
        Self::ThrowRock,
        Self::HitStagger,
        Self::PhaselockLifted,
        Self::Death,
    ];

    /// Whether this combat clip loops continuously (`Wrap::Loop`) or clamps at its final frame
    /// (`Wrap::Clamp`, notably [`Self::Death`]; **UNVERIFIED** host mapping).
    pub const fn is_looping(self) -> bool {
        matches!(self, Self::Idle | Self::Run | Self::PhaselockLifted)
    }

    /// Default crossfade duration in seconds when transitioning into this clip (`0.12–0.15 s` for
    /// combat & locomotion transitions so enemies never snap or pop; **UNVERIFIED** host stand-in).
    pub const fn default_crossfade_s(self) -> f32 {
        match self {
            Self::HitStagger => 0.08,
            Self::Death => 0.12,
            Self::MeleeWindup | Self::MeleeStrike | Self::Leap | Self::ThrowRock => 0.14,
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
                "idle_injured",
                "idle_turn",
                "idle_patrol_turn",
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
            .or_else(|| match_clip_patterns(lower_clips, &["idle"], &["leap_idle"]))
        }
        EnemyAnimClipKind::Run => {
            let ex = ["death", "dead", "phaselock", "phase_lock", "idle", "run_how"];
            match_clip_patterns(
                lower_clips,
                &[
                    "run_f_var",
                    "run_f",
                    "run_fwd",
                    "run_forward",
                    "sprint_f",
                    "sprint",
                    "patrol_f",
                    "charge",
                    "gallop",
                    "lope",
                ],
                &ex,
            )
            .or_else(|| {
                match_clip_patterns(
                    lower_clips,
                    &["run", "chase", "jog", "move_f", "walk_f", "walk", "patrol"],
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
                    "attack_telegraph",
                    "telegraph",
                ],
                &ex,
            )
            .or_else(|| {
                match_clip_patterns(
                    lower_clips,
                    &[
                        "attack_melee",
                        "attack_punch",
                        "melee",
                        "claw",
                        "swipe",
                        "punch",
                        "bash",
                        "axe",
                        "swing",
                        "grab",
                        "roar",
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
                "telegraph",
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
            let ex = ["death", "dead", "phaselock", "phase_lock", "spawn_denleap"];
            match_clip_patterns(
                lower_clips,
                &[
                    "attack_leap_start",
                    "attack_leap",
                    "leap_start",
                    "attack_leap_idle",
                    "leap_idle",
                    "attack_leap_end",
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
                    "attack_throwrock",
                    "throwrock",
                    "throw_rock",
                    "attack_throw",
                    "rock_throw",
                    "throw_ice",
                    "throw_boulder",
                    "throw_grenade",
                    "throw_var",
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
            let ex = [
                "death",
                "dead",
                "melee_hit",
                "attack_hit",
                "hitwall",
                "loop",
                "idle",
                "walk",
                "run",
                "sprint",
                "jog",
                "move_",
                "add_",
                "paint",
            ];
            match_clip_patterns(
                lower_clips,
                &[
                    "hit_stagger",
                    "hitstagger",
                    "hit_react",
                    "hitreact",
                    "hardflinch",
                    "hard_flinch",
                    "flinch",
                    "stagger",
                    "recoil_hit",
                    "pain",
                    "hurt",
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
            let ex = [
                "death",
                "dead",
                "phaselock_fall",
                "phaselock_land",
                "phase_lock_fall",
                "phase_lock_land",
            ];
            match_clip_patterns(
                lower_clips,
                &[
                    "phaselock_loop",
                    "phase_lock_loop",
                    "phaselock_lift",
                    "phase_lock_lift",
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
        EnemyAnimClipKind::Death => {
            // Prefer grounded directional/collapse animations over elemental/gib/vaporize clips
            // (**UNVERIFIED** host mapping).
            let gore_ex = [
                "gib",
                "vaporize",
                "vapour",
                "disintegrate",
                "explode",
                "shatter",
                "melt",
                "neardeath",
                "near_death",
            ];
            match_clip_patterns(
                lower_clips,
                &[
                    "death_front",
                    "death_back",
                    "death_left",
                    "death_right",
                    "death_collapse",
                    "fall_dead",
                    "death_ragdoll",
                    "death_head",
                    "death_crit",
                    "death_shield",
                    "death_var",
                    "death_a",
                    "death_b",
                    "die_",
                ],
                &gore_ex,
            )
            .or_else(|| {
                match_clip_patterns(
                    lower_clips,
                    &["death", "collapse", "fall_dead", "killed", "die", "dead"],
                    &gore_ex,
                )
            })
            .or_else(|| {
                match_clip_patterns(
                    lower_clips,
                    &["death", "die", "dead", "kill", "collapse", "explode", "gib", "vaporize"],
                    &["neardeath", "near_death"],
                )
            })
        }
    }
}

/// Resolves every [`EnemyAnimClipKind`] directly against `available_clips` without silent fallback
/// to `Idle`, returning `(kind, Some(clip_name))` or `(kind, None)` in [`EnemyAnimClipKind::ALL`] order.
pub fn resolve_enemy_clip_table(
    available_clips: &[&str],
) -> Vec<(EnemyAnimClipKind, Option<String>)> {
    EnemyAnimClipKind::ALL
        .into_iter()
        .map(|kind| {
            let matched = select_enemy_clip_direct_name(kind, available_clips)
                .and_then(|idx| available_clips.get(idx))
                .map(|s| (*s).to_string());
            (kind, matched)
        })
        .collect()
}

/// Deterministically selects the best direct `AnimSequence` clip match for `kind` without falling
/// back to [`EnemyAnimClipKind::Idle`] (**UNVERIFIED** host mapping).
///
/// Use this when callers need to know whether an archetype actually provides a cooked `HitStagger`
/// or `Death` sequence (as opposed to falling back to procedural flinch or procedural death
/// collapse).
pub fn select_enemy_clip_direct_name(
    kind: EnemyAnimClipKind,
    available_clips: &[&str],
) -> Option<usize> {
    if available_clips.is_empty() {
        return None;
    }
    let lower: Vec<String> = available_clips
        .iter()
        .map(|s| s.to_ascii_lowercase())
        .collect();
    select_enemy_clip_direct(kind, &lower)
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
/// via [`Pawn::from_parts`] without an explicit `.psa` clip list (includes cooked `Anim_PrimalBeast.Unarmed`
/// sequence names from `Glacial_P.upk` plus Bandit/Psycho/Loader names; **UNVERIFIED** host list).
const CANONICAL_ENEMY_CLIP_PROBES: &[&str] = &[
    "Idle",
    "Idle_var1",
    "Idle_Unarmed",
    "Idle_Combat",
    "Combat_Idle",
    "Idle_Injured",
    "Run",
    "Run_F",
    "Run_F_var1",
    "Run_F_var4",
    "Run_Fwd",
    "Sprint",
    "Patrol_F",
    "Run_L",
    "Run_R",
    "Run_B",
    "Walk_F",
    "Attack_Melee",
    "Attack_Melee_Var1",
    "Attack_Telegraph_GroundPound",
    "Attack_Punch_var1",
    "Attack_Punch_var2",
    "Attack_punch_var3",
    "Attack_Punch_var4",
    "Attack_Punch_var5",
    "Grab_var1",
    "Roar_var1",
    "Melee_Windup",
    "Melee_Strike",
    "Attack_Leap_Start",
    "Attack_Leap_Idle",
    "Attack_Leap_End",
    "Leap_Start",
    "Leap_Idle",
    "Leap_End",
    "Attack_ThrowRock_var1",
    "Attack_ThrowRock_var2",
    "Attack_ThrowRock_var3",
    "Attack_ThrowRock_var4",
    "Throw_var1",
    "Hit_React",
    "Hit_Stagger",
    "HardFlinch_Crit_Head",
    "HardFlinch_L_var1",
    "Hardflinch_L_var2",
    "HardFlinch_R_var1",
    "HardFlinch_R_var2",
    "Flinch",
    "Stagger",
    "PhaseLock_Loop",
    "PhaseLock_Lift",
    "Phase_Lock_Lift",
    "Death",
    "Death_Front",
    "Death_Back",
    "Death_Left_var1",
    "Death_Right_var1",
    "Death_Critical",
    "Death_Collapse",
    "Death_Shield",
    "Death_Fire_var1",
    "Death_Corrosive_var1",
    "Death_Shock_var1",
    "Death_Var1",
];

// --- Wave B Lane WB-4: Hit-Stagger / Flinch, Death Collapse, Elemental/Slag Aura & Status Proc ---

/// Default damped-spring hit-stagger impulse duration in seconds (**UNVERIFIED** host calibration).
pub const HIT_STAGGER_DURATION_S: f32 = 0.24;

/// Minimum seconds between consecutive hit-stagger triggers so rapid SMG fire does not permastun-
/// jiggle the mesh (**UNVERIFIED** host calibration).
pub const HIT_STAGGER_COOLDOWN_S: f32 = 0.35;

/// Impulse multiplier applied on critical hits and heavy melee impacts (**UNVERIFIED** host calibration).
pub const HIT_STAGGER_CRIT_MULTIPLIER: f32 = 1.65;

/// Nominal upper-torso tilt angle (radians, ~12.6 deg) at unit hit strength (**UNVERIFIED** host calibration).
pub const HIT_STAGGER_BASE_ANGLE_RAD: f32 = 0.22;

/// Maximum upper-torso tilt angle (radians, ~24 deg) for crits / heavy melee (**UNVERIFIED** host calibration).
pub const HIT_STAGGER_MAX_ANGLE_RAD: f32 = 0.42;

/// Maximum procedural upper-body knockback recoil offset in uu (**UNVERIFIED** host calibration).
pub const HIT_STAGGER_MAX_RECOIL_UU: f32 = 8.0;

/// Smooth procedural fall-to-ground collapse duration in seconds when an archetype has no cooked
/// `Death` clip (**UNVERIFIED** host calibration).
pub const DEATH_COLLAPSE_DURATION_S: f32 = 0.55;

/// Target ground-collapse tilt angle in radians (`85 deg`, **UNVERIFIED** host calibration).
pub const DEATH_COLLAPSE_TARGET_ANGLE_RAD: f32 = 85.0 * std::f32::consts::PI / 180.0;

/// Duration in seconds a collapsed corpse lingers at full opacity before dissolving
/// (**UNVERIFIED** host calibration).
pub const CORPSE_LINGER_DURATION_S: f32 = 6.0;

/// Duration in seconds a corpse smoothly dissolves from alpha `1.0` to `0.0`
/// (**UNVERIFIED** host calibration).
pub const CORPSE_DISSOLVE_DURATION_S: f32 = 1.8;

/// Fallback standing pawn capsule height in uu used by procedural death collapse when caller does
/// not supply a cooked `CylinderComponent` height (**UNVERIFIED** host calibration).
pub const DEFAULT_CORPSE_CAPSULE_HEIGHT_UU: f32 = 160.0;

/// Fallback fallen body ground-contact radius in uu preventing collapsed corpses from sinking below
/// `z = 0` (**UNVERIFIED** host calibration).
pub const DEFAULT_CORPSE_GROUND_RADIUS_UU: f32 = 14.0;

/// Periodic VFX particle-burst cadence in seconds while an elemental or Slag aura is active
/// (**UNVERIFIED** host calibration).
pub const ELEMENTAL_AURA_BURST_INTERVAL_S: f32 = 0.18;

/// Final tail fade window in seconds during which an expiring elemental/Slag aura smoothly ramps
/// down its emissive intensity (**UNVERIFIED** host calibration).
pub const ELEMENTAL_AURA_FADE_TAIL_S: f32 = 0.35;

/// Normalizes a pawn-local horizontal direction `[x, y, _]` onto the unit XY circle, falling back
/// cleanly to backward `[-1.0, 0.0]` when the input is non-finite or near zero.
fn normalize_horizontal_dir_local(dir_local: [f32; 3]) -> [f64; 2] {
    if dir_local[0].is_finite() && dir_local[1].is_finite() {
        let dx = f64::from(dir_local[0]);
        let dy = f64::from(dir_local[1]);
        let len_sq = dx * dx + dy * dy;
        if len_sq.is_finite() && len_sq > 1e-8 {
            let inv = 1.0 / sqrt_f64(len_sq);
            if inv.is_finite() {
                return [dx * inv, dy * inv];
            }
        }
    }
    [-1.0, 0.0]
}

/// Builds a right-handed unit quaternion tipping local `+Z` toward horizontal unit direction
/// `dir_xy = [dx, dy]` by `angle_rad` radians (rotation axis `Z x [dx, dy, 0] = [-dy, dx, 0]`).
fn tilt_quat_towards_xy(dir_xy: [f64; 2], angle_rad: f64) -> Quat {
    if !angle_rad.is_finite() || angle_rad.abs() <= 1e-9 {
        return [0.0, 0.0, 0.0, 1.0];
    }
    let half = 0.5 * angle_rad;
    let s = sin_f64(half);
    let c = cos_f64(half);
    if !s.is_finite() || !c.is_finite() {
        return [0.0, 0.0, 0.0, 1.0];
    }
    [-dir_xy[1] * s, dir_xy[0] * s, 0.0, c]
}

/// Critically-damped spring pulse over `u in [0.0, 1.0]`: starts at `0.0`, peaks quickly near
/// `u ≈ 0.23` (`~0.055 s` for a `0.24 s` stagger), and decays smoothly back to exact `0.0` at
/// `u = 1.0` (**UNVERIFIED** host calibration).
fn damped_stagger_envelope(u: f64) -> f64 {
    if !u.is_finite() || u <= 0.0 || u >= 1.0 {
        return 0.0;
    }
    const PEAK_NORM: f64 = 1.0 / 0.3065;
    let raw = (1.0 - u) * sin_f64(std::f64::consts::PI * u) * exp_f64(-2.2 * u);
    if raw.is_finite() {
        (raw * PEAK_NORM).clamp(0.0, 1.0)
    } else {
        0.0
    }
}

/// Strictly monotonic gravity-accelerated fall curve with exponential ground-impact damping over
/// `u in [0.0, 1.0]`, permanently clamped at `1.0` for `u >= 1.0` (**UNVERIFIED** host calibration).
fn monotonic_collapse_progress(u: f64) -> f64 {
    if !u.is_finite() || u <= 0.0 {
        return 0.0;
    }
    if u >= 1.0 {
        return 1.0;
    }
    let denom = 1.0 - exp_f64(-5.0);
    let num = 1.0 - exp_f64(-5.0 * u * u);
    if denom.is_finite() && denom > 0.0 && num.is_finite() {
        (num / denom).clamp(0.0, 1.0)
    } else {
        u
    }
}

/// Evaluated per-frame hit-stagger / flinch impulse sample (**UNVERIFIED** host calibration).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HitStaggerSample {
    /// `true` while a hit-stagger impulse is actively deforming the torso or driving a `HitReact` clip.
    pub active: bool,
    /// Damped spring impulse weight (`0.0` at rest, peaks early and decays smoothly to `0.0`).
    pub weight: f32,
    /// Total tilt magnitude in radians away from incoming impact (`0.0..=HIT_STAGGER_MAX_ANGLE_RAD`).
    pub angle_rad: f32,
    /// Rotation around pawn-local `+Y` (positive tilts forward `+X`, negative tilts backward `-X`).
    pub pitch_rad: f32,
    /// Rotation around pawn-local `+X` (negative tilts right `+Y`, positive tilts left `-Y`).
    pub roll_rad: f32,
    /// Unit horizontal push direction `[dx, dy]` in pawn-local space.
    pub dir_xy: [f32; 2],
    /// Unit quaternion tipping `+Z` along `dir_xy` by `angle_rad`.
    pub tilt_quat: Quat,
    /// Subtle damped upper-body recoil translation in pawn-local uu.
    pub recoil_offset_local: [f32; 3],
    /// Elapsed stagger time in seconds (`0.0..=duration_s`) for sampling a cooked `HitReact` clip
    /// with [`Wrap::Clamp`].
    pub clip_time_sec: f32,
}

impl Default for HitStaggerSample {
    fn default() -> Self {
        Self {
            active: false,
            weight: 0.0,
            angle_rad: 0.0,
            pitch_rad: 0.0,
            roll_rad: 0.0,
            dir_xy: [-1.0, 0.0],
            tilt_quat: [0.0, 0.0, 0.0, 1.0],
            recoil_offset_local: [0.0; 3],
            clip_time_sec: 0.0,
        }
    }
}

/// Self-contained damped-spring hit-stagger / flinch controller with SMG spam cooldown throttling
/// (**UNVERIFIED** host calibration).
///
/// AI-assisted (Antigravity / Gemini 4 Neon). Usable standalone by `story_actors.rs` /
/// `play/combat.rs` per enemy instance or through [`Pawn::trigger_hit_stagger`].
#[derive(Debug, Clone, PartialEq)]
pub struct HitStaggerState {
    active: bool,
    elapsed_s: f32,
    duration_s: f32,
    cooldown_s: f32,
    cooldown_remaining_s: f32,
    dir_xy: [f64; 2],
    amplitude: f32,
    last_was_crit: bool,
}

impl Default for HitStaggerState {
    fn default() -> Self {
        Self::new()
    }
}

impl HitStaggerState {
    /// Creates an idle hit-stagger controller calibrated to `~0.24 s` duration and `~0.35 s`
    /// cooldown (**UNVERIFIED** host calibration).
    pub fn new() -> Self {
        Self {
            active: false,
            elapsed_s: 0.0,
            duration_s: HIT_STAGGER_DURATION_S,
            cooldown_s: HIT_STAGGER_COOLDOWN_S,
            cooldown_remaining_s: 0.0,
            dir_xy: [-1.0, 0.0],
            amplitude: 0.0,
            last_was_crit: false,
        }
    }

    /// Triggers a short damped-spring flinch impulse pushing the upper torso/head along
    /// `hit_dir_local` (the incoming impact travel direction in pawn-local space; stronger on
    /// crits / heavy melee). Returns `false` when throttled by the `~0.35 s` cooldown or when
    /// `strength` is non-positive / non-finite (**UNVERIFIED** host calibration).
    pub fn trigger_hit_stagger(
        &mut self,
        hit_dir_local: [f32; 3],
        strength: f32,
        is_crit: bool,
    ) -> bool {
        if self.cooldown_remaining_s > 0.0 || !strength.is_finite() || strength <= 0.0 {
            return false;
        }
        let base = strength.clamp(0.05, 2.0);
        let amp = if is_crit {
            (base * HIT_STAGGER_CRIT_MULTIPLIER).min(2.5)
        } else {
            base
        };
        self.dir_xy = normalize_horizontal_dir_local(hit_dir_local);
        self.amplitude = amp;
        self.elapsed_s = 0.0;
        self.active = true;
        self.last_was_crit = is_crit;
        self.cooldown_remaining_s = self.cooldown_s;
        true
    }

    /// Advances the stagger timer and spam-throttle cooldown by `dt_sec` seconds (non-finite or
    /// non-positive `dt_sec` is ignored) and returns the current [`HitStaggerSample`].
    pub fn tick(&mut self, dt_sec: f32) -> HitStaggerSample {
        if dt_sec.is_finite() && dt_sec > 0.0 {
            self.cooldown_remaining_s = (self.cooldown_remaining_s - dt_sec).max(0.0);
            if self.active {
                self.elapsed_s += dt_sec;
                if self.elapsed_s >= self.duration_s {
                    self.elapsed_s = self.duration_s;
                    self.active = false;
                }
            }
        }
        self.sample()
    }

    /// Evaluates the current damped-spring flinch sample without mutating state.
    pub fn sample(&self) -> HitStaggerSample {
        if !self.active || !(self.duration_s.is_finite() && self.duration_s > 0.0) {
            return HitStaggerSample::default();
        }
        let u = (f64::from(self.elapsed_s) / f64::from(self.duration_s)).clamp(0.0, 1.0);
        let env = damped_stagger_envelope(u);
        let amp = f64::from(self.amplitude.clamp(0.0, 2.5));
        let weight = (env * amp).clamp(0.0, 2.5) as f32;
        let angle = (env * amp * f64::from(HIT_STAGGER_BASE_ANGLE_RAD))
            .min(f64::from(HIT_STAGGER_MAX_ANGLE_RAD));
        let pitch_rad = (angle * self.dir_xy[0]) as f32;
        let roll_rad = (-angle * self.dir_xy[1]) as f32;
        let tilt_quat = tilt_quat_towards_xy(self.dir_xy, angle);
        let recoil_mag = (env * amp * 3.5).min(f64::from(HIT_STAGGER_MAX_RECOIL_UU));
        let recoil_offset_local = [
            (recoil_mag * self.dir_xy[0]) as f32,
            (recoil_mag * self.dir_xy[1]) as f32,
            0.0,
        ];
        HitStaggerSample {
            active: true,
            weight,
            angle_rad: angle as f32,
            pitch_rad,
            roll_rad,
            dir_xy: [self.dir_xy[0] as f32, self.dir_xy[1] as f32],
            tilt_quat,
            recoil_offset_local,
            clip_time_sec: self.elapsed_s.clamp(0.0, self.duration_s),
        }
    }

    /// `true` while a stagger impulse is currently active.
    pub fn is_active(&self) -> bool {
        self.active
    }

    /// Remaining cooldown seconds before another hit-stagger impulse can fire.
    pub fn cooldown_remaining_s(&self) -> f32 {
        self.cooldown_remaining_s
    }

    /// Whether the most recent triggered stagger came from a critical hit.
    pub fn last_was_crit(&self) -> bool {
        self.last_was_crit
    }

    /// Resets the controller back to idle with zero cooldown.
    pub fn reset(&mut self) {
        self.active = false;
        self.elapsed_s = 0.0;
        self.cooldown_remaining_s = 0.0;
        self.amplitude = 0.0;
        self.last_was_crit = false;
    }
}

/// Evaluated per-frame procedural death-collapse & corpse-dissolve sample
/// (**UNVERIFIED** host calibration).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DeathCollapseSample {
    /// `true` once death collapse has been triggered.
    pub active: bool,
    /// Monotonic collapse progress in `0.0..=1.0`, permanently clamped at `1.0` once grounded.
    pub progress: f32,
    /// Monotonic fall angle in radians (`0.0..=85 deg`), clamped permanently at target angle.
    pub fall_angle_rad: f32,
    /// Directional pitch component around pawn-local `+Y`.
    pub pitch_rad: f32,
    /// Directional roll component around pawn-local `+X`.
    pub roll_rad: f32,
    /// Unit quaternion tipping local `+Z` along `fall_dir_local` by `fall_angle_rad`.
    pub fall_quat: Quat,
    /// Downward shift of the pawn's torso center in uu (`0.0` standing, monotonically increasing).
    pub center_drop_uu: f32,
    /// Resulting height of the pawn's torso center above ground `z = 0` (`>= ground_radius_uu`,
    /// guaranteeing zero floor sinking).
    pub center_height_uu: f32,
    /// Upward root-pivot clearance lift in uu (`ground_radius_uu * (1 - cos(fall_angle))`) so a
    /// feet-origin mesh rests on the floor without dipping below `z = 0`.
    pub root_lift_uu: f32,
    /// Corpse visibility / dissolve alpha in `0.0..=1.0` (`1.0` during collapse and linger, smooth
    /// fade to `0.0` during dissolve).
    pub dissolve_alpha: f32,
    /// Elapsed death time in seconds for sampling a cooked `Death` clip with [`Wrap::Clamp`].
    pub clip_time_sec: f32,
    /// `true` once the body has reached its grounded rest angle (`progress >= 1.0`).
    pub collapsed: bool,
    /// `true` once the corpse linger + dissolve phases have finished (`dissolve_alpha <= 0.0`).
    pub fully_dissolved: bool,
}

impl Default for DeathCollapseSample {
    fn default() -> Self {
        Self {
            active: false,
            progress: 0.0,
            fall_angle_rad: 0.0,
            pitch_rad: 0.0,
            roll_rad: 0.0,
            fall_quat: [0.0, 0.0, 0.0, 1.0],
            center_drop_uu: 0.0,
            center_height_uu: DEFAULT_CORPSE_CAPSULE_HEIGHT_UU * 0.5,
            root_lift_uu: 0.0,
            dissolve_alpha: 1.0,
            clip_time_sec: 0.0,
            collapsed: false,
            fully_dissolved: false,
        }
    }
}

/// Self-contained death-collapse & corpse-dissolve controller (`~0.55 s` smooth fall to `~85 deg`
/// with zero floor sinking, followed by corpse linger and `1.0 -> 0.0` dissolve alpha;
/// **UNVERIFIED** host calibration).
///
/// AI-assisted (Antigravity / Gemini 4 Neon). Drives either a discovered cooked `Death` clip
/// (clamped at its final frame) or the procedural fall-to-ground transform when no cooked death
/// sequence exists for the archetype.
#[derive(Debug, Clone, PartialEq)]
pub struct DeathCollapseState {
    active: bool,
    elapsed_s: f32,
    collapse_duration_s: f32,
    linger_duration_s: f32,
    dissolve_duration_s: f32,
    dir_xy: [f64; 2],
}

impl Default for DeathCollapseState {
    fn default() -> Self {
        Self::new()
    }
}

impl DeathCollapseState {
    /// Creates an inactive death-collapse controller with default host timings
    /// (`collapse = 0.55 s`, `linger = 6.0 s`, `dissolve = 1.8 s`; **UNVERIFIED**).
    pub fn new() -> Self {
        Self {
            active: false,
            elapsed_s: 0.0,
            collapse_duration_s: DEATH_COLLAPSE_DURATION_S,
            linger_duration_s: CORPSE_LINGER_DURATION_S,
            dissolve_duration_s: CORPSE_DISSOLVE_DURATION_S,
            dir_xy: [-1.0, 0.0],
        }
    }

    /// Creates a death-collapse controller with custom finite non-negative timings (**UNVERIFIED**).
    pub fn with_timings(
        collapse_duration_s: f32,
        linger_duration_s: f32,
        dissolve_duration_s: f32,
    ) -> Self {
        let clean = |v: f32, fallback: f32| {
            if v.is_finite() && v >= 0.0 { v } else { fallback }
        };
        Self {
            active: false,
            elapsed_s: 0.0,
            collapse_duration_s: clean(collapse_duration_s, DEATH_COLLAPSE_DURATION_S),
            linger_duration_s: clean(linger_duration_s, CORPSE_LINGER_DURATION_S),
            dissolve_duration_s: clean(dissolve_duration_s, CORPSE_DISSOLVE_DURATION_S),
            dir_xy: [-1.0, 0.0],
        }
    }

    /// Begins a death collapse falling along `fall_dir_local` (normalized horizontal XY in
    /// pawn-local space; defaults to backward `[-1, 0]` for non-finite/zero input). Idempotent once
    /// already dying/dead (returns `false` on duplicate triggers so follow-up pellets do not reset
    /// a collapsing corpse upright).
    pub fn trigger_death_collapse(&mut self, fall_dir_local: [f32; 3]) -> bool {
        if self.active {
            return false;
        }
        self.dir_xy = normalize_horizontal_dir_local(fall_dir_local);
        self.elapsed_s = 0.0;
        self.active = true;
        true
    }

    /// Advances the death collapse / linger / dissolve clock by `dt_sec` seconds and returns a
    /// [`DeathCollapseSample`] using default capsule dimensions.
    pub fn tick(&mut self, dt_sec: f32) -> DeathCollapseSample {
        if self.active && dt_sec.is_finite() && dt_sec > 0.0 {
            self.elapsed_s += dt_sec;
        }
        self.sample(
            DEFAULT_CORPSE_CAPSULE_HEIGHT_UU,
            DEFAULT_CORPSE_GROUND_RADIUS_UU,
        )
    }

    /// Evaluates the collapse kinematics and corpse dissolve alpha for a pawn of standing height
    /// `capsule_height_uu` and resting body radius `ground_radius_uu` without mutating state.
    pub fn sample(
        &self,
        capsule_height_uu: f32,
        ground_radius_uu: f32,
    ) -> DeathCollapseSample {
        let h = if capsule_height_uu.is_finite() && capsule_height_uu > 0.0 {
            f64::from(capsule_height_uu)
        } else {
            f64::from(DEFAULT_CORPSE_CAPSULE_HEIGHT_UU)
        };
        let r_raw = if ground_radius_uu.is_finite() && ground_radius_uu >= 0.0 {
            f64::from(ground_radius_uu)
        } else {
            f64::from(DEFAULT_CORPSE_GROUND_RADIUS_UU)
        };
        let r = r_raw.min(h * 0.5);

        if !self.active {
            return DeathCollapseSample {
                center_height_uu: (h * 0.5) as f32,
                ..DeathCollapseSample::default()
            };
        }

        let u = if self.collapse_duration_s > 0.0 {
            f64::from(self.elapsed_s) / f64::from(self.collapse_duration_s)
        } else {
            1.0
        };
        let progress = monotonic_collapse_progress(u);
        let fall_angle = f64::from(DEATH_COLLAPSE_TARGET_ANGLE_RAD) * progress;
        let cos_a = cos_f64(fall_angle);
        let center_drop = (h * 0.5 - r).max(0.0) * (1.0 - cos_a);
        let center_height = (h * 0.5 - center_drop).max(r);
        let root_lift = r * (1.0 - cos_a);
        let fall_quat = tilt_quat_towards_xy(self.dir_xy, fall_angle);
        let pitch_rad = (fall_angle * self.dir_xy[0]) as f32;
        let roll_rad = (-fall_angle * self.dir_xy[1]) as f32;
        let dissolve_alpha = self.dissolve_alpha();

        DeathCollapseSample {
            active: true,
            progress: progress as f32,
            fall_angle_rad: fall_angle as f32,
            pitch_rad,
            roll_rad,
            fall_quat,
            center_drop_uu: center_drop as f32,
            center_height_uu: center_height as f32,
            root_lift_uu: root_lift as f32,
            dissolve_alpha,
            clip_time_sec: self.elapsed_s.max(0.0),
            collapsed: progress >= 1.0 - 1e-6,
            fully_dissolved: dissolve_alpha <= 0.0,
        }
    }

    /// `true` once death collapse has been triggered.
    pub fn is_active(&self) -> bool {
        self.active
    }

    /// Current corpse visibility alpha in `0.0..=1.0` (`1.0` while standing, collapsing, or
    /// lingering; decays linearly to `0.0` across `dissolve_duration_s`).
    pub fn dissolve_alpha(&self) -> f32 {
        if !self.active {
            return 1.0;
        }
        let linger_end = self.collapse_duration_s + self.linger_duration_s;
        if self.elapsed_s <= linger_end {
            return 1.0;
        }
        if self.dissolve_duration_s <= 0.0 {
            return 0.0;
        }
        (1.0 - (self.elapsed_s - linger_end) / self.dissolve_duration_s).clamp(0.0, 1.0)
    }

    /// `true` once collapse, linger, and dissolve have all completed (`dissolve_alpha == 0.0`).
    pub fn is_fully_dissolved(&self) -> bool {
        self.active && self.dissolve_alpha() <= 0.0
    }

    /// Resets back to standing/alive state (e.g. if an actor is respawned/reused).
    pub fn reset(&mut self) {
        self.active = false;
        self.elapsed_s = 0.0;
    }
}

/// Active elemental / Slag visual status aura category for pawn shading & VFX bursts
/// (**UNVERIFIED** host presentation).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ElementalAuraKind {
    /// Flickering fiery orange incendiary burn.
    Burn,
    /// Crackling electric blue-white electrocution.
    Shock,
    /// Bubbling toxic green acid corrosion.
    Corrosive,
    /// Saturated glowing purple Slag coating (visual priority when active alongside DoTs).
    Slag,
}

impl From<crate::ai::ElementalDotKind> for ElementalAuraKind {
    fn from(kind: crate::ai::ElementalDotKind) -> Self {
        match kind {
            crate::ai::ElementalDotKind::Fire => Self::Burn,
            crate::ai::ElementalDotKind::Shock => Self::Shock,
            crate::ai::ElementalDotKind::Corrosive => Self::Corrosive,
            crate::ai::ElementalDotKind::Slag => Self::Slag,
        }
    }
}

/// Per-frame elemental & Slag visual aura output consumed by `story_actors.rs` / `anim/gpu.rs`
/// (**UNVERIFIED** host calibration).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ElementalAuraSample {
    /// Linear RGB emissive tint (`[0.0, 0.0, 0.0]` when no status aura is active; clamped `<= 4.0`).
    pub emissive_tint_rgb: [f32; 3],
    /// Scalar emissive aura strength (`0.0` when inactive, `> 0.0` when active).
    pub emissive_strength: f32,
    /// `true` on fresh status onset and at periodic cadence ticks when VFX should emit a burst.
    pub particle_burst_due: bool,
    /// Primary aura element driving visual tone (`Slag` takes priority when active alongside DoTs).
    pub dominant_element: Option<ElementalAuraKind>,
}

impl Default for ElementalAuraSample {
    fn default() -> Self {
        Self {
            emissive_tint_rgb: [0.0, 0.0, 0.0],
            emissive_strength: 0.0,
            particle_burst_due: false,
            dominant_element: None,
        }
    }
}

impl ElementalAuraSample {
    /// Unpacks the core 3-tuple `(emissive_tint_rgb, emissive_strength, particle_burst_due)` for
    /// direct consumption by `story_actors.rs` / `anim/gpu.rs`.
    pub const fn to_tuple(&self) -> ([f32; 3], f32, bool) {
        (
            self.emissive_tint_rgb,
            self.emissive_strength,
            self.particle_burst_due,
        )
    }
}

/// Tracks active `Burn`, `Shock`, `Corrosive`, and `Slag` visual status timers on a pawn and
/// evaluates per-frame emissive tint, strength, and particle-burst timing
/// (**UNVERIFIED** host visual calibration).
///
/// AI-assisted (Antigravity / Gemini 4 Neon). When `Slag` is active alongside one or more DoTs,
/// Slag's saturated purple coating remains unmistakably visible while subtly blending the active
/// DoT glow.
#[derive(Debug, Clone, PartialEq)]
pub struct ElementalAuraState {
    burn_remaining_s: f32,
    shock_remaining_s: f32,
    corrosive_remaining_s: f32,
    slag_remaining_s: f32,
    elapsed_s: f64,
    burst_accum_s: f32,
    burst_interval_s: f32,
    pending_onset_burst: bool,
    particle_burst_due: bool,
}

impl Default for ElementalAuraState {
    fn default() -> Self {
        Self::new()
    }
}

impl ElementalAuraState {
    /// Creates an empty elemental/Slag aura tracker with zero active timers.
    pub fn new() -> Self {
        Self {
            burn_remaining_s: 0.0,
            shock_remaining_s: 0.0,
            corrosive_remaining_s: 0.0,
            slag_remaining_s: 0.0,
            elapsed_s: 0.0,
            burst_accum_s: 0.0,
            burst_interval_s: ELEMENTAL_AURA_BURST_INTERVAL_S,
            pending_onset_burst: false,
            particle_burst_due: false,
        }
    }

    /// Applies or refreshes `kind` for `duration_s` seconds (never shortening an existing longer
    /// timer; non-finite or non-positive `duration_s` is ignored). Schedules an immediate onset
    /// particle burst.
    pub fn apply(&mut self, kind: ElementalAuraKind, duration_s: f32) {
        if !duration_s.is_finite() || duration_s <= 0.0 {
            return;
        }
        let slot = match kind {
            ElementalAuraKind::Burn => &mut self.burn_remaining_s,
            ElementalAuraKind::Shock => &mut self.shock_remaining_s,
            ElementalAuraKind::Corrosive => &mut self.corrosive_remaining_s,
            ElementalAuraKind::Slag => &mut self.slag_remaining_s,
        };
        if duration_s > *slot {
            *slot = duration_s;
        }
        self.pending_onset_burst = true;
        self.particle_burst_due = true;
    }

    /// Clears a single status aura timer.
    pub fn clear_kind(&mut self, kind: ElementalAuraKind) {
        match kind {
            ElementalAuraKind::Burn => self.burn_remaining_s = 0.0,
            ElementalAuraKind::Shock => self.shock_remaining_s = 0.0,
            ElementalAuraKind::Corrosive => self.corrosive_remaining_s = 0.0,
            ElementalAuraKind::Slag => self.slag_remaining_s = 0.0,
        }
        if !self.any_active() {
            self.pending_onset_burst = false;
            self.particle_burst_due = false;
            self.burst_accum_s = 0.0;
        }
    }

    /// Clears all elemental and Slag aura timers immediately.
    pub fn clear(&mut self) {
        self.burn_remaining_s = 0.0;
        self.shock_remaining_s = 0.0;
        self.corrosive_remaining_s = 0.0;
        self.slag_remaining_s = 0.0;
        self.pending_onset_burst = false;
        self.particle_burst_due = false;
        self.burst_accum_s = 0.0;
    }

    /// Remaining active duration in seconds for `kind` (`0.0` when inactive).
    pub fn remaining_s(&self, kind: ElementalAuraKind) -> f32 {
        match kind {
            ElementalAuraKind::Burn => self.burn_remaining_s,
            ElementalAuraKind::Shock => self.shock_remaining_s,
            ElementalAuraKind::Corrosive => self.corrosive_remaining_s,
            ElementalAuraKind::Slag => self.slag_remaining_s,
        }
    }

    /// `true` when `kind` has remaining duration `> 0.0`.
    pub fn is_active(&self, kind: ElementalAuraKind) -> bool {
        self.remaining_s(kind) > 0.0
    }

    /// `true` when Slag coating is currently active.
    pub fn is_slagged(&self) -> bool {
        self.slag_remaining_s > 0.0
    }

    /// `true` when at least one elemental or Slag aura is active.
    pub fn any_active(&self) -> bool {
        self.burn_remaining_s > 0.0
            || self.shock_remaining_s > 0.0
            || self.corrosive_remaining_s > 0.0
            || self.slag_remaining_s > 0.0
    }

    /// Advances all status timers and procedural flicker/crackle/bubble phase by `dt_sec` seconds
    /// and returns the current frame's [`ElementalAuraSample`].
    pub fn tick(&mut self, dt_sec: f32) -> ElementalAuraSample {
        if dt_sec.is_finite() && dt_sec > 0.0 {
            self.burn_remaining_s = (self.burn_remaining_s - dt_sec).max(0.0);
            self.shock_remaining_s = (self.shock_remaining_s - dt_sec).max(0.0);
            self.corrosive_remaining_s = (self.corrosive_remaining_s - dt_sec).max(0.0);
            self.slag_remaining_s = (self.slag_remaining_s - dt_sec).max(0.0);
            let next_elapsed = self.elapsed_s + f64::from(dt_sec);
            self.elapsed_s = if next_elapsed.is_finite() { next_elapsed } else { 0.0 };

            if !self.any_active() {
                self.pending_onset_burst = false;
                self.particle_burst_due = false;
                self.burst_accum_s = 0.0;
            } else if self.pending_onset_burst {
                self.pending_onset_burst = false;
                self.particle_burst_due = true;
                self.burst_accum_s = 0.0;
            } else {
                if !self.burst_accum_s.is_finite() || self.burst_accum_s < 0.0 {
                    self.burst_accum_s = 0.0;
                }
                let next_accum = self.burst_accum_s + dt_sec;
                if self.burst_interval_s.is_finite() && self.burst_interval_s > 0.0 {
                    if !next_accum.is_finite() {
                        self.particle_burst_due = true;
                        self.burst_accum_s = 0.0;
                    } else if next_accum >= self.burst_interval_s {
                        self.particle_burst_due = true;
                        let wrapped = next_accum.rem_euclid(self.burst_interval_s);
                        self.burst_accum_s = if wrapped.is_finite() { wrapped } else { 0.0 };
                    } else {
                        self.particle_burst_due = false;
                        self.burst_accum_s = next_accum;
                    }
                } else {
                    self.particle_burst_due = false;
                    self.burst_accum_s = 0.0;
                }
            }
        }
        self.sample()
    }

    /// Evaluates the current frame's `(emissive_tint_rgb, emissive_strength, particle_burst_due)`
    /// without mutating timers (**UNVERIFIED** host visual calibration).
    pub fn sample(&self) -> ElementalAuraSample {
        if !self.any_active() {
            return ElementalAuraSample::default();
        }
        let t = self.elapsed_s;
        let tail = |rem: f32| -> f64 {
            if rem <= 0.0 || !rem.is_finite() {
                0.0
            } else {
                (f64::from(rem) / f64::from(ELEMENTAL_AURA_FADE_TAIL_S)).clamp(0.0, 1.0)
            }
        };

        // Accumulate active DoT elements (Burn, Shock, Corrosive) independently of Slag coating.
        let mut dot_rgb = [0.0f64; 3];
        let mut dot_weight_sum = 0.0f64;
        let mut dot_max_strength = 0.0f64;
        let mut best_dot: Option<(ElementalAuraKind, f32)> = None;

        if self.burn_remaining_s > 0.0 {
            let fade = tail(self.burn_remaining_s);
            let flicker =
                0.78 + 0.22 * (0.65 * sin_f64(t * 23.0) + 0.35 * sin_f64(t * 41.0));
            let s = 1.15 * flicker * fade;
            let rgb = [1.35 * flicker * fade, 0.42 * flicker * fade, 0.06 * flicker * fade];
            for k in 0..3 {
                dot_rgb[k] += rgb[k] * s;
            }
            dot_weight_sum += s;
            dot_max_strength = dot_max_strength.max(s);
            best_dot = Some((ElementalAuraKind::Burn, self.burn_remaining_s));
        }

        if self.shock_remaining_s > 0.0 {
            let fade = tail(self.shock_remaining_s);
            let s1 = sin_f64(t * 53.0);
            let s2 = cos_f64(t * 97.0);
            let crackle_spike = s1 * s2 > 0.55;
            let amp = if crackle_spike {
                1.35
            } else {
                0.74 + 0.26 * s1.abs()
            };
            let s = 1.20 * amp * fade;
            let rgb = if crackle_spike {
                [0.95 * fade, 1.18 * fade, 1.68 * fade]
            } else {
                [0.42 * amp * fade, 0.84 * amp * fade, 1.55 * amp * fade]
            };
            for k in 0..3 {
                dot_rgb[k] += rgb[k] * s;
            }
            dot_weight_sum += s;
            dot_max_strength = dot_max_strength.max(s);
            if best_dot.is_none_or(|(_, r)| self.shock_remaining_s > r) {
                best_dot = Some((ElementalAuraKind::Shock, self.shock_remaining_s));
            }
        }

        if self.corrosive_remaining_s > 0.0 {
            let fade = tail(self.corrosive_remaining_s);
            let bubble = 0.76 + 0.24 * (0.60 * sin_f64(t * 11.5) + 0.40 * cos_f64(t * 19.0));
            let s = 1.10 * bubble * fade;
            let rgb = [0.32 * bubble * fade, 1.38 * bubble * fade, 0.14 * bubble * fade];
            for k in 0..3 {
                dot_rgb[k] += rgb[k] * s;
            }
            dot_weight_sum += s;
            dot_max_strength = dot_max_strength.max(s);
            if best_dot.is_none_or(|(_, r)| self.corrosive_remaining_s > r) {
                best_dot = Some((ElementalAuraKind::Corrosive, self.corrosive_remaining_s));
            }
        }

        let dot_norm = if dot_weight_sum > 1e-9 {
            Some([
                dot_rgb[0] / dot_weight_sum,
                dot_rgb[1] / dot_weight_sum,
                dot_rgb[2] / dot_weight_sum,
            ])
        } else {
            None
        };

        // Slag coating carries BL2's iconic saturated glowing purple intensity and remains clearly
        // purple even when paired with Burn/Shock/Corrosive DoTs, ramping smoothly down across its
        // final fade tail (or handing off smoothly to any still-active DoT; **UNVERIFIED**).
        let (final_rgb, final_strength, dominant) = if self.slag_remaining_s > 0.0 {
            let fade = tail(self.slag_remaining_s);
            let shimmer = 0.90 + 0.10 * sin_f64(t * 7.5);
            let slag_strength = 1.55 * shimmer * fade;
            let slag_rgb = [0.98 * shimmer, 0.14 * shimmer, 1.72 * shimmer];
            if let Some(d_rgb) = dot_norm {
                // Keep Slag purple unmistakably dominant (70% at full strength) while handing off
                // smoothly to the active DoT during Slag's final fade tail.
                let w_slag = 0.70 * fade;
                let w_dot = 1.0 - w_slag;
                let blended = [
                    w_slag * slag_rgb[0] + w_dot * d_rgb[0],
                    w_slag * slag_rgb[1] + w_dot * d_rgb[1],
                    w_slag * slag_rgb[2] + w_dot * d_rgb[2],
                ];
                let strength = slag_strength.max(dot_max_strength) * (1.0 + 0.12 * fade);
                (blended, strength, Some(ElementalAuraKind::Slag))
            } else {
                let faded_rgb = [slag_rgb[0] * fade, slag_rgb[1] * fade, slag_rgb[2] * fade];
                (faded_rgb, slag_strength, Some(ElementalAuraKind::Slag))
            }
        } else if let Some(d_rgb) = dot_norm {
            (d_rgb, dot_max_strength, best_dot.map(|(k, _)| k))
        } else {
            ([0.0; 3], 0.0, None)
        };

        let clamp_c = |v: f64| -> f32 {
            if v.is_finite() && v > 0.0 {
                (v as f32).min(4.0)
            } else {
                0.0
            }
        };
        let strength_f32 = if final_strength.is_finite() && final_strength > 0.0 {
            (final_strength as f32).min(2.5)
        } else {
            0.0
        };

        ElementalAuraSample {
            emissive_tint_rgb: [
                clamp_c(final_rgb[0]),
                clamp_c(final_rgb[1]),
                clamp_c(final_rgb[2]),
            ],
            emissive_strength: strength_f32,
            particle_burst_due: self.particle_burst_due,
            dominant_element: dominant,
        }
    }
}

/// Deterministic BL2-style probabilistic elemental status proc roll (**UNVERIFIED** host stand-in
/// until native `ApplyDamage` status chance / resistance scaling is confirmed in-game).
///
/// Strictly honors:
/// - `proc_chance_0_to_1 <= 0.0` (or non-finite) -> always `false` (never procs),
/// - `proc_chance_0_to_1 >= 1.0` -> always `true`,
/// - intermediate `p in (0.0, 1.0)` -> unbiased comparison of `rng_u32 / 2^32 < p` (never forcing
///   100% status procs on elemental hits).
pub fn roll_elemental_proc(proc_chance_0_to_1: f32, rng_u32: u32) -> bool {
    if !proc_chance_0_to_1.is_finite() || proc_chance_0_to_1 <= 0.0 {
        return false;
    }
    if proc_chance_0_to_1 >= 1.0 {
        return true;
    }
    let u = f64::from(rng_u32) / 4_294_967_296.0;
    u < f64::from(proc_chance_0_to_1)
}

/// Combined pawn combat-reaction & elemental/Slag visual aura state (**UNVERIFIED** host stand-in).
///
/// Embedded inside [`Pawn`] and directly reusable per enemy entity inside `story_actors.rs` /
/// `play/combat.rs`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PawnReactionState {
    pub stagger: HitStaggerState,
    pub death: DeathCollapseState,
    pub aura: ElementalAuraState,
}

impl PawnReactionState {
    /// Creates an idle reaction controller with zero active stagger, collapse, or elemental aura.
    pub fn new() -> Self {
        Self::default()
    }

    /// Triggers a hit-stagger impulse when the pawn is still alive and not throttled by cooldown.
    pub fn trigger_hit_stagger(
        &mut self,
        hit_dir_local: [f32; 3],
        strength: f32,
        is_crit: bool,
    ) -> bool {
        if self.death.is_active() {
            return false;
        }
        self.stagger
            .trigger_hit_stagger(hit_dir_local, strength, is_crit)
    }

    /// Triggers a death collapse (clearing any in-flight hit stagger so collapse transitions cleanly).
    pub fn trigger_death_collapse(&mut self, fall_dir_local: [f32; 3]) -> bool {
        if self.death.trigger_death_collapse(fall_dir_local) {
            self.stagger.reset();
            true
        } else {
            false
        }
    }

    /// Applies or refreshes an elemental / Slag visual status aura timer.
    pub fn apply_elemental_aura(&mut self, kind: ElementalAuraKind, duration_s: f32) {
        self.aura.apply(kind, duration_s);
    }

    /// Advances stagger, death collapse, and elemental aura timers by `dt_sec` seconds.
    pub fn tick(&mut self, dt_sec: f32) {
        let _ = self.stagger.tick(dt_sec);
        let _ = self.death.tick(dt_sec);
        let _ = self.aura.tick(dt_sec);
    }

    /// Evaluates the current hit-stagger sample.
    pub fn sample_stagger(&self) -> HitStaggerSample {
        self.stagger.sample()
    }

    /// Evaluates the current death-collapse sample for the given capsule dimensions.
    pub fn sample_death(
        &self,
        capsule_height_uu: f32,
        ground_radius_uu: f32,
    ) -> DeathCollapseSample {
        self.death.sample(capsule_height_uu, ground_radius_uu)
    }

    /// Evaluates the current elemental / Slag aura visual sample.
    pub fn sample_aura(&self) -> ElementalAuraSample {
        self.aura.sample()
    }

    /// `true` once death collapse has begun.
    pub fn is_dead(&self) -> bool {
        self.death.is_active()
    }
}

/// Computes each bone's parent mesh-space rotation quaternion from `locals` in topological bone
/// order (`skeleton.parents[i] < i`).
fn parent_model_rotations(skeleton: &Skeleton, locals: &[Local]) -> Vec<Quat> {
    let mut model_rot: Vec<Quat> = Vec::with_capacity(locals.len());
    let mut parent_rot: Vec<Quat> = Vec::with_capacity(locals.len());
    for (idx, local) in locals.iter().enumerate() {
        let p_q = match skeleton.parents.get(idx).copied().flatten() {
            Some(p) => model_rot.get(p).copied().unwrap_or([0.0, 0.0, 0.0, 1.0]),
            None => [0.0, 0.0, 0.0, 1.0],
        };
        let l_q = normalize(local.rotation).unwrap_or([0.0, 0.0, 0.0, 1.0]);
        let m_q = normalize(mul(p_q, l_q)).unwrap_or(p_q);
        parent_rot.push(p_q);
        model_rot.push(m_q);
    }
    parent_rot
}

/// Layers a procedural upper-torso/head damped-spring hit stagger onto `pose` in mesh space so
/// pawns without a cooked `HitReact` sequence visibly pitch/tilt away from incoming fire
/// (**UNVERIFIED** host procedural pose layer).
pub fn apply_hit_stagger_to_pose(
    skeleton: &Skeleton,
    pose: &Pose,
    sample: &HitStaggerSample,
) -> Result<Pose, super::pose::AnimError> {
    if !sample.active
        || !(sample.angle_rad.is_finite() && sample.angle_rad.abs() > 1e-6)
        || pose.locals.is_empty()
    {
        return Ok(pose.clone());
    }

    let mut torso_idx: Option<usize> = None;
    let mut head_idx: Option<usize> = None;
    for (idx, name) in skeleton.names.iter().enumerate() {
        let low = name.to_ascii_lowercase();
        if torso_idx.is_none()
            && (low.contains("spine")
                || low.contains("torso")
                || low.contains("chest")
                || low.contains("upperbody"))
        {
            torso_idx = Some(idx);
        } else if head_idx.is_none() && (low.contains("head") || low.contains("neck")) {
            head_idx = Some(idx);
        }
    }

    let targets: [(Option<usize>, f64); 2] = match (torso_idx, head_idx) {
        (Some(t), Some(h)) => [(Some(t), 0.55), (Some(h), 0.45)],
        (Some(t), None) => [(Some(t), 1.0), (None, 0.0)],
        (None, Some(h)) => [(Some(h), 1.0), (None, 0.0)],
        (None, None) => {
            let fallback = if pose.locals.len() >= 2 { 1 } else { 0 };
            [(Some(fallback), 1.0), (None, 0.0)]
        }
    };

    let mut locals = pose.locals.clone();
    let dir_xy = [f64::from(sample.dir_xy[0]), f64::from(sample.dir_xy[1])];
    let angle = f64::from(sample.angle_rad);
    let recoil_mesh = [
        f64::from(sample.recoil_offset_local[0]),
        f64::from(sample.recoil_offset_local[1]),
        f64::from(sample.recoil_offset_local[2]),
    ];

    let mut applied_recoil = false;
    for (bone_opt, frac) in targets {
        let Some(bone_idx) = bone_opt else { continue };
        // Recompute parent rotations after each earlier target mutates so descendant bones (e.g.
        // `Head` under a tilted `Spine`) apply their mesh-space tilt around the exact live axis.
        let parent_rots = parent_model_rotations(skeleton, &locals);
        let Some(local) = locals.get_mut(bone_idx) else {
            continue;
        };
        let p_q = parent_rots
            .get(bone_idx)
            .copied()
            .unwrap_or([0.0, 0.0, 0.0, 1.0]);
        let inv_p = conjugate(p_q);
        let q_step_mesh = tilt_quat_towards_xy(dir_xy, angle * frac);
        let q_step_parent = mul(inv_p, mul(q_step_mesh, p_q));
        if let Some(next_rot) = normalize(mul(q_step_parent, local.rotation)) {
            local.rotation = next_rot;
        }
        if !applied_recoil && recoil_mesh.iter().all(|c| c.is_finite()) {
            let recoil_parent = rotate(inv_p, recoil_mesh);
            for k in 0..3 {
                local.translation[k] += recoil_parent[k];
            }
            applied_recoil = true;
        }
    }

    skeleton.pose_from_locals(locals)
}

/// Applies a procedural fall-to-ground death collapse transform onto `pose` (`0 -> ~85 deg` tip
/// around the ground contact point directly underneath the pawn's root, with ground-radius
/// clearance and zero floor sinking below `z = 0`; **UNVERIFIED** host procedural pose layer).
pub fn apply_death_collapse_to_pose(
    skeleton: &Skeleton,
    pose: &Pose,
    sample: &DeathCollapseSample,
) -> Result<Pose, super::pose::AnimError> {
    if !sample.active
        || !(sample.fall_angle_rad.is_finite() && sample.fall_angle_rad.abs() > 1e-6)
        || !sample.fall_quat.iter().all(|c| c.is_finite())
        || !sample.root_lift_uu.is_finite()
        || pose.locals.is_empty()
    {
        return Ok(pose.clone());
    }

    let mut locals = pose.locals.clone();
    let base_root_rot = normalize(locals[0].rotation).unwrap_or([0.0, 0.0, 0.0, 1.0]);
    let fall_q = normalize(sample.fall_quat).unwrap_or([0.0, 0.0, 0.0, 1.0]);
    let root_rot = normalize(mul(fall_q, base_root_rot)).unwrap_or(base_root_rot);
    // Pivot around the floor contact point `[tx, ty, 0]` beneath the root rather than `[0, 0, 0]`,
    // so a creature or bandit killed mid-run/lunge with non-zero root XY collapses smoothly onto
    // the ground right where it died instead of launching upward or sinking underground.
    let pivot_xy = [locals[0].translation[0], locals[0].translation[1]];
    let rel_rot = rotate(fall_q, [0.0, 0.0, locals[0].translation[2]]);
    locals[0].rotation = root_rot;
    locals[0].translation = [
        pivot_xy[0] + rel_rot[0],
        pivot_xy[1] + rel_rot[1],
        rel_rot[2] + f64::from(sample.root_lift_uu),
    ];

    let collapsed = skeleton.pose_from_locals(locals.clone())?;
    // Zero-floor-sinking guard: if any skeleton bone dipped below `z = 0`, lift the root cleanly
    // so every bone stays at or above the floor plane.
    let min_z = collapsed
        .model
        .iter()
        .map(|m| m.translation[2])
        .fold(f64::INFINITY, f64::min);
    if min_z.is_finite() && min_z < 0.0 {
        locals[0].translation[2] += -min_z;
        return skeleton.pose_from_locals(locals);
    }
    Ok(collapsed)
}

// --- Wave 15: Directional Hit-Flinch, Elemental Agony Collapse & Boss Choreo Pose Hooks (UNVERIFIED) ---

/// Distinction between headshot/crit snap-back, torso flinch, and directional staggers so enemies
/// visibly recoil according to impact zone without breaking lower-body locomotion cycles
/// (**UNVERIFIED** clean-room host tuning).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum EnemyHitReactionKind {
    /// Sharp high-weight head/neck snap-back on critical hits or headshots.
    CritHeadSnap,
    /// Moderate upper-spine/chest recoil on body hits.
    #[default]
    TorsoFlinch,
    /// Heavy backward stagger across upper spine, chest, neck, and head.
    StaggerBackward,
    /// Lateral stagger tilting upper torso sideways away from flanking/explosive impact.
    StaggerSide,
}

impl EnemyHitReactionKind {
    /// All enemy hit-reaction categories in deterministic order.
    pub const ALL: [Self; 4] = [
        Self::CritHeadSnap,
        Self::TorsoFlinch,
        Self::StaggerBackward,
        Self::StaggerSide,
    ];

    /// Exponential decay rate (`lambda` in `exp(-lambda * t)`) controlling recoil snap-back speed
    /// (**UNVERIFIED** host tuning).
    pub const fn decay_rate(self) -> f32 {
        match self {
            Self::CritHeadSnap => 11.0,
            Self::TorsoFlinch => 9.5,
            Self::StaggerBackward => 6.0,
            Self::StaggerSide => 6.5,
        }
    }

    /// Maximum active duration in seconds before the overlay snaps cleanly to inactive
    /// (**UNVERIFIED** host tuning).
    pub const fn max_duration_s(self) -> f32 {
        match self {
            Self::CritHeadSnap => 0.34,
            Self::TorsoFlinch => 0.30,
            Self::StaggerBackward => 0.55,
            Self::StaggerSide => 0.50,
        }
    }

    /// Maximum additive tilt angle in radians (**UNVERIFIED** host tuning).
    pub const fn max_angle_rad(self) -> f32 {
        match self {
            Self::CritHeadSnap => 0.56,
            Self::TorsoFlinch => 0.28,
            Self::StaggerBackward => 0.44,
            Self::StaggerSide => 0.38,
        }
    }

    /// Maximum mesh-space recoil offset in uu (**UNVERIFIED** host tuning).
    pub const fn max_recoil_uu(self) -> f32 {
        match self {
            Self::CritHeadSnap => 6.0,
            Self::TorsoFlinch => 4.5,
            Self::StaggerBackward => 10.0,
            Self::StaggerSide => 8.5,
        }
    }

    /// Bone-mask weight (`0.0..=1.0`) for `bone_name`. Lower-body and locomotion bones always
    /// return exact `0.0` so walking/running cycles remain intact (**UNVERIFIED** host mapping).
    pub fn bone_weight(self, bone_name: &str) -> f32 {
        let low = bone_name.to_ascii_lowercase();
        if low.contains("root")
            || low.contains("pelvis")
            || low.contains("hip")
            || low.contains("thigh")
            || low.contains("calf")
            || low.contains("shin")
            || low.contains("knee")
            || low.contains("foot")
            || low.contains("toe")
            || low.contains("ankle")
            || low.contains("leg")
        {
            return 0.0;
        }
        let is_head = low.contains("head");
        let is_neck = low.contains("neck");
        let is_upper_spine = low.contains("spine2")
            || low.contains("spine_2")
            || low.contains("spine3")
            || low.contains("spine_3")
            || low.contains("chest")
            || low.contains("upperbody")
            || low.contains("ribcage");
        let is_spine = is_upper_spine || low.contains("spine") || low.contains("torso");

        match self {
            Self::CritHeadSnap => {
                if is_head {
                    1.0
                } else if is_neck {
                    0.70
                } else if is_upper_spine {
                    0.28
                } else if is_spine {
                    0.15
                } else {
                    0.0
                }
            }
            Self::TorsoFlinch => {
                if is_upper_spine {
                    0.85
                } else if is_spine {
                    0.60
                } else if is_neck {
                    0.35
                } else if is_head {
                    0.25
                } else {
                    0.0
                }
            }
            Self::StaggerBackward | Self::StaggerSide => {
                if is_upper_spine {
                    1.0
                } else if is_spine {
                    0.85
                } else if is_neck {
                    0.50
                } else if is_head {
                    0.40
                } else {
                    0.0
                }
            }
        }
    }
}

/// Evaluated per-frame directional hit-flinch additive sample (**UNVERIFIED** host tuning).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EnemyHitFlinchSample {
    /// `true` while an additive hit-flinch reaction is active.
    pub active: bool,
    /// Reaction category driving bone-mask weights and decay rate.
    pub kind: EnemyHitReactionKind,
    /// Exponentially decayed intensity in `0.0..=1.0`.
    pub intensity: f32,
    /// Clamped mesh-space tilt angle in radians (`0.0..=kind.max_angle_rad()`).
    pub angle_rad: f32,
    /// Unit horizontal push direction `[dx, dy]` in pawn-local space.
    pub dir_xy: [f32; 2],
    /// Damped mesh-space recoil offset in uu.
    pub recoil_local_uu: [f32; 3],
    /// Elapsed seconds since trigger.
    pub elapsed_s: f32,
}

impl Default for EnemyHitFlinchSample {
    fn default() -> Self {
        Self {
            active: false,
            kind: EnemyHitReactionKind::TorsoFlinch,
            intensity: 0.0,
            angle_rad: 0.0,
            dir_xy: [-1.0, 0.0],
            recoil_local_uu: [0.0; 3],
            elapsed_s: 0.0,
        }
    }
}

/// Bounded, `Send + Sync` directional hit-flinch controller using finite-guarded exponential
/// decay (**UNVERIFIED** clean-room host tuning).
#[derive(Debug, Clone, PartialEq)]
pub struct EnemyHitFlinchState {
    active: bool,
    kind: EnemyHitReactionKind,
    initial_strength: f32,
    elapsed_s: f32,
    dir_xy: [f64; 2],
}

impl Default for EnemyHitFlinchState {
    fn default() -> Self {
        Self::new()
    }
}

impl EnemyHitFlinchState {
    /// Creates an idle hit-flinch controller.
    pub fn new() -> Self {
        Self {
            active: false,
            kind: EnemyHitReactionKind::TorsoFlinch,
            initial_strength: 0.0,
            elapsed_s: 0.0,
            dir_xy: [-1.0, 0.0],
        }
    }

    /// Triggers a directional hit-flinch reaction. Rejects non-finite or non-positive `strength`.
    /// Non-finite or zero `hit_dir_local` falls back cleanly to backward `[-1.0, 0.0]`.
    pub fn trigger(
        &mut self,
        kind: EnemyHitReactionKind,
        hit_dir_local: [f32; 3],
        strength: f32,
    ) -> bool {
        if !strength.is_finite() || strength <= 0.0 {
            return false;
        }
        let dir = match kind {
            EnemyHitReactionKind::StaggerBackward => {
                let d = normalize_horizontal_dir_local(hit_dir_local);
                // Ensure backward bias when input direction is neutral.
                if d[0] > 0.25 { [-d[0], d[1]] } else { d }
            }
            EnemyHitReactionKind::StaggerSide => {
                let d = normalize_horizontal_dir_local(hit_dir_local);
                // Bias sideways perpendicular if impact is purely axial.
                if d[1].abs() < 0.15 { [0.15, 0.988_686] } else { d }
            }
            EnemyHitReactionKind::CritHeadSnap | EnemyHitReactionKind::TorsoFlinch => {
                normalize_horizontal_dir_local(hit_dir_local)
            }
        };
        self.kind = kind;
        self.initial_strength = strength.clamp(0.0, 1.0);
        self.elapsed_s = 0.0;
        self.dir_xy = dir;
        self.active = true;
        true
    }

    /// Advances the exponential decay clock by `dt_sec` seconds (ignoring `0`, negative, `NaN`,
    /// or `Inf`; clamping hitch steps to `10.0 s`) and returns the current sample.
    pub fn tick(&mut self, dt_sec: f32) -> EnemyHitFlinchSample {
        if self.active && dt_sec.is_finite() && dt_sec > 0.0 {
            self.elapsed_s = (self.elapsed_s + dt_sec.min(10.0)).min(self.kind.max_duration_s());
            if self.elapsed_s >= self.kind.max_duration_s() {
                self.active = false;
            }
        }
        let sample = self.sample();
        if self.active && sample.intensity < 1e-3 {
            self.active = false;
            return EnemyHitFlinchSample {
                kind: self.kind,
                ..EnemyHitFlinchSample::default()
            };
        }
        sample
    }

    /// Evaluates the current exponentially decayed hit-flinch sample without mutating state.
    pub fn sample(&self) -> EnemyHitFlinchSample {
        if !self.active {
            return EnemyHitFlinchSample {
                kind: self.kind,
                ..EnemyHitFlinchSample::default()
            };
        }
        let t = if self.elapsed_s.is_finite() && self.elapsed_s >= 0.0 {
            f64::from(self.elapsed_s)
        } else {
            0.0
        };
        let lambda = f64::from(self.kind.decay_rate());
        let decay = exp_f64(-lambda * t);
        let intensity_f64 = if decay.is_finite() {
            (f64::from(self.initial_strength.clamp(0.0, 1.0)) * decay).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let angle = (intensity_f64 * f64::from(self.kind.max_angle_rad()))
            .clamp(0.0, f64::from(self.kind.max_angle_rad()));
        let recoil_mag = (intensity_f64 * f64::from(self.kind.max_recoil_uu()))
            .clamp(0.0, f64::from(self.kind.max_recoil_uu()));
        EnemyHitFlinchSample {
            active: true,
            kind: self.kind,
            intensity: intensity_f64 as f32,
            angle_rad: angle as f32,
            dir_xy: [self.dir_xy[0] as f32, self.dir_xy[1] as f32],
            recoil_local_uu: [
                (recoil_mag * self.dir_xy[0]) as f32,
                (recoil_mag * self.dir_xy[1]) as f32,
                0.0,
            ],
            elapsed_s: t as f32,
        }
    }

    /// Whether a hit-flinch overlay is currently active.
    pub fn is_active(&self) -> bool {
        self.active
    }

    /// Resets back to inactive.
    pub fn reset(&mut self) {
        self.active = false;
        self.initial_strength = 0.0;
        self.elapsed_s = 0.0;
    }
}

/// Applies an [`EnemyHitFlinchSample`] onto `pose` through [`apply_additive_flinch_overlay`]
/// using bone-category weights so head/neck/upper-spine recoil without modifying lower-body
/// locomotion bones (**UNVERIFIED** host additive pose layer).
pub fn apply_enemy_hit_flinch_to_pose(
    skeleton: &Skeleton,
    pose: &Pose,
    sample: &EnemyHitFlinchSample,
) -> Result<Pose, super::pose::AnimError> {
    if !sample.active
        || !(sample.intensity.is_finite() && sample.intensity > 1e-6)
        || !(sample.angle_rad.is_finite() && sample.angle_rad.abs() > 1e-6)
        || pose.locals.is_empty()
    {
        return Ok(pose.clone());
    }

    let dir_xy = normalize_horizontal_dir_local([sample.dir_xy[0], sample.dir_xy[1], 0.0]);
    let q_tilt = tilt_quat_towards_xy(dir_xy, f64::from(sample.angle_rad));
    let recoil = if sample.recoil_local_uu.iter().all(|c| c.is_finite()) {
        [
            f64::from(sample.recoil_local_uu[0]),
            f64::from(sample.recoil_local_uu[1]),
            f64::from(sample.recoil_local_uu[2]),
        ]
    } else {
        [0.0; 3]
    };

    let deltas: Vec<AdditiveBoneDelta> = skeleton
        .names
        .iter()
        .map(|name| {
            let w = f64::from(sample.kind.bone_weight(name));
            if w <= 1e-6 {
                AdditiveBoneDelta::identity()
            } else {
                // Only apply recoil translation on upper-spine bones to avoid shearing the neck.
                let low = name.to_ascii_lowercase();
                let t = if low.contains("spine") || low.contains("torso") || low.contains("chest") {
                    recoil
                } else {
                    [0.0; 3]
                };
                AdditiveBoneDelta::new(q_tilt, t, w)
            }
        })
        .collect();

    let mut locals = pose.locals.clone();
    let _ = apply_additive_flinch_overlay(skeleton, &mut locals, &deltas);
    skeleton.pose_from_locals(locals)
}

/// Death collapse & elemental agony curve style aligned with Wave 14 `#1377`
/// `ElementalDeathDissolveState` durations (`1.1–1.6 s`; **UNVERIFIED** clean-room host tuning).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum DeathCollapseStyle {
    /// Standard grounded slump/fall (`1.20 s`).
    #[default]
    NormalSlump,
    /// High-frequency electrocution tremor jitter while collapsing (`1.45 s`).
    ElectrocutionTremor,
    /// Corrosive agony forward hunch while dissolving/collapsing (`1.60 s`).
    CorrosiveHunch,
    /// Explosive knockback ballistic arc and tumble (`1.10 s`).
    ExplosiveKnockbackTumble,
}

impl DeathCollapseStyle {
    /// All death collapse & elemental agony styles in deterministic order.
    pub const ALL: [Self; 4] = [
        Self::NormalSlump,
        Self::ElectrocutionTremor,
        Self::CorrosiveHunch,
        Self::ExplosiveKnockbackTumble,
    ];

    /// Total collapse duration in seconds (`1.10..=1.60 s`, aligned with Wave 14 `#1377`
    /// `ElementalDeathDissolveState`; **UNVERIFIED** host tuning).
    pub const fn duration_s(self) -> f32 {
        match self {
            Self::NormalSlump => 1.20,
            Self::ElectrocutionTremor => 1.45,
            Self::CorrosiveHunch => 1.60,
            Self::ExplosiveKnockbackTumble => 1.10,
        }
    }

    /// Target ground-collapse root tilt angle in radians (**UNVERIFIED** host tuning).
    pub const fn target_fall_angle_rad(self) -> f32 {
        match self {
            Self::NormalSlump => 85.0 * std::f32::consts::PI / 180.0,
            Self::ElectrocutionTremor => 84.0 * std::f32::consts::PI / 180.0,
            Self::CorrosiveHunch => 78.0 * std::f32::consts::PI / 180.0,
            Self::ExplosiveKnockbackTumble => 92.0 * std::f32::consts::PI / 180.0,
        }
    }
}

/// Evaluated per-frame death collapse & elemental agony curve sample (**UNVERIFIED** host tuning).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ElementalAgonySample {
    pub active: bool,
    pub style: DeathCollapseStyle,
    /// Monotonic frame-rate-independent collapse progress in `0.0..=1.0`.
    pub progress: f32,
    /// Collapse duration in seconds (`1.10..=1.60 s` default).
    pub duration_s: f32,
    /// Elapsed collapse time in seconds.
    pub elapsed_s: f32,
    /// Root fall tilt angle in radians.
    pub fall_angle_rad: f32,
    /// Unit quaternion tipping local `+Z` along `fall_dir_local` by `fall_angle_rad`.
    pub fall_quat: Quat,
    /// Forward spine hunch angle in radians (pronounced for [`DeathCollapseStyle::CorrosiveHunch`]).
    pub spine_hunch_rad: f32,
    /// High-frequency decaying electrocution tremor angle in radians (non-zero for
    /// [`DeathCollapseStyle::ElectrocutionTremor`] while collapsing).
    pub tremor_offset_rad: f32,
    /// Knockback slide/arc translation in pawn-local uu (pronounced for
    /// [`DeathCollapseStyle::ExplosiveKnockbackTumble`]).
    pub knockback_offset_local_uu: [f32; 3],
    /// Ground clearance lift in uu preventing floor sinking.
    pub root_lift_uu: f32,
    /// `true` once `progress >= 1.0`.
    pub complete: bool,
}

impl Default for ElementalAgonySample {
    fn default() -> Self {
        Self {
            active: false,
            style: DeathCollapseStyle::NormalSlump,
            progress: 0.0,
            duration_s: DeathCollapseStyle::NormalSlump.duration_s(),
            elapsed_s: 0.0,
            fall_angle_rad: 0.0,
            fall_quat: [0.0, 0.0, 0.0, 1.0],
            spine_hunch_rad: 0.0,
            tremor_offset_rad: 0.0,
            knockback_offset_local_uu: [0.0; 3],
            root_lift_uu: 0.0,
            complete: false,
        }
    }
}

/// Frame-rate-independent death collapse & elemental agony curve controller (`1.1–1.6 s`,
/// NaN/Inf/zero-dt safe; **UNVERIFIED** clean-room host tuning).
#[derive(Debug, Clone, PartialEq)]
pub struct ElementalAgonyState {
    active: bool,
    style: DeathCollapseStyle,
    elapsed_s: f32,
    duration_s: f32,
    dir_xy: [f64; 2],
}

impl Default for ElementalAgonyState {
    fn default() -> Self {
        Self::new()
    }
}

impl ElementalAgonyState {
    /// Creates an inactive elemental agony collapse controller.
    pub fn new() -> Self {
        Self {
            active: false,
            style: DeathCollapseStyle::NormalSlump,
            elapsed_s: 0.0,
            duration_s: DeathCollapseStyle::NormalSlump.duration_s(),
            dir_xy: [-1.0, 0.0],
        }
    }

    /// Triggers a collapse of `style` falling along `fall_dir_local`. Idempotent once active.
    pub fn trigger(&mut self, style: DeathCollapseStyle, fall_dir_local: [f32; 3]) -> bool {
        if self.active {
            return false;
        }
        self.style = style;
        self.duration_s = style.duration_s();
        self.elapsed_s = 0.0;
        self.dir_xy = normalize_horizontal_dir_local(fall_dir_local);
        self.active = true;
        true
    }

    /// Advances the collapse timer by `dt_sec` seconds (ignoring `0`, negative, `NaN`, or `Inf`;
    /// clamping hitch steps to `10.0 s`) and returns the current sample.
    pub fn tick(&mut self, dt_sec: f32) -> ElementalAgonySample {
        if self.active && dt_sec.is_finite() && dt_sec > 0.0 {
            self.elapsed_s = (self.elapsed_s + dt_sec.min(10.0)).min(self.duration_s);
        }
        self.sample()
    }

    /// Evaluates the current collapse & elemental agony sample without mutating state.
    pub fn sample(&self) -> ElementalAgonySample {
        if !self.active {
            return ElementalAgonySample {
                style: self.style,
                duration_s: self.duration_s,
                ..ElementalAgonySample::default()
            };
        }
        let dur = if self.duration_s.is_finite() && self.duration_s > 0.0 {
            f64::from(self.duration_s)
        } else {
            f64::from(self.style.duration_s())
        };
        let elapsed = if self.elapsed_s.is_finite() && self.elapsed_s >= 0.0 {
            f64::from(self.elapsed_s).min(dur)
        } else {
            0.0
        };
        let u = (elapsed / dur).clamp(0.0, 1.0);
        let progress = monotonic_collapse_progress(u);
        let fall_angle = f64::from(self.style.target_fall_angle_rad()) * progress;
        let cos_a = cos_f64(fall_angle);
        let root_lift = f64::from(DEFAULT_CORPSE_GROUND_RADIUS_UU) * (1.0 - cos_a);

        let (spine_hunch_rad, tremor_offset_rad, knockback_offset_local_uu) = match self.style {
            DeathCollapseStyle::NormalSlump => (0.18 * progress, 0.0, [0.0; 3]),
            DeathCollapseStyle::ElectrocutionTremor => {
                // High-frequency spasm jitter strongest during the first 75% of the collapse,
                // decaying cleanly to 0.0 at rest (**UNVERIFIED**).
                let env = (1.0 - u).max(0.0) * (1.0 - u).max(0.0);
                let tremor = 0.20 * env * sin_f64(elapsed * 48.0);
                let t = if tremor.is_finite() { tremor } else { 0.0 };
                (0.14 * progress, t, [0.0; 3])
            }
            DeathCollapseStyle::CorrosiveHunch => {
                // Pronounced forward curling hunch peaking early as acid eats through armor/flesh.
                let hunch = 0.58 * (1.0 - exp_f64(-3.8 * u)).clamp(0.0, 1.0);
                (hunch, 0.0, [0.0; 3])
            }
            DeathCollapseStyle::ExplosiveKnockbackTumble => {
                // Ballistic arc (rises then lands at u = 1.0) + horizontal knockback slide.
                let slide = 68.0 * (1.0 - exp_f64(-3.0 * u)).clamp(0.0, 1.0);
                let arc_z = 38.0 * sin_f64(std::f64::consts::PI * u).max(0.0);
                let z = if arc_z.is_finite() { arc_z } else { 0.0 };
                (
                    0.08 * progress,
                    0.0,
                    [
                        (slide * self.dir_xy[0]) as f32,
                        (slide * self.dir_xy[1]) as f32,
                        z as f32,
                    ],
                )
            }
        };

        let fall_quat = tilt_quat_towards_xy(self.dir_xy, fall_angle + tremor_offset_rad * 0.35);

        ElementalAgonySample {
            active: true,
            style: self.style,
            progress: progress as f32,
            duration_s: dur as f32,
            elapsed_s: elapsed as f32,
            fall_angle_rad: fall_angle as f32,
            fall_quat,
            spine_hunch_rad: spine_hunch_rad as f32,
            tremor_offset_rad: tremor_offset_rad as f32,
            knockback_offset_local_uu,
            root_lift_uu: root_lift as f32,
            complete: progress >= 1.0 - 1e-6,
        }
    }

    pub fn is_active(&self) -> bool {
        self.active
    }

    pub const fn style(&self) -> DeathCollapseStyle {
        self.style
    }

    pub fn reset(&mut self) {
        self.active = false;
        self.elapsed_s = 0.0;
    }
}

/// Applies an [`ElementalAgonySample`] onto `pose` with root fall/tumble, spine hunch/tremor
/// additive modulation, and a zero-floor-sinking clamp (`min_z >= 0.0`; **UNVERIFIED**).
pub fn apply_elemental_agony_to_pose(
    skeleton: &Skeleton,
    pose: &Pose,
    sample: &ElementalAgonySample,
) -> Result<Pose, super::pose::AnimError> {
    if !sample.active || pose.locals.is_empty() {
        return Ok(pose.clone());
    }
    let mut locals = pose.locals.clone();
    let root_rot = normalize(mul(sample.fall_quat, locals[0].rotation)).unwrap_or(locals[0].rotation);
    let pivot_xy = [locals[0].translation[0], locals[0].translation[1]];
    let rel_rot = rotate(sample.fall_quat, [0.0, 0.0, locals[0].translation[2]]);
    let kb = if sample.knockback_offset_local_uu.iter().all(|c| c.is_finite()) {
        [
            f64::from(sample.knockback_offset_local_uu[0]),
            f64::from(sample.knockback_offset_local_uu[1]),
            f64::from(sample.knockback_offset_local_uu[2]),
        ]
    } else {
        [0.0; 3]
    };
    let lift = if sample.root_lift_uu.is_finite() {
        f64::from(sample.root_lift_uu)
    } else {
        0.0
    };
    locals[0].rotation = root_rot;
    locals[0].translation = [
        pivot_xy[0] + rel_rot[0] + kb[0],
        pivot_xy[1] + rel_rot[1] + kb[1],
        rel_rot[2] + lift + kb[2],
    ];

    // Layer spine hunch and electrocution tremor onto upper-body bones via additive overlay.
    let hunch = if sample.spine_hunch_rad.is_finite() {
        f64::from(sample.spine_hunch_rad)
    } else {
        0.0
    };
    let tremor = if sample.tremor_offset_rad.is_finite() {
        f64::from(sample.tremor_offset_rad)
    } else {
        0.0
    };
    if hunch.abs() > 1e-6 || tremor.abs() > 1e-6 {
        let q_hunch = tilt_quat_towards_xy([1.0, 0.0], hunch);
        let q_tremor = tilt_quat_towards_xy([0.0, 1.0], tremor);
        let q_combined = normalize(mul(q_hunch, q_tremor)).unwrap_or([0.0, 0.0, 0.0, 1.0]);
        let deltas: Vec<AdditiveBoneDelta> = skeleton
            .names
            .iter()
            .map(|name| {
                let low = name.to_ascii_lowercase();
                if low.contains("spine") || low.contains("torso") || low.contains("chest") {
                    AdditiveBoneDelta::new(q_combined, [0.0; 3], 0.85)
                } else if low.contains("neck") || low.contains("head") {
                    AdditiveBoneDelta::new(q_combined, [0.0; 3], 0.55)
                } else {
                    AdditiveBoneDelta::identity()
                }
            })
            .collect();
        let _ = apply_additive_flinch_overlay(skeleton, &mut locals, &deltas);
    }

    let collapsed = skeleton.pose_from_locals(locals.clone())?;
    let min_z = collapsed
        .model
        .iter()
        .map(|m| m.translation[2])
        .fold(f64::INFINITY, f64::min);
    if min_z.is_finite() && min_z < 0.0 {
        locals[0].translation[2] += -min_z;
        return skeleton.pose_from_locals(locals);
    }
    Ok(collapsed)
}

/// Applies subtle procedural upper-body choreography offsets for [`BossChoreoWeights`]
/// (`IntroRoar` throws head/chest back, `PhaseTaunt` flares upright, `StaggerRecover` dips
/// forward, `Defeated` slumps down; `Idle` leaves `pose` unchanged; **UNVERIFIED**).
pub fn apply_boss_choreo_to_pose(
    skeleton: &Skeleton,
    pose: &Pose,
    weights: &BossChoreoWeights,
    time_in_state_s: f32,
) -> Result<Pose, super::pose::AnimError> {
    if pose.locals.is_empty() {
        return Ok(pose.clone());
    }
    let t = if time_in_state_s.is_finite() && time_in_state_s >= 0.0 {
        f64::from(time_in_state_s)
    } else {
        0.0
    };
    let clean_w = |w: f32| if w.is_finite() && w > 0.0 { f64::from(w.clamp(0.0, 1.0)) } else { 0.0 };
    let w_roar = clean_w(weights.intro_roar);
    let w_taunt = clean_w(weights.phase_taunt);
    let w_recover = clean_w(weights.stagger_recover);
    let w_defeat = clean_w(weights.defeated);

    let roar_pulse = 1.0 + 0.12 * sin_f64(t * 9.0);
    let pitch = -0.34 * w_roar * roar_pulse
        + -0.18 * w_taunt
        + 0.28 * w_recover
        + 0.72 * w_defeat;
    let total_active = (w_roar + w_taunt + w_recover + w_defeat).clamp(0.0, 1.0);
    if total_active <= 1e-6 || !pitch.is_finite() || pitch.abs() <= 1e-6 {
        return Ok(pose.clone());
    }

    let q_choreo = tilt_quat_towards_xy([1.0, 0.0], pitch);
    let deltas: Vec<AdditiveBoneDelta> = skeleton
        .names
        .iter()
        .map(|name| {
            let low = name.to_ascii_lowercase();
            if low.contains("spine") || low.contains("torso") || low.contains("chest") {
                AdditiveBoneDelta::new(q_choreo, [0.0; 3], 0.85 * total_active)
            } else if low.contains("neck") || low.contains("head") {
                AdditiveBoneDelta::new(q_choreo, [0.0; 3], 0.65 * total_active)
            } else {
                AdditiveBoneDelta::identity()
            }
        })
        .collect();

    let mut locals = pose.locals.clone();
    let _ = apply_additive_flinch_overlay(skeleton, &mut locals, &deltas);
    skeleton.pose_from_locals(locals)
}

/// Applies an active elemental/Slag emissive tint onto a pawn's per-draw [`Lighting`] without
/// altering scene lighting when the tint is zero (**UNVERIFIED** host presentation).
fn apply_aura_tint_to_lighting(lighting: &Lighting, tint: [f32; 3]) -> Lighting {
    let mut out = *lighting;
    let sanitize = |c: f32| if c.is_finite() && c > 0.0 { c.min(4.0) } else { 0.0 };
    let t = [sanitize(tint[0]), sanitize(tint[1]), sanitize(tint[2])];
    if t[0] > 0.0 || t[1] > 0.0 || t[2] > 0.0 {
        for k in 0..3 {
            out.sky_upper[k] = (out.sky_upper[k] + t[k]).min(4.0);
            out.sky_lower[k] = (out.sky_lower[k] + t[k] * 0.85).min(4.0);
        }
    }
    out
}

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

impl PawnDef {
    /// Builds a [`PawnDef`] from explicit parts (usable by integration tests and dynamic spawners).
    pub fn new(
        archetype: impl Into<String>,
        component: impl Into<String>,
        mesh: impl Into<String>,
        anim_sets: Vec<String>,
        tree: impl Into<String>,
        component_placement: Placement,
    ) -> Self {
        Self {
            archetype: archetype.into(),
            component: component.into(),
            mesh: mesh.into(),
            anim_sets,
            tree: tree.into(),
            component_placement,
        }
    }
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
    reaction: PawnReactionState,
    stagger_restore_clip: Option<Option<EnemyAnimClipKind>>,
    stagger_driving_clip: bool,
    death_base_pose: Option<Pose>,
    capsule_height_uu: f32,
    ground_radius_uu: f32,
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
            reaction: PawnReactionState::new(),
            stagger_restore_clip: None,
            stagger_driving_clip: false,
            death_base_pose: None,
            capsule_height_uu: DEFAULT_CORPSE_CAPSULE_HEIGHT_UU,
            ground_radius_uu: DEFAULT_CORPSE_GROUND_RADIUS_UU,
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

    /// Playback duration (seconds) of the currently resolved enemy combat `AnimSequence`, if any.
    pub fn resolved_clip_duration_s(&self) -> Option<f32> {
        let name = self.resolved_clip_name.as_deref()?;
        let (_, info) = self.clips.find(name)?;
        let len = info.length() as f32;
        (len.is_finite() && len > 0.0).then_some(len)
    }

    /// Resolves every [`EnemyAnimClipKind`] directly against this pawn's loaded `ClipLibrary`
    /// (without silent fallback to `Idle`), returning `(kind, Some(clip_name))` or `(kind, None)`.
    pub fn resolve_all_enemy_clips(&self) -> Vec<(EnemyAnimClipKind, Option<String>)> {
        let refs: Vec<&str> = self.available_clips.iter().map(String::as_str).collect();
        EnemyAnimClipKind::ALL
            .into_iter()
            .map(|kind| {
                let matched = select_enemy_clip_direct_name(kind, &refs)
                    .and_then(|idx| self.available_clips.get(idx))
                    .filter(|name| self.clips.find(name).is_some())
                    .cloned();
                (kind, matched)
            })
            .collect()
    }

    /// Computes the world-space position of the first skeleton bone whose name matches any
    /// case-insensitive substring in `bone_hints`, using the pawn's latest evaluated pose and
    /// world [`Pawn::placement`] (**UNVERIFIED** host helper).
    pub fn bone_world_position(&self, bone_hints: &[&str]) -> Option<[f32; 3]> {
        let pose = self.last_pose.as_ref()?;
        let world = self.placement()?;
        let lower_hints: Vec<String> = bone_hints.iter().map(|h| h.to_ascii_lowercase()).collect();
        for hint in &lower_hints {
            for (idx, bone) in self.mesh.bones.iter().enumerate() {
                if bone.name.to_ascii_lowercase().contains(hint)
                    && let Some(model_pos) = pose.bone_position(idx)
                {
                    let wp = world.point(model_pos);
                    if wp.iter().all(|c| c.is_finite()) {
                        return Some([wp[0] as f32, wp[1] as f32, wp[2] as f32]);
                    }
                }
            }
        }
        None
    }

    /// World-space position of this pawn's throwing hand/forearm bone (e.g. `R_Hand_Rear`, `rHand`,
    /// `RightHand`, `R_Forearm`) from the current evaluated pose so rock projectiles release cleanly
    /// from the animated raised hand rather than the feet (**UNVERIFIED** host helper).
    pub fn hand_throw_world_position(&self) -> Option<[f32; 3]> {
        const HAND_HINTS: &[&str] = &[
            "r_hand_rear",
            "l_hand_rear",
            "r_hand",
            "rhand",
            "righthand",
            "hand_r",
            "r_forearm",
            "rforearm",
            "forearm",
            "hand",
        ];
        self.bone_world_position(HAND_HINTS)
    }

    /// Synchronizes this pawn's placement and active [`EnemyAnimClipKind`] from a live
    /// [`crate::ai::WorldEnemyInstance`], crossfading smoothly between Idle, Run, Melee, Leap,
    /// ThrowRock, HitStagger, PhaselockLifted, and Death (**UNVERIFIED** host helper).
    pub fn sync_from_world_enemy(&mut self, enemy: &crate::ai::WorldEnemyInstance) {
        if let Some(place) = actor_placement(
            [
                enemy.location[0] as f32,
                enemy.location[1] as f32,
                enemy.location[2] as f32,
            ],
            f64::from(enemy.yaw_deg),
        ) {
            self.actor = place;
        }
        let (clip_kind, clip_time) = enemy.recommended_anim_clip();
        if self.enemy_clip != Some(clip_kind) {
            self.set_enemy_clip(Some(clip_kind), clip_time);
        }
    }

    /// Returns `true` when this pawn has a direct cooked `AnimSequence` match for `kind` inside
    /// [`Pawn::clips`] without falling back to [`EnemyAnimClipKind::Idle`] (**UNVERIFIED**).
    pub fn has_direct_enemy_clip(&self, kind: EnemyAnimClipKind) -> bool {
        let refs: Vec<&str> = self.available_clips.iter().map(String::as_str).collect();
        let Some(idx) = select_enemy_clip_direct_name(kind, &refs) else {
            return false;
        };
        self.available_clips
            .get(idx)
            .is_some_and(|name| self.clips.find(name).is_some())
    }

    /// Borrows this pawn's combined hit-stagger, death-collapse, and elemental/Slag aura state.
    pub fn reaction(&self) -> &PawnReactionState {
        &self.reaction
    }

    /// Mutably borrows this pawn's combined hit-stagger, death-collapse, and elemental/Slag aura state.
    pub fn reaction_mut(&mut self) -> &mut PawnReactionState {
        &mut self.reaction
    }

    /// Overrides standing capsule height and resting body radius (uu) used when evaluating
    /// procedural death collapse (**UNVERIFIED** host calibration).
    pub fn set_corpse_dimensions(&mut self, capsule_height_uu: f32, ground_radius_uu: f32) {
        if capsule_height_uu.is_finite() && capsule_height_uu > 0.0 {
            self.capsule_height_uu = capsule_height_uu;
        }
        if ground_radius_uu.is_finite() && ground_radius_uu >= 0.0 {
            self.ground_radius_uu = ground_radius_uu;
        }
    }

    /// Triggers a short `~0.24 s` hit-stagger / flinch reaction with `~0.35 s` spam cooldown
    /// throttling (**UNVERIFIED** host calibration).
    ///
    /// When this pawn owns a direct cooked [`EnemyAnimClipKind::HitStagger`] clip, plays that clip
    /// and restores the previous clip once the impulse completes; otherwise applies a procedural
    /// damped-spring upper-torso/head tilt away from `hit_dir_local` on top of the evaluated pose.
    pub fn trigger_hit_stagger(
        &mut self,
        hit_dir_local: [f32; 3],
        strength: f32,
        is_crit: bool,
    ) -> bool {
        if self.pose_state.is_dead() || self.reaction.is_dead() {
            return false;
        }
        if !self
            .reaction
            .trigger_hit_stagger(hit_dir_local, strength, is_crit)
        {
            return false;
        }
        if self.has_direct_enemy_clip(EnemyAnimClipKind::HitStagger) {
            if !self.stagger_driving_clip {
                self.stagger_restore_clip = Some(self.enemy_clip);
            }
            self.stagger_driving_clip = true;
            self.set_enemy_clip(Some(EnemyAnimClipKind::HitStagger), 0.0);
        } else {
            self.stagger_driving_clip = false;
            self.stagger_restore_clip = None;
        }
        true
    }

    /// Triggers a death collapse falling along `fall_dir_local` (**UNVERIFIED** host calibration).
    ///
    /// Transitions into the pawn's cooked [`EnemyAnimClipKind::Death`] clip (clamped at its final
    /// frame) when available, or captures the current standing pose and drives a smooth `~0.55 s`
    /// procedural collapse (`0 -> ~85 deg`, ground-radius clearance, zero floor sinking) followed
    /// by corpse linger and `1.0 -> 0.0` dissolve alpha.
    pub fn trigger_death_collapse(&mut self, fall_dir_local: [f32; 3]) -> bool {
        if !self.reaction.trigger_death_collapse(fall_dir_local) {
            return false;
        }
        self.stagger_driving_clip = false;
        self.stagger_restore_clip = None;
        if self.has_direct_enemy_clip(EnemyAnimClipKind::Death) {
            self.death_base_pose = None;
            self.pose_state = PawnPoseState::from_enemy_clip(Some(EnemyAnimClipKind::Death), 0.0);
            self.set_enemy_clip(Some(EnemyAnimClipKind::Death), 0.0);
            self.visible = true;
        } else {
            let base = self
                .last_pose
                .clone()
                .unwrap_or_else(|| self.skeleton.bind_pose());
            self.death_base_pose = Some(base);
            self.set_enemy_clip(None, 0.0);
            self.crossfade_from_pose = None;
            self.crossfade_elapsed_s = 0.0;
            self.pose_state = PawnPoseState::Dead;
            self.visible = true;
        }
        true
    }

    /// Applies or refreshes an elemental or Slag visual status aura on this pawn.
    pub fn apply_elemental_aura(&mut self, kind: ElementalAuraKind, duration_s: f32) {
        self.reaction.apply_elemental_aura(kind, duration_s);
    }

    /// Evaluates this pawn's current elemental / Slag visual aura sample, attenuating cleanly with
    /// corpse dissolve alpha once dead so dissolving corpses never leave full-brightness glow
    /// artifacts (**UNVERIFIED** host presentation).
    pub fn elemental_aura_sample(&self) -> ElementalAuraSample {
        let mut sample = self.reaction.sample_aura();
        if self.reaction.is_dead() {
            let alpha = self.corpse_dissolve_alpha().clamp(0.0, 1.0);
            if alpha <= 0.0 {
                return ElementalAuraSample::default();
            }
            if alpha < 1.0 {
                for c in &mut sample.emissive_tint_rgb {
                    *c *= alpha;
                }
                sample.emissive_strength *= alpha;
                sample.particle_burst_due = false;
            }
        }
        sample
    }

    /// Current corpse visibility / dissolve alpha in `0.0..=1.0`.
    pub fn corpse_dissolve_alpha(&self) -> f32 {
        self.reaction.death.dissolve_alpha()
    }

    /// Sets or clears the active enemy combat clip and playback time, starting a smooth pose crossfade
    /// whenever the clip kind changes (including returning from a cooked combat/stagger clip back to
    /// the AnimTree while alive; **UNVERIFIED** host mapping).
    pub fn set_enemy_clip(&mut self, clip: Option<EnemyAnimClipKind>, clip_time_s: f32) {
        let clean_time = sanitize_clip_time_s(clip_time_s);
        if self.enemy_clip != clip {
            if let Some(next_kind) = clip {
                self.crossfade_from_pose = self.last_pose.clone();
                self.crossfade_elapsed_s = 0.0;
                self.crossfade_duration_s = next_kind.default_crossfade_s();
            } else if !self.pose_state.is_dead() && !self.reaction.is_dead() {
                self.crossfade_from_pose = self.last_pose.clone();
                self.crossfade_elapsed_s = 0.0;
                self.crossfade_duration_s = DEFAULT_ENEMY_CLIP_CROSSFADE_S;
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
        if !state.is_dead() && self.reaction.is_dead() {
            self.reaction.death.reset();
            self.death_base_pose = None;
        }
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
    /// last evaluated pose (or evaluates procedural death collapse when [`Pawn::trigger_death_collapse`] is
    /// active) without advancing the AnimTree driver.
    pub fn advance_steps(&mut self, steps: u32, step: f64) -> Result<Pose, String> {
        if !step.is_finite() || step < 0.0 {
            return Err(EvalError::BadStep.to_string());
        }
        let dt_total = (f64::from(steps) * step) as f32;
        if dt_total.is_finite()
            && dt_total > 0.0
            && (self.reaction.stagger.is_active()
                || self.reaction.stagger.cooldown_remaining_s() > 0.0
                || self.reaction.death.is_active()
                || self.reaction.aura.any_active())
        {
            self.reaction.tick(dt_total);
        }
        if self.stagger_driving_clip && !self.reaction.stagger.is_active() {
            self.stagger_driving_clip = false;
            if let Some(prev) = self.stagger_restore_clip.take() {
                self.set_enemy_clip(prev, 0.0);
            }
        }
        if let Some(kind) = self.enemy_clip {
            let dt = dt_total;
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
            let blended_pose = if let Some(prev) = &self.crossfade_from_pose {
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
            let final_pose = if !self.stagger_driving_clip && self.reaction.stagger.is_active() {
                let st = self.reaction.sample_stagger();
                apply_hit_stagger_to_pose(&self.skeleton, &blended_pose, &st)
                    .map_err(|e| e.to_string())?
            } else {
                blended_pose
            };
            self.last_pose = Some(final_pose.clone());
            return Ok(final_pose);
        }
        if self.pose_state == PawnPoseState::Dead {
            if self.reaction.death.is_active() {
                let base = self
                    .death_base_pose
                    .clone()
                    .or_else(|| self.last_pose.clone())
                    .unwrap_or_else(|| self.skeleton.bind_pose());
                let sample = self
                    .reaction
                    .sample_death(self.capsule_height_uu, self.ground_radius_uu);
                let collapsed = apply_death_collapse_to_pose(&self.skeleton, &base, &sample)
                    .map_err(|e| e.to_string())?;
                self.last_pose = Some(collapsed.clone());
                return Ok(collapsed);
            }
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
        let base_pose = self
            .skeleton
            .pose_from_locals(locals)
            .map_err(|e| e.to_string())?;
        if dt_total.is_finite() && dt_total > 0.0 && self.crossfade_from_pose.is_some() {
            self.crossfade_elapsed_s += dt_total;
            if self.crossfade_elapsed_s >= self.crossfade_duration_s {
                self.crossfade_from_pose = None;
                self.crossfade_elapsed_s = self.crossfade_duration_s;
            }
        }
        let blended_base = if let Some(prev) = &self.crossfade_from_pose {
            let w = self.crossfade_weight();
            if w < 1.0 && prev.locals.len() == base_pose.locals.len() {
                blend_poses(&self.skeleton, prev, &base_pose, f64::from(w))
                    .map_err(|e| e.to_string())?
            } else {
                base_pose
            }
        } else {
            base_pose
        };
        let pose = if !self.stagger_driving_clip && self.reaction.stagger.is_active() {
            let st = self.reaction.sample_stagger();
            apply_hit_stagger_to_pose(&self.skeleton, &blended_base, &st)
                .map_err(|e| e.to_string())?
        } else {
            blended_base
        };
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
    let w = if alpha.is_finite() {
        alpha.clamp(0.0, 1.0)
    } else {
        1.0
    };
    let mut locals = Vec::with_capacity(to.locals.len());
    for (a, b) in from.locals.iter().zip(&to.locals) {
        let rot_a = normalize(a.rotation).unwrap_or([0.0, 0.0, 0.0, 1.0]);
        let rot_b = normalize(b.rotation).unwrap_or([0.0, 0.0, 0.0, 1.0]);
        let rotation = nlerp(rot_a, rot_b, w).unwrap_or(rot_b);
        let translation = [0, 1, 2].map(|i| {
            let v = a.translation[i] * (1.0 - w) + b.translation[i] * w;
            if v.is_finite() {
                v
            } else if b.translation[i].is_finite() {
                b.translation[i]
            } else {
                0.0
            }
        });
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
            let aura = pawn.elemental_aura_sample();
            if aura.emissive_strength > 0.0 {
                let tinted = apply_aura_tint_to_lighting(lighting, aura.emissive_tint_rgb);
                gpu.set_view(queue, view_proj, &tinted);
            } else {
                gpu.set_view(queue, view_proj, lighting);
            }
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

    #[test]
    fn hit_stagger_crossfades_smoothly_back_to_anim_tree_without_popping() {
        let mut pawn = synthetic_combat_pawn(true);
        // Start in AnimTree mode (`enemy_clip == None`), where Idle_Unarmed places Spine at x ~ 1..4.
        let before = pawn.advance_steps(1, 0.1).unwrap();
        let before_x = before.model[1].translation[0];
        assert!(before_x < 10.0, "AnimTree Idle_Unarmed x={before_x:?}");

        // Trigger cooked Hit_React (`x = 100..105`).
        assert!(pawn.trigger_hit_stagger([-1.0, 0.0, 0.0], 1.0, false));
        assert_eq!(pawn.enemy_clip(), Some(EnemyAnimClipKind::HitStagger));
        let during = pawn.advance_steps(2, 0.1).unwrap();
        assert!(
            during.model[1].translation[0] > 90.0,
            "Hit_React pose must reach ~100 uu, got {:?}",
            during.model[1].translation[0]
        );

        // Advance just past 0.24 s (0.20 + 0.06 = 0.26 s): restores AnimTree (`enemy_clip == None`)
        // AND crossfades smoothly instead of snap-popping straight to x ~ 2 on one frame!
        let restoring = pawn.advance_steps(1, 0.06).unwrap();
        assert_eq!(pawn.enemy_clip(), None);
        assert!(
            pawn.crossfade_weight() < 0.9,
            "return from HitStagger to AnimTree must crossfade smoothly, weight={:?}",
            pawn.crossfade_weight()
        );
        let mid_x = restoring.model[1].translation[0];
        assert!(
            mid_x > 20.0 && mid_x < 95.0,
            "crossfade-out midpoint must lie smoothly between Hit_React (~100) and Idle (~2), got {mid_x:?}"
        );

        // Finish crossfade -> settles cleanly onto AnimTree pose.
        let settled = pawn.advance_steps(3, 0.1).unwrap();
        assert!((pawn.crossfade_weight() - 1.0).abs() < 1e-6);
        assert!(
            settled.model[1].translation[0] < 10.0,
            "settled AnimTree pose must return to Idle range, got {:?}",
            settled.model[1].translation[0]
        );
    }

    #[test]
    fn death_collapse_pivots_under_offset_root_without_floating_or_sinking_corpse() {
        let id = [0.0, 0.0, 0.0, 1.0];
        let bones = vec![
            Bone::new("Root", None, BoneTransform::new(id, [0.0; 3])),
            Bone::new("Hips", Some(0), BoneTransform::new(id, [0.0, 0.0, 85.0])),
            Bone::new("Head", Some(1), BoneTransform::new(id, [0.0, 0.0, 80.0])),
        ];
        let v = |p: [f32; 3], i: usize| {
            SkinVertex::new(p, [0.0, 0.0], i, vec![Influence::new(1, 1.0)])
        };
        let mesh = SkeletalMesh::new(
            bones,
            vec![v([0.0, 0.0, 0.0], 0), v([10.0, 0.0, 80.0], 1), v([0.0, 10.0, 165.0], 2)],
            vec![0, 1, 2],
            vec![SkinSection::new(0, 0, 1)],
            vec!["SynthMat".into()],
        );
        let skel = Skeleton::new(&mesh).unwrap();
        // Simulate a pawn mid-lunge whose root shifted +60 uu horizontally in X before dying.
        let offset_locals = vec![
            Local { rotation: [0.0, 0.0, 0.0, 1.0], translation: [60.0, -25.0, 0.0] },
            Local { rotation: [0.0, 0.0, 0.0, 1.0], translation: [0.0, 0.0, 85.0] },
            Local { rotation: [0.0, 0.0, 0.0, 1.0], translation: [0.0, 0.0, 80.0] },
        ];
        let lunge_pose = skel.pose_from_locals(offset_locals).unwrap();

        let mut death = DeathCollapseState::with_timings(0.55, 2.0, 1.0);
        assert!(death.trigger_death_collapse([-1.0, 0.0, 0.0]));
        let settled = death.tick(1.0);
        let collapsed = apply_death_collapse_to_pose(&skel, &lunge_pose, &settled).unwrap();

        // Root must stay at death XY [60, -25] and rest at ground radius (~12.8 uu), NEVER launched
        // +60 uu into the air or sunk below z = 0!
        assert!((collapsed.model[0].translation[0] - 60.0).abs() < 1e-3);
        assert!((collapsed.model[0].translation[1] - (-25.0)).abs() < 1e-3);
        assert!(
            collapsed.model[0].translation[2] >= 0.0 && collapsed.model[0].translation[2] <= 20.0,
            "offset-root collapsed corpse must rest on ground without floating or sinking, rootZ={:?}",
            collapsed.model[0].translation[2]
        );
        for (idx, m) in collapsed.model.iter().enumerate() {
            assert!(
                m.translation[2] >= -1e-6 && m.translation[2] < 40.0,
                "collapsed bone {idx} must rest near ground plane, got z={:?}",
                m.translation[2]
            );
        }
    }

    #[test]
    fn elemental_aura_fades_rgb_smoothly_in_tail_and_attenuates_on_corpse_dissolve() {
        // 1. Solo Slag RGB fades monotonically toward zero across the final 0.35 s tail.
        let mut slag = ElementalAuraState::new();
        slag.apply(ElementalAuraKind::Slag, 1.0);
        let full = slag.tick(0.5); // 0.5 s remaining -> fade = 1.0
        let tail_hi = slag.tick(0.325); // 0.175 s remaining -> fade = 0.5
        let tail_lo = slag.tick(0.14); // 0.035 s remaining -> fade = 0.1
        assert!(
            full.emissive_tint_rgb[2] > tail_hi.emissive_tint_rgb[2] * 1.5
                && tail_hi.emissive_tint_rgb[2] > tail_lo.emissive_tint_rgb[2] * 3.0
                && tail_lo.emissive_tint_rgb[2] > 0.0,
            "Slag RGB must ramp down smoothly in final tail: full={:?} hi={:?} lo={:?}",
            full.emissive_tint_rgb,
            tail_hi.emissive_tint_rgb,
            tail_lo.emissive_tint_rgb
        );

        // 2. Slag + Burn smoothly hands off to Burn as Slag expires.
        let mut combo = ElementalAuraState::new();
        combo.apply(ElementalAuraKind::Slag, 0.5);
        combo.apply(ElementalAuraKind::Burn, 2.0);
        let early = combo.tick(0.05);
        assert!(early.emissive_tint_rgb[2] > early.emissive_tint_rgb[0]);
        let late_tail = combo.tick(0.415); // Slag rem = 0.035 s (fade=0.1), Burn rem = 1.535 s (fade=1.0)
        assert!(
            late_tail.emissive_tint_rgb[0] > late_tail.emissive_tint_rgb[2],
            "expiring Slag alongside active Burn must smoothly hand off to fiery orange, got {:?}",
            late_tail.emissive_tint_rgb
        );

        // 3. Corpse dissolve attenuates Pawn::elemental_aura_sample cleanly to exact zero.
        let mut pawn = synthetic_combat_pawn(false);
        pawn.reaction_mut().death = DeathCollapseState::with_timings(0.5, 1.0, 1.0);
        pawn.apply_elemental_aura(ElementalAuraKind::Slag, 10.0);
        assert!(pawn.trigger_death_collapse([-1.0, 0.0, 0.0]));
        let _ = pawn.advance_steps(10, 0.1).unwrap(); // t = 1.0 s (linger, alpha = 1.0)
        let linger_aura = pawn.elemental_aura_sample();
        assert!(linger_aura.emissive_strength > 0.5);

        let _ = pawn.advance_steps(10, 0.1).unwrap(); // t = 2.0 s (mid-dissolve, alpha = 0.5)
        let mid_aura = pawn.elemental_aura_sample();
        assert!(
            mid_aura.emissive_strength < linger_aura.emissive_strength * 0.65
                && mid_aura.emissive_tint_rgb[2] < linger_aura.emissive_tint_rgb[2] * 0.65,
            "mid-dissolve aura must attenuate cleanly: linger={linger_aura:?} mid={mid_aura:?}"
        );
        assert!(!mid_aura.particle_burst_due);

        let _ = pawn.advance_steps(10, 0.1).unwrap(); // t = 3.0 s (fully dissolved, alpha = 0.0)
        let gone_aura = pawn.elemental_aura_sample();
        assert_eq!(gone_aura, ElementalAuraSample::default());
    }
}
