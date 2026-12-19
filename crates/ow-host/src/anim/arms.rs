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
use ow_assets::skeletal_lods::SkeletalSocket;
use ow_core::units::Rotator;
use ow_core::{DetMap, NotYet};
use ow_defs::DefStore;
use ow_object::heap::ObjectSpace;

use super::gpu::{
    SkinnedMaterialInput, SkinnedMaterialSpec, SkinnedMesh, bind_normals, socket_world_affine,
};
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
use crate::viewmodel::{
    ViewModelSway, WEAPON_ATTACH_BONES, evaluate_procedural_arms_pose_for_stance, feel_local_affine,
};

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

/// Default horizontal first-person `ForegroundFOV` (`WeaponTypeDefinition.FirstPersonMeshFOV`) for Pistol,
/// Shotgun, and Assault Rifle in degrees (`docs/verification/WEAPON_VISUALS.md` section 10,
/// `docs/verification/NATIVE_WEAPON_VISUALS.md` section 4).
pub const DEFAULT_FOREGROUND_FOV_DEG: f32 = 45.0;
/// Cooked horizontal `FirstPersonMeshFOV` for SMGs in degrees (`docs/verification/WEAPON_VISUALS.md` section 10).
pub const SMG_FOREGROUND_FOV_DEG: f32 = 50.0;
/// Cooked horizontal `GlobalsDefinition.UnarmedFirstPersonFOV` in degrees
/// (`docs/verification/NATIVE_WEAPON_VISUALS.md` section 4).
pub const UNARMED_FOREGROUND_FOV_DEG: f32 = 60.0;
/// Offset of Maya's `Hands_Siren` `Camera` bone from the arms origin in the idle clip `[forward, right, up]` uu
/// (`docs/verification/WEAPON_VISUALS.md` section 10). Because [`Arms::placement`] pins the `Camera` bone to the eye,
/// adding this offset together with `PlayerViewOffset` restores the arms origin to `eye + PlayerViewOffset`.
pub const CAMERA_BONE_OFFSET_UU: [f32; 3] = [9.42, -2.15, -0.36];
/// Cooked `PlayerViewOffset` `[forward, right, up]` uu for unarmed Maya (`1st_Person_Unarmed`): `[0.0, 0.0, 0.0]`.
/// Real BL2 unarmed idle (`1st_Person_Unarmed.Idle`) rests hands below the bottom edge of the viewport; the opening
/// wake-up reach across the lower-left foreground comes from `Glacial_Dynamic.upk`'s cooked
/// `Anim_Glacial.Anim_UnarmedHands.ClaptrapIntro` clip rather than an artificial view offset (**UNVERIFIED**).
pub const UNARMED_PLAYER_VIEW_OFFSET_UU: [f32; 3] = [0.0, 0.0, 0.0];
/// Cooked `BlendOutTime` in seconds for `Glacial_Dynamic.upk`'s `SpecialMove_ClaptrapIntroHands_First`
/// (`Anim_Glacial.Anim_UnarmedHands.ClaptrapIntro`, `902` frames / `30.0667 s`; `RE-Matinee-2`).
pub const UNARMED_INTRO_BLEND_OUT_SECS: f64 = 1.0;
/// Stock `Anim_Siren.Siren_1st.Phase_Lock_Lift` duration (`26` frames at `30 fps` = `0.8667 s`;
/// `docs/verification/NATIVE_PHASELOCK_PRESENTATION.md` section 3, **UNVERIFIED** live).
pub const PHASELOCK_CAST_CLIP_DURATION_SECS: f64 = 26.0 / 30.0;
/// Stock `Anim_Siren.Siren_1st.Phase_Lock_Fail` duration (`16` frames at `30 fps` = `0.5333 s`;
/// `docs/verification/NATIVE_PHASELOCK_PRESENTATION.md` section 3, **UNVERIFIED** live).
pub const PHASELOCK_MISS_CLIP_DURATION_SECS: f64 = 16.0 / 30.0;
/// Stock `Default__GearboxAnimDefinition.BlendInTime` for `Anim_Phaselock` (`0.1 s`;
/// `docs/verification/PHASELOCK_STOCK_DATA.md`, **UNVERIFIED** live).
pub const PHASELOCK_BLEND_IN_SECS: f64 = 0.1;
/// Stock `Default__GearboxAnimDefinition.BlendOutTime` for `Anim_Phaselock` (`0.1 s`, `EC_OnBlendOut`;
/// `docs/verification/PHASELOCK_STOCK_DATA.md`, **UNVERIFIED** live).
pub const PHASELOCK_BLEND_OUT_SECS: f64 = 0.1;
/// Stock `Phase_Lock_Lift` `AnimNotify_UseBehavior` (`PlayPhaselockHandFXFirstPerson`) notify time in seconds
/// (`0.25 s`; `docs/verification/NATIVE_PHASELOCK_PRESENTATION.md` section 3, **UNVERIFIED** live).
pub const PHASELOCK_CAST_HAND_FX_NOTIFY_SECS: f64 = 0.25;
/// Stock `Phase_Lock_Fail` `AnimNotify_UseBehavior` (`PlayPhaselockHandFXFirstPerson`) notify time in seconds
/// (`0.05 s`; `docs/verification/NATIVE_PHASELOCK_PRESENTATION.md` section 3, **UNVERIFIED** live).
pub const PHASELOCK_MISS_HAND_FX_NOTIFY_SECS: f64 = 0.05;
/// Stock first-person arms attachment socket name for `Part_SirenASHandOrb` / `Part_SirenASHandFizzle`
/// (`LiftActionSkill.FirstPersonAttachmentName`, `docs/verification/NATIVE_PHASELOCK_PRESENTATION.md` section 3).
pub const PHASELOCK_HAND_FX_SOCKET: &str = "LilithMeleeFX";
/// Stock bone carrying `LilithMeleeFX` on `Char_Siren.Hands_Siren`
/// (`docs/verification/NATIVE_PHASELOCK_PRESENTATION.md` section 3).
pub const PHASELOCK_HAND_FX_BONE: &str = "L_Weapon_Bone";
/// Stock `LiftActionSkill.FirstPersonTranslation` `(3.5, -4.0, -0.5)` uu at `LilithMeleeFX`
/// (`docs/verification/NATIVE_PHASELOCK_PRESENTATION.md` section 3, **UNVERIFIED** live).
pub const PHASELOCK_HAND_FX_TRANSLATION_UU: [f32; 3] = [3.5, -4.0, -0.5];
/// Stock `LiftActionSkill.FirstPersonScale` (`0.35`) for the first-person Siren hand orb
/// (`docs/verification/NATIVE_PHASELOCK_PRESENTATION.md` section 3, **UNVERIFIED** live).
pub const PHASELOCK_HAND_FX_SCALE: f32 = 0.35;
/// Stock `Phaselock_TatooGlow` coordinated effect duration (`1.0 s`, rising to ~`0.8` near midpoint and back
/// to `0.0`; `docs/verification/PHASELOCK_STOCK_DATA.md`, **UNVERIFIED** live).
pub const PHASELOCK_TATTOO_GLOW_DURATION_SECS: f64 = 1.0;
/// Short cross-fade duration when Phaselock interrupts an active weapon action (e.g. manual reload;
/// **UNVERIFIED** host smoothing to prevent frame-0 popping).
const PHASELOCK_INTERRUPT_CROSSFADE_SECS: f64 = 0.06;

/// Returns Borderlands 2's horizontal first-person `ForegroundFOV` in degrees for `(family, unarmed)`:
/// - Unarmed: `60.0°` (`GlobalsDefinition.UnarmedFirstPersonFOV`, `NATIVE_WEAPON_VISUALS.md` section 4)
/// - Pistol / Shotgun / AssaultRifle: `45.0°` (cooked `WeaponTypeDefinition.FirstPersonMeshFOV`, `WEAPON_VISUALS.md` section 10)
/// - SMG: `50.0°` (cooked `WeaponTypeDefinition.FirstPersonMeshFOV`, `WEAPON_VISUALS.md` section 10)
/// - SniperRifle / Launcher: `45.0°` (**UNVERIFIED** host default matching base weapon `FirstPersonMeshFOV`)
pub const fn foreground_fov_for_stance(family: WeaponFamily, unarmed: bool) -> f32 {
    if unarmed {
        return UNARMED_FOREGROUND_FOV_DEG;
    }
    match family {
        WeaponFamily::Pistol | WeaponFamily::Shotgun | WeaponFamily::AssaultRifle => {
            DEFAULT_FOREGROUND_FOV_DEG
        }
        WeaponFamily::Smg => SMG_FOREGROUND_FOV_DEG,
        // UNVERIFIED host default matching base weapon FirstPersonMeshFOV.
        WeaponFamily::SniperRifle | WeaponFamily::Launcher => DEFAULT_FOREGROUND_FOV_DEG,
    }
}

/// Returns Borderlands 2's cooked per-weapon-family `PlayerViewOffset` `[forward, right, up]` in uu
/// (`Startup.upk` `WeaponTypeDefinition.PlayerViewOffset`, `docs/verification/WEAPON_VISUALS.md` section 10):
/// - Pistol: `(20.0, 4.0, 2.0)` (Dahl starter pistol, Vladof, Hyperion, Tediore; Jakobs/Maliwan/Torgue `(15.0, 4.0, 2.0)`
///   and Bandit `(20.0, 8.0, 2.0)` are returned by [`player_view_offset_for_weapon`])
/// - Shotgun: `(12.5, 4.0, 2.0)`
/// - AssaultRifle: `(12.0, 2.0, 2.0)`
/// - SMG: `(10.0, 3.0, 0.0)`
/// - SniperRifle / Launcher: `(12.0, 2.0, 2.0)` (**UNVERIFIED** host stand-in matching rifle class)
pub const fn player_view_offset_for_family(family: WeaponFamily) -> [f32; 3] {
    match family {
        WeaponFamily::Pistol => [20.0, 4.0, 2.0],
        WeaponFamily::Shotgun => [12.5, 4.0, 2.0],
        WeaponFamily::AssaultRifle => [12.0, 2.0, 2.0],
        WeaponFamily::Smg => [10.0, 3.0, 0.0],
        // UNVERIFIED host defaults matching long-gun class.
        WeaponFamily::SniperRifle | WeaponFamily::Launcher => [12.0, 2.0, 2.0],
    }
}

/// Returns Borderlands 2's cooked `WeaponTypeDefinition.PlayerViewOffset` `[forward, right, up]` in uu for
/// `(family, manufacturer)` (`Startup.upk` `WeaponType_*_Pistol` and `docs/verification/WEAPON_VISUALS.md` section 10;
/// host application is **UNVERIFIED** in the running game).
pub fn player_view_offset_for_weapon(family: WeaponFamily, manufacturer: Option<&str>) -> [f32; 3] {
    if family == WeaponFamily::Pistol
        && let Some(mfr) = manufacturer
    {
        if mfr.eq_ignore_ascii_case("Bandit") {
            return [20.0, 8.0, 2.0];
        }
        if mfr.eq_ignore_ascii_case("Jakobs")
            || mfr.eq_ignore_ascii_case("Maliwan")
            || mfr.eq_ignore_ascii_case("Torgue")
        {
            return [15.0, 4.0, 2.0];
        }
        if mfr.eq_ignore_ascii_case("Dahl")
            || mfr.eq_ignore_ascii_case("Hyperion")
            || mfr.eq_ignore_ascii_case("Tediore")
            || mfr.eq_ignore_ascii_case("Vladof")
        {
            return [20.0, 4.0, 2.0];
        }
    }
    player_view_offset_for_family(family)
}

/// Computes the combined camera-space arms origin offset `PlayerViewOffset + CAMERA_BONE_OFFSET_UU` `[forward, right, up]`
/// in uu (`docs/verification/WEAPON_VISUALS.md` section 10; host application is **UNVERIFIED** in the running game).
pub fn arms_origin_offset(
    family: WeaponFamily,
    unarmed: bool,
    player_view_offset_override: Option<[f32; 3]>,
) -> [f32; 3] {
    let view_off = match player_view_offset_override {
        Some(off) if off.iter().all(|c| c.is_finite()) => off,
        _ if unarmed => UNARMED_PLAYER_VIEW_OFFSET_UU,
        _ => player_view_offset_for_family(family),
    };
    [
        view_off[0] + CAMERA_BONE_OFFSET_UU[0],
        view_off[1] + CAMERA_BONE_OFFSET_UU[1],
        view_off[2] + CAMERA_BONE_OFFSET_UU[2],
    ]
}

/// Full cooked `SkeletalMeshSocket` transform (bone name, relative translation, relative rotation, and relative
/// scale) used to attach a first-person weapon mesh to Maya's arms skeleton
/// (`Char_Siren.Hands_Siren.SkeletalMeshSocket_0` `"Weapon"` on `R_Weapon_Bone`; **UNVERIFIED** in the running game).
#[derive(Debug, Clone, PartialEq)]
pub struct WeaponSocketTransform {
    pub bone_name: String,
    pub relative_location: [f32; 3],
    pub relative_rotation: Rotator,
    pub relative_scale: [f32; 3],
}

impl WeaponSocketTransform {
    /// Constructs a validated [`WeaponSocketTransform`], returning `None` if `bone_name` is empty,
    /// `relative_location` has any non-finite coordinate, or `relative_scale` has any non-finite or zero axis.
    pub fn new(
        bone_name: impl Into<String>,
        relative_location: [f32; 3],
        relative_rotation: Rotator,
        relative_scale: [f32; 3],
    ) -> Option<Self> {
        let bone_name = bone_name.into();
        let trimmed = bone_name.trim();
        if trimmed.is_empty()
            || !relative_location.iter().all(|c| c.is_finite())
            || !relative_scale.iter().all(|c| c.is_finite() && *c != 0.0)
        {
            return None;
        }
        let socket = Self {
            bone_name: trimmed.to_string(),
            relative_location,
            relative_rotation,
            relative_scale,
        };
        socket.affine()?;
        Some(socket)
    }

    /// Converts a decoded `ow_assets::skeletal_lods::SkeletalSocket` into a validated [`WeaponSocketTransform`].
    pub fn from_skeletal_socket(socket: &SkeletalSocket) -> Option<Self> {
        Self::new(
            socket.bone_name.as_str(),
            socket.relative_location,
            socket.relative_rotation,
            socket.relative_scale,
        )
    }

    /// UE3 local socket [`Placement`] (`Scale -> Rotation -> Translation` in parent bone space).
    pub fn placement(&self) -> Placement {
        Placement::new(
            self.relative_location,
            self.relative_rotation,
            1.0,
            self.relative_scale,
        )
    }

    /// Local bone-space [`Affine`] of this socket, or `None` if non-finite.
    pub fn affine(&self) -> Option<Affine> {
        self.placement().affine()
    }
}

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
///   `OnBlendOut` (clip name & `Default__GearboxAnimDefinition` blends/ending from `NATIVE_PHASELOCK_PRESENTATION.md`
///   section 3 & `PHASELOCK_STOCK_DATA.md`; node choice UNVERIFIED).
/// - `PhaselockMiss`: `SlotTarget::Named("WeaponAction")`, candidate clip `["Phase_Lock_Fail"]`, blends 0.1 / 0.1 s,
///   `OnBlendOut` (clip name & `Default__GearboxAnimDefinition` blends/ending from `NATIVE_PHASELOCK_PRESENTATION.md`
///   section 3 & `PHASELOCK_STOCK_DATA.md`; node choice UNVERIFIED).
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
                PHASELOCK_BLEND_IN_SECS as f32,
                PHASELOCK_BLEND_OUT_SECS as f32,
            ),
            phaselock_miss: ActionBinding::once(
                SlotTarget::Named("WeaponAction".into()),
                ["Phase_Lock_Fail"],
                PHASELOCK_BLEND_IN_SECS as f32,
                PHASELOCK_BLEND_OUT_SECS as f32,
            ),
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

/// Smooth C1 Hermite blend envelope for Maya's first-person Siren Phaselock cast & miss clips.
///
/// Honors `NATIVE_PHASELOCK_PRESENTATION.md` section 2.3's short-clip rule (dropping blends when
/// `duration < blend_in + blend_out`), and applies cubic smoothstep (`u^2 * (3 - 2u)`) to both
/// `BlendInTime` (`0.1 s`) and `BlendOutTime` (`0.1 s`) so the left-hand Siren snap enters crisply and
/// returns to idle without popping (**UNVERIFIED** blend curve shape).
pub fn phaselock_cast_envelope(elapsed: f64, duration: f64, blend_in: f64, blend_out: f64) -> f64 {
    if !elapsed.is_finite() || !duration.is_finite() || duration <= 0.0 || elapsed < 0.0 || elapsed >= duration {
        return 0.0;
    }
    let bi = if blend_in.is_finite() { blend_in.max(0.0) } else { 0.0 };
    let bo = if blend_out.is_finite() { blend_out.max(0.0) } else { 0.0 };
    if duration < bi + bo {
        return 1.0;
    }
    let smooth = |u: f64| -> f64 {
        let x = u.clamp(0.0, 1.0);
        x * x * (3.0 - 2.0 * x)
    };
    let in_w = if bi > 1e-6 { smooth(elapsed / bi) } else { 1.0 };
    let rem = (duration - elapsed).max(0.0);
    let out_w = if bo > 1e-6 { smooth(rem / bo) } else { 1.0 };
    in_w.min(out_w)
}

/// Deterministic read-only snapshot of Maya's active first-person Phaselock hand presentation state
/// (`PlayPhaselockHandFXFirstPerson` notify timing, cast-peak snap pulse, and `Phaselock_TatooGlow`
/// emissive envelope; `docs/verification/NATIVE_PHASELOCK_PRESENTATION.md` section 3 &
/// `docs/verification/PHASELOCK_STOCK_DATA.md`, **UNVERIFIED** live).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PhaselockHandFxState {
    pub action: ArmsAction,
    pub elapsed_sec: f64,
    pub duration_sec: f64,
    pub blend_weight: f64,
    /// `true` once the clip passes its stock `PlayPhaselockHandFXFirstPerson` notify (`0.25 s` cast, `0.05 s` miss).
    pub hand_fx_triggered: bool,
    /// Crisp `[0.0, 1.0]` Siren cast-peak snap pulse centred on the hand-FX notify (**UNVERIFIED** host curve).
    pub cast_peak_snap: f32,
    /// Siren left-arm tattoo glow scalar in `[0.0, 0.8]` approximating `Phaselock_TatooGlow` over `1.0 s`
    /// (`0.0` on miss; **UNVERIFIED** host curve).
    pub tattoo_glow: f32,
}

fn evaluate_phaselock_hand_fx_state(
    action: ArmsAction,
    elapsed: f64,
    duration: f64,
    blend_in: f64,
    blend_out: f64,
) -> Option<PhaselockHandFxState> {
    if !matches!(action, ArmsAction::PhaselockCast | ArmsAction::PhaselockMiss)
        || !elapsed.is_finite()
        || !duration.is_finite()
        || duration <= 0.0
        || elapsed < 0.0
        || elapsed >= duration
    {
        return None;
    }
    let notify_sec = match action {
        ArmsAction::PhaselockCast => PHASELOCK_CAST_HAND_FX_NOTIFY_SECS,
        ArmsAction::PhaselockMiss => PHASELOCK_MISS_HAND_FX_NOTIFY_SECS,
        _ => return None,
    };
    let blend_weight = phaselock_cast_envelope(elapsed, duration, blend_in, blend_out);
    let hand_fx_triggered = elapsed + 1e-9 >= notify_sec;
    // Crisp asymmetric cast-peak snap pulse: sharp rise into notify_sec, controlled settle after.
    let snap_window = if action == ArmsAction::PhaselockCast { 0.14 } else { 0.09 };
    let dist = (elapsed - notify_sec).abs();
    let cast_peak_snap = if dist < snap_window {
        let u = 1.0 - dist / snap_window;
        (u * u * (3.0 - 2.0 * u)) as f32
    } else {
        0.0
    };
    // Approximate Phaselock_TatooGlow: rises smoothly to ~0.8 near middle of 1.0 s and back to 0.0 on hit.
    let tattoo_glow = if action == ArmsAction::PhaselockCast && elapsed < PHASELOCK_TATTOO_GLOW_DURATION_SECS {
        let u = (elapsed / PHASELOCK_TATTOO_GLOW_DURATION_SECS).clamp(0.0, 1.0);
        let bell = ow_core::num::sin_f64(u * std::f64::consts::PI).clamp(0.0, 1.0);
        (0.8 * bell) as f32
    } else {
        0.0
    };
    Some(PhaselockHandFxState {
        action,
        elapsed_sec: elapsed,
        duration_sec: duration,
        blend_weight,
        hand_fx_triggered,
        cast_peak_snap,
        tattoo_glow,
    })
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
    tree_action_elapsed: f64,
    tree_action_duration: f64,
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
    /// Optional cooked unarmed opening wake-up / hand-reach clip (e.g. `Glacial_Dynamic.upk`'s
    /// `Anim_Glacial.Anim_UnarmedHands.ClaptrapIntro`, **UNVERIFIED** host mapping).
    unarmed_intro: Option<BoundClip>,
    /// Ensures the one-shot unarmed wake-up intro plays automatically only on initial unarmed entry.
    unarmed_intro_played: bool,
    /// Full cooked `SkeletalMeshSocket` `"Weapon"` transform (bone name, relative translation, relative rotation, and
    /// relative scale; `Char_Siren.Hands_Siren.SkeletalMeshSocket_0` on `R_Weapon_Bone`, **UNVERIFIED**).
    weapon_socket: Option<WeaponSocketTransform>,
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
            tree_action_elapsed: 0.0,
            tree_action_duration: 0.0,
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
            unarmed_intro: None,
            unarmed_intro_played: false,
            weapon_socket: None,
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
            tree_action_elapsed: 0.0,
            tree_action_duration: 0.0,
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
            unarmed_intro: None,
            unarmed_intro_played: false,
            weapon_socket: None,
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
            tree_action_elapsed: 0.0,
            tree_action_duration: 0.0,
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
            unarmed_intro: None,
            unarmed_intro_played: false,
            weapon_socket: None,
        };
        arms.advance(0.0)?;
        Ok(arms)
    }

    /// Sets the full cooked `SkeletalMeshSocket` `"Weapon"` transform (bone name, relative translation, relative
    /// rotation, and relative scale; **UNVERIFIED**). Invalid `Some(...)` transforms (empty bone name, non-finite
    /// coordinates, or zero/non-finite scale) are ignored safely; `None` clears the explicit socket.
    pub fn set_weapon_socket(&mut self, socket: Option<WeaponSocketTransform>) {
        match socket {
            None => self.weapon_socket = None,
            Some(s) => {
                if let Some(valid) = WeaponSocketTransform::new(
                    s.bone_name,
                    s.relative_location,
                    s.relative_rotation,
                    s.relative_scale,
                ) {
                    self.weapon_socket = Some(valid);
                }
            }
        }
    }

    /// Full cooked `"Weapon"` socket transform when configured.
    pub fn weapon_socket(&self) -> Option<&WeaponSocketTransform> {
        self.weapon_socket.as_ref()
    }

    /// Sets the cooked `SkeletalMeshSocket` `"Weapon"` relative translation `[x, y, z]` uu on `R_Weapon_Bone`
    /// (preserving any configured socket bone/rotation/scale; non-finite inputs are ignored safely; **UNVERIFIED**).
    pub fn set_weapon_socket_offset(&mut self, offset: [f32; 3]) {
        if !offset.iter().all(|c| c.is_finite()) {
            return;
        }
        if let Some(sock) = self.weapon_socket.as_mut() {
            sock.relative_location = offset;
        } else {
            let rot = if self.has_native_clips() {
                Rotator::new(0, 16384, 0)
            } else {
                Rotator::default()
            };
            self.weapon_socket = WeaponSocketTransform::new(WEAPON_ATTACH_BONES[0], offset, rot, [1.0; 3]);
        }
    }

    /// Cooked `Weapon` socket relative translation `[x, y, z]` uu on `R_Weapon_Bone`.
    pub fn weapon_socket_offset(&self) -> [f32; 3] {
        self.weapon_socket
            .as_ref()
            .map_or([0.0; 3], |s| s.relative_location)
    }

    /// Sets an optional cooked one-shot unarmed wake-up / hand-reach clip (e.g. `Glacial_Dynamic.upk`'s
    /// `Anim_Glacial.Anim_UnarmedHands.ClaptrapIntro`, **UNVERIFIED**).
    pub fn set_unarmed_intro_clip(&mut self, clip: Option<BoundClip>) {
        self.unarmed_intro = clip;
        self.unarmed_intro_played = false;
    }

    /// Whether a cooked unarmed wake-up / hand-reach intro clip is bound.
    pub fn has_unarmed_intro_clip(&self) -> bool {
        self.unarmed_intro.is_some()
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
    ///
    /// On the first transition into `unarmed = true`, if a cooked unarmed wake-up intro clip is bound (such as
    /// `Glacial_Dynamic.upk`'s `Anim_Glacial.Anim_UnarmedHands.ClaptrapIntro`), it automatically begins playing once
    /// as [`ArmsAction::Equip`] and settles cleanly into `1st_Person_Unarmed.Idle` when complete.
    pub fn set_unarmed(&mut self, unarmed: bool) {
        if self.unarmed != unarmed {
            if unarmed
                && !self.unarmed_intro_played
                && let Some(intro) = self.unarmed_intro.as_ref()
            {
                let duration = clip_duration_secs(intro);
                if duration.is_finite() && duration > 0.0 {
                    self.unarmed = true;
                    self.unarmed_intro_played = true;
                    self.native_idle_time = 0.0;
                    self.native_transition_from = None;
                    self.native_transition_elapsed = 0.0;
                    self.native_transition_duration = 0.0;
                    self.active_action = ArmsAction::Equip;
                    self.active_slot = Some("native_unarmed_intro".to_string());
                    self.active_clip = Some(intro.name.clone());
                    self.native_action_elapsed = 0.0;
                    self.native_action_duration = duration;
                    self.native_blend_in = 0.0;
                    self.native_blend_out = UNARMED_INTRO_BLEND_OUT_SECS;
                    self.proc_action_elapsed = 0.0;
                    self.proc_action_duration = 0.0;
                    return;
                }
            }
            if self.native_clips.is_some() {
                if let Some(prev) = self.native_last_locals.clone() {
                    self.native_transition_from = Some(prev);
                    self.native_transition_elapsed = 0.0;
                    self.native_transition_duration = 0.14;
                }
                self.native_idle_time = 0.0;
            }
            if (unarmed
                && matches!(
                    self.active_action,
                    ArmsAction::Fire | ArmsAction::Reload | ArmsAction::Equip
                ))
                || (!unarmed && self.active_slot.as_deref() == Some("native_unarmed_intro"))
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

    /// Currently active weapon family for native clips and viewmodel stance offsets.
    pub fn weapon_family(&self) -> WeaponFamily {
        self.weapon_family
    }

    /// Updates whether the player is actively sprinting so unarmed hands smoothly cross-fade into
    /// `1st_Person_Unarmed`'s `Sprint` / `Run_F` locomotion clip (**UNVERIFIED** host mapping).
    pub fn set_sprinting(&mut self, sprinting: bool) {
        if self.sprinting != sprinting {
            if sprinting
                && self.unarmed
                && self.active_slot.as_deref() == Some("native_unarmed_intro")
            {
                if let Some(prev) = self.native_last_locals.clone() {
                    self.native_transition_from = Some(prev);
                    self.native_transition_elapsed = 0.0;
                    self.native_transition_duration = 0.15;
                }
                self.active_action = ArmsAction::Idle;
                self.active_slot = None;
                self.active_clip = None;
                self.native_action_elapsed = 0.0;
                self.native_action_duration = 0.0;
                self.native_idle_time = 0.0;
            } else if self.unarmed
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

    /// Returns Maya's active first-person Phaselock hand-FX & tattoo-glow presentation state while
    /// [`ArmsAction::PhaselockCast`] or [`ArmsAction::PhaselockMiss`] is playing, or `None` otherwise
    /// (`docs/verification/NATIVE_PHASELOCK_PRESENTATION.md` section 3, **UNVERIFIED** live).
    pub fn phaselock_hand_fx_state(&self) -> Option<PhaselockHandFxState> {
        if !matches!(self.active_action, ArmsAction::PhaselockCast | ArmsAction::PhaselockMiss) {
            return None;
        }
        if self.native_clips.is_some() {
            evaluate_phaselock_hand_fx_state(
                self.active_action,
                self.native_action_elapsed,
                self.native_action_duration,
                self.native_blend_in,
                self.native_blend_out,
            )
        } else if self.procedural {
            evaluate_phaselock_hand_fx_state(
                self.active_action,
                self.proc_action_elapsed,
                self.proc_action_duration,
                PHASELOCK_BLEND_IN_SECS,
                PHASELOCK_BLEND_OUT_SECS,
            )
        } else {
            let binding = self.actions.binding(self.active_action)?;
            evaluate_phaselock_hand_fx_state(
                self.active_action,
                self.tree_action_elapsed,
                self.tree_action_duration,
                f64::from(binding.blend_in),
                f64::from(binding.blend_out),
            )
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
                ArmsAction::Equip if self.unarmed => match self.unarmed_intro.as_ref() {
                    Some(c) => (
                        c.name.clone(),
                        clip_duration_secs(c),
                        0.0,
                        UNARMED_INTRO_BLEND_OUT_SECS,
                        "native_unarmed_intro",
                    ),
                    None => {
                        return Err(ArmsActionError::MissingClip {
                            action,
                            candidates: vec!["ClaptrapIntro".into()],
                            not_yet: NotYet::not_read(
                                "UNVERIFIED native unarmed intro clip absent",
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
                        PHASELOCK_BLEND_IN_SECS,
                        PHASELOCK_BLEND_OUT_SECS,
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
                        PHASELOCK_BLEND_IN_SECS,
                        PHASELOCK_BLEND_OUT_SECS,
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
            } else if matches!(action, ArmsAction::PhaselockCast | ArmsAction::PhaselockMiss)
                && self.active_action != ArmsAction::Idle
                && let Some(prev) = self.native_last_locals.clone()
            {
                // Smoothly cross-fade out of an interrupted reload/fire/equip/melee pose into the
                // Siren cast so Maya's arms never snap through Idle on frame 0 (UNVERIFIED).
                self.native_transition_from = Some(prev);
                self.native_transition_elapsed = 0.0;
                self.native_transition_duration = PHASELOCK_INTERRUPT_CROSSFADE_SECS;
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
                ArmsAction::PhaselockCast => PHASELOCK_CAST_CLIP_DURATION_SECS,
                ArmsAction::PhaselockMiss => PHASELOCK_MISS_CLIP_DURATION_SECS,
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
            self.tree_action_elapsed = 0.0;
            self.tree_action_duration = 0.0;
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

        let tree_duration = clip_duration_secs(&info.clip) / speed;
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
        self.tree_action_elapsed = 0.0;
        self.tree_action_duration = if tree_duration.is_finite() && tree_duration > 0.0 {
            tree_duration
        } else {
            0.0
        };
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
                    let equip_clip = if self.unarmed
                        && self.active_slot.as_deref() == Some("native_unarmed_intro")
                    {
                        self.unarmed_intro.as_ref()
                    } else {
                        native.equip_for(self.weapon_family)
                    };
                    match equip_clip {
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
                    let w = phaselock_cast_envelope(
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
                    let w = phaselock_cast_envelope(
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
            return evaluate_procedural_arms_pose_for_stance(
                &self.skeleton,
                self.camera_bone,
                self.proc_time,
                self.active_action,
                progress,
                self.weapon_family,
                self.unarmed,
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
            self.tree_action_elapsed += f64::from(steps) * step;
            let still_playing = self
                .active_slot
                .as_deref()
                .is_some_and(|slot| d.is_playing(slot));
            if !still_playing {
                self.active_action = ArmsAction::Idle;
                self.active_slot = None;
                self.active_clip = None;
                self.tree_action_elapsed = 0.0;
                self.tree_action_duration = 0.0;
            }
        }
        // Notifies are reported, not applied (H7); a long session must not keep them.
        d.log.notifies.clear();
        self.state = Some(d.into_state());
        self.skeleton
            .pose_from_locals(locals)
            .map_err(|e| e.to_string())
    }

    /// Computes the posed `Camera` bone's displacement `(pos - rest_pos, relative_rotator)` relative to its
    /// standing-idle / bind rest pose while the cooked unarmed opening intro clip (`ClaptrapIntro`) is actively
    /// playing (`None` once finished or cancelled, strictly finite-guarded; **UNVERIFIED** sign/scale until
    /// live verified in `Borderlands2.exe`).
    pub fn active_intro_camera_delta(&self) -> Option<([f32; 3], Rotator)> {
        if !(self.unarmed
            && self.active_action == ArmsAction::Equip
            && self.active_slot.as_deref() == Some("native_unarmed_intro")
            && self.native_action_duration.is_finite()
            && self.native_action_duration > 0.0
            && self.native_action_elapsed.is_finite()
            && self.native_action_elapsed >= 0.0
            && self.native_action_elapsed < self.native_action_duration)
        {
            return None;
        }
        let intro = self.unarmed_intro.as_ref()?;
        let w = oneshot_envelope(
            self.native_action_elapsed,
            self.native_action_duration,
            self.native_blend_in,
            self.native_blend_out,
        );
        if !(w.is_finite() && w > 0.0) {
            return None;
        }
        let rest_locals = self
            .native_clips
            .as_ref()
            .and_then(|n| n.unarmed_idle.as_ref())
            .and_then(|idle| self.skeleton.sample(idle, 0.0, Wrap::Clamp).ok())
            .map(|p| p.locals)
            .unwrap_or_else(|| self.skeleton.bind.clone());
        let intro_locals = self
            .skeleton
            .sample(intro, self.native_action_elapsed, Wrap::Clamp)
            .ok()?
            .locals;
        let blended_locals: Vec<Local> = rest_locals
            .iter()
            .zip(intro_locals)
            .map(|(&rest, act)| blend_local(rest, act, w))
            .collect();
        let rest_pose = self.skeleton.pose_from_locals(rest_locals).ok()?;
        let cur_pose = self.skeleton.pose_from_locals(blended_locals).ok()?;
        let rest_cam = rest_pose.model.get(self.camera_bone)?;
        let cur_cam = cur_pose.model.get(self.camera_bone)?;
        if !(rest_cam.is_finite() && cur_cam.is_finite()) {
            return None;
        }
        let delta = cur_cam.then(&rigid_inverse(rest_cam));
        if !delta.is_finite() {
            return None;
        }
        let delta_pos = [
            crate::frame::to_f32(delta.translation[0]),
            crate::frame::to_f32(delta.translation[1]),
            crate::frame::to_f32(delta.translation[2]),
        ];
        if !delta_pos.iter().all(|c| c.is_finite()) {
            return None;
        }
        let delta_rot = crate::frame::rotator_from_engine(&delta.to_engine())?;
        Some((delta_pos, delta_rot))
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
    /// Optional per-section GPU-ready [`SkinnedMaterialSpec`]s (takes precedence over `materials` when non-empty).
    material_specs: Vec<SkinnedMaterialSpec>,
    /// Optional preferred colour attachment format (e.g. `wgpu::TextureFormat::Rgba16Float` for HDR scene passes).
    preferred_target_format: Option<wgpu::TextureFormat>,
    /// Optional explicit horizontal first-person `ForegroundFOV` override in degrees (`10.0..=120.0`).
    viewmodel_fov_override_deg: Option<f32>,
    /// Optional explicit `PlayerViewOffset` `[forward, right, up]` override in uu.
    player_view_offset_override: Option<[f32; 3]>,
    /// Camera-space weapon/arms feel offset `(pos_uu, [pitch, yaw, roll]_rad)` from `WeaponFeel::local_offset()`.
    feel_offset: ([f32; 3], [f32; 3]),
    /// Native viewmodel look-lead sway (`ViewModelRotationOriginOffset`, `LeadingSpeed = 6.0`; **UNVERIFIED**).
    viewmodel_sway: ViewModelSway,
    /// Previous frame view rotation for computing frame-to-frame camera look deltas for viewmodel sway.
    prev_view_rotation: Option<Rotator>,
    /// Last evaluated pose and world placement, retained for rigid bone attachment (`weapon_attachment`).
    last_pose: Option<Pose>,
    last_placement: Option<Affine>,
    /// Last view-projection matrix used to draw the arms (`ForegroundFOV` + `ARMS_NEAR`).
    last_view_proj: Option<Mat4>,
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
            material_specs: Vec::new(),
            preferred_target_format: None,
            viewmodel_fov_override_deg: None,
            player_view_offset_override: None,
            feel_offset: ([0.0; 3], [0.0; 3]),
            viewmodel_sway: ViewModelSway::new(),
            prev_view_rotation: None,
            last_pose: None,
            last_placement: None,
            last_view_proj: None,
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

    /// Attaches GPU-ready [`SkinnedMaterialSpec`]s (preserving native BC1/BC3 textures + normal/emissive maps)
    /// for `attach_with_queue` (**UNVERIFIED** host path).
    pub fn with_material_specs(mut self, specs: Vec<SkinnedMaterialSpec>) -> Self {
        self.material_specs = specs;
        self
    }

    /// Sets a preferred render target format (e.g. `wgpu::TextureFormat::Rgba16Float` for the HDR scene buffer
    /// before tonemapping and comic-ink outlining) honored by [`ArmsLayer::attach`] and
    /// [`ArmsLayer::attach_with_queue`].
    pub fn with_target_format(mut self, format: wgpu::TextureFormat) -> Self {
        self.preferred_target_format = Some(format);
        self
    }

    /// Updates or clears the preferred render target format before GPU attachment.
    pub fn set_target_format(&mut self, format: Option<wgpu::TextureFormat>) {
        self.preferred_target_format = format;
    }

    /// Returns the attached GPU pipeline's target format, or the configured preferred target format if not yet attached.
    pub fn target_format(&self) -> Option<wgpu::TextureFormat> {
        self.gpu
            .as_ref()
            .map(|g| g.shared_pipelines().target_format())
            .or(self.preferred_target_format)
    }

    /// Overrides the horizontal first-person `ForegroundFOV` in degrees (`10.0..=120.0`), or pass `None` to restore
    /// Borderlands 2's automatic per-stance FOV (`45°` Pistol/Shotgun/AR, `50°` SMG, `60°` Unarmed).
    pub fn set_viewmodel_fov_deg(&mut self, fov_deg: Option<f32>) {
        self.viewmodel_fov_override_deg = fov_deg
            .filter(|f| f.is_finite() && *f >= 10.0 && *f <= 120.0);
    }

    /// Active horizontal first-person `ForegroundFOV` in degrees used by [`ArmsLayer::encode`].
    pub fn effective_viewmodel_fov_deg(&self) -> f32 {
        self.viewmodel_fov_override_deg.unwrap_or_else(|| {
            foreground_fov_for_stance(self.arms.weapon_family(), self.arms.is_unarmed())
        })
    }

    /// Overrides the per-weapon `PlayerViewOffset` `[forward, right, up]` in uu (e.g. `[20.0, 4.0, 2.0]` for Dahl /
    /// Infinity pistols), or pass `None` to restore the default per-family offset.
    pub fn set_player_view_offset(&mut self, offset: Option<[f32; 3]>) {
        self.player_view_offset_override =
            offset.filter(|off| off.iter().all(|c| c.is_finite()));
    }

    /// Active `PlayerViewOffset` `[forward, right, up]` in uu before adding [`CAMERA_BONE_OFFSET_UU`].
    pub fn effective_player_view_offset(&self) -> [f32; 3] {
        match self.player_view_offset_override {
            Some(off) => off,
            None if self.arms.is_unarmed() => UNARMED_PLAYER_VIEW_OFFSET_UU,
            None => player_view_offset_for_family(self.arms.weapon_family()),
        }
    }

    /// Combined camera-space arms origin offset (`PlayerViewOffset + CAMERA_BONE_OFFSET_UU`) applied to native clips.
    pub fn effective_arms_origin_offset(&self) -> [f32; 3] {
        arms_origin_offset(
            self.arms.weapon_family(),
            self.arms.is_unarmed(),
            self.player_view_offset_override,
        )
    }

    /// Current native viewmodel look-lead sway state (`ViewModelRotationOriginOffset`, `LeadingSpeed = 6.0`).
    pub fn viewmodel_sway(&self) -> &ViewModelSway {
        &self.viewmodel_sway
    }

    /// Mutable access to the native viewmodel look-lead sway state.
    pub fn viewmodel_sway_mut(&mut self) -> &mut ViewModelSway {
        &mut self.viewmodel_sway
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
    /// attached 3D weapon via [`SkinnedMesh::draw_into_depth`] or running the standalone viewmodel comic-ink pass.
    pub fn depth_texture_view(&self) -> Option<&wgpu::TextureView> {
        self.gpu.as_ref().and_then(SkinnedMesh::depth_texture_view)
    }

    /// Alias for [`ArmsLayer::depth_texture_view`] so post-process / comic-ink passes can sample `arms_depth` directly.
    pub fn depth_view(&self) -> Option<&wgpu::TextureView> {
        self.depth_texture_view()
    }

    /// Most recent view-projection matrix computed during [`ArmsLayer::encode`].
    pub fn last_view_projection(&self) -> Option<Mat4> {
        self.last_view_proj
    }

    /// Attaches the full cooked `SkeletalMeshSocket` `"Weapon"` transform (bone name, relative translation, relative
    /// rotation, and relative scale; `Char_Siren.Hands_Siren.SkeletalMeshSocket_0` on `R_Weapon_Bone`, **UNVERIFIED**).
    pub fn with_weapon_socket(mut self, socket: Option<WeaponSocketTransform>) -> Self {
        self.arms.set_weapon_socket(socket);
        self
    }

    /// Full cooked `"Weapon"` socket transform bound on these arms, if any.
    pub fn weapon_socket(&self) -> Option<&WeaponSocketTransform> {
        self.arms.weapon_socket()
    }

    /// Attaches the cooked `SkeletalMeshSocket` `"Weapon"` relative translation `[x, y, z]` uu on `R_Weapon_Bone`
    /// (`Char_Siren.Hands_Siren.SkeletalMeshSocket_0`; **UNVERIFIED**).
    pub fn with_weapon_socket_offset(mut self, offset: [f32; 3]) -> Self {
        self.arms.set_weapon_socket_offset(offset);
        self
    }

    /// Attaches an optional cooked one-shot unarmed wake-up / hand-reach clip (e.g. `Glacial_Dynamic.upk`'s
    /// `Anim_Glacial.Anim_UnarmedHands.ClaptrapIntro`, **UNVERIFIED**).
    pub fn with_unarmed_intro_clip(mut self, clip: Option<BoundClip>) -> Self {
        self.arms.set_unarmed_intro_clip(clip);
        self
    }

    /// Whether a cooked unarmed wake-up / hand-reach intro clip is bound.
    pub fn has_unarmed_intro_clip(&self) -> bool {
        self.arms.has_unarmed_intro_clip()
    }

    /// Posed `Camera` bone displacement `(pos - rest_pos, relative_rotator)` relative to its standing-idle / bind
    /// rest pose while the cooked unarmed opening intro clip (`ClaptrapIntro`) is actively playing (`None` once
    /// finished or cancelled, strictly finite-guarded; **UNVERIFIED** sign/scale until live verified).
    pub fn active_intro_camera_delta(&self) -> Option<([f32; 3], Rotator)> {
        self.arms.active_intro_camera_delta()
    }

    /// World-space [`Affine`] of Maya's weapon attachment socket from the most recent [`ArmsLayer::encode`] call,
    /// composing the full cooked `"Weapon"` socket transform (`bone_name`, `relative_location`, `relative_rotation`,
    /// `relative_scale`) via [`socket_world_affine`].
    ///
    /// When no explicit cooked socket is bound:
    /// - Native-clip arms (`has_native_clips() == true`) fall back to BL2's standard `+90°` yaw weapon-socket
    ///   rotation (`Rotator(0, 16384, 0)`) on the first matching bone in [`WEAPON_ATTACH_BONES`].
    /// - Procedural IK / legacy PSA arms return the raw bone world transform (which `weapon_bone_local_alignment`
    ///   aligns).
    pub fn weapon_attachment(&self) -> Option<Affine> {
        let pose = self.last_pose.as_ref()?;
        let placement = self.last_placement.as_ref()?;
        if let Some(socket) = self.arms.weapon_socket() {
            let relative = socket.placement();
            if let Some(world) = socket_world_affine(
                &self.arms.skeleton,
                pose,
                placement,
                &socket.bone_name,
                &relative,
            ) {
                return Some(world);
            }
            for bone in WEAPON_ATTACH_BONES {
                if let Some(world) =
                    socket_world_affine(&self.arms.skeleton, pose, placement, bone, &relative)
                {
                    return Some(world);
                }
            }
            return None;
        }
        let fallback_local = if self.arms.has_native_clips() {
            Placement::new([0.0; 3], Rotator::new(0, 16384, 0), 1.0, [1.0; 3])
        } else {
            Placement::default()
        };
        for bone in WEAPON_ATTACH_BONES {
            if let Some(world) =
                socket_world_affine(&self.arms.skeleton, pose, placement, bone, &fallback_local)
            {
                return Some(world);
            }
        }
        None
    }

    /// Returns Maya's active first-person Phaselock hand-FX & tattoo-glow presentation state while
    /// [`ArmsAction::PhaselockCast`] or [`ArmsAction::PhaselockMiss`] is playing, or `None` otherwise.
    pub fn phaselock_hand_fx_state(&self) -> Option<PhaselockHandFxState> {
        self.arms.phaselock_hand_fx_state()
    }

    /// World-space [`Affine`] of Maya's first-person left-hand Phaselock FX socket (`LilithMeleeFX` on
    /// `L_Weapon_Bone`, fallback `L_Hand`) with stock `FirstPersonTranslation` `(3.5, -4.0, -0.5)` uu and
    /// `FirstPersonScale` `0.35` (`docs/verification/NATIVE_PHASELOCK_PRESENTATION.md` section 3, **UNVERIFIED**).
    pub fn phaselock_hand_socket_attachment(&self) -> Option<Affine> {
        let pose = self.last_pose.as_ref()?;
        let placement = self.last_placement.as_ref()?;
        let relative = Placement::new(
            PHASELOCK_HAND_FX_TRANSLATION_UU,
            Rotator::default(),
            PHASELOCK_HAND_FX_SCALE,
            [1.0; 3],
        );
        for bone in [PHASELOCK_HAND_FX_BONE, "L_Hand", "Bip01_L_Hand"] {
            if let Some(world) =
                socket_world_affine(&self.arms.skeleton, pose, placement, bone, &relative)
            {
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
        let effective_format = self.preferred_target_format.unwrap_or(format);
        self.gpu = Some(SkinnedMesh::new(
            device,
            effective_format,
            &self.arms.mesh,
            &self.arms.normals,
        )?);
        Ok(())
    }

    /// Uploads Maya's arms mesh using GPU-ready [`SkinnedMaterialSpec`]s when [`ArmsLayer::with_material_specs`] was
    /// supplied, else per-section [`SkinnedMaterialInput`]s from [`ArmsLayer::with_materials`], falling back to
    /// [`ArmsLayer::attach`] otherwise. Honors [`ArmsLayer::with_target_format`] (including HDR `Rgba16Float`).
    pub fn attach_with_queue(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        format: wgpu::TextureFormat,
    ) -> Result<(), String> {
        let effective_format = self.preferred_target_format.unwrap_or(format);
        if !self.material_specs.is_empty() {
            self.gpu = Some(SkinnedMesh::new_with_specs(
                device,
                queue,
                effective_format,
                &self.arms.mesh,
                Some(&self.arms.normals),
                &self.material_specs,
            )?);
            return Ok(());
        }
        if self.materials.is_empty() {
            return self.attach(device, effective_format);
        }
        self.gpu = Some(SkinnedMesh::new_textured(
            device,
            queue,
            effective_format,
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

    /// First-person arms view-projection for an explicit horizontal `ForegroundFOV` in degrees (`10.0..=120.0`)
    /// with the [`ARMS_NEAR`] near plane, through `crate::play::view_projection_fov_render`.
    pub fn view_projection_with_fov(
        view: &ViewPose,
        size: (u32, u32),
        horiz_fov_deg: f64,
    ) -> Option<Mat4> {
        crate::play::view_projection_fov_render(view, size.0, size.1, ARMS_NEAR, horiz_fov_deg)
    }

    /// The arms' default view-projection: Borderlands 2's cooked `45.0°` horizontal `ForegroundFOV`
    /// ([`DEFAULT_FOREGROUND_FOV_DEG`]) with the [`ARMS_NEAR`] plane. `None` for a zero size or an invalid view.
    pub fn view_projection(view: &ViewPose, size: (u32, u32)) -> Option<Mat4> {
        Self::view_projection_with_fov(view, size, f64::from(DEFAULT_FOREGROUND_FOV_DEG))
    }

    /// View-projection matrix for this [`ArmsLayer`]'s active stance (`45°` Pistol/Shotgun/AR, `50°` SMG, `60°`
    /// Unarmed, or explicit [`ArmsLayer::set_viewmodel_fov_deg`] override).
    pub fn active_view_projection(&self, view: &ViewPose, size: (u32, u32)) -> Option<Mat4> {
        Self::view_projection_with_fov(view, size, f64::from(self.effective_viewmodel_fov_deg()))
    }

    /// Advances the pose to the latest frame-time clock in step-sized chunks, skins, and draws over `target` with the
    /// arms' own `ForegroundFOV` projection (`45°`/`50°`/`60°`) and `PlayerViewOffset` + `Camera`-bone offset, lit by
    /// the scene's `lighting`.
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
        let step_s = crate::play::step_seconds();
        let dt_s = (f64::from(steps) * step_s) as f32;
        if let Some(prev_rot) = self.prev_view_rotation
            && dt_s > 0.0
        {
            let wrap_ru = |delta: i32| -> f32 {
                let d = delta.rem_euclid(65536);
                let signed = if d > 32768 { d - 65536 } else { d };
                (f64::from(signed) * (std::f64::consts::PI / 32768.0)) as f32
            };
            let dyaw = wrap_ru(view.rotation.yaw.wrapping_sub(prev_rot.yaw));
            let dpitch = wrap_ru(view.rotation.pitch.wrapping_sub(prev_rot.pitch));
            self.viewmodel_sway.step(dt_s, dyaw, dpitch, 0.0);
        }
        self.prev_view_rotation = Some(view.rotation);

        let pose = self.arms.advance_steps(steps, step_s)?;
        let base_placement = self
            .arms
            .placement(&pose, &view)
            .ok_or("the arms' placement is not finite")?;

        let origin_offset = if self.arms.has_native_clips() || self.player_view_offset_override.is_some()
        {
            self.effective_arms_origin_offset()
        } else {
            [0.0; 3]
        };
        let (sway_pos, sway_rot) = self.viewmodel_sway.local_offset();
        let combined_pos = [
            origin_offset[0] + self.feel_offset.0[0] + sway_pos[0],
            origin_offset[1] + self.feel_offset.0[1] + sway_pos[1],
            origin_offset[2] + self.feel_offset.0[2] + sway_pos[2],
        ];
        let combined_rot = [
            self.feel_offset.1[0] + sway_rot[0],
            self.feel_offset.1[1] + sway_rot[1],
            self.feel_offset.1[2] + sway_rot[2],
        ];

        let placement = if (combined_pos != [0.0; 3] || combined_rot != [0.0; 3])
            && let Some(cam) = pose.model.get(self.arms.camera_bone)
            && let Some(eye) = Placement::new(view.eye, view.rotation, 1.0, [1.0; 3]).affine()
        {
            let combined = feel_local_affine(combined_pos, combined_rot);
            let shifted = rigid_inverse(cam).then(&combined).then(&eye);
            if shifted.is_finite() { shifted } else { base_placement }
        } else {
            base_placement
        };
        let view_proj = self
            .active_view_projection(&view, size)
            .ok_or("the arms' view matrices are not finite")?;
        self.arms.palette_into(&pose, &mut self.palette);
        self.last_pose = Some(pose);
        self.last_placement = Some(placement);
        self.last_view_proj = Some(view_proj);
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

    #[test]
    fn p3_foreground_fov_player_view_offset_and_hdr_target_format() {
        assert_eq!(foreground_fov_for_stance(WeaponFamily::Pistol, false), 45.0);
        assert_eq!(foreground_fov_for_stance(WeaponFamily::Shotgun, false), 45.0);
        assert_eq!(foreground_fov_for_stance(WeaponFamily::AssaultRifle, false), 45.0);
        assert_eq!(foreground_fov_for_stance(WeaponFamily::Smg, false), 50.0);
        assert_eq!(foreground_fov_for_stance(WeaponFamily::Pistol, true), 60.0);
        assert_eq!(foreground_fov_for_stance(WeaponFamily::Smg, true), 60.0);

        assert_eq!(player_view_offset_for_family(WeaponFamily::Pistol), [20.0, 4.0, 2.0]);
        assert_eq!(player_view_offset_for_weapon(WeaponFamily::Pistol, Some("Dahl")), [20.0, 4.0, 2.0]);
        assert_eq!(player_view_offset_for_weapon(WeaponFamily::Pistol, Some("Jakobs")), [15.0, 4.0, 2.0]);
        assert_eq!(player_view_offset_for_weapon(WeaponFamily::Pistol, Some("Maliwan")), [15.0, 4.0, 2.0]);
        assert_eq!(player_view_offset_for_weapon(WeaponFamily::Pistol, Some("Bandit")), [20.0, 8.0, 2.0]);
        assert_eq!(player_view_offset_for_family(WeaponFamily::Shotgun), [12.5, 4.0, 2.0]);
        assert_eq!(player_view_offset_for_family(WeaponFamily::AssaultRifle), [12.0, 2.0, 2.0]);
        assert_eq!(player_view_offset_for_family(WeaponFamily::Smg), [10.0, 3.0, 0.0]);
        assert_eq!(CAMERA_BONE_OFFSET_UU, [9.42, -2.15, -0.36]);
        assert_eq!(UNARMED_PLAYER_VIEW_OFFSET_UU, [0.0, 0.0, 0.0]);

        let mut layer = synthetic_native_arms_with_unarmed_clip()
            .with_target_format(wgpu::TextureFormat::Rgba16Float);
        assert_eq!(layer.target_format(), Some(wgpu::TextureFormat::Rgba16Float));
        assert_eq!(layer.effective_viewmodel_fov_deg(), 45.0);
        let pistol_origin = layer.effective_arms_origin_offset();
        assert!((pistol_origin[0] - 29.42).abs() < 1e-4);
        assert!((pistol_origin[1] - 1.85).abs() < 1e-4);
        assert!((pistol_origin[2] - 1.64).abs() < 1e-4);

        // Switching to SMG -> 50 deg FOV and (10, 3, 0) + (9.42, -2.15, -0.36).
        layer.set_weapon_family(WeaponFamily::Smg);
        assert_eq!(layer.effective_viewmodel_fov_deg(), 50.0);
        let smg_origin = layer.effective_arms_origin_offset();
        assert!((smg_origin[0] - 19.42).abs() < 1e-4);
        assert!((smg_origin[1] - 0.85).abs() < 1e-4);
        assert!((smg_origin[2] - (-0.36)).abs() < 1e-4);

        // Switching to unarmed -> 60 deg UnarmedFirstPersonFOV.
        layer.set_unarmed(true);
        assert_eq!(layer.effective_viewmodel_fov_deg(), 60.0);

        // Explicit overrides take precedence and reject non-finite / out-of-range inputs.
        layer.set_viewmodel_fov_deg(Some(52.0));
        assert_eq!(layer.effective_viewmodel_fov_deg(), 52.0);
        layer.set_viewmodel_fov_deg(Some(f32::NAN));
        assert_eq!(layer.effective_viewmodel_fov_deg(), 60.0);
        layer.set_player_view_offset(Some([20.0, 4.0, 2.0]));
        assert_eq!(layer.effective_player_view_offset(), [20.0, 4.0, 2.0]);
        layer.set_player_view_offset(Some([f32::INFINITY, 0.0, 0.0]));
        assert_eq!(layer.effective_player_view_offset(), UNARMED_PLAYER_VIEW_OFFSET_UU);

        // Active projection differs cleanly between 45 deg (Pistol) and 60 deg (Unarmed).
        let view = ViewPose {
            eye: [0.0; 3],
            rotation: Rotator::default(),
            fly: false,
        };
        let vp_unarmed = layer.active_view_projection(&view, (1280, 720)).unwrap();
        layer.set_unarmed(false);
        layer.set_weapon_family(WeaponFamily::Pistol);
        let vp_pistol = layer.active_view_projection(&view, (1280, 720)).unwrap();
        assert!(
            vp_pistol.cols[1][0].abs() > vp_unarmed.cols[1][0].abs()
                || vp_pistol.cols[0][0].abs() != vp_unarmed.cols[0][0].abs(),
            "45 deg foreground projection must differ from 60 deg unarmed projection"
        );
        assert!(layer.depth_view().is_none(), "depth_view is None before GPU draw");
    }

    #[test]
    fn p3_arms_layer_supports_hdr_rgba16float_pipeline_and_exposes_depth_view() {
        use ow_assets::skeletal::{Influence, SkinSection, SkinVertex};

        let Some((device, queue, _errors)) = crate::anim::gpu::tests::headless() else {
            return;
        };
        let id = [0.0, 0.0, 0.0, 1.0];
        let mesh = SkeletalMesh::new(
            vec![
                Bone::new("Camera", None, BoneTransform::new(id, [0.0; 3])),
                Bone::new("R_Hand", Some(0), BoneTransform::new(id, [20.0, 4.0, -4.0])),
            ],
            vec![
                SkinVertex::new([18.0, 2.0, -4.0], [0.0, 0.0], 0, vec![Influence::new(1, 1.0)]),
                SkinVertex::new([22.0, 6.0, -4.0], [1.0, 0.0], 1, vec![Influence::new(1, 1.0)]),
                SkinVertex::new([20.0, 4.0, 0.0], [0.5, 1.0], 2, vec![Influence::new(1, 1.0)]),
            ],
            vec![0, 1, 2],
            vec![SkinSection::new(0, 0, 1)],
            vec!["None".to_string()],
        );
        let skeleton = Skeleton::new(&mesh).expect("skeleton");
        let normals = vec![[0.0, 0.0, 1.0]; 3];
        let arms = Arms::from_native_procedural(
            mesh,
            skeleton,
            TreeDef::empty("Syn.HdrArms"),
            ClipLibrary::new(),
            normals,
            0,
        )
        .expect("procedural arms");
        let mut layer = ArmsLayer::new(arms).with_target_format(wgpu::TextureFormat::Rgba16Float);
        // Caller passing SDR swapchain format still gets HDR Rgba16Float when with_target_format was set.
        layer
            .attach_with_queue(&device, &queue, wgpu::TextureFormat::Bgra8UnormSrgb)
            .expect("HDR Rgba16Float ArmsLayer pipeline");
        assert_eq!(layer.target_format(), Some(wgpu::TextureFormat::Rgba16Float));
        let hdr_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("p3_arms_hdr_target"),
            size: wgpu::Extent3d {
                width: 64,
                height: 64,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba16Float,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let hdr_view = hdr_tex.create_view(&Default::default());
        layer.snapshot(
            Some(ViewPose {
                eye: [0.0; 3],
                rotation: Rotator::default(),
                fly: false,
            }),
            Duration::from_millis(16),
        );
        let mut encoder = device.create_command_encoder(&Default::default());
        layer
            .encode(
                &device,
                &queue,
                &mut encoder,
                &hdr_view,
                (64, 64),
                &Lighting::viewer(),
            )
            .expect("encode HDR arms");
        queue.submit([encoder.finish()]);
        assert!(
            layer.depth_view().is_some(),
            "ArmsLayer::depth_view() must expose arms_depth after HDR draw"
        );
    }

    #[test]
    fn unarmed_intro_clip_plays_once_on_initial_unarmed_entry_and_cancels_on_sprint_or_equip() {
        assert!((UNARMED_INTRO_BLEND_OUT_SECS - 1.0).abs() < 1e-12);
        let id = [0.0, 0.0, 0.0, 1.0];
        let intro_frames = 25;
        let cam = vec![BoneTransform::new(id, [0.0; 3]); intro_frames];
        let hand = vec![BoneTransform::new(id, [77.0, 0.0, 0.0]); intro_frames];
        let intro_clip = BoundClip::new("ClaptrapIntro", 10.0, intro_frames, vec![Some(cam), Some(hand)]);

        let mut layer = synthetic_native_arms_with_unarmed_clip()
            .with_unarmed_intro_clip(Some(intro_clip.clone()))
            .with_weapon_socket_offset([-0.25, -0.30, -0.60]);
        assert!(layer.has_unarmed_intro_clip());
        assert_eq!(layer.arms().weapon_socket_offset(), [-0.25, -0.30, -0.60]);
        // Non-finite socket offsets are ignored safely.
        layer.arms_mut().set_weapon_socket_offset([f32::NAN, 0.0, 0.0]);
        assert_eq!(layer.arms().weapon_socket_offset(), [-0.25, -0.30, -0.60]);

        // Initial entry into unarmed starts the one-shot intro clip immediately (no pop on frame 0).
        layer.set_unarmed(true);
        let active = layer.active_action();
        assert_eq!(active.action, ArmsAction::Equip);
        assert_eq!(active.clip.as_deref(), Some("ClaptrapIntro"));
        let intro_pose = layer.arms_mut().advance_steps(2, 0.05).unwrap();
        assert!(
            (intro_pose.model[1].translation[0] - 77.0).abs() < 1e-3,
            "unarmed intro must sample ClaptrapIntro (77.0), got {}",
            intro_pose.model[1].translation[0]
        );

        // Advancing past the 2.5 s duration settles cleanly onto normal unarmed_idle (42.0).
        let after_intro = layer.arms_mut().advance_steps(55, 0.05).unwrap();
        assert_eq!(layer.action(), ArmsAction::Idle);
        assert!(
            (after_intro.model[1].translation[0] - 42.0).abs() < 1e-4,
            "post-intro must settle onto unarmed_idle (42.0), got {}",
            after_intro.model[1].translation[0]
        );

        // Re-entering unarmed later does NOT replay the one-shot opening wake-up clip.
        layer.set_unarmed(false);
        layer.set_unarmed(true);
        assert_eq!(layer.action(), ArmsAction::Idle);

        // Sprinting during an active unarmed intro cancels cleanly into unarmed_sprint (63.0).
        let mut layer2 = synthetic_native_arms_with_unarmed_clip()
            .with_unarmed_intro_clip(Some(intro_clip.clone()));
        layer2.set_unarmed(true);
        assert_eq!(layer2.action(), ArmsAction::Equip);
        layer2.set_sprinting(true);
        assert_eq!(layer2.action(), ArmsAction::Idle);
        let sprint_pose = layer2.arms_mut().advance_steps(10, 0.05).unwrap();
        assert!(
            (sprint_pose.model[1].translation[0] - 63.0).abs() < 1e-4,
            "sprinting must take over from intro onto unarmed_sprint (63.0), got {}",
            sprint_pose.model[1].translation[0]
        );

        // Switching to armed during an active unarmed intro cancels cleanly into weapon idle (12.0).
        let mut layer3 = synthetic_native_arms_with_unarmed_clip()
            .with_unarmed_intro_clip(Some(intro_clip));
        layer3.set_unarmed(true);
        assert_eq!(layer3.action(), ArmsAction::Equip);
        layer3.set_unarmed(false);
        assert_eq!(layer3.action(), ArmsAction::Idle);
        let armed_pose = layer3.arms_mut().advance_steps(10, 0.05).unwrap();
        assert!(
            (armed_pose.model[1].translation[0] - 12.0).abs() < 1e-4,
            "equipping weapon must cancel intro onto Pistol_Idle (12.0), got {}",
            armed_pose.model[1].translation[0]
        );
    }

    #[test]
    fn active_intro_camera_delta_tracks_camera_bone_and_clears_on_cancel_or_finish() {
        let id = [0.0f32, 0.0, 0.0, 1.0];
        let rest_pos = [9.0f32, -2.0, -0.5];
        let posed_pos = [12.5f32, 3.5, -24.5];
        // +90 deg yaw about +Z (Hamilton quat [0, 0, sin(pi/4), cos(pi/4)] -> Rotator(0, 16384, 0)).
        let yaw_90 = [0.0f32, 0.0, std::f32::consts::FRAC_1_SQRT_2, std::f32::consts::FRAC_1_SQRT_2];

        let mesh = SkeletalMesh::new(
            vec![
                Bone::new("Camera", None, BoneTransform::new(id, rest_pos)),
                Bone::new("R_Hand", Some(0), BoneTransform::new(id, [5.0, 0.0, 0.0])),
            ],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
        );
        let skeleton = Skeleton::new(&mesh).expect("skeleton");
        let make_clip = |name: &str, frames: usize, cam_rot: [f32; 4], cam_pos: [f32; 3]| -> BoundClip {
            let cam = vec![BoneTransform::new(cam_rot, cam_pos); frames];
            let hand = vec![BoneTransform::new(id, [15.0, 0.0, 0.0]); frames];
            BoundClip::new(name, 10.0, frames, vec![Some(cam), Some(hand)])
        };
        let mut by_family = DetMap::new();
        by_family.insert(
            WeaponFamily::Pistol,
            NativeWeaponClips {
                idle: Some(make_clip("Pistol_Idle", 4, id, rest_pos)),
                ..NativeWeaponClips::default()
            },
        );
        let native_clips = NativeHandsClips {
            by_family,
            unarmed_idle: Some(make_clip("1st_Person_Unarmed_Idle", 4, id, rest_pos)),
            unarmed_sprint: Some(make_clip("1st_Person_Unarmed_Sprint", 4, id, rest_pos)),
            ..NativeHandsClips::default()
        };
        // 30 frames at 10 fps = 3.0 s duration; final 1.0 s (t in 2.0..3.0) uses cooked BlendOutTime = 1.0 s.
        let intro_clip = make_clip("ClaptrapIntro", 30, yaw_90, posed_pos);
        let build_layer = |clip: BoundClip| -> ArmsLayer {
            let arms = Arms::from_native_clips(
                mesh.clone(),
                skeleton.clone(),
                TreeDef::empty("Syn.IntroCam"),
                ClipLibrary::new(),
                Vec::new(),
                0,
                native_clips.clone(),
            )
            .expect("native arms");
            ArmsLayer::new(arms).with_unarmed_intro_clip(Some(clip))
        };

        let mut layer = build_layer(intro_clip.clone());
        assert_eq!(layer.active_intro_camera_delta(), None, "armed idle must report no intro camera delta");
        assert_eq!(layer.arms().active_intro_camera_delta(), None);

        // Entering unarmed starts ClaptrapIntro with cooked 1.0 s BlendOutTime.
        layer.set_unarmed(true);
        assert!((layer.arms().native_blend_out - 1.0).abs() < 1e-12);
        let _ = layer.arms_mut().advance_steps(10, 0.05).unwrap(); // t = 0.5 s (full weight)
        let (dpos, drot) = layer
            .active_intro_camera_delta()
            .expect("intro camera delta during active playback");
        assert_eq!(layer.arms().active_intro_camera_delta(), Some((dpos, drot)));
        assert!((dpos[0] - (posed_pos[0] - rest_pos[0])).abs() < 1e-4, "dx={}", dpos[0]);
        assert!((dpos[1] - (posed_pos[1] - rest_pos[1])).abs() < 1e-4, "dy={}", dpos[1]);
        assert!((dpos[2] - (posed_pos[2] - rest_pos[2])).abs() < 1e-4, "dz={}", dpos[2]);
        assert_eq!(drot.pitch, 0, "pitch={}", drot.pitch);
        assert!((drot.yaw - 16384).abs() <= 1, "expected +90 deg yaw (16384), got {}", drot.yaw);
        assert_eq!(drot.roll, 0, "roll={}", drot.roll);

        // Halfway through the cooked 1.0 s blend-out (t = 2.5 s, rem = 0.5 s -> w = 0.5): half translation and +45 deg yaw.
        let _ = layer.arms_mut().advance_steps(40, 0.05).unwrap(); // t = 2.5 s
        let (bpos, brot) = layer
            .active_intro_camera_delta()
            .expect("intro camera delta during 1.0 s blend-out");
        assert!((bpos[0] - 0.5 * (posed_pos[0] - rest_pos[0])).abs() < 1e-3, "blend dx={}", bpos[0]);
        assert!((bpos[1] - 0.5 * (posed_pos[1] - rest_pos[1])).abs() < 1e-3, "blend dy={}", bpos[1]);
        assert!((bpos[2] - 0.5 * (posed_pos[2] - rest_pos[2])).abs() < 1e-3, "blend dz={}", bpos[2]);
        assert!((brot.yaw - 8192).abs() <= 2, "expected +45 deg yaw (8192) at mid-blend-out, got {}", brot.yaw);

        // Completing the clip clears the intro camera delta to None.
        let _ = layer.arms_mut().advance_steps(12, 0.05).unwrap(); // t = 3.1 s > 3.0 s
        assert_eq!(layer.action(), ArmsAction::Idle);
        assert_eq!(layer.active_intro_camera_delta(), None);

        // Cancelling via sprint clears the delta immediately.
        let mut sprint_cancel = build_layer(intro_clip.clone());
        sprint_cancel.set_unarmed(true);
        assert!(sprint_cancel.active_intro_camera_delta().is_some());
        sprint_cancel.set_sprinting(true);
        assert_eq!(sprint_cancel.active_intro_camera_delta(), None);

        // Cancelling via equipping a weapon clears the delta immediately.
        let mut equip_cancel = build_layer(intro_clip);
        equip_cancel.set_unarmed(true);
        assert!(equip_cancel.active_intro_camera_delta().is_some());
        equip_cancel.set_unarmed(false);
        assert_eq!(equip_cancel.active_intro_camera_delta(), None);

        // Non-finite Camera bone tracks are strictly guarded and return None.
        let nan_clip = make_clip("BadIntro", 30, id, [f32::NAN, 0.0, 0.0]);
        let mut nan_layer = build_layer(nan_clip);
        nan_layer.set_unarmed(true);
        assert_eq!(nan_layer.active_intro_camera_delta(), None);
    }

    #[test]
    fn weapon_socket_transform_validates_and_composes_translation_rotation_and_scale() {
        use ow_assets::skeletal::{Bone, BoneTransform, Influence, SkeletalMesh, SkinSection, SkinVertex};
        use ow_assets::skeletal_lods::SkeletalSocket;

        // Validation rejects empty bone name, non-finite translation, and zero/non-finite scale.
        assert!(WeaponSocketTransform::new("", [0.0; 3], Rotator::default(), [1.0; 3]).is_none());
        assert!(WeaponSocketTransform::new("R_Weapon_Bone", [f32::NAN, 0.0, 0.0], Rotator::default(), [1.0; 3]).is_none());
        assert!(WeaponSocketTransform::new("R_Weapon_Bone", [0.0; 3], Rotator::default(), [1.0, 0.0, 1.0]).is_none());
        assert!(WeaponSocketTransform::new("R_Weapon_Bone", [0.0; 3], Rotator::default(), [f32::INFINITY, 1.0, 1.0]).is_none());

        let raw = SkeletalSocket::new(
            "Weapon",
            "CustomWeaponBone",
            [1.25, -2.5, 0.75],
            Rotator::new(4096, 16384, -2048),
            [0.9, 1.1, 1.05],
        );
        let socket = WeaponSocketTransform::from_skeletal_socket(&raw).expect("valid synthetic socket");
        assert_eq!(socket.bone_name, "CustomWeaponBone");
        assert_eq!(socket.relative_location, [1.25, -2.5, 0.75]);
        assert_eq!(socket.relative_rotation, Rotator::new(4096, 16384, -2048));
        assert_eq!(socket.relative_scale, [0.9, 1.1, 1.05]);

        // Synthetic 3-bone skeleton with Camera, R_Weapon_Bone, and CustomWeaponBone.
        let id = [0.0, 0.0, 0.0, 1.0];
        let mesh = SkeletalMesh::new(
            vec![
                Bone::new("Camera", None, BoneTransform::new(id, [0.0; 3])),
                Bone::new("R_Weapon_Bone", Some(0), BoneTransform::new(id, [30.0, 8.0, -6.0])),
                Bone::new("CustomWeaponBone", Some(1), BoneTransform::new(id, [5.0, -2.0, 3.0])),
            ],
            vec![
                SkinVertex::new([0.0, 0.0, 0.0], [0.0, 0.0], 0, vec![Influence::new(0, 1.0)]),
                SkinVertex::new([1.0, 0.0, 0.0], [1.0, 0.0], 1, vec![Influence::new(0, 1.0)]),
                SkinVertex::new([0.0, 1.0, 0.0], [0.0, 1.0], 2, vec![Influence::new(0, 1.0)]),
            ],
            vec![0, 1, 2],
            vec![SkinSection::new(0, 0, 1)],
            vec!["Mat0".to_string()],
        );
        let skeleton = Skeleton::new(&mesh).expect("skeleton");
        let normals = vec![[0.0, 0.0, 1.0]; 3];
        let idle_tracks = vec![
            Some(vec![BoneTransform::new(id, [0.0; 3]); 2]),
            Some(vec![BoneTransform::new(id, [30.0, 8.0, -6.0]); 2]),
            Some(vec![BoneTransform::new(id, [5.0, -2.0, 3.0]); 2]),
        ];
        let mut by_family = DetMap::new();
        by_family.insert(
            WeaponFamily::Pistol,
            NativeWeaponClips {
                idle: Some(BoundClip::new("Idle", 30.0, 2, idle_tracks)),
                ..NativeWeaponClips::default()
            },
        );
        let native_clips = NativeHandsClips {
            by_family,
            anim_set_count: 1,
            sequence_count: 1,
            ..NativeHandsClips::default()
        };
        let arms = Arms::from_native_clips(
            mesh.clone(),
            skeleton.clone(),
            TreeDef::empty("Syn.FullSocket"),
            ClipLibrary::new(),
            normals.clone(),
            0,
            native_clips,
        )
        .expect("native arms");
        let placement = Placement::new([100.0, -50.0, 25.0], Rotator::new(0, 8192, 0), 1.0, [1.0; 3])
            .affine()
            .expect("placement");
        let mut layer = ArmsLayer::new(arms).with_weapon_socket(Some(socket.clone()));
        let pose = layer.arms_mut().advance(0.0).expect("pose");
        layer.last_pose = Some(pose.clone());
        layer.last_placement = Some(placement);

        let attached = layer.weapon_attachment().expect("attached full socket");
        let expected = socket_world_affine(
            &layer.arms().skeleton,
            &pose,
            &placement,
            "CustomWeaponBone",
            &socket.placement(),
        )
        .expect("expected socket_world_affine");
        assert!(
            crate::anim::math::max_difference(&attached, &expected) < 1e-6,
            "weapon_attachment must compose full translation + rotation + scale onto named bone: got {attached:?}, expected {expected:?}"
        );
        // Non-uniform scale must affect basis row lengths (0.9, 1.1, 1.05).
        let row_len = |r: [f64; 3]| ow_core::num::sqrt_f64(r[0] * r[0] + r[1] * r[1] + r[2] * r[2]);
        assert!((row_len(attached.rows[0]) - 0.9).abs() < 1e-5);
        assert!((row_len(attached.rows[1]) - 1.1).abs() < 1e-5);
        assert!((row_len(attached.rows[2]) - 1.05).abs() < 1e-5);

        // Clearing explicit socket on native-clip arms falls back to R_Weapon_Bone with +90 deg yaw (-Y -> +X).
        layer.arms_mut().set_weapon_socket(None);
        layer.last_placement = Some(Affine::IDENTITY);
        let fallback_native = layer.weapon_attachment().expect("native fallback");
        let barrel_dir = fallback_native.direction([0.0, -1.0, 0.0]);
        assert!(
            (barrel_dir[0] - 1.0).abs() < 1e-6 && barrel_dir[1].abs() < 1e-6 && barrel_dir[2].abs() < 1e-6,
            "native socketless fallback must map weapon -Y onto bone +X, got {barrel_dir:?}"
        );

        // Procedural arms without an explicit socket keep identity rotation on R_Weapon_Bone.
        let proc_arms = Arms::from_native_procedural(
            mesh,
            skeleton,
            TreeDef::empty("Syn.ProcSocket"),
            ClipLibrary::new(),
            normals,
            0,
        )
        .expect("procedural arms");
        let mut proc_layer = ArmsLayer::new(proc_arms);
        proc_layer.last_pose = Some(pose);
        proc_layer.last_placement = Some(Affine::IDENTITY);
        let proc_attached = proc_layer.weapon_attachment().expect("proc attachment");
        // Procedural fallback without socket retains raw bone orientation.
        assert!(
            (proc_attached.rows[0][0] - 1.0).abs() < 1e-6
                && (proc_attached.rows[1][1] - 1.0).abs() < 1e-6
                && (proc_attached.rows[2][2] - 1.0).abs() < 1e-6,
            "procedural fallback without socket must retain raw bone orientation, got {:?}",
            proc_attached.rows
        );
    }
}

#[cfg(test)]
mod phaselock_arms_tests {
    use super::*;
    use ow_assets::skeletal::{Bone, BoneTransform};

    fn synthetic_siren_native_arms() -> ArmsLayer {
        let id = [0.0f32, 0.0, 0.0, 1.0];
        let mesh = SkeletalMesh::new(
            vec![
                Bone::new("Camera", None, BoneTransform::new(id, [0.0; 3])),
                Bone::new("R_Hand", Some(0), BoneTransform::new(id, [18.0, 6.0, -6.0])),
                Bone::new("L_Weapon_Bone", Some(0), BoneTransform::new(id, [16.0, -8.0, -8.0])),
            ],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
        );
        let skeleton = Skeleton::new(&mesh).expect("skeleton");
        let make_clip = |name: &str, fps: f32, frames: usize, rh_x: f32, lh_z: f32| -> BoundClip {
            let cam = vec![BoneTransform::new(id, [0.0; 3]); frames];
            let rh = vec![BoneTransform::new(id, [rh_x, 6.0, -6.0]); frames];
            let lh = vec![BoneTransform::new(id, [16.0, -8.0, lh_z]); frames];
            BoundClip::new(name, fps, frames, vec![Some(cam), Some(rh), Some(lh)])
        };
        let mut by_family = DetMap::new();
        by_family.insert(
            WeaponFamily::Pistol,
            NativeWeaponClips {
                idle: Some(make_clip("Pistol_Idle", 30.0, 6, 18.0, -8.0)),
                reload: Some(make_clip("Pistol_Reload", 30.0, 30, 44.0, 6.0)),
                ..NativeWeaponClips::default()
            },
        );
        let native_clips = NativeHandsClips {
            by_family,
            unarmed_idle: Some(make_clip("1st_Person_Unarmed_Idle", 30.0, 6, 10.0, -18.0)),
            phaselock_cast: Some(make_clip("Phase_Lock_Lift", 30.0, 26, 14.0, 24.0)),
            phaselock_miss: Some(make_clip("Phase_Lock_Fail", 30.0, 16, 15.0, 14.0)),
            anim_set_count: 2,
            sequence_count: 5,
            ..NativeHandsClips::default()
        };
        let arms = Arms::from_native_clips(
            mesh,
            skeleton,
            TreeDef::empty("Syn.SirenPhaselock"),
            ClipLibrary::new(),
            Vec::new(),
            0,
            native_clips,
        )
        .expect("native Siren arms");
        ArmsLayer::new(arms)
    }

    #[test]
    fn phaselock_action_map_uses_stock_on_blend_out_and_envelope_is_smooth_and_guarded() {
        let map = ArmsActionMap::default();
        assert_eq!(map.phaselock_cast.ending, Ending::OnBlendOut);
        assert_eq!(map.phaselock_miss.ending, Ending::OnBlendOut);
        assert!((map.phaselock_cast.blend_in - 0.1).abs() < 1e-6);
        assert!((map.phaselock_cast.blend_out - 0.1).abs() < 1e-6);
        assert!((map.phaselock_miss.blend_in - 0.1).abs() < 1e-6);
        assert!((map.phaselock_miss.blend_out - 0.1).abs() < 1e-6);

        // Smooth C1 Hermite envelope over Phase_Lock_Lift (0.867 s, 0.1 / 0.1 s blends).
        let dur = PHASELOCK_CAST_CLIP_DURATION_SECS;
        assert_eq!(phaselock_cast_envelope(0.0, dur, 0.1, 0.1), 0.0);
        assert!((phaselock_cast_envelope(0.05, dur, 0.1, 0.1) - 0.5).abs() < 1e-12);
        assert!((phaselock_cast_envelope(0.25, dur, 0.1, 0.1) - 1.0).abs() < 1e-12);
        assert!((phaselock_cast_envelope(dur - 0.05, dur, 0.1, 0.1) - 0.5).abs() < 1e-12);
        assert_eq!(phaselock_cast_envelope(dur, dur, 0.1, 0.1), 0.0);

        // Stock short-clip rule (NATIVE_PHASELOCK_PRESENTATION.md section 2.3): duration < bi + bo drops blends.
        assert!((phaselock_cast_envelope(0.02, 0.15, 0.1, 0.1) - 1.0).abs() < 1e-12);

        // Non-finite / negative / out-of-range inputs return 0.0 safely.
        assert_eq!(phaselock_cast_envelope(f64::NAN, dur, 0.1, 0.1), 0.0);
        assert_eq!(phaselock_cast_envelope(-0.1, dur, 0.1, 0.1), 0.0);
        assert_eq!(phaselock_cast_envelope(0.2, 0.0, 0.1, 0.1), 0.0);
    }

    #[test]
    fn siren_phaselock_cast_miss_unarmed_and_reload_interrupt_blend_smoothly_without_popping() {
        let mut layer = synthetic_siren_native_arms();
        let step = 1.0 / 60.0;
        let _ = layer.arms_mut().advance_steps(1, step).unwrap();
        assert!(layer.phaselock_hand_fx_state().is_none());

        // 1. Armed PhaselockCast: smooth blend-in, hand FX notify at 0.25 s, tattoo glow, smooth return-to-idle.
        let active = layer.trigger_action(ArmsAction::PhaselockCast).unwrap();
        assert_eq!(active.clip.as_deref(), Some("Phase_Lock_Lift"));
        let mut prev_z = -8.0_f64;
        let mut max_step_jump = 0.0_f64;
        let mut saw_pre_notify = false;
        let mut saw_post_notify = false;
        let mut peak_snap = 0.0_f32;
        let mut peak_glow = 0.0_f32;
        for tick in 1..=54 {
            let pose = layer.arms_mut().advance_steps(1, step).unwrap();
            let lz = pose.model[2].translation[2];
            max_step_jump = max_step_jump.max((lz - prev_z).abs());
            prev_z = lz;
            if let Some(fx) = layer.phaselock_hand_fx_state() {
                if tick < 15 {
                    assert!(!fx.hand_fx_triggered, "hand FX must not trigger before 0.25 s (tick {tick})");
                    saw_pre_notify = true;
                } else if tick >= 15 && tick <= 48 {
                    assert!(fx.hand_fx_triggered, "hand FX must trigger at/after 0.25 s (tick {tick})");
                    saw_post_notify = true;
                }
                peak_snap = peak_snap.max(fx.cast_peak_snap);
                peak_glow = peak_glow.max(fx.tattoo_glow);
            }
            if tick == 15 {
                layer.last_pose = Some(pose);
                layer.last_placement = Some(Affine::IDENTITY);
                let sock = layer
                    .phaselock_hand_socket_attachment()
                    .expect("LilithMeleeFX socket on L_Weapon_Bone");
                assert!(sock.is_finite());
                let row0_len = ow_core::num::sqrt_f64(
                    sock.rows[0][0] * sock.rows[0][0]
                        + sock.rows[0][1] * sock.rows[0][1]
                        + sock.rows[0][2] * sock.rows[0][2],
                );
                assert!(
                    (row0_len - f64::from(PHASELOCK_HAND_FX_SCALE)).abs() < 1e-4,
                    "expected 0.35 FirstPersonScale, got {row0_len}"
                );
            }
        }
        assert_eq!(layer.action(), ArmsAction::Idle);
        assert!(layer.phaselock_hand_fx_state().is_none());
        assert!(saw_pre_notify && saw_post_notify);
        assert!(peak_snap > 0.9, "expected cast_peak_snap near 1.0 at 0.25 s, got {peak_snap}");
        assert!(peak_glow > 0.7, "expected Phaselock_TatooGlow peak ~0.8, got {peak_glow}");
        assert!(
            max_step_jump < 9.0,
            "smooth C1 blend-in/blend-out must avoid single-frame pops (max step jump={max_step_jump})"
        );
        assert!((prev_z - (-8.0)).abs() < 1e-4, "must settle smoothly onto Pistol_Idle (-8.0), got {prev_z}");

        // 2. Armed PhaselockMiss: notify triggers at 0.05 s, tattoo_glow stays 0.0, settles by 0.533 s.
        layer.trigger_action(ArmsAction::PhaselockMiss).unwrap();
        let _ = layer.arms_mut().advance_steps(2, step).unwrap(); // 0.033 s < 0.05 s
        let pre_miss = layer.phaselock_hand_fx_state().unwrap();
        assert!(!pre_miss.hand_fx_triggered);
        assert_eq!(pre_miss.tattoo_glow, 0.0);
        let _ = layer.arms_mut().advance_steps(2, step).unwrap(); // 0.067 s >= 0.05 s
        let post_miss = layer.phaselock_hand_fx_state().unwrap();
        assert!(post_miss.hand_fx_triggered);
        assert_eq!(post_miss.tattoo_glow, 0.0);
        let _ = layer.arms_mut().advance_steps(30, step).unwrap();
        assert_eq!(layer.action(), ArmsAction::Idle);

        // 3. Interrupting Reload mid-clip with PhaselockCast cross-fades cleanly without frame-0 Idle pop.
        layer.trigger_action(ArmsAction::Reload).unwrap();
        let mid_reload = layer.arms_mut().advance_steps(10, step).unwrap();
        assert!(mid_reload.model[1].translation[0] > 40.0, "Reload must move R_Hand toward 44.0");
        layer.trigger_action(ArmsAction::PhaselockCast).unwrap();
        let frame0_cast = layer.arms_mut().advance_steps(0, step).unwrap();
        assert!(
            (frame0_cast.model[1].translation[0] - mid_reload.model[1].translation[0]).abs() < 1e-6,
            "interrupting Reload with PhaselockCast must hold prior pose at dt=0 (got {}, expected {})",
            frame0_cast.model[1].translation[0],
            mid_reload.model[1].translation[0]
        );
        let settled = layer.arms_mut().advance_steps(60, step).unwrap();
        assert_eq!(layer.action(), ArmsAction::Idle);
        assert!((settled.model[1].translation[0] - 18.0).abs() < 1e-4);

        // 4. Unarmed PhaselockCast transitions cleanly from unarmed_idle (-18) -> lift (24) -> unarmed_idle (-18).
        layer.set_unarmed(true);
        let unarmed_idle = layer.arms_mut().advance_steps(12, step).unwrap();
        assert!((unarmed_idle.model[2].translation[2] - (-18.0)).abs() < 1e-4);
        layer.trigger_action(ArmsAction::PhaselockCast).unwrap();
        let unarmed_peak = layer.arms_mut().advance_steps(15, step).unwrap();
        assert!(
            (unarmed_peak.model[2].translation[2] - 24.0).abs() < 1e-3,
            "unarmed cast peak must reach Phase_Lock_Lift (24.0), got {}",
            unarmed_peak.model[2].translation[2]
        );
        let unarmed_done = layer.arms_mut().advance_steps(45, step).unwrap();
        assert_eq!(layer.action(), ArmsAction::Idle);
        assert!(
            (unarmed_done.model[2].translation[2] - (-18.0)).abs() < 1e-4,
            "unarmed cast must return smoothly to unarmed_idle (-18.0), got {}",
            unarmed_done.model[2].translation[2]
        );
    }

    #[test]
    fn procedural_phaselock_uses_stock_clip_durations_and_reports_hand_fx_state() {
        let id = [0.0f32, 0.0, 0.0, 1.0];
        let mesh = SkeletalMesh::new(
            vec![
                Bone::new("Camera", None, BoneTransform::new(id, [0.0; 3])),
                Bone::new("R_Hand", Some(0), BoneTransform::new(id, [18.0, 6.0, -6.0])),
            ],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
        );
        let skeleton = Skeleton::new(&mesh).expect("skeleton");
        let mut arms = Arms::from_native_procedural(
            mesh,
            skeleton,
            TreeDef::empty("Syn.ProcPhaselock"),
            ClipLibrary::new(),
            Vec::new(),
            0,
        )
        .expect("procedural arms");

        arms.trigger_action(ArmsAction::PhaselockCast).unwrap();
        let _ = arms.advance_steps(18, 1.0 / 60.0).unwrap(); // 0.30 s
        let fx = arms.phaselock_hand_fx_state().expect("procedural PhaselockCast fx state");
        assert!((fx.duration_sec - PHASELOCK_CAST_CLIP_DURATION_SECS).abs() < 1e-9);
        assert!(fx.hand_fx_triggered);
        assert!(fx.tattoo_glow > 0.5);
        // Still active at 0.65 s (old 0.55 s bug would have ended early!).
        let _ = arms.advance_steps(21, 1.0 / 60.0).unwrap(); // 0.65 s
        assert_eq!(arms.action(), ArmsAction::PhaselockCast);
        // Ends cleanly after 0.867 s.
        let _ = arms.advance_steps(20, 1.0 / 60.0).unwrap();
        assert_eq!(arms.action(), ArmsAction::Idle);
    }
}
