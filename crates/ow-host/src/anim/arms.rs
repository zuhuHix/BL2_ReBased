//! Owner: lane H6-SKIN (H6 stage 2). Maya's first-person arms in the play window: the mesh and her hands AnimTree
//! (H7) driven on the simulation's clock, skinned on the GPU ([`super::gpu`]) and attached to the pawn's eye.
//!
//! AI-assisted (Claude Code). Decision: `docs/decisions/2026-11/2026-11-16-64-*`.
//!
//! **What is posed.** The hands tree (`GD_PlayerShared.Character.AnimTree_PlayerHands`) with no input set for the
//! idle path, as H7's installed report drives it, with the same AnimSets (the hands component's three and the
//! pistol's). One-shot action triggers ([`ArmsAction`]: `Idle`, `Fire`, `Reload`, `Equip`, `PhaselockCast`,
//! `PhaselockMiss`) drive slot and
//! special-move nodes on the same deterministic clock ([`Arms::trigger_action`]), automatically returning to
//! [`ArmsAction::Idle`] when the clip ends; absent slots or clips are refused with a typed `NotYet`
//! ([`ArmsActionError`]) and never fabricated (**UNVERIFIED** host mapping: which node and blend times the game uses
//! for fire, reload, and Phaselock cast are not confirmed live). Its two `NotYet` nodes are passed to their first
//! child ([`Unsupported::PassFirstChild`]), as in that report.
//! The clock is the host's frame-time clock (`Snapshot::sim_time`, the sum of the real frame times, dropped time
//! included), cut into step-sized chunks (`crate::play::step_seconds`, 1/60 s) with the remainder carried to the
//! next frame. So the pose after `n` chunks is the same whatever the frame times. It is not tied to
//! `Snapshot::step`: after a stall the simulation takes at most `crate::play::MAX_STEPS_PER_FRAME` (8) steps and
//! drops the rest, while the pose runs up to [`MAX_POSE_STEPS`] (240) chunks. On a 250 ms frame the simulation
//! takes 8 steps and the arms 15.
//!
//! **Where the arms go** (a host choice, UNVERIFIED: the game's rule, which `WillowAnimNode_AddCameraBone` takes part
//! in, is not read). The posed `Camera` bone is put at the eye with its axes on the view's: the mesh's placement is
//! the inverse of that bone's model matrix, then the eye's placement (`frame::Placement` of the eye and the view
//! rotation, unit scale). The retired UE5 host anchored the arms on the same bone. Every matrix goes through
//! `crate::frame` (`Affine::then`, `Affine::to_engine`, the perspective and view matrices): this module converts
//! nothing itself.
//!
//! **Their own projection** (a host choice, UNVERIFIED): the scene's vertical field of view
//! (`crate::play::vertical_fov_deg`) with a near plane of [`ARMS_NEAR`] uu, not the scene's 10 uu
//! (`crate::play::NEAR`), which cut the forearms where they run back toward the eye. The arms clear their own depth
//! (`super::gpu`), so the two near planes do not meet. The game's first-person near plane and field of view are not
//! read.
//!
//! **Debt.** [`capture_with`] repeats the readback of `crate::render::SceneRenderer::capture`, so the arms can be
//! drawn into the same captured frame without changing that file; the two should become one helper.

use std::fmt;
use std::path::PathBuf;
use std::time::Duration;

use ow_assets::animation::BoundClip;
use ow_assets::skeletal::{SkeletalMesh, read_psk_file};
use ow_core::{DetMap, NotYet};
use ow_defs::DefStore;
use ow_object::heap::ObjectSpace;

use super::gpu::{SkinnedMaterialInput, SkinnedMesh, bind_normals, bone_world_affine};
use super::math::{mul as quat_mul, nlerp, normalize as quat_norm, rigid_inverse};
use super::pose::{Local, Pose, Skeleton, Wrap};
use super::skin::skin_matrices;
use super::tree::eval::DriverState;
use super::tree::report::{HANDS_SETS, HANDS_TREE, library, locate};
use super::tree::{
    ClipLibrary, Driver, Ending, EvalError, Inputs, Play, TreeDef, Unsupported, load_tree,
};
use crate::frame::{Affine, Mat4, Placement, ToEngine};
use crate::loadout::WeaponFamily;
use crate::render::Lighting;
use crate::sim::ViewPose;
use crate::viewmodel::{WEAPON_ATTACH_BONES, evaluate_procedural_arms_pose, feel_local_affine};

const ACTION_RECORD: &str = "docs/decisions/2026-11/2026-11-16-56";

/// The bone the arms hang from (module notes).
pub const CAMERA_BONE: &str = "Camera";
/// The arms mesh in a UModel export folder of `GD_Siren_Streaming_SF`.
pub const ARMS_MESH: &str = "SkeletalMesh3/Hands_Siren.psk";
/// The arms' near plane, uu (module notes: a host choice).
pub const ARMS_NEAR: f32 = 1.0;
/// Most step-sized chunks one frame advances the pose by: a longer gap (a stall) is advanced in this many chunks and
/// the rest dropped. Not the simulation's limit (`crate::play::MAX_STEPS_PER_FRAME`, 8): see the module notes.
pub const MAX_POSE_STEPS: u32 = 240;

/// First-person arms action state (**UNVERIFIED** host mapping: which AnimTree slot and blend times the game uses
/// for fire, reload, and Phaselock cast are not confirmed live; see decision 2026-11-16-56 and
/// `NATIVE_PHASELOCK_PRESENTATION.md` section 3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ArmsAction {
    #[default]
    Idle,
    Fire,
    Reload,
    Equip,
    Melee,
    PhaselockCast,
    PhaselockMiss,
}

impl ArmsAction {
    pub fn label(self) -> &'static str {
        match self {
            ArmsAction::Idle => "idle",
            ArmsAction::Fire => "fire",
            ArmsAction::Reload => "reload",
            ArmsAction::Equip => "equip",
            ArmsAction::Melee => "melee",
            ArmsAction::PhaselockCast => "phaselock_cast",
            ArmsAction::PhaselockMiss => "phaselock_miss",
        }
    }
}

/// Which AnimTree slot or special-move node an [`ArmsAction`] targets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SlotTarget {
    /// Exact `NodeName` or export path tail of a `Kind::Slot` or `Kind::SpecialMove` node.
    Named(String),
    /// First `Kind::Slot` node in deterministic export-index order.
    FirstSlot,
    /// First `Kind::SpecialMove` node in deterministic export-index order.
    FirstSpecialMove,
}

impl SlotTarget {
    fn describe(&self) -> String {
        match self {
            SlotTarget::Named(name) => name.clone(),
            SlotTarget::FirstSlot => "<first Kind::Slot>".into(),
            SlotTarget::FirstSpecialMove => "<first Kind::SpecialMove>".into(),
        }
    }

    fn resolve(&self, tree: &TreeDef) -> Option<String> {
        let (_, node) = match self {
            SlotTarget::Named(name) => tree.find_slot_node(name)?,
            SlotTarget::FirstSlot => tree.first_slot_node(false)?,
            SlotTarget::FirstSpecialMove => tree.first_slot_node(true)?,
        };
        if !node.name.is_empty() {
            Some(node.name.clone())
        } else {
            Some(node.path.rsplit('.').next().unwrap_or(&node.path).to_string())
        }
    }
}

/// Binding of one non-idle [`ArmsAction`] to an AnimTree slot/special-move node and candidate clips.
///
/// Default bindings are labelled host stand-ins (**UNVERIFIED** in the running game; decision 2026-11-16-56).
#[derive(Debug, Clone, PartialEq)]
pub struct ActionBinding {
    pub target: SlotTarget,
    /// Candidate clip names checked in order against the loaded [`ClipLibrary`].
    pub clips: Vec<String>,
    pub rate: f32,
    pub blend_in: f32,
    pub blend_out: f32,
    pub ending: Ending,
}

impl ActionBinding {
    /// A one-shot binding at rate 1.0 with `Ending::OnBlendOut`.
    pub fn once(
        target: SlotTarget,
        clips: impl IntoIterator<Item = impl Into<String>>,
        blend_in: f32,
        blend_out: f32,
    ) -> Self {
        ActionBinding {
            target,
            clips: clips.into_iter().map(Into::into).collect(),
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

    pub fn with_rate(mut self, rate: f32) -> Self {
        self.rate = rate;
        self
    }
}

/// Action-to-slot/clip table for [`Arms`].
///
/// Default bindings (all **UNVERIFIED** in the running game):
/// - `Fire`: first `Kind::Slot` node, candidate clips `["Fire", "Fire_Pistol", "Fire_Jakobs"]`, blends 0.02 / 0.08 s,
///   `OnBlendOut`. Note that `WillowAnimNode_WeaponRecoil` is `Kind::NotYet` and additive `ADD_Fire_Recoil` clips are
///   not fed into a replacement slot; when no full-pose fire clip exists in the loaded AnimSets, triggering `Fire`
///   refuses with [`ArmsActionError::MissingClip`] carrying a typed [`NotYet`].
/// - `Reload`: first `Kind::Slot` node, candidate clips `["Reload", "Reload_Jakobs"]`, blends 0.2 / 0.2 s,
///   `OnBlendOut` (same stand-in clip and blends as `anim::tree::report`).
/// - `PhaselockCast`: `SlotTarget::Named("WeaponAction")`, candidate clip `["Phase_Lock_Lift"]`, blends 0.1 / 0.1 s,
///   `OnAnimEnd` (clip name from `NATIVE_PHASELOCK_PRESENTATION.md` section 3; node choice UNVERIFIED).
/// - `PhaselockMiss`: `SlotTarget::Named("WeaponAction")`, candidate clip `["Phase_Lock_Fail"]`, blends 0.1 / 0.1 s,
///   `OnAnimEnd` (clip name from `NATIVE_PHASELOCK_PRESENTATION.md` section 3 & `PHASELOCK_STOCK_DATA.md` line 265;
///   node choice UNVERIFIED).
#[derive(Debug, Clone, PartialEq)]
pub struct ArmsActionMap {
    pub fire: ActionBinding,
    pub reload: ActionBinding,
    pub equip: ActionBinding,
    pub melee: ActionBinding,
    pub phaselock_cast: ActionBinding,
    pub phaselock_miss: ActionBinding,
}

impl Default for ArmsActionMap {
    fn default() -> Self {
        ArmsActionMap {
            fire: ActionBinding::once(
                SlotTarget::FirstSlot,
                ["Fire", "Fire_Pistol", "Fire_Jakobs"],
                0.02,
                0.08,
            ),
            reload: ActionBinding::once(
                SlotTarget::FirstSlot,
                ["Reload", "Reload_Jakobs"],
                0.2,
                0.2,
            ),
            equip: ActionBinding::once(
                SlotTarget::FirstSlot,
                ["Draw", "PickUp_Equip"],
                0.06,
                0.08,
            ),
            melee: ActionBinding::once(
                SlotTarget::Named("WeaponAction".into()),
                ["Melee"],
                0.05,
                0.10,
            )
            .with_ending(Ending::OnAnimEnd),
            phaselock_cast: ActionBinding::once(
                SlotTarget::Named("WeaponAction".into()),
                ["Phase_Lock_Lift"],
                0.1,
                0.1,
            )
            .with_ending(Ending::OnAnimEnd),
            phaselock_miss: ActionBinding::once(
                SlotTarget::Named("WeaponAction".into()),
                ["Phase_Lock_Fail"],
                0.1,
                0.1,
            )
            .with_ending(Ending::OnAnimEnd),
        }
    }
}

impl ArmsActionMap {
    /// The binding for a non-idle action (`None` for [`ArmsAction::Idle`]).
    pub fn binding(&self, action: ArmsAction) -> Option<&ActionBinding> {
        match action {
            ArmsAction::Idle => None,
            ArmsAction::Fire => Some(&self.fire),
            ArmsAction::Reload => Some(&self.reload),
            ArmsAction::Equip => Some(&self.equip),
            ArmsAction::Melee => Some(&self.melee),
            ArmsAction::PhaselockCast => Some(&self.phaselock_cast),
            ArmsAction::PhaselockMiss => Some(&self.phaselock_miss),
        }
    }
}

/// Snapshot of the currently active first-person arms action.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActiveArmsAction {
    pub action: ArmsAction,
    /// The resolved AnimTree slot or special-move node driving this action (`None` when `Idle`).
    pub slot: Option<String>,
    /// The resolved clip playing for this action (`None` when `Idle`).
    pub clip: Option<String>,
}

/// Why triggering an [`ArmsAction`] was refused.
///
/// Preflight checks run before any driver or action state is written: a refused trigger leaves the current action and
/// AnimTree driver state untouched.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub enum ArmsActionError {
    /// No matching `Kind::Slot` or `Kind::SpecialMove` node exists in the loaded AnimTree (never fabricated).
    MissingSlot {
        action: ArmsAction,
        target: String,
        not_yet: NotYet,
    },
    /// None of the candidate clips exist in the loaded [`ClipLibrary`] (never fabricated).
    MissingClip {
        action: ArmsAction,
        candidates: Vec<String>,
        not_yet: NotYet,
    },
    /// The action binding has invalid play parameters (non-finite/non-positive rate, non-finite blend, or empty clips).
    BadBinding { action: ArmsAction, reason: String },
    /// Underlying AnimTree evaluator error.
    Eval(EvalError),
}

impl ArmsActionError {
    /// The typed [`NotYet`] when this refusal reports an absent slot, absent clip, or unread AnimTree node.
    pub fn not_yet(&self) -> Option<&NotYet> {
        match self {
            ArmsActionError::MissingSlot { not_yet, .. }
            | ArmsActionError::MissingClip { not_yet, .. } => Some(not_yet),
            ArmsActionError::Eval(EvalError::NotYet(not_yet)) => Some(not_yet),
            ArmsActionError::BadBinding { .. } | ArmsActionError::Eval(_) => None,
        }
    }
}

impl fmt::Display for ArmsActionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ArmsActionError::MissingSlot {
                action,
                target,
                not_yet,
            } => write!(
                f,
                "arms action {} refused: missing slot {} ({not_yet})",
                action.label(),
                target
            ),
            ArmsActionError::MissingClip {
                action,
                candidates,
                not_yet,
            } => write!(
                f,
                "arms action {} refused: none of {:?} in loaded AnimSets ({not_yet})",
                action.label(),
                candidates
            ),
            ArmsActionError::BadBinding { action, reason } => {
                write!(f, "arms action {} has bad binding: {reason}", action.label())
            }
            ArmsActionError::Eval(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for ArmsActionError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            ArmsActionError::MissingSlot { not_yet, .. }
            | ArmsActionError::MissingClip { not_yet, .. } => Some(not_yet),
            ArmsActionError::Eval(e) => Some(e),
            ArmsActionError::BadBinding { .. } => None,
        }
    }
}

/// Fire clip for a weapon family: either a full-pose replacement clip (e.g. `Shotgun.Fire`) or an additive recoil
/// delta overlaid onto the active `Idle` pose (e.g. `ADD_Fire_Recoil`; **UNVERIFIED** in the running game).
#[derive(Debug, Clone)]
pub enum NativeFireClip {
    Full(BoundClip),
    Additive(BoundClip),
}

impl NativeFireClip {
    pub fn clip(&self) -> &BoundClip {
        match self {
            NativeFireClip::Full(c) | NativeFireClip::Additive(c) => c,
        }
    }
}

/// Bound native `.upk` `AnimSequence` clips for one weapon family on Maya's `Hands_Siren` skeleton (**UNVERIFIED**).
#[derive(Debug, Clone, Default)]
pub struct NativeWeaponClips {
    pub idle: Option<BoundClip>,
    pub fire: Option<NativeFireClip>,
    pub reload: Option<BoundClip>,
    pub equip: Option<BoundClip>,
}

/// Collection of bound native `.upk` `AnimSequence` clips decoded from `GD_Siren_Streaming_SF.upk` for zero-flag
/// `ow-host --play` (**UNVERIFIED** in the running game).
#[derive(Debug, Clone, Default)]
pub struct NativeHandsClips {
    pub by_family: DetMap<WeaponFamily, NativeWeaponClips>,
    pub unarmed_idle: Option<BoundClip>,
    pub unarmed_sprint: Option<BoundClip>,
    pub melee: Option<BoundClip>,
    pub phaselock_cast: Option<BoundClip>,
    pub phaselock_miss: Option<BoundClip>,
    pub anim_set_count: usize,
    pub sequence_count: usize,
}

impl NativeHandsClips {
    pub fn idle_for(&self, family: WeaponFamily) -> Option<&BoundClip> {
        self.by_family
            .get(&family)
            .and_then(|w| w.idle.as_ref())
            .or(self.unarmed_idle.as_ref())
            .or_else(|| self.by_family.values().find_map(|w| w.idle.as_ref()))
    }

    pub fn fire_for(&self, family: WeaponFamily) -> Option<&NativeFireClip> {
        self.by_family
            .get(&family)
            .and_then(|w| w.fire.as_ref())
            .or_else(|| self.by_family.values().find_map(|w| w.fire.as_ref()))
    }

    pub fn reload_for(&self, family: WeaponFamily) -> Option<&BoundClip> {
        self.by_family
            .get(&family)
            .and_then(|w| w.reload.as_ref())
            .or_else(|| self.by_family.values().find_map(|w| w.reload.as_ref()))
    }

    pub fn equip_for(&self, family: WeaponFamily) -> Option<&BoundClip> {
        self.by_family
            .get(&family)
            .and_then(|w| w.equip.as_ref())
            .or_else(|| self.by_family.values().find_map(|w| w.equip.as_ref()))
    }
}

fn clip_duration_secs(clip: &BoundClip) -> f64 {
    let rate = f64::from(clip.frame_rate);
    if clip.frame_count == 0 || !rate.is_finite() || rate <= 0.0 {
        return 0.0;
    }
    clip.frame_count as f64 / rate
}

fn blend_local(a: Local, b: Local, w: f64) -> Local {
    let w = w.clamp(0.0, 1.0);
    let rotation = nlerp(a.rotation, b.rotation, w).unwrap_or(a.rotation);
    let translation = [0, 1, 2].map(|k| a.translation[k] * (1.0 - w) + b.translation[k] * w);
    Local {
        rotation,
        translation,
    }
}

fn apply_additive_locals(skeleton: &Skeleton, base: &[Local], delta: &[Local], w: f64) -> Vec<Local> {
    let w = w.clamp(0.0, 1.0);
    base.iter()
        .zip(delta)
        .enumerate()
        .map(|(bone, (b, d))| {
            let dw = nlerp([0.0, 0.0, 0.0, 1.0], d.rotation, w).unwrap_or([0.0, 0.0, 0.0, 1.0]);
            // In our Hamilton BoneTransform convention (`p_parent = q p q* + t`), non-root bones store the
            // conjugate of UE3's FQuat, so UE3's `Target = Base * Delta` becomes `dw * b` for child bones
            // (`(B * D)* = D* * B*`) and `b * dw` for the unconjugated root bone (verified to <= 0.06 uu
            // two-hand grip separation across all 6 weapon families' cooked `ADD_Fire_Recoil` clips;
            // UNVERIFIED in the running game).
            let rotation = if skeleton.parents.get(bone).copied().flatten().is_some() {
                quat_mul(dw, b.rotation)
            } else {
                quat_mul(b.rotation, dw)
            };
            let rotation = quat_norm(rotation).unwrap_or(b.rotation);
            let translation = [0, 1, 2].map(|k| b.translation[k] + w * d.translation[k]);
            Local {
                rotation,
                translation,
            }
        })
        .collect()
}

fn sample_additive_locals(skeleton: &Skeleton, clip: &BoundClip, time: f64) -> Result<Vec<Local>, String> {
    let mut locals = skeleton
        .sample(clip, time, Wrap::Clamp)
        .map_err(|e| e.to_string())?
        .locals;
    for (local, track) in locals.iter_mut().zip(&clip.tracks) {
        if track.is_none() {
            *local = Local {
                rotation: [0.0, 0.0, 0.0, 1.0],
                translation: [0.0; 3],
            };
        }
    }
    Ok(locals)
}

fn oneshot_envelope(elapsed: f64, duration: f64, blend_in: f64, blend_out: f64) -> f64 {
    if duration <= 0.0 {
        return 0.0;
    }
    let t = elapsed.clamp(0.0, duration);
    let in_w = if blend_in > 1e-6 {
        (t / blend_in).clamp(0.0, 1.0)
    } else {
        1.0
    };
    let rem = (duration - t).max(0.0);
    let out_w = if blend_out > 1e-6 {
        (rem / blend_out).clamp(0.0, 1.0)
    } else {
        1.0
    };
    in_w.min(out_w)
}

/// The arms, loaded: mesh, skeleton, tree, clips, bind normals, action state, and the driver's state between frames.
pub struct Arms {
    pub mesh: SkeletalMesh,
    pub skeleton: Skeleton,
    pub tree: TreeDef,
    pub clips: ClipLibrary,
    pub normals: Vec<[f32; 3]>,
    pub camera_bone: usize,
    actions: ArmsActionMap,
    active_action: ArmsAction,
    active_slot: Option<String>,
    active_clip: Option<String>,
    state: Option<DriverState>,
    /// Native `.upk` `AnimSequence` clips decoded directly from `GD_Siren_Streaming_SF.upk` (**UNVERIFIED**).
    native_clips: Option<NativeHandsClips>,
    native_idle_time: f64,
    native_action_elapsed: f64,
    native_action_duration: f64,
    native_blend_in: f64,
    native_blend_out: f64,
    native_transition_from: Option<Vec<Local>>,
    native_transition_elapsed: f64,
    native_transition_duration: f64,
    native_last_locals: Option<Vec<Local>>,
    /// True when loaded natively from `.upk` without native `.upk` or UModel `.psa` clips, driven by
    /// `crate::viewmodel::evaluate_procedural_arms_pose` (**UNVERIFIED** host approximation).
    procedural: bool,
    proc_time: f64,
    proc_action_elapsed: f64,
    proc_action_duration: f64,
    weapon_family: WeaponFamily,
    /// When `true`, renders Maya's hands in `1st_Person_Unarmed` (`native_clips.unarmed_idle` /
    /// `unarmed_sprint`) and suppresses weapon fire/reload clips (**UNVERIFIED** host mapping).
    unarmed: bool,
    /// When `true` while unarmed, loops `1st_Person_Unarmed`'s `Sprint` / `Run_F` clip so Maya's
    /// tattooed Siren hands visibly pump while sprinting (**UNVERIFIED** host mapping).
    sprinting: bool,
}

/// Loads the arms from UModel exports under `roots` and the hands tree and AnimSet tags from `defs` (the store the
/// scene was loaded with, and its object space).
pub fn load(
    defs: &mut DefStore,
    space: &mut ObjectSpace,
    roots: &[PathBuf],
) -> Result<Arms, String> {
    let mesh = read_psk_file(&locate(roots, ARMS_MESH).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    let skeleton = Skeleton::new(&mesh).map_err(|e| e.to_string())?;
    let camera_bone = mesh
        .bone_index(CAMERA_BONE)
        .ok_or("the arms mesh has no Camera bone")?;
    let tree = load_tree(defs, space, HANDS_TREE).map_err(|e| e.to_string())?;
    let clips = library(defs, space, &mesh, &HANDS_SETS, roots).map_err(|e| e.to_string())?;
    let normals = bind_normals(&mesh);
    Arms::from_parts(mesh, skeleton, tree, clips, normals, camera_bone)
}

impl Arms {
    /// Builds [`Arms`] directly from already-loaded parts (used by [`load`] and synthetic tests). Evaluates the tree
    /// once at `0.0` s so a broken setup fails at load and not on the first frame.
    pub fn from_parts(
        mesh: SkeletalMesh,
        skeleton: Skeleton,
        tree: TreeDef,
        clips: ClipLibrary,
        normals: Vec<[f32; 3]>,
        camera_bone: usize,
    ) -> Result<Arms, String> {
        if camera_bone >= skeleton.bone_count() {
            return Err(format!(
                "camera bone index {camera_bone} out of range for {} bones",
                skeleton.bone_count()
            ));
        }
        if normals.len() != mesh.vertices.len() {
            return Err("not one bind normal per vertex".into());
        }
        let mut arms = Arms {
            mesh,
            skeleton,
            tree,
            clips,
            normals,
            camera_bone,
            actions: ArmsActionMap::default(),
            active_action: ArmsAction::Idle,
            active_slot: None,
            active_clip: None,
            state: None,
            native_clips: None,
            native_idle_time: 0.0,
            native_action_elapsed: 0.0,
            native_action_duration: 0.0,
            native_blend_in: 0.0,
            native_blend_out: 0.0,
            native_transition_from: None,
            native_transition_elapsed: 0.0,
            native_transition_duration: 0.0,
            native_last_locals: None,
            procedural: false,
            proc_time: 0.0,
            proc_action_elapsed: 0.0,
            proc_action_duration: 0.0,
            weapon_family: WeaponFamily::Pistol,
            unarmed: false,
            sprinting: false,
        };
        // Check the tree evaluates at once, so a broken set-up fails at load and not on the first frame.
        arms.advance(0.0)?;
        Ok(arms)
    }

    /// Builds [`Arms`] from a natively decoded `.upk` skeletal mesh driven by real decoded `.upk` `AnimSequence`
    /// clips (`ow_assets::anim_seq::load_siren_hands_anim_sets`, **UNVERIFIED** in the running game).
    pub fn from_native_clips(
        mesh: SkeletalMesh,
        skeleton: Skeleton,
        tree: TreeDef,
        clips: ClipLibrary,
        normals: Vec<[f32; 3]>,
        camera_bone: usize,
        native_clips: NativeHandsClips,
    ) -> Result<Arms, String> {
        if camera_bone >= skeleton.bone_count() {
            return Err(format!(
                "camera bone index {camera_bone} out of range for {} bones",
                skeleton.bone_count()
            ));
        }
        if normals.len() != mesh.vertices.len() {
            return Err("not one bind normal per vertex".into());
        }
        let mut arms = Arms {
            mesh,
            skeleton,
            tree,
            clips,
            normals,
            camera_bone,
            actions: ArmsActionMap::default(),
            active_action: ArmsAction::Idle,
            active_slot: None,
            active_clip: None,
            state: None,
            native_clips: Some(native_clips),
            native_idle_time: 0.0,
            native_action_elapsed: 0.0,
            native_action_duration: 0.0,
            native_blend_in: 0.0,
            native_blend_out: 0.0,
            native_transition_from: None,
            native_transition_elapsed: 0.0,
            native_transition_duration: 0.0,
            native_last_locals: None,
            procedural: false,
            proc_time: 0.0,
            proc_action_elapsed: 0.0,
            proc_action_duration: 0.0,
            weapon_family: WeaponFamily::Pistol,
            unarmed: false,
            sprinting: false,
        };
        arms.advance(0.0)?;
        Ok(arms)
    }

    /// Builds [`Arms`] from a natively decoded `.upk` skeletal mesh driven by clean-room procedural 2-bone IK posing
    /// (`crate::viewmodel::evaluate_procedural_arms_pose`, **UNVERIFIED** host approximation used only when no native
    /// `.upk` or UModel `.psa` clips are available).
    pub fn from_native_procedural(
        mesh: SkeletalMesh,
        skeleton: Skeleton,
        tree: TreeDef,
        clips: ClipLibrary,
        normals: Vec<[f32; 3]>,
        camera_bone: usize,
    ) -> Result<Arms, String> {
        if camera_bone >= skeleton.bone_count() {
            return Err(format!(
                "camera bone index {camera_bone} out of range for {} bones",
                skeleton.bone_count()
            ));
        }
        if normals.len() != mesh.vertices.len() {
            return Err("not one bind normal per vertex".into());
        }
        let mut arms = Arms {
            mesh,
            skeleton,
            tree,
            clips,
            normals,
            camera_bone,
            actions: ArmsActionMap::default(),
            active_action: ArmsAction::Idle,
            active_slot: None,
            active_clip: None,
            state: None,
            native_clips: None,
            native_idle_time: 0.0,
            native_action_elapsed: 0.0,
            native_action_duration: 0.0,
            native_blend_in: 0.0,
            native_blend_out: 0.0,
            native_transition_from: None,
            native_transition_elapsed: 0.0,
            native_transition_duration: 0.0,
            native_last_locals: None,
            procedural: true,
            proc_time: 0.0,
            proc_action_elapsed: 0.0,
            proc_action_duration: 0.0,
            weapon_family: WeaponFamily::Pistol,
            unarmed: false,
            sprinting: false,
        };
        arms.advance(0.0)?;
        Ok(arms)
    }

    /// Whether these arms use clean-room procedural posing rather than native `.upk` or `.psa` clips.
    pub fn is_procedural(&self) -> bool {
        self.procedural
    }

    /// Whether these arms are driven by natively decoded `.upk` `AnimSequence` clips.
    pub fn has_native_clips(&self) -> bool {
        self.native_clips.is_some()
    }

    /// Sets the active weapon family so native `.upk` per-family clips (or procedural fallback stances) match the
    /// held gun, cross-fading smoothly when switching slots (**UNVERIFIED**).
    pub fn set_weapon_family(&mut self, family: WeaponFamily) {
        if self.weapon_family != family && self.native_clips.is_some() {
            if let Some(prev) = self.native_last_locals.clone() {
                self.native_transition_from = Some(prev);
                self.native_transition_elapsed = 0.0;
                self.native_transition_duration = 0.14;
            }
            self.native_idle_time = 0.0;
        }
        self.weapon_family = family;
    }

    /// Switches between Maya's unarmed hands stance (`1st_Person_Unarmed` idle clip) and weapon-holding stances,
    /// cross-fading smoothly when native clips are loaded (**UNVERIFIED** host mapping).
    pub fn set_unarmed(&mut self, unarmed: bool) {
        if self.unarmed != unarmed {
            if self.native_clips.is_some() {
                if let Some(prev) = self.native_last_locals.clone() {
                    self.native_transition_from = Some(prev);
                    self.native_transition_elapsed = 0.0;
                    self.native_transition_duration = 0.14;
                }
                self.native_idle_time = 0.0;
            }
            if unarmed
                && matches!(
                    self.active_action,
                    ArmsAction::Fire | ArmsAction::Reload | ArmsAction::Equip
                )
            {
                self.active_action = ArmsAction::Idle;
                self.active_slot = None;
                self.active_clip = None;
                self.native_action_elapsed = 0.0;
                self.native_action_duration = 0.0;
                self.proc_action_elapsed = 0.0;
                self.proc_action_duration = 0.0;
            }
            self.unarmed = unarmed;
        }
    }

    /// Whether Maya's arms are currently in the unarmed stance (`1st_Person_Unarmed`).
    pub fn is_unarmed(&self) -> bool {
        self.unarmed
    }

    /// Updates whether the player is actively sprinting so unarmed hands smoothly cross-fade into
    /// `1st_Person_Unarmed`'s `Sprint` / `Run_F` locomotion clip (**UNVERIFIED** host mapping).
    pub fn set_sprinting(&mut self, sprinting: bool) {
        if self.sprinting != sprinting {
            if self.unarmed
                && self.active_action == ArmsAction::Idle
                && self
                    .native_clips
                    .as_ref()
                    .is_some_and(|n| n.unarmed_sprint.is_some())
            {
                if let Some(prev) = self.native_last_locals.clone() {
                    self.native_transition_from = Some(prev);
                    self.native_transition_elapsed = 0.0;
                    self.native_transition_duration = 0.12;
                }
                self.native_idle_time = 0.0;
            }
            self.sprinting = sprinting;
        }
    }

    /// The current action-to-slot/clip mapping.
    pub fn action_map(&self) -> &ArmsActionMap {
        &self.actions
    }

    /// Replaces the action-to-slot/clip mapping (does not interrupt an already-playing one-shot).
    pub fn set_action_map(&mut self, map: ArmsActionMap) {
        self.actions = map;
    }

    /// The currently active first-person arms action (`Idle` when no action clip is playing).
    pub fn action(&self) -> ArmsAction {
        self.active_action
    }

    /// The currently active action together with the resolved slot node and clip name.
    pub fn active_action(&self) -> ActiveArmsAction {
        ActiveArmsAction {
            action: self.active_action,
            slot: self.active_slot.clone(),
            clip: self.active_clip.clone(),
        }
    }

    /// Triggers `action` on the hands AnimTree.
    ///
    /// - [`ArmsAction::Idle`] stops any active action one-shot and returns immediately to idle.
    /// - [`ArmsAction::Fire`], [`ArmsAction::Reload`], and [`ArmsAction::PhaselockCast`] preflight the binding,
    ///   target slot/special-move node, and candidate clips in the loaded AnimSets **before** mutating any state.
    ///   If the slot or clip is absent, returns [`ArmsActionError::MissingSlot`] or [`ArmsActionError::MissingClip`]
    ///   with a typed [`NotYet`] (never fabricating a missing clip) and leaves the current state untouched.
    /// - Once started, advancing past the clip's duration via [`Arms::advance_steps`] or [`Arms::advance`]
    ///   automatically returns [`Arms::action`] to [`ArmsAction::Idle`].
    pub fn trigger_action(
        &mut self,
        action: ArmsAction,
    ) -> Result<ActiveArmsAction, ArmsActionError> {
        if self.unarmed && matches!(action, ArmsAction::Fire | ArmsAction::Reload) {
            return Ok(self.active_action());
        }
        if let Some(native) = &self.native_clips {
            if action == ArmsAction::Idle {
                self.active_action = ArmsAction::Idle;
                self.active_slot = None;
                self.active_clip = None;
                self.native_action_elapsed = 0.0;
                self.native_action_duration = 0.0;
                return Ok(self.active_action());
            }
            let (clip_name, duration, blend_in, blend_out, slot_label) = match action {
                ArmsAction::Idle => unreachable!(),
                ArmsAction::Fire => match native.fire_for(self.weapon_family) {
                    Some(fire_clip) => {
                        let c = fire_clip.clip();
                        (
                            c.name.clone(),
                            clip_duration_secs(c),
                            0.02,
                            0.08,
                            "native_fire",
                        )
                    }
                    None => {
                        return Err(ArmsActionError::MissingClip {
                            action,
                            candidates: vec!["Fire".into(), "ADD_Fire_Recoil".into()],
                            not_yet: NotYet::not_read(
                                format!(
                                    "UNVERIFIED native fire clip absent for {:?}",
                                    self.weapon_family
                                ),
                                ACTION_RECORD,
                            ),
                        });
                    }
                },
                ArmsAction::Reload => match native.reload_for(self.weapon_family) {
                    Some(c) => (
                        c.name.clone(),
                        clip_duration_secs(c),
                        0.10,
                        0.12,
                        "native_reload",
                    ),
                    None => {
                        return Err(ArmsActionError::MissingClip {
                            action,
                            candidates: vec!["Reload".into()],
                            not_yet: NotYet::not_read(
                                format!(
                                    "UNVERIFIED native reload clip absent for {:?}",
                                    self.weapon_family
                                ),
                                ACTION_RECORD,
                            ),
                        });
                    }
                },
                ArmsAction::Equip => match native.equip_for(self.weapon_family) {
                    Some(c) => (
                        c.name.clone(),
                        clip_duration_secs(c),
                        0.05,
                        0.10,
                        "native_equip",
                    ),
                    None => {
                        return Err(ArmsActionError::MissingClip {
                            action,
                            candidates: vec!["Draw".into(), "PickUp_Equip".into()],
                            not_yet: NotYet::not_read(
                                format!(
                                    "UNVERIFIED native equip clip absent for {:?}",
                                    self.weapon_family
                                ),
                                ACTION_RECORD,
                            ),
                        });
                    }
                },
                ArmsAction::Melee => match native.melee.as_ref() {
                    Some(c) => (
                        c.name.clone(),
                        clip_duration_secs(c),
                        0.05,
                        0.10,
                        "native_melee",
                    ),
                    None => {
                        return Err(ArmsActionError::MissingClip {
                            action,
                            candidates: vec!["Melee".into()],
                            not_yet: NotYet::not_read(
                                "UNVERIFIED native Siren_1st Melee clip absent",
                                ACTION_RECORD,
                            ),
                        });
                    }
                },
                ArmsAction::PhaselockCast => match native.phaselock_cast.as_ref() {
                    Some(c) => (
                        c.name.clone(),
                        clip_duration_secs(c),
                        0.08,
                        0.12,
                        "native_phaselock",
                    ),
                    None => {
                        return Err(ArmsActionError::MissingClip {
                            action,
                            candidates: vec!["Phase_Lock_Lift".into()],
                            not_yet: NotYet::not_read(
                                "UNVERIFIED native Phase_Lock_Lift clip absent",
                                ACTION_RECORD,
                            ),
                        });
                    }
                },
                ArmsAction::PhaselockMiss => match native.phaselock_miss.as_ref() {
                    Some(c) => (
                        c.name.clone(),
                        clip_duration_secs(c),
                        0.1,
                        0.1,
                        "native_phaselock_miss",
                    ),
                    None => {
                        return Err(ArmsActionError::MissingClip {
                            action,
                            candidates: vec!["Phase_Lock_Fail".into()],
                            not_yet: NotYet::not_read(
                                "UNVERIFIED native Phase_Lock_Fail clip absent",
                                ACTION_RECORD,
                            ),
                        });
                    }
                },
            };
            if !(duration.is_finite() && duration > 0.0) {
                return Err(ArmsActionError::BadBinding {
                    action,
                    reason: format!("native clip {clip_name} has non-positive duration"),
                });
            }
            if action == ArmsAction::Fire
                && self.active_action == ArmsAction::Fire
                && (self.native_transition_from.is_none() || self.native_transition_duration <= 0.03)
                && let Some(prev) = self.native_last_locals.clone()
            {
                self.native_transition_from = Some(prev);
                self.native_transition_elapsed = 0.0;
                self.native_transition_duration = 0.025;
            }
            self.active_action = action;
            self.active_slot = Some(slot_label.to_string());
            self.active_clip = Some(clip_name);
            self.native_action_elapsed = 0.0;
            self.native_action_duration = duration;
            self.native_blend_in = blend_in;
            self.native_blend_out = blend_out;
            return Ok(self.active_action());
        }
        if self.procedural {
            self.active_action = action;
            self.proc_action_elapsed = 0.0;
            self.proc_action_duration = match action {
                ArmsAction::Idle => 0.0,
                ArmsAction::Fire => 0.14,
                ArmsAction::Reload => 1.25,
                ArmsAction::Equip => 0.35,
                ArmsAction::Melee => 0.55,
                ArmsAction::PhaselockCast => 0.55,
                ArmsAction::PhaselockMiss => 0.533,
            };
            self.active_slot = (action != ArmsAction::Idle).then(|| "procedural".to_string());
            self.active_clip = (action != ArmsAction::Idle).then(|| action.label().to_string());
            return Ok(self.active_action());
        }
        if action == ArmsAction::Idle {
            if let Some(prev_slot) = self.active_slot.take() {
                if let Some(saved) = self.state.take() {
                    match Driver::resume(
                        &self.tree,
                        &self.clips,
                        &self.skeleton,
                        Inputs::default(),
                        saved.clone(),
                    ) {
                        Ok(mut d) => {
                            d.unsupported = Unsupported::PassFirstChild;
                            let _ = d.stop(&prev_slot);
                            self.state = Some(d.into_state());
                        }
                        Err(e) => {
                            self.state = Some(saved);
                            self.active_slot = Some(prev_slot);
                            return Err(ArmsActionError::Eval(e));
                        }
                    }
                }
            }
            self.active_action = ArmsAction::Idle;
            self.active_clip = None;
            return Ok(self.active_action());
        }

        // Write-free preflight: validate binding, slot node, clip presence, and effective playback speed.
        let binding = self
            .actions
            .binding(action)
            .ok_or_else(|| ArmsActionError::BadBinding {
                action,
                reason: "no binding for action".into(),
            })?;
        if !(binding.rate.is_finite() && binding.rate > 0.0) {
            return Err(ArmsActionError::BadBinding {
                action,
                reason: "rate must be finite and above 0".into(),
            });
        }
        if !(binding.blend_in.is_finite() && binding.blend_out.is_finite()) {
            return Err(ArmsActionError::BadBinding {
                action,
                reason: "blend times must be finite".into(),
            });
        }
        if binding.clips.is_empty() {
            return Err(ArmsActionError::BadBinding {
                action,
                reason: "candidate clip list is empty".into(),
            });
        }
        let slot_name = binding.target.resolve(&self.tree).ok_or_else(|| {
            let target = binding.target.describe();
            ArmsActionError::MissingSlot {
                action,
                target: target.clone(),
                not_yet: NotYet::not_read(
                    format!(
                        "UNVERIFIED arms {} slot '{}' absent in loaded AnimTree '{}'",
                        action.label(),
                        target,
                        self.tree.path
                    ),
                    ACTION_RECORD,
                ),
            }
        })?;
        let (clip_name, info) = binding
            .clips
            .iter()
            .find_map(|c| self.clips.find(c).map(|(_, info)| (c.clone(), info)))
            .ok_or_else(|| ArmsActionError::MissingClip {
                action,
                candidates: binding.clips.clone(),
                not_yet: NotYet::not_read(
                    format!(
                        "UNVERIFIED arms {} clip (candidates {:?}) absent in loaded AnimSets",
                        action.label(),
                        binding.clips
                    ),
                    ACTION_RECORD,
                ),
            })?;
        let speed = f64::from(binding.rate) * f64::from(info.rate_scale);
        if !(speed.is_finite() && speed > 0.0) {
            return Err(ArmsActionError::BadBinding {
                action,
                reason: format!("rate of {clip_name} times its RateScale must be finite and above 0"),
            });
        }

        let play = Play {
            clip: clip_name.clone(),
            rate: binding.rate,
            blend_in: binding.blend_in,
            blend_out: binding.blend_out,
            ending: binding.ending,
        };

        // Commit to the AnimTree driver; restore prior state on any unexpected failure.
        let saved = self.state.take();
        let driver_res = match saved.clone() {
            Some(s) => Driver::resume(&self.tree, &self.clips, &self.skeleton, Inputs::default(), s),
            None => Driver::new(&self.tree, &self.clips, &self.skeleton, Inputs::default()),
        };
        let mut d = match driver_res {
            Ok(d) => d,
            Err(e) => {
                self.state = saved;
                return Err(ArmsActionError::Eval(e));
            }
        };
        d.unsupported = Unsupported::PassFirstChild;
        if let Some(prev_slot) = self.active_slot.as_deref()
            && prev_slot != slot_name
        {
            let _ = d.stop(prev_slot);
        }
        if let Err(e) = d.play(&slot_name, play) {
            self.state = saved;
            return Err(ArmsActionError::Eval(e));
        }
        self.state = Some(d.into_state());
        self.active_action = action;
        self.active_slot = Some(slot_name);
        self.active_clip = Some(clip_name);
        Ok(self.active_action())
    }

    /// Ticks the tree `steps` times by `step` seconds and returns the pose.
    /// Automatically returns [`Arms::action`] to [`ArmsAction::Idle`] when an active action clip finishes.
    pub fn advance_steps(&mut self, steps: u32, step: f64) -> Result<Pose, String> {
        if !step.is_finite() || step < 0.0 {
            return Err(EvalError::BadStep.to_string());
        }
        if self.native_clips.is_some() {
            let dt = f64::from(steps) * step;
            self.native_idle_time += dt;
            if self.native_transition_from.is_some() {
                self.native_transition_elapsed += dt;
                if self.native_transition_elapsed >= self.native_transition_duration {
                    self.native_transition_from = None;
                    self.native_transition_elapsed = 0.0;
                    self.native_transition_duration = 0.0;
                }
            }
            if self.active_action != ArmsAction::Idle {
                self.native_action_elapsed += dt;
                if self.native_action_elapsed >= self.native_action_duration {
                    self.active_action = ArmsAction::Idle;
                    self.active_slot = None;
                    self.active_clip = None;
                    self.native_action_elapsed = 0.0;
                    self.native_action_duration = 0.0;
                }
            }
            let native = self.native_clips.as_ref().expect("checked is_some");
            let idle_clip = if self.unarmed {
                if self.sprinting {
                    native.unarmed_sprint.as_ref().or(native.unarmed_idle.as_ref())
                } else {
                    native.unarmed_idle.as_ref()
                }
            } else {
                native.idle_for(self.weapon_family)
            };
            let base = match idle_clip {
                Some(idle_clip) => self
                    .skeleton
                    .sample(idle_clip, self.native_idle_time, Wrap::Loop)
                    .map_err(|e| e.to_string())?
                    .locals,
                None => self.skeleton.bind.clone(),
            };
            let effective_action = if self.unarmed
                && matches!(self.active_action, ArmsAction::Fire | ArmsAction::Reload)
            {
                ArmsAction::Idle
            } else {
                self.active_action
            };
            let mut locals = match effective_action {
                ArmsAction::Idle => base,
                ArmsAction::Fire => {
                    let w = oneshot_envelope(
                        self.native_action_elapsed,
                        self.native_action_duration,
                        self.native_blend_in,
                        self.native_blend_out,
                    );
                    match native.fire_for(self.weapon_family) {
                        Some(NativeFireClip::Additive(clip)) if w > 1e-6 => {
                            let delta = sample_additive_locals(
                                &self.skeleton,
                                clip,
                                self.native_action_elapsed,
                            )?;
                            apply_additive_locals(&self.skeleton, &base, &delta, w)
                        }
                        Some(NativeFireClip::Full(clip)) if w > 1e-6 => {
                            let act = self
                                .skeleton
                                .sample(clip, self.native_action_elapsed, Wrap::Clamp)
                                .map_err(|e| e.to_string())?
                                .locals;
                            base.iter()
                                .zip(act)
                                .map(|(&b, a)| blend_local(b, a, w))
                                .collect()
                        }
                        _ => base,
                    }
                }
                ArmsAction::Reload => {
                    let w = oneshot_envelope(
                        self.native_action_elapsed,
                        self.native_action_duration,
                        self.native_blend_in,
                        self.native_blend_out,
                    );
                    match native.reload_for(self.weapon_family) {
                        Some(clip) if w > 1e-6 => {
                            let act = self
                                .skeleton
                                .sample(clip, self.native_action_elapsed, Wrap::Clamp)
                                .map_err(|e| e.to_string())?
                                .locals;
                            base.iter()
                                .zip(act)
                                .map(|(&b, a)| blend_local(b, a, w))
                                .collect()
                        }
                        _ => base,
                    }
                }
                ArmsAction::Equip => {
                    let w = oneshot_envelope(
                        self.native_action_elapsed,
                        self.native_action_duration,
                        self.native_blend_in,
                        self.native_blend_out,
                    );
                    match native.equip_for(self.weapon_family) {
                        Some(clip) if w > 1e-6 => {
                            let act = self
                                .skeleton
                                .sample(clip, self.native_action_elapsed, Wrap::Clamp)
                                .map_err(|e| e.to_string())?
                                .locals;
                            base.iter()
                                .zip(act)
                                .map(|(&b, a)| blend_local(b, a, w))
                                .collect()
                        }
                        _ => base,
                    }
                }
                ArmsAction::Melee => {
                    let w = oneshot_envelope(
                        self.native_action_elapsed,
                        self.native_action_duration,
                        self.native_blend_in,
                        self.native_blend_out,
                    );
                    match native.melee.as_ref() {
                        Some(clip) if w > 1e-6 => {
                            let act = self
                                .skeleton
                                .sample(clip, self.native_action_elapsed, Wrap::Clamp)
                                .map_err(|e| e.to_string())?
                                .locals;
                            base.iter()
                                .zip(act)
                                .map(|(&b, a)| blend_local(b, a, w))
                                .collect()
                        }
                        _ => base,
                    }
                }
                ArmsAction::PhaselockCast => {
                    let w = oneshot_envelope(
                        self.native_action_elapsed,
                        self.native_action_duration,
                        self.native_blend_in,
                        self.native_blend_out,
                    );
                    match native.phaselock_cast.as_ref() {
                        Some(clip) if w > 1e-6 => {
                            let act = self
                                .skeleton
                                .sample(clip, self.native_action_elapsed, Wrap::Clamp)
                                .map_err(|e| e.to_string())?
                                .locals;
                            base.iter()
                                .zip(act)
                                .map(|(&b, a)| blend_local(b, a, w))
                                .collect()
                        }
                        _ => base,
                    }
                }
                ArmsAction::PhaselockMiss => {
                    let w = oneshot_envelope(
                        self.native_action_elapsed,
                        self.native_action_duration,
                        self.native_blend_in,
                        self.native_blend_out,
                    );
                    match native.phaselock_miss.as_ref() {
                        Some(clip) if w > 1e-6 => {
                            let act = self
                                .skeleton
                                .sample(clip, self.native_action_elapsed, Wrap::Clamp)
                                .map_err(|e| e.to_string())?
                                .locals;
                            base.iter()
                                .zip(act)
                                .map(|(&b, a)| blend_local(b, a, w))
                                .collect()
                        }
                        _ => base,
                    }
                }
            };
            if let Some(prev) = &self.native_transition_from
                && prev.len() == locals.len()
                && self.native_transition_duration > 1e-6
            {
                let alpha =
                    (self.native_transition_elapsed / self.native_transition_duration).clamp(0.0, 1.0);
                locals = prev
                    .iter()
                    .zip(locals)
                    .map(|(&p, cur)| blend_local(p, cur, alpha))
                    .collect();
            }
            self.native_last_locals = Some(locals.clone());
            return self
                .skeleton
                .pose_from_locals(locals)
                .map_err(|e| e.to_string());
        }
        if self.procedural {
            let dt = f64::from(steps) * step;
            self.proc_time += dt;
            if self.active_action != ArmsAction::Idle {
                self.proc_action_elapsed += dt;
                if self.proc_action_elapsed >= self.proc_action_duration {
                    self.active_action = ArmsAction::Idle;
                    self.active_slot = None;
                    self.active_clip = None;
                    self.proc_action_elapsed = 0.0;
                    self.proc_action_duration = 0.0;
                }
            }
            let progress = if self.proc_action_duration > 0.0 {
                (self.proc_action_elapsed / self.proc_action_duration).clamp(0.0, 1.0)
            } else {
                0.0
            };
            return evaluate_procedural_arms_pose(
                &self.skeleton,
                self.camera_bone,
                self.proc_time,
                self.active_action,
                progress,
                self.weapon_family,
            );
        }
        let saved = self.state.take();
        let mut d = match saved.clone() {
            Some(s) => Driver::resume(
                &self.tree,
                &self.clips,
                &self.skeleton,
                Inputs::default(),
                s,
            ),
            None => Driver::new(&self.tree, &self.clips, &self.skeleton, Inputs::default()),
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
        if self.active_action != ArmsAction::Idle {
            let still_playing = self
                .active_slot
                .as_deref()
                .is_some_and(|slot| d.is_playing(slot));
            if !still_playing {
                self.active_action = ArmsAction::Idle;
                self.active_slot = None;
                self.active_clip = None;
            }
        }
        // Notifies are reported, not applied (H7); a long session must not keep them.
        d.log.notifies.clear();
        self.state = Some(d.into_state());
        self.skeleton
            .pose_from_locals(locals)
            .map_err(|e| e.to_string())
    }

    /// The mesh's placement in the world for `pose` seen from `view` (module notes). `None` when the eye's placement
    /// is not finite.
    pub fn placement(&self, pose: &Pose, view: &ViewPose) -> Option<Affine> {
        let camera = pose.model.get(self.camera_bone)?;
        let eye = Placement::new(view.eye, view.rotation, 1.0, [1.0; 3]).affine()?;
        let placed = rigid_inverse(camera).then(&eye);
        placed.is_finite().then_some(placed)
    }

    /// Ticks the tree once by `dt` seconds and returns the pose.
    pub fn advance(&mut self, dt: f64) -> Result<Pose, String> {
        self.advance_steps(1, dt)
    }

    /// The palette into `out` (cleared first, its allocation kept): each bone's skin matrix in model space, in the
    /// engine's form. The placement goes to the GPU apart (`super::gpu`).
    pub fn palette_into(&self, pose: &Pose, out: &mut Vec<Mat4>) {
        out.clear();
        out.extend(
            skin_matrices(&self.skeleton, pose)
                .iter()
                .map(Affine::to_engine),
        );
    }
}

/// The arms in the play window: [`Arms`] plus its GPU mesh, attached when the device exists, posed on the
/// simulation's clock.
pub struct ArmsLayer {
    arms: Arms,
    /// Optional per-section textured/normal-mapped materials uploaded when `attach_with_queue` is called.
    materials: Vec<SkinnedMaterialInput>,
    /// Camera-space weapon/arms feel offset `(pos_uu, [pitch, yaw, roll]_rad)` from `WeaponFeel::local_offset()`.
    feel_offset: ([f32; 3], [f32; 3]),
    /// Last evaluated pose and world placement, retained for rigid bone attachment (`weapon_attachment`).
    last_pose: Option<Pose>,
    last_placement: Option<Affine>,
    /// The palette of the last frame, its allocation reused.
    palette: Vec<Mat4>,
    gpu: Option<SkinnedMesh>,
    view: Option<ViewPose>,
    /// The simulation time of the last snapshot, and of the last frame drawn.
    sim_time: Duration,
    drawn_at: Duration,
    /// Simulated seconds not yet advanced: less than one step after each frame.
    carry: f64,
}

impl ArmsLayer {
    pub fn new(arms: Arms) -> ArmsLayer {
        ArmsLayer {
            arms,
            materials: Vec::new(),
            feel_offset: ([0.0; 3], [0.0; 3]),
            last_pose: None,
            last_placement: None,
            palette: Vec::new(),
            gpu: None,
            view: None,
            sim_time: Duration::ZERO,
            drawn_at: Duration::ZERO,
            carry: 0.0,
        }
    }

    /// Attaches resolved per-section textured materials (diffuse + normal maps) for `attach_with_queue`.
    pub fn with_materials(mut self, materials: Vec<SkinnedMaterialInput>) -> Self {
        self.materials = materials;
        self
    }

    /// Sets the active camera-space feel offset `(pos_uu, [pitch, yaw, roll]_rad)` applied to both the arms and the
    /// attached weapon bone (**UNVERIFIED** host approximation).
    pub fn set_feel_offset(&mut self, offset: ([f32; 3], [f32; 3])) {
        self.feel_offset = offset;
    }

    /// Updates the held weapon family for native `.upk` per-family clips or procedural arm grip stances.
    pub fn set_weapon_family(&mut self, family: WeaponFamily) {
        self.arms.set_weapon_family(family);
    }

    /// Toggles Maya's unarmed hands stance (`1st_Person_Unarmed` idle clip; suppresses weapon fire/reload clips).
    pub fn set_unarmed(&mut self, unarmed: bool) {
        self.arms.set_unarmed(unarmed);
    }

    /// Whether Maya's first-person arms are currently in the unarmed stance (`1st_Person_Unarmed`).
    pub fn is_unarmed(&self) -> bool {
        self.arms.is_unarmed()
    }

    /// Updates whether the player is actively sprinting (drives unarmed `Sprint` / `Run_F` clip).
    pub fn set_sprinting(&mut self, sprinting: bool) {
        self.arms.set_sprinting(sprinting);
    }

    /// Whether the underlying arms use procedural 2-bone IK fallback rather than real `.upk` / `.psa` clips.
    pub fn is_procedural(&self) -> bool {
        self.arms.is_procedural()
    }

    /// Whether the underlying arms are driven by natively decoded `.upk` `AnimSequence` clips.
    pub fn has_native_clips(&self) -> bool {
        self.arms.has_native_clips()
    }

    /// Shared first-person reverse-Z depth texture view produced by the most recent arms draw, for drawing an
    /// attached 3D weapon via [`SkinnedMesh::draw_into_depth`].
    pub fn depth_texture_view(&self) -> Option<&wgpu::TextureView> {
        self.gpu.as_ref().and_then(SkinnedMesh::depth_texture_view)
    }

    /// World-space [`Affine`] of Maya's weapon attachment bone (`R_Weapon_Bone`, `Weapon`, or `R_Hand`) from the
    /// most recent [`ArmsLayer::encode`] call.
    pub fn weapon_attachment(&self) -> Option<Affine> {
        let pose = self.last_pose.as_ref()?;
        let placement = self.last_placement.as_ref()?;
        for bone in WEAPON_ATTACH_BONES {
            if let Some(world) = bone_world_affine(&self.arms.skeleton, pose, placement, bone) {
                return Some(world);
            }
        }
        None
    }

    /// The underlying arms state.
    pub fn arms(&self) -> &Arms {
        &self.arms
    }

    /// Mutable access to the underlying arms state.
    pub fn arms_mut(&mut self) -> &mut Arms {
        &mut self.arms
    }

    /// The currently active first-person arms action.
    pub fn action(&self) -> ArmsAction {
        self.arms.action()
    }

    /// The currently active action together with the resolved slot node and clip name.
    pub fn active_action(&self) -> ActiveArmsAction {
        self.arms.active_action()
    }

    /// Replaces the action-to-slot/clip table on the underlying arms.
    pub fn set_action_map(&mut self, map: ArmsActionMap) {
        self.arms.set_action_map(map);
    }

    /// Triggers `action` on the underlying arms AnimTree (write-free preflight; refuses absent clips or slots with a
    /// typed [`ArmsActionError`]).
    pub fn trigger_action(
        &mut self,
        action: ArmsAction,
    ) -> Result<ActiveArmsAction, ArmsActionError> {
        self.arms.trigger_action(action)
    }

    pub fn attach(
        &mut self,
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
    ) -> Result<(), String> {
        self.gpu = Some(SkinnedMesh::new(
            device,
            format,
            &self.arms.mesh,
            &self.arms.normals,
        )?);
        Ok(())
    }

    /// Uploads Maya's arms mesh using per-section textures/normal maps when [`ArmsLayer::with_materials`] was
    /// supplied, falling back to [`ArmsLayer::attach`] otherwise.
    pub fn attach_with_queue(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        format: wgpu::TextureFormat,
    ) -> Result<(), String> {
        if self.materials.is_empty() {
            return self.attach(device, format);
        }
        self.gpu = Some(SkinnedMesh::new_textured(
            device,
            queue,
            format,
            &self.arms.mesh,
            Some(&self.arms.normals),
            &self.materials,
        )?);
        Ok(())
    }

    /// The snapshot's view and clock. A fly-camera view hides nothing: the arms follow whatever view is drawn.
    pub fn snapshot(&mut self, view: Option<ViewPose>, sim_time: Duration) {
        if view.is_some() {
            self.view = view;
        }
        self.sim_time = sim_time;
    }

    /// How many whole simulation steps the pose advances by now, the remainder carried (module notes).
    fn steps_due(&mut self) -> u32 {
        let delta = self.sim_time.saturating_sub(self.drawn_at).as_secs_f64();
        self.drawn_at = self.sim_time;
        whole_steps(&mut self.carry, delta, crate::play::step_seconds())
    }

    /// The arms' view-projection: the scene's vertical field of view with the [`ARMS_NEAR`] plane, through
    /// `crate::frame`. `None` for a zero size or a view the boundary refuses.
    pub fn view_projection(view: &ViewPose, size: (u32, u32)) -> Option<Mat4> {
        crate::play::view_projection_near(view, size.0, size.1, ARMS_NEAR)
    }

    /// Advances the pose to the latest frame-time clock in step-sized chunks, skins, and draws over `target` with the
    /// arms' own projection, lit by the scene's `lighting`.
    pub fn encode(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        size: (u32, u32),
        lighting: &Lighting,
    ) -> Result<(), String> {
        let view = self.view.ok_or("the arms have no view yet")?;
        let steps = self.steps_due();
        let pose = self
            .arms
            .advance_steps(steps, crate::play::step_seconds())?;
        let base_placement = self
            .arms
            .placement(&pose, &view)
            .ok_or("the arms' placement is not finite")?;
        let placement = if self.feel_offset != ([0.0; 3], [0.0; 3])
            && let Some(cam) = pose.model.get(self.arms.camera_bone)
            && let Some(eye) = Placement::new(view.eye, view.rotation, 1.0, [1.0; 3]).affine()
        {
            let feel = feel_local_affine(self.feel_offset.0, self.feel_offset.1);
            let shifted = rigid_inverse(cam).then(&feel).then(&eye);
            if shifted.is_finite() { shifted } else { base_placement }
        } else {
            base_placement
        };
        let view_proj = ArmsLayer::view_projection(&view, size)
            .ok_or("the arms' view matrices are not finite")?;
        self.arms.palette_into(&pose, &mut self.palette);
        self.last_pose = Some(pose);
        self.last_placement = Some(placement);
        let gpu = self.gpu.as_mut().ok_or("the arms are not attached")?;
        gpu.skin(queue, encoder, &self.palette, &placement.to_engine())?;
        gpu.draw(device, queue, encoder, target, size, &view_proj, lighting);
        Ok(())
    }
}

/// Adds `delta` seconds to `carry` and takes the whole `step`s out of it: their count, at most [`MAX_POSE_STEPS`]
/// (steps past that are dropped with the carry). The carry is left in `0..step`, also after a huge jump, where
/// `carry - whole * step` could round to a value outside it.
pub fn whole_steps(carry: &mut f64, delta: f64, step: f64) -> u32 {
    if delta.is_finite() && delta > 0.0 {
        *carry += delta;
    }
    let whole = (*carry / step).floor();
    if !(step > 0.0 && whole.is_finite() && whole >= 1.0) {
        return 0;
    }
    *carry = (*carry - whole * step).rem_euclid(step);
    if !(*carry >= 0.0 && *carry < step) {
        // rem_euclid can round up to exactly `step` for a tiny negative input: that is a carry of 0.
        *carry = 0.0;
    }
    // Checked: 1 <= whole, and it is capped at MAX_POSE_STEPS, so the float-to-int `as` is exact here (N5).
    whole.min(f64::from(MAX_POSE_STEPS)) as u32
}

/// Draws one frame with `encode` into a texture of its own and reads it back: `width` x `height` RGBA bytes, rows top
/// first. The same readback as `crate::render::SceneRenderer::capture` (kept here so the arms can be drawn into the
/// same frame without changing that file).
pub fn capture_with(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    format: wgpu::TextureFormat,
    size: (u32, u32),
    encode: &mut dyn FnMut(&mut wgpu::CommandEncoder, &wgpu::TextureView) -> Result<(), String>,
) -> Result<Vec<u8>, String> {
    use std::sync::{Arc, Mutex};
    let (width, height) = size;
    let bgra = crate::render::capture_order(format)
        .ok_or_else(|| format!("no capture conversion for {format:?}"))?;
    let target = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("capture"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let view = target.create_view(&Default::default());
    let row = u64::from(width) * 4;
    let align = u64::from(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
    let padded = row.div_ceil(align) * align;
    let readback = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("capture readback"),
        size: padded * u64::from(height),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("capture"),
    });
    encode(&mut encoder, &view)?;
    encoder.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture: &target,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyBufferInfo {
            buffer: &readback,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(u32::try_from(padded).map_err(|e| e.to_string())?),
                rows_per_image: Some(height),
            },
        },
        wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
    );
    queue.submit([encoder.finish()]);
    let slice = readback.slice(..);
    // wgpu wants a Send callback; a Mutex in an Arc carries the outcome back to this thread.
    let mapped = Arc::new(Mutex::new(None));
    let done = Arc::clone(&mapped);
    slice.map_async(wgpu::MapMode::Read, move |r| {
        if let Ok(mut slot) = done.lock() {
            *slot = Some(r);
        }
    });
    device
        .poll(wgpu::PollType::wait_indefinitely())
        .map_err(|e| e.to_string())?;
    match mapped
        .lock()
        .map_err(|_| "the capture callback panicked")?
        .take()
    {
        Some(Ok(())) => {}
        Some(Err(e)) => return Err(e.to_string()),
        None => return Err("the capture buffer was not mapped".into()),
    }
    let data = slice.get_mapped_range().map_err(|e| e.to_string())?;
    let row = usize::try_from(row).map_err(|e| e.to_string())?;
    let padded = usize::try_from(padded).map_err(|e| e.to_string())?;
    let mut out = Vec::with_capacity(row * height as usize);
    for y in 0..height as usize {
        for px in data[y * padded..y * padded + row].chunks_exact(4) {
            if bgra {
                out.extend_from_slice(&[px[2], px[1], px[0], px[3]]);
            } else {
                out.extend_from_slice(px);
            }
        }
    }
    drop(data);
    readback.unmap();
    Ok(out)
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod unarmed_tests {
    use super::*;
    use crate::anim::tree::{Child, Kind, Node, SequenceParams};
    use ow_assets::skeletal::{Bone, BoneTransform};
    use ow_core::OrderedMap;

    fn synthetic_native_arms_with_unarmed_clip() -> ArmsLayer {
        let id = [0.0, 0.0, 0.0, 1.0];
        let mesh = SkeletalMesh::new(
            vec![
                Bone::new("Camera", None, BoneTransform::new(id, [0.0; 3])),
                Bone::new("R_Hand", Some(0), BoneTransform::new(id, [5.0, 0.0, 0.0])),
            ],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
        );
        let skeleton = Skeleton::new(&mesh).expect("skeleton");
        let mut nodes: OrderedMap<i32, Node> = OrderedMap::new();
        nodes.insert(
            2,
            Node::new(
                "Syn.Idle",
                "Engine.AnimNodeSequence",
                Kind::Sequence(SequenceParams::new(Some("Idle".into()), 1.0, true, true)),
                Vec::new(),
            ),
        );
        nodes.insert(
            1,
            Node::new(
                "Syn.Root",
                "Engine.AnimTree",
                Kind::Root,
                vec![Child::new("Child", Some(2))],
            ),
        );
        let tree = TreeDef::new("Syn.Tree", 1, nodes);

        let make_clip = |name: &str, frames: usize, hand_x: f32| -> BoundClip {
            let cam = vec![BoneTransform::new(id, [0.0; 3]); frames];
            let hand = vec![BoneTransform::new(id, [hand_x, 0.0, 0.0]); frames];
            BoundClip::new(name, 10.0, frames, vec![Some(cam), Some(hand)])
        };

        let mut by_family = DetMap::new();
        by_family.insert(
            WeaponFamily::Pistol,
            NativeWeaponClips {
                idle: Some(make_clip("Pistol_Idle", 4, 12.0)),
                fire: Some(NativeFireClip::Full(make_clip("Pistol_Fire", 4, 70.0))),
                reload: Some(make_clip("Pistol_Reload", 6, 85.0)),
                equip: Some(make_clip("Pistol_Draw", 4, 55.0)),
            },
        );
        let native_clips = NativeHandsClips {
            by_family,
            unarmed_idle: Some(make_clip("1st_Person_Unarmed_Idle", 4, 42.0)),
            unarmed_sprint: Some(make_clip("1st_Person_Unarmed_Sprint", 4, 63.0)),
            melee: Some(make_clip("Siren_1st_Melee", 6, 99.0)),
            phaselock_cast: None,
            phaselock_miss: None,
            anim_set_count: 2,
            sequence_count: 7,
        };
        let arms = Arms::from_native_clips(
            mesh,
            skeleton,
            tree,
            ClipLibrary::new(),
            Vec::new(),
            0,
            native_clips,
        )
        .expect("native arms");
        ArmsLayer::new(arms)
    }

    #[test]
    fn arms_layer_set_unarmed_selects_unarmed_idle_and_suppresses_weapon_clips() {
        let mut layer = synthetic_native_arms_with_unarmed_clip();
        assert!(!layer.is_unarmed(), "ArmsLayer must default to armed");
        let armed_pose = layer.arms_mut().advance_steps(10, 0.05).unwrap();
        assert!(
            (armed_pose.model[1].translation[0] - 12.0).abs() < 1e-4,
            "armed idle must sample Pistol_Idle (12.0), got {}",
            armed_pose.model[1].translation[0]
        );

        // Switching to unarmed selects `unarmed_idle` (42.0) and ignores Fire/Reload triggers.
        layer.set_unarmed(true);
        assert!(layer.is_unarmed());
        let unarmed_pose = layer.arms_mut().advance_steps(10, 0.05).unwrap();
        assert!(
            (unarmed_pose.model[1].translation[0] - 42.0).abs() < 1e-4,
            "unarmed idle must sample unarmed_idle (42.0), got {}",
            unarmed_pose.model[1].translation[0]
        );
        let fire_res = layer.trigger_action(ArmsAction::Fire).unwrap();
        assert_eq!(fire_res.action, ArmsAction::Idle, "Fire must be ignored while unarmed");
        let reload_res = layer.trigger_action(ArmsAction::Reload).unwrap();
        assert_eq!(reload_res.action, ArmsAction::Idle, "Reload must be ignored while unarmed");
        let still_unarmed = layer.arms_mut().advance_steps(4, 0.05).unwrap();
        assert!(
            (still_unarmed.model[1].translation[0] - 42.0).abs() < 1e-4,
            "unarmed pose must stay on unarmed_idle (42.0), got {}",
            still_unarmed.model[1].translation[0]
        );

        // While unarmed, sprinting switches to `unarmed_sprint` (63.0) and Melee triggers `Siren_1st_Melee` (99.0).
        layer.set_sprinting(true);
        let sprint_pose = layer.arms_mut().advance_steps(10, 0.05).unwrap();
        assert!(
            (sprint_pose.model[1].translation[0] - 63.0).abs() < 1e-4,
            "unarmed sprint must sample unarmed_sprint (63.0), got {}",
            sprint_pose.model[1].translation[0]
        );
        layer.set_sprinting(false);
        let melee_active = layer
            .trigger_action(ArmsAction::Melee)
            .expect("unarmed melee must be allowed");
        assert_eq!(melee_active.action, ArmsAction::Melee);
        let melee_pose = layer.arms_mut().advance_steps(2, 0.05).unwrap();
        assert!(
            melee_pose.model[1].translation[0] > 75.0,
            "unarmed melee must blend toward Siren_1st_Melee (99.0), got {}",
            melee_pose.model[1].translation[0]
        );
        let _ = layer.arms_mut().advance_steps(10, 0.05).unwrap();

        // Looting the starter pistol flips unarmed off and plays the weapon Equip clip -> Pistol_Idle.
        layer.set_unarmed(false);
        assert!(!layer.is_unarmed());
        let equip_res = layer.trigger_action(ArmsAction::Equip).unwrap();
        assert_eq!(equip_res.action, ArmsAction::Equip);
        assert_eq!(equip_res.clip.as_deref(), Some("Pistol_Draw"));
        let post_equip = layer.arms_mut().advance_steps(20, 0.05).unwrap();
        assert_eq!(layer.action(), ArmsAction::Idle);
        assert!(
            (post_equip.model[1].translation[0] - 12.0).abs() < 1e-4,
            "post-equip idle must settle onto Pistol_Idle (12.0), got {}",
            post_equip.model[1].translation[0]
        );
    }
}
