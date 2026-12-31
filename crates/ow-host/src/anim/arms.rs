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
use super::math::{Quat, affine as quat_affine, mul as quat_mul, nlerp, normalize as quat_norm, rigid_inverse};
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
    ReloadCadencePose, ViewModelSway, WEAPON_ATTACH_BONES, WeaponViewmodelClass,
    evaluate_procedural_arms_pose_for_stance, evaluate_reload_cadence_pose, feel_local_affine,
    weapon_draw_speed_profile,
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

/// Cooked & live-confirmed `FirstPersonMeshFOV` (`GetFOVAngleForeground() = 45.0°`).
///
/// In running `Borderlands2.exe`, world FOV widens during sprint (`58.7155° -> 76.7834°` VFOV / `90.0° -> 109.26°`
/// HFOV), while foreground arms & weapon projection stays STRICTLY LOCKED at `45.0°` so `L_Clav`, `R_Clav`,
/// `L_Upperarm`, and `R_Upperarm` stay well below the `720 px` bottom screen edge.
/// Note on horizontal vs vertical convention (**UNVERIFIED** direct projection-matrix read): `ORACLE-LIVE-2`
/// `sprint_viewmodel_truth.json` logged `GetFOVAngleForeground = 45.0` alongside a derived `fg_hfov_16x9_deg`
/// assuming vertical FOV, whereas live BL2 framing (`ref_pistol_hip_baseline.png` / `ref_pistol_sprint.png`) and
/// Wave 5 match treating `45.0°` as **horizontal** FOV (`26.2313°` 16:9 VFOV via `vertical_fov_deg_for_render`) so
/// the pistol fills the lower-right cleanly with zero forearm or left-shoulder cap on screen.
pub const FIRST_PERSON_MESH_VFOV_DEG: f32 = 45.0;
/// Default first-person foreground horizontal `FirstPersonMeshFOV` (`45.0°` HFOV -> `26.2313°` 16:9 VFOV) for
/// Pistol, Shotgun, and Assault Rifle in degrees (`docs/verification/WEAPON_VISUALS.md` section 10,
/// `docs/verification/NATIVE_WEAPON_VISUALS.md` section 4; HFOV-vs-VFOV projection matrix **UNVERIFIED** live).
pub const DEFAULT_FOREGROUND_FOV_DEG: f32 = FIRST_PERSON_MESH_VFOV_DEG;
/// Cooked first-person `FirstPersonMeshFOV` for SMGs in degrees (`docs/verification/WEAPON_VISUALS.md` section 10;
/// live SMG confirmation **UNVERIFIED**).
pub const SMG_FOREGROUND_FOV_DEG: f32 = 50.0;
/// Cooked `GlobalsDefinition.UnarmedFirstPersonFOV` in degrees
/// (`docs/verification/NATIVE_WEAPON_VISUALS.md` section 4; live confirmation **UNVERIFIED**).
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
/// Soft downward-pitch floor in degrees for the `ClaptrapIntro` opening wake camera (**UNVERIFIED**
/// host framing calibration).
///
/// Allows natural downward pitch (`~-15°`) toward Claptrap digging in the snow during the opening
/// snow wake-up while still protecting against extreme `-35°` snow-floor clipping, and converging
/// smoothly to exact zero at clip end.
pub const INTRO_CAMERA_MAX_DOWNWARD_PITCH_DEG: f64 = 15.0;
/// Recommended minimum eye clearance (uu) above player spawn feet during the `ClaptrapIntro` snow
/// wake-up (low in the snow rather than artificially floating at 36 uu; **UNVERIFIED**).
pub const INTRO_CAMERA_MIN_FEET_CLEARANCE_UU: f64 = 18.0;
/// Maximum continuous frame `dt` (seconds, `UNVERIFIED` dt-spike clamp) applied in a single
/// [`Arms::advance_dt`] / [`ArmsLayer::encode`] call so huge stalls or pause hitches stay safely
/// bounded (`<= 0.1 s`) for smooth 240 Hz first-person arms animation.
pub const MAX_CONTINUOUS_FRAME_DT_SECS: f64 = 0.1;
/// Minimum directional sun shadow depth bias applied to eye-anchored first-person viewmodels
/// (`ArmsLayer` and `LoadoutVisuals`) so thin indoor walls/roofs do not self-acne while still
/// cleanly shadowing Maya's hands and gun indoors (**UNVERIFIED** host calibration).
pub const VIEWMODEL_EYE_SHADOW_BIAS_MIN: f32 = 0.0015;
/// Minimum (most-negative) camera-space weapon feel pitch (radians) permitted when native
/// `Hands_Siren` clips are active outside ADS (**UNVERIFIED** host framing guard).
pub const NATIVE_ARMS_MIN_NON_ADS_FEEL_PITCH_RAD: f32 = -0.10;
/// Maximum absolute camera-space weapon feel yaw (radians) permitted when native `Hands_Siren`
/// clips are active outside ADS (**UNVERIFIED** host framing guard).
pub const NATIVE_ARMS_MAX_NON_ADS_FEEL_YAW_RAD: f32 = 0.08;
/// Maximum absolute camera-space weapon feel roll (radians) permitted when native `Hands_Siren`
/// clips are active outside ADS (**UNVERIFIED** host framing guard).
pub const NATIVE_ARMS_MAX_NON_ADS_FEEL_ROLL_RAD: f32 = 0.08;

/// Computes an eye-anchored directional shadow `(shadow_view_proj, shadow_params)` pair for
/// first-person viewmodels (`ArmsLayer` and `LoadoutVisuals`) so viewmodel projection-depth
/// scaling (`ARMS_NEAR`, `FirstPersonMeshFOV`, `PlayerViewOffset`) and vertex normal offsets
/// never break or shimmer the world CSM/directional shadow lookup (**UNVERIFIED** host
/// calibration).
///
/// Evaluates `sc_eye = shadow_vp * [eye.x, eye.y, eye.z, 1.0]` in world space and builds a
/// translation-only shadow matrix `[0, 0, 0, sc_eye]` so `globals.shadow_view_proj *
/// vec4(world_pos + normal_offset, 1.0)` always samples the directional shadow map at `eye`
/// while preserving the shader's 3x3 PCF comparison filter. Degrades safely to
/// `(Mat4::IDENTITY, [0.0; 4])` (graceful `1.0` sunlit fallback) whenever `eye`, `shadow_vp`,
/// or `shadow_params` contains any non-finite value, `shadow_params[3] < 0.5`, or
/// `shadow_params[0] <= 0.0`.
pub fn eye_anchored_viewmodel_shadow(
    shadow_vp: Mat4,
    shadow_params: [f32; 4],
    eye: [f32; 3],
) -> (Mat4, [f32; 4]) {
    if !eye.iter().all(|c| c.is_finite())
        || !shadow_params.iter().all(|c| c.is_finite())
        || !shadow_vp.cols.iter().flatten().all(|c| c.is_finite())
    {
        return (Mat4::IDENTITY, [0.0; 4]);
    }
    let strength = shadow_params[0].clamp(0.0, 1.0);
    let active = shadow_params[3] >= 0.5;
    if !active || strength <= 0.0 {
        return (Mat4::IDENTITY, [0.0; 4]);
    }
    let sc_x = shadow_vp.cols[0][0] * eye[0]
        + shadow_vp.cols[1][0] * eye[1]
        + shadow_vp.cols[2][0] * eye[2]
        + shadow_vp.cols[3][0];
    let sc_y = shadow_vp.cols[0][1] * eye[0]
        + shadow_vp.cols[1][1] * eye[1]
        + shadow_vp.cols[2][1] * eye[2]
        + shadow_vp.cols[3][1];
    let sc_z = shadow_vp.cols[0][2] * eye[0]
        + shadow_vp.cols[1][2] * eye[1]
        + shadow_vp.cols[2][2] * eye[2]
        + shadow_vp.cols[3][2];
    let sc_w = shadow_vp.cols[0][3] * eye[0]
        + shadow_vp.cols[1][3] * eye[1]
        + shadow_vp.cols[2][3] * eye[2]
        + shadow_vp.cols[3][3];
    if !(sc_x.is_finite() && sc_y.is_finite() && sc_z.is_finite() && sc_w.is_finite())
        || sc_w.abs() <= 1e-6
    {
        return (Mat4::IDENTITY, [0.0; 4]);
    }
    let inv_w = if (sc_w - 1.0).abs() > 1e-5 {
        1.0 / sc_w
    } else {
        1.0
    };
    let anchored_col = [sc_x * inv_w, sc_y * inv_w, sc_z * inv_w, 1.0];
    if !anchored_col.iter().all(|c| c.is_finite()) {
        return (Mat4::IDENTITY, [0.0; 4]);
    }
    let anchored_vp = Mat4 {
        cols: [
            [0.0, 0.0, 0.0, 0.0],
            [0.0, 0.0, 0.0, 0.0],
            [0.0, 0.0, 0.0, 0.0],
            anchored_col,
        ],
    };
    let bias = shadow_params[1]
        .max(VIEWMODEL_EYE_SHADOW_BIAS_MIN)
        .clamp(0.0, 0.1);
    let inv_dim = shadow_params[2].clamp(0.0, 1.0);
    (anchored_vp, [strength, bias, inv_dim, 1.0])
}

/// Smoothly limits downward intro camera pitch (`pitch < 0`) toward `-INTRO_CAMERA_MAX_DOWNWARD_PITCH_DEG`
/// via a C-infinity rational curve (`-limit * d / (d + limit)`), passing upward and zero pitch
/// through unchanged (**UNVERIFIED** host framing calibration).
fn horizon_limit_intro_camera_pitch(raw_pitch_units: i32) -> i32 {
    if raw_pitch_units >= 0 {
        return raw_pitch_units;
    }
    let d_deg = -(f64::from(raw_pitch_units) / ow_core::units::ROTATOR_UNITS_PER_DEGREE);
    if !(d_deg.is_finite() && d_deg > 0.0) {
        return 0;
    }
    let limit = INTRO_CAMERA_MAX_DOWNWARD_PITCH_DEG;
    let compressed_deg = (limit * d_deg) / (d_deg + limit);
    let units = -(compressed_deg * ow_core::units::ROTATOR_UNITS_PER_DEGREE);
    if !units.is_finite() {
        return 0;
    }
    units.round() as i32
}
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
/// Host emissive gain scaling Maya's `Phaselock_TatooGlow` (`0.0..=0.8`) into `SkinnedMesh::set_emissive_scale`
/// (`1.0 + tattoo_glow * GAIN`, peaking at `3.8` for `0.8`; **UNVERIFIED** live).
pub const PHASELOCK_TATTOO_EMISSIVE_GAIN: f32 = 3.5;
/// Safe upper clamp on Maya's first-person arms `SkinnedMesh::set_emissive_scale` (**UNVERIFIED** live).
pub const PHASELOCK_TATTOO_EMISSIVE_MAX: f32 = 8.0;

/// Maps Maya's `Phaselock_TatooGlow` scalar (`0.0..=0.8`) to a finite, clamped GPU emissive scale
/// multiplier (`1.0` when idle, non-finite, or `<= 0.0`; up to [`PHASELOCK_TATTOO_EMISSIVE_MAX`];
/// **UNVERIFIED** live).
pub fn phaselock_arms_emissive_scale(tattoo_glow: f32) -> f32 {
    if tattoo_glow.is_finite() && tattoo_glow > 0.0 {
        (1.0 + tattoo_glow * PHASELOCK_TATTOO_EMISSIVE_GAIN)
            .clamp(0.0, PHASELOCK_TATTOO_EMISSIVE_MAX)
    } else {
        1.0
    }
}
/// Short cross-fade duration when Phaselock interrupts an active weapon action (e.g. manual reload;
/// **UNVERIFIED** host smoothing to prevent frame-0 popping).
const PHASELOCK_INTERRUPT_CROSSFADE_SECS: f64 = 0.06;

/// Returns Borderlands 2's cooked first-person `FirstPersonMeshFOV` in degrees for `(family, unarmed)`
/// (rendered as horizontal FOV via [`viewmodel_projection_matrix_hfov`] -> `26.2313°` 16:9 VFOV at `45.0°`,
/// matching live BL2 screenshot framing & Wave 5; direct projection-matrix convention **UNVERIFIED** live):
/// - Pistol / Shotgun / AssaultRifle: `45.0°` (cooked `WeaponTypeDefinition.FirstPersonMeshFOV`; live Pistol
///   hipfire & sprint `GetFOVAngleForeground() = 45.0` confirmed in `ORACLE-LIVE-2` `sprint_viewmodel_truth.json`)
/// - SMG: `50.0°` (cooked `WeaponTypeDefinition.FirstPersonMeshFOV`, `WEAPON_VISUALS.md` section 10; live **UNVERIFIED**)
/// - Unarmed: `60.0°` (`GlobalsDefinition.UnarmedFirstPersonFOV`, `NATIVE_WEAPON_VISUALS.md` section 4; live **UNVERIFIED**)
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

/// Canonical foreground viewmodel `FirstPersonMeshFOV` in degrees (rendered as horizontal FOV via
/// [`viewmodel_projection_matrix_hfov`] -> `26.2313°` 16:9 VFOV):
/// - Strictly locked at `45.0°` during hipfire AND sprint, NEVER inheriting world sprint FOV kick.
/// - Only narrows linearly toward `zoomed_fov` during ADS (`ads_blend > 0.0`) when `zoomed_fov` is finite and
///   narrower than `45.0°` (ADS foreground narrowing behaviour **UNVERIFIED** live).
pub fn foreground_viewmodel_vfov_deg(ads_blend: f32, zoomed_vfov: Option<f32>) -> f32 {
    foreground_viewmodel_vfov_from_base(FIRST_PERSON_MESH_VFOV_DEG, ads_blend, zoomed_vfov)
}

/// Stance-aware variant of [`foreground_viewmodel_vfov_deg`] anchored at [`foreground_fov_for_stance`] (`45.0°`
/// Pistol/Shotgun/AR/Sniper/Launcher, `50.0°` SMG, `60.0°` Unarmed), never widening on sprint and only narrowing
/// during ADS if `zoomed_vfov < base`.
pub fn foreground_viewmodel_vfov_deg_for_stance(
    family: WeaponFamily,
    unarmed: bool,
    ads_blend: f32,
    zoomed_vfov: Option<f32>,
) -> f32 {
    let base = foreground_fov_for_stance(family, unarmed);
    if unarmed {
        return base;
    }
    foreground_viewmodel_vfov_from_base(base, ads_blend, zoomed_vfov)
}

fn foreground_viewmodel_vfov_from_base(base_vfov: f32, ads_blend: f32, zoomed_vfov: Option<f32>) -> f32 {
    let base = if base_vfov.is_finite() {
        base_vfov.clamp(10.0, 120.0)
    } else {
        FIRST_PERSON_MESH_VFOV_DEG
    };
    let ads = if ads_blend.is_finite() {
        ads_blend.clamp(0.0, 1.0)
    } else {
        0.0
    };
    if ads <= 1e-6 {
        return base;
    }
    match zoomed_vfov {
        Some(z) if z.is_finite() && z < base => {
            let target = z.clamp(10.0, base);
            base + (target - base) * ads
        }
        _ => base,
    }
}

/// Builds a foreground reverse-Z infinite-far projection [`Mat4`] using an explicit **vertical** FOV
/// (`vfov_deg`, `10.0..=120.0`) with the [`ARMS_NEAR`] (`1.0 uu`) near plane.
///
/// Returns `None` for zero viewport dimensions or non-finite `vfov_deg`.
pub fn viewmodel_projection_matrix(size: (u32, u32), vfov_deg: f32) -> Option<Mat4> {
    if size.0 == 0 || size.1 == 0 || !vfov_deg.is_finite() {
        return None;
    }
    let aspect = size.0 as f32 / size.1 as f32;
    let clamped_vfov = vfov_deg.clamp(10.0, 120.0);
    crate::frame::perspective_reverse_z_infinite(clamped_vfov, aspect, ARMS_NEAR)
}

/// Builds the foreground viewmodel reverse-Z infinite-far projection [`Mat4`] from a **horizontal**
/// `FirstPersonMeshFOV` (`hfov_deg`, e.g. `45.0°` HFOV -> `26.2313°` VFOV at 16:9, `28.9403°` VFOV
/// at 16:10 via true `1.0 / aspect` conversion so non-16:9 displays such as 1920x1200 do not zoom
/// the weapon larger horizontally; direct projection matrix **UNVERIFIED**) with the [`ARMS_NEAR`]
/// (`1.0 uu`) near plane.
///
/// Returns `None` for zero viewport dimensions or non-finite `hfov_deg`.
pub fn viewmodel_projection_matrix_hfov(size: (u32, u32), hfov_deg: f32) -> Option<Mat4> {
    if size.0 == 0 || size.1 == 0 || !hfov_deg.is_finite() {
        return None;
    }
    let aspect_f64 = f64::from(size.0) / f64::from(size.1);
    let aspect = aspect_f64 as f32;
    let clamped_hfov = f64::from(hfov_deg.clamp(10.0, 120.0));
    let half = clamped_hfov.to_radians() * 0.5;
    let vfov_deg = (2.0 * ow_core::num::atan_f64(ow_core::num::tan_f64(half) / aspect_f64))
        .to_degrees()
        .clamp(10.0, 120.0) as f32;
    crate::frame::perspective_reverse_z_infinite(vfov_deg, aspect, ARMS_NEAR)
}

/// Canonical lowercase manufacturer key for Borderlands 2's 8 weapon manufacturers (`"bandit"`, `"dahl"`,
/// `"hyperion"`, `"jakobs"`, `"maliwan"`, `"tediore"`, `"torgue"`, `"vladof"`). Accepts display names,
/// `"BanditMade"` clip tokens, or UE3 object paths containing the manufacturer name.
pub fn canonical_weapon_manufacturer_key(manufacturer: &str) -> Option<&'static str> {
    let lower = manufacturer.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return None;
    }
    match lower.as_str() {
        "bandit" | "banditmade" | "bandit made" | "scav" => return Some("bandit"),
        "dahl" => return Some("dahl"),
        "hyperion" => return Some("hyperion"),
        "jakobs" => return Some("jakobs"),
        "maliwan" => return Some("maliwan"),
        "tediore" => return Some("tediore"),
        "torgue" => return Some("torgue"),
        "vladof" => return Some("vladof"),
        _ => {}
    }
    if lower.contains("bandit") || lower.contains("scav") {
        Some("bandit")
    } else if lower.contains("dahl") {
        Some("dahl")
    } else if lower.contains("hyperion") {
        Some("hyperion")
    } else if lower.contains("jakobs") {
        Some("jakobs")
    } else if lower.contains("maliwan") {
        Some("maliwan")
    } else if lower.contains("tediore") {
        Some("tediore")
    } else if lower.contains("torgue") {
        Some("torgue")
    } else if lower.contains("vladof") {
        Some("vladof")
    } else {
        None
    }
}

/// Returns Borderlands 2's cooked per-weapon-family `PlayerViewOffset` `[forward, right, up]` in uu
/// (`Startup.upk` `WeaponTypeDefinition.PlayerViewOffset`, `docs/verification/WEAPON_VISUALS.md` section 10):
/// - Pistol: `(20.0, 4.0, 2.0)` (Dahl, Hyperion, Tediore, Vladof; Jakobs/Maliwan/Torgue `(15.0, 4.0, 2.0)` and
///   Bandit `(20.0, 8.0, 2.0)` are returned by [`player_view_offset_for_weapon`])
/// - Shotgun: `(12.5, 4.0, 2.0)` (all 5 manufacturers)
/// - AssaultRifle: `(12.0, 2.0, 2.0)` (Dahl, Jakobs, Torgue, Vladof; Bandit `(12.0, 4.0, 3.0)` via
///   [`player_view_offset_for_weapon`])
/// - SMG: `(10.0, 3.0, 0.0)` (all 5 manufacturers)
/// - SniperRifle: `(12.5, 4.0, 2.0)` (all 5 manufacturers in `Startup.upk`)
/// - Launcher: `(15.0, 4.0, 2.0)` (Maliwan, Tediore, Torgue, Vladof; Bandit `(20.0, 0.0, 2.0)` via
///   [`player_view_offset_for_weapon`])
pub const fn player_view_offset_for_family(family: WeaponFamily) -> [f32; 3] {
    match family {
        WeaponFamily::Pistol => [20.0, 4.0, 2.0],
        WeaponFamily::Shotgun => [12.5, 4.0, 2.0],
        WeaponFamily::AssaultRifle => [12.0, 2.0, 2.0],
        WeaponFamily::Smg => [10.0, 3.0, 0.0],
        WeaponFamily::SniperRifle => [12.5, 4.0, 2.0],
        WeaponFamily::Launcher => [15.0, 4.0, 2.0],
    }
}

/// Returns Borderlands 2's cooked `WeaponTypeDefinition.PlayerViewOffset` `[forward, right, up]` in uu for all 33
/// `(family, manufacturer)` definitions in `Startup.upk` (host application is **UNVERIFIED** in the running game).
pub fn player_view_offset_for_weapon(family: WeaponFamily, manufacturer: Option<&str>) -> [f32; 3] {
    let mfr = manufacturer.and_then(canonical_weapon_manufacturer_key);
    match (family, mfr) {
        (WeaponFamily::Pistol, Some("bandit")) => [20.0, 8.0, 2.0],
        (WeaponFamily::Pistol, Some("jakobs" | "maliwan" | "torgue")) => [15.0, 4.0, 2.0],
        (WeaponFamily::Pistol, Some("dahl" | "hyperion" | "tediore" | "vladof")) => [20.0, 4.0, 2.0],
        (WeaponFamily::AssaultRifle, Some("bandit")) => [12.0, 4.0, 3.0],
        (WeaponFamily::AssaultRifle, Some("dahl" | "jakobs" | "torgue" | "vladof")) => [12.0, 2.0, 2.0],
        (WeaponFamily::Launcher, Some("bandit")) => [20.0, 0.0, 2.0],
        (WeaponFamily::Launcher, Some("maliwan" | "tediore" | "torgue" | "vladof")) => [15.0, 4.0, 2.0],
        (WeaponFamily::Smg, _) => [10.0, 3.0, 0.0],
        (WeaponFamily::Shotgun, _) => [12.5, 4.0, 2.0],
        (WeaponFamily::SniperRifle, _) => [12.5, 4.0, 2.0],
        _ => player_view_offset_for_family(family),
    }
}

/// Computes the combined camera-space arms origin offset `PlayerViewOffset + CAMERA_BONE_OFFSET_UU` `[forward, right, up]`
/// in uu (`docs/verification/WEAPON_VISUALS.md` section 10; host application is **UNVERIFIED** in the running game).
pub fn arms_origin_offset(
    family: WeaponFamily,
    unarmed: bool,
    player_view_offset_override: Option<[f32; 3]>,
) -> [f32; 3] {
    arms_origin_offset_for_weapon(family, None, unarmed, player_view_offset_override)
}

/// Computes the combined camera-space arms origin offset `PlayerViewOffset(family, manufacturer) + CAMERA_BONE_OFFSET_UU`
/// `[forward, right, up]` in uu (`Startup.upk` `WeaponTypeDefinition.PlayerViewOffset`; **UNVERIFIED** live).
pub fn arms_origin_offset_for_weapon(
    family: WeaponFamily,
    manufacturer: Option<&str>,
    unarmed: bool,
    player_view_offset_override: Option<[f32; 3]>,
) -> [f32; 3] {
    let view_off = match player_view_offset_override {
        Some(off) if off.iter().all(|c| c.is_finite()) => off,
        _ if unarmed => UNARMED_PLAYER_VIEW_OFFSET_UU,
        _ => player_view_offset_for_weapon(family, manufacturer),
    };
    [
        view_off[0] + CAMERA_BONE_OFFSET_UU[0],
        view_off[1] + CAMERA_BONE_OFFSET_UU[1],
        view_off[2] + CAMERA_BONE_OFFSET_UU[2],
    ]
}

/// Camera-space forward (`+X`) pull in uu at mid-reload (`0.0` — real BL2 applies zero camera lift
/// during reload because native `Reload_*` clips already frame the tilted weapon and magazine swap
/// at `PlayerViewOffset`; **UNVERIFIED** live reload camera check).
pub const RELOAD_FRAMING_LIFT_FORWARD_UU: f32 = 0.0;

/// Camera-space upward (`+Z`) lift in uu at mid-reload (`0.0` — real BL2 applies zero camera lift
/// during reload; the previous `+4.8 uu` lift intruded `L_Upperarm` ~172 px upward into the
/// viewport during `Reload_Dahl`; **UNVERIFIED** live reload camera check).
pub const RELOAD_FRAMING_LIFT_UP_UU: f32 = 0.0;

/// Computes the camera-space framing lift `[dx_fwd, dy_right, dz_up]` uu during [`ArmsAction::Reload`]
/// (zero `[0.0; 3]` since native BL2 `Reload_*` clips already frame the weapon at `PlayerViewOffset`;
/// **UNVERIFIED** host framing calibration).
pub fn reload_framing_lift_offset(reload_frac: f32) -> [f32; 3] {
    if !reload_frac.is_finite() || reload_frac <= 0.0 || reload_frac >= 1.0 {
        return [0.0; 3];
    }
    let env = ow_core::num::sin_f64(std::f64::consts::PI * f64::from(reload_frac)).clamp(0.0, 1.0);
    if !(env.is_finite() && env > 1e-6) {
        return [0.0; 3];
    }
    [
        (f64::from(RELOAD_FRAMING_LIFT_FORWARD_UU) * env) as f32,
        0.0,
        (f64::from(RELOAD_FRAMING_LIFT_UP_UU) * env) as f32,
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

/// Outcome of [`Arms::trigger_action_or_fallback`] / [`ArmsLayer::trigger_action_or_fallback`]:
/// either the requested native/AnimTree clip started cleanly, or an optional clip/slot was absent
/// and the arms gracefully degraded to an idle/generic timed pose with an explicit diagnostic
/// rather than aborting reload/equip/melee/Phaselock in `--play` (**UNVERIFIED** host fallback).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArmsActionFallbackOutcome {
    pub active: ActiveArmsAction,
    /// `true` when the requested clip or slot was absent and a graceful idle/generic fallback was used.
    pub degraded_to_fallback: bool,
    /// Explicit diagnostic explaining why fallback was used (`None` when the requested clip played).
    pub diagnostic: Option<String>,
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

/// Additional per-family ADS sight clips (`Sight_Idle`, `Sight_Walk_F`), per-family armed sprint clip (`Sprint`,
/// confirmed active in `ORACLE-LIVE-2` `sprint_viewmodel_truth.json`), and per-manufacturer reload clips
/// (`Reload_<Manufacturer>` + `_Fast` variants) bound from `GD_Siren_Streaming_SF.upk`.
///
/// Kept separate from [`NativeWeaponClips`] / [`NativeHandsClips`] so existing struct literals remain compatible.
#[derive(Debug, Clone, Default)]
pub struct NativeWeaponExtendedClips {
    pub sight_idle: Option<BoundClip>,
    pub sight_walk_f: Option<BoundClip>,
    /// Armed first-person locomotion sprint clip (`Sprint` / fallback `Run_F`, e.g. `1st_Person_Pistol.Sprint`,
    /// live-confirmed active in `ORACLE-LIVE-2` `sprint_viewmodel_truth.json` with upright right-hand pistol carry).
    pub sprint: Option<BoundClip>,
    /// Standard reload clips keyed by canonical lowercase manufacturer name (see [`canonical_weapon_manufacturer_key`]).
    pub reload_by_manufacturer: DetMap<String, BoundClip>,
    /// Fast reload clip variants (`Reload_<Manufacturer>_Fast`) keyed by canonical lowercase manufacturer name.
    pub reload_fast_by_manufacturer: DetMap<String, BoundClip>,
}

/// Collection of extended per-family native clips (ADS `Sight_Idle` / `Sight_Walk_F`, armed `Sprint`, and all 33
/// per-manufacturer `Reload_<Manufacturer>` + `_Fast` clips) bound onto Maya's `Hands_Siren` skeleton.
#[derive(Debug, Clone, Default)]
pub struct NativeHandsExtendedClips {
    pub by_family: DetMap<WeaponFamily, NativeWeaponExtendedClips>,
}

impl NativeHandsExtendedClips {
    pub fn sight_idle_for(&self, family: WeaponFamily) -> Option<&BoundClip> {
        self.by_family.get(&family).and_then(|w| w.sight_idle.as_ref())
    }

    pub fn sight_walk_f_for(&self, family: WeaponFamily) -> Option<&BoundClip> {
        self.by_family.get(&family).and_then(|w| w.sight_walk_f.as_ref())
    }

    /// Returns the armed per-family `Sprint` locomotion clip (confirmed active on `Hands_Siren` during sprint in
    /// `ORACLE-LIVE-2` `sprint_viewmodel_truth.json`), if bound.
    pub fn sprint_for(&self, family: WeaponFamily) -> Option<&BoundClip> {
        self.by_family.get(&family).and_then(|w| w.sprint.as_ref())
    }

    /// Selects the per-manufacturer reload clip for `(family, manufacturer)`, preferring `_Fast` when
    /// `target_duration_secs` is closer to the fast variant's duration (avoiding extreme playback speedup).
    /// Returns `(clip, used_fast)`.
    pub fn reload_for_manufacturer(
        &self,
        family: WeaponFamily,
        manufacturer: Option<&str>,
        target_duration_secs: Option<f64>,
    ) -> Option<(&BoundClip, bool)> {
        let mfr_key = manufacturer.and_then(canonical_weapon_manufacturer_key)?;
        let fam = self.by_family.get(&family)?;
        let normal = fam.reload_by_manufacturer.get(mfr_key);
        let fast = fam.reload_fast_by_manufacturer.get(mfr_key);
        match (normal, fast) {
            (Some(n), Some(f)) => {
                if let Some(target) = target_duration_secs
                    && target.is_finite()
                    && target > 0.0
                {
                    let n_dur = clip_duration_secs(n);
                    let f_dur = clip_duration_secs(f);
                    if f_dur > 0.0 && f_dur < n_dur * 0.95 && target <= f_dur * 1.15 {
                        return Some((f, true));
                    }
                }
                Some((n, false))
            }
            (Some(n), None) => Some((n, false)),
            (None, Some(f)) => Some((f, true)),
            (None, None) => None,
        }
    }

    /// Looks up a previously chosen `(manufacturer, used_fast)` reload clip for consistent frame-to-frame sampling.
    pub fn reload_exact(
        &self,
        family: WeaponFamily,
        manufacturer: Option<&str>,
        use_fast: bool,
    ) -> Option<&BoundClip> {
        let mfr_key = manufacturer.and_then(canonical_weapon_manufacturer_key)?;
        let fam = self.by_family.get(&family)?;
        if use_fast {
            fam.reload_fast_by_manufacturer
                .get(mfr_key)
                .or_else(|| fam.reload_by_manufacturer.get(mfr_key))
        } else {
            fam.reload_by_manufacturer
                .get(mfr_key)
                .or_else(|| fam.reload_fast_by_manufacturer.get(mfr_key))
        }
    }

    pub fn total_reload_clip_count(&self) -> usize {
        self.by_family
            .values()
            .map(|w| w.reload_by_manufacturer.len())
            .sum()
    }

    pub fn total_sight_clip_count(&self) -> usize {
        self.by_family
            .values()
            .map(|w| usize::from(w.sight_idle.is_some()) + usize::from(w.sight_walk_f.is_some()))
            .sum()
    }
}

/// Safe lower and upper playback-rate bounds when time-scaling native reload clips to `gun.reload_duration`.
const NATIVE_RELOAD_MIN_RATE: f64 = 0.25;
const NATIVE_RELOAD_MAX_RATE: f64 = 4.0;

/// Fallback camera-space weapon grip pivot `[x_fwd, y_right, z_up]` uu when `weapon_socket_in_camera_space` is
/// unavailable (e.g., socketless synthetic rigs; **UNVERIFIED** host calibration).
const FALLBACK_FEEL_PIVOT_CAM_UU: [f64; 3] = [24.0, 0.0, -8.0];

fn v3_dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn v3_cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn v3_norm(a: [f64; 3]) -> Option<[f64; 3]> {
    let len = ow_core::num::sqrt_f64(v3_dot(a, a));
    (len.is_finite() && len > 1e-8).then(|| [a[0] / len, a[1] / len, a[2] / len])
}

/// Converts a proper orthonormal row-vector rotation (`rows[i]` = image of local axis `i`) into a unit Hamilton
/// quaternion with `w >= 0` (shortest-arc hemisphere).
fn quat_from_rows_shortest(rows: [[f64; 3]; 3]) -> Option<Quat> {
    let m00 = rows[0][0];
    let m11 = rows[1][1];
    let m22 = rows[2][2];
    let m10 = rows[0][1];
    let m01 = rows[1][0];
    let m20 = rows[0][2];
    let m02 = rows[2][0];
    let m21 = rows[1][2];
    let m12 = rows[2][1];
    let trace = m00 + m11 + m22;
    let raw = if trace > 0.0 {
        let s = ow_core::num::sqrt_f64(trace + 1.0) * 2.0;
        [(m21 - m12) / s, (m02 - m20) / s, (m10 - m01) / s, 0.25 * s]
    } else if m00 > m11 && m00 > m22 {
        let s = ow_core::num::sqrt_f64(1.0 + m00 - m11 - m22) * 2.0;
        [0.25 * s, (m01 + m10) / s, (m02 + m20) / s, (m21 - m12) / s]
    } else if m11 > m22 {
        let s = ow_core::num::sqrt_f64(1.0 + m11 - m00 - m22) * 2.0;
        [(m01 + m10) / s, 0.25 * s, (m12 + m21) / s, (m02 - m20) / s]
    } else {
        let s = ow_core::num::sqrt_f64(1.0 + m22 - m00 - m11) * 2.0;
        [(m02 + m20) / s, (m12 + m21) / s, 0.25 * s, (m10 - m01) / s]
    };
    let q = quat_norm(raw)?;
    Some(if q[3] < 0.0 { q.map(|c| -c) } else { q })
}

fn clip_duration_secs(clip: &BoundClip) -> f64 {
    let rate = f64::from(clip.frame_rate);
    if clip.frame_count == 0 || !rate.is_finite() || rate <= 0.0 {
        return 0.0;
    }
    clip.frame_count as f64 / rate
}

fn blend_local(a: Local, b: Local, w: f64) -> Local {
    let w = if w.is_finite() { w.clamp(0.0, 1.0) } else { 0.0 };
    let rotation = nlerp(a.rotation, b.rotation, w).unwrap_or(a.rotation);
    let translation = [0, 1, 2].map(|k| {
        let ak = if a.translation[k].is_finite() { a.translation[k] } else { 0.0 };
        let bk = if b.translation[k].is_finite() { b.translation[k] } else { ak };
        let out = ak * (1.0 - w) + bk * w;
        if out.is_finite() { out } else { ak }
    });
    Local {
        rotation,
        translation,
    }
}

fn apply_additive_locals(skeleton: &Skeleton, base: &[Local], delta: &[Local], w: f64) -> Vec<Local> {
    let w = if w.is_finite() { w.clamp(0.0, 1.0) } else { 0.0 };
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
            let translation = [0, 1, 2].map(|k| {
                let bk = if b.translation[k].is_finite() { b.translation[k] } else { 0.0 };
                let dk = if d.translation[k].is_finite() { d.translation[k] } else { 0.0 };
                let out = bk + w * dk;
                if out.is_finite() { out } else { bk }
            });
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
    if !elapsed.is_finite()
        || !duration.is_finite()
        || duration <= 0.0
        || elapsed < 0.0
        || elapsed >= duration
    {
        return 0.0;
    }
    let bi = if blend_in.is_finite() { blend_in.max(0.0) } else { 0.0 };
    let bo = if blend_out.is_finite() { blend_out.max(0.0) } else { 0.0 };
    if duration < bi + bo {
        return 1.0;
    }
    let t = elapsed.clamp(0.0, duration);
    let in_w = if bi > 1e-6 {
        (t / bi).clamp(0.0, 1.0)
    } else {
        1.0
    };
    let rem = (duration - t).max(0.0);
    let out_w = if bo > 1e-6 {
        (rem / bo).clamp(0.0, 1.0)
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
    /// Extended native per-manufacturer reload (`Reload_<Manufacturer>` + `_Fast`) and ADS sight
    /// (`Sight_Idle` / `Sight_Walk_F`) clips (**UNVERIFIED**).
    native_extended_clips: NativeHandsExtendedClips,
    native_idle_time: f64,
    native_action_elapsed: f64,
    native_action_duration: f64,
    native_action_rate: f64,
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
    /// Canonical lowercase manufacturer name of the active weapon (drives per-manufacturer `Reload_*` and
    /// `PlayerViewOffset` lookup; **UNVERIFIED**).
    weapon_manufacturer: Option<String>,
    /// Optional target reload duration in seconds (`gun.reload_duration`) used to time-scale native reload clips.
    reload_duration_secs: Option<f64>,
    /// Manufacturer and fast-variant choice captured at the start of the active reload clip.
    active_reload_manufacturer: Option<String>,
    active_reload_use_fast: bool,
    /// Continuous ADS blend in `0.0..=1.0` driving smooth `Idle` -> `Sight_Idle` / `Sight_Walk_F` blending.
    ads_blend: f32,
    /// Continuous grounded walk blend in `0.0..=1.0` driving `Sight_Idle` -> `Sight_Walk_F` while aiming.
    walk_blend: f32,
    /// Frame-rate-independent weapon draw/raise blend in `0.0..=1.0` (`0.0 = stowed`, `1.0 = ready`;
    /// **UNVERIFIED** host curve).
    draw_raise_blend: f32,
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
    /// Set by [`Self::sync_unarmed_intro_time`] so the subsequent render-frame advance does not
    /// double-advance `native_action_elapsed` on the same frame.
    native_unarmed_intro_synced_this_frame: bool,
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
            native_extended_clips: NativeHandsExtendedClips::default(),
            native_idle_time: 0.0,
            native_action_elapsed: 0.0,
            native_action_duration: 0.0,
            native_action_rate: 1.0,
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
            weapon_manufacturer: None,
            reload_duration_secs: None,
            active_reload_manufacturer: None,
            active_reload_use_fast: false,
            ads_blend: 0.0,
            walk_blend: 0.0,
            draw_raise_blend: 1.0,
            unarmed: false,
            sprinting: false,
            unarmed_intro: None,
            unarmed_intro_played: false,
            native_unarmed_intro_synced_this_frame: false,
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
            native_extended_clips: NativeHandsExtendedClips::default(),
            native_idle_time: 0.0,
            native_action_elapsed: 0.0,
            native_action_duration: 0.0,
            native_action_rate: 1.0,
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
            weapon_manufacturer: None,
            reload_duration_secs: None,
            active_reload_manufacturer: None,
            active_reload_use_fast: false,
            ads_blend: 0.0,
            walk_blend: 0.0,
            draw_raise_blend: 1.0,
            unarmed: false,
            sprinting: false,
            unarmed_intro: None,
            unarmed_intro_played: false,
            native_unarmed_intro_synced_this_frame: false,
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
            native_extended_clips: NativeHandsExtendedClips::default(),
            native_idle_time: 0.0,
            native_action_elapsed: 0.0,
            native_action_duration: 0.0,
            native_action_rate: 1.0,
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
            weapon_manufacturer: None,
            reload_duration_secs: None,
            active_reload_manufacturer: None,
            active_reload_use_fast: false,
            ads_blend: 0.0,
            walk_blend: 0.0,
            draw_raise_blend: 1.0,
            unarmed: false,
            sprinting: false,
            unarmed_intro: None,
            unarmed_intro_played: false,
            native_unarmed_intro_synced_this_frame: false,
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
                    self.native_action_rate = 1.0;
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

    /// Attaches extended per-family native clips (`Sight_Idle`, `Sight_Walk_F`, and per-manufacturer
    /// `Reload_<Manufacturer>` + `_Fast` variants; **UNVERIFIED** live).
    pub fn set_native_extended_clips(&mut self, extended: NativeHandsExtendedClips) {
        self.native_extended_clips = extended;
    }

    /// Read-only access to the extended per-family native sight & per-manufacturer reload clips.
    pub fn native_extended_clips(&self) -> &NativeHandsExtendedClips {
        &self.native_extended_clips
    }

    /// Sets the active weapon manufacturer (e.g. `"Bandit"`, `"Dahl"`, `"Hyperion"`, `"Jakobs"`, `"Maliwan"`,
    /// `"Tediore"`, `"Torgue"`, `"Vladof"`) for per-manufacturer `Reload_<Manufacturer>` clip selection and
    /// cooked `PlayerViewOffset` lookup (**UNVERIFIED** live).
    pub fn set_weapon_manufacturer(&mut self, manufacturer: Option<&str>) {
        self.weapon_manufacturer = manufacturer.and_then(|m| {
            canonical_weapon_manufacturer_key(m)
                .map(str::to_string)
                .or_else(|| {
                    let t = m.trim();
                    (!t.is_empty()).then(|| t.to_ascii_lowercase())
                })
        });
    }

    /// Canonical lowercase manufacturer key of the active weapon, if configured.
    pub fn weapon_manufacturer(&self) -> Option<&str> {
        self.weapon_manufacturer.as_deref()
    }

    /// Sets the target reload duration in seconds (`gun.reload_duration`) used to time-scale subsequent
    /// [`ArmsAction::Reload`] clip playback (`rate = (raw_clip_duration / target).clamp(0.25, 4.0)`).
    pub fn set_reload_duration_secs(&mut self, secs: Option<f32>) {
        self.reload_duration_secs = secs
            .filter(|s| s.is_finite() && *s > 0.0)
            .map(f64::from);
    }

    /// Configured target reload duration in seconds, if any.
    pub fn reload_duration_secs(&self) -> Option<f32> {
        self.reload_duration_secs.map(|s| s as f32)
    }

    /// Triggers [`ArmsAction::Reload`] with an explicit target `duration_secs` (`gun.reload_duration`),
    /// selecting the matching per-manufacturer `Reload_<Manufacturer>` (or `_Fast`) clip and time-scaling its
    /// playback rate so the visual magazine swap finishes in lockstep with `duration_secs`.
    pub fn trigger_reload_with_duration(
        &mut self,
        duration_secs: f32,
    ) -> Result<ActiveArmsAction, ArmsActionError> {
        let prev = self.reload_duration_secs;
        if duration_secs.is_finite() && duration_secs > 0.0 {
            self.reload_duration_secs = Some(f64::from(duration_secs));
        }
        let res = self.trigger_action(ArmsAction::Reload);
        self.reload_duration_secs = prev;
        res
    }

    /// Alias for [`Arms::trigger_reload_with_duration`].
    pub fn trigger_reload(&mut self, duration_secs: f32) -> Result<ActiveArmsAction, ArmsActionError> {
        self.trigger_reload_with_duration(duration_secs)
    }

    /// Normalized progress in `0.0..=1.0` of an active [`ArmsAction::Reload`] clip, or `None` when not reloading.
    pub fn active_reload_progress(&self) -> Option<f32> {
        if self.active_action != ArmsAction::Reload {
            return None;
        }
        let (elapsed, duration) = if self.native_clips.is_some() {
            (self.native_action_elapsed, self.native_action_duration)
        } else if self.procedural {
            (self.proc_action_elapsed, self.proc_action_duration)
        } else {
            (self.tree_action_elapsed, self.tree_action_duration)
        };
        if elapsed.is_finite() && duration.is_finite() && duration > 0.0 {
            Some((elapsed / duration).clamp(0.0, 1.0) as f32)
        } else {
            None
        }
    }

    /// Active playback speed multiplier (`raw_clip_duration / target_duration`, clamped to `0.25..=4.0`) for
    /// the current native action clip (`1.0` when unscaled).
    pub fn native_action_rate(&self) -> f64 {
        self.native_action_rate
    }

    /// Sets the continuous ADS blend in `0.0..=1.0` driving smooth `Idle` -> `Sight_Idle` / `Sight_Walk_F`
    /// native clip blending (**UNVERIFIED** live).
    pub fn set_ads_blend(&mut self, blend: f32) {
        self.ads_blend = if blend.is_finite() {
            blend.clamp(0.0, 1.0)
        } else {
            0.0
        };
    }

    /// Current continuous ADS blend in `0.0..=1.0`.
    pub fn ads_blend(&self) -> f32 {
        self.ads_blend
    }

    /// Sets the continuous grounded walk blend in `0.0..=1.0` driving `Sight_Idle` -> `Sight_Walk_F` while aiming.
    pub fn set_walk_blend(&mut self, blend: f32) {
        self.walk_blend = if blend.is_finite() {
            blend.clamp(0.0, 1.0)
        } else {
            0.0
        };
    }

    /// Current grounded walk blend in `0.0..=1.0`.
    pub fn walk_blend(&self) -> f32 {
        self.walk_blend
    }

    /// Current frame-rate-independent weapon draw/raise blend in `0.0..=1.0` (`0.0 = stowed`, `1.0 = ready`;
    /// **UNVERIFIED** host feel).
    pub fn draw_raise_blend(&self) -> f32 {
        self.draw_raise_blend
    }

    /// Sets `draw_raise_blend` safely clamped to `0.0..=1.0` (non-finite inputs map to `1.0` ready).
    pub fn set_draw_raise_blend(&mut self, blend: f32) {
        self.draw_raise_blend = if blend.is_finite() {
            blend.clamp(0.0, 1.0)
        } else {
            1.0
        };
    }

    /// Starts a fresh draw/raise from stowed (`draw_raise_blend = 0.0`; **UNVERIFIED**).
    pub fn begin_draw_raise(&mut self) {
        self.draw_raise_blend = 0.0;
    }

    /// Advances `draw_raise_blend` frame-rate-independently toward `1.0` using the active weapon family's
    /// [`weapon_draw_speed_profile`] (`UNVERIFIED`). NaN/Inf/zero/negative `dt_sec` is safely ignored.
    pub fn step_draw_raise(&mut self, dt_sec: f64) -> f32 {
        if !self.draw_raise_blend.is_finite() {
            self.draw_raise_blend = 1.0;
            return 1.0;
        }
        self.draw_raise_blend = self.draw_raise_blend.clamp(0.0, 1.0);
        if self.draw_raise_blend >= 1.0 || !(dt_sec.is_finite() && dt_sec > 0.0) {
            return self.draw_raise_blend;
        }
        let clamped_dt = dt_sec.min(MAX_CONTINUOUS_FRAME_DT_SECS);
        let profile = weapon_draw_speed_profile(WeaponViewmodelClass::from_family(self.weapon_family));
        let rate = f64::from(profile.raise_rate_per_s.max(0.5));
        let rem = (1.0 - f64::from(self.draw_raise_blend)).max(0.0)
            * ow_core::num::exp_f64(-rate * clamped_dt);
        self.draw_raise_blend = if !rem.is_finite() || rem <= 0.005 {
            1.0
        } else {
            ((1.0 - rem) as f32).clamp(0.0, 1.0)
        };
        self.draw_raise_blend
    }

    /// Evaluates the four-beat procedural [`ReloadCadencePose`] (`dip -> mag-out/pump -> seat -> return`)
    /// when a reload action is active, or `None` when not reloading (`UNVERIFIED` host fallback).
    pub fn reload_cadence_pose(&self) -> Option<ReloadCadencePose> {
        let progress = self.active_reload_progress()?;
        Some(evaluate_reload_cadence_pose(
            WeaponViewmodelClass::from_family(self.weapon_family),
            progress,
        ))
    }

    /// Whether a native `Sight_Idle` clip is bound for the active weapon family while armed.
    pub fn has_native_sight_idle(&self) -> bool {
        !self.unarmed && self.native_extended_clips.sight_idle_for(self.weapon_family).is_some()
    }

    /// Camera-space translation delta `[dx_fwd, dy_right, dz_up]` uu that the active family's native
    /// `Sight_Idle` clip ALREADY applies to the weapon attachment socket (`R_Weapon_Bone + Weapon`
    /// socket when present, matching [`ArmsLayer::ads_reference_weapon_in_camera_space`] and
    /// [`ArmsLayer::compute_placement_for_pose`]) relative to `Idle` at `t = 0`, so rig-level ADS
    /// centering eliminates vertical/lateral socket-rotation drift without double-shifting (`None`
    /// when unarmed or `Sight_Idle` is absent).
    pub fn native_sight_idle_weapon_delta(&self) -> Option<[f32; 3]> {
        if self.unarmed {
            return None;
        }
        let native = self.native_clips.as_ref()?;
        let idle = native.idle_for(self.weapon_family)?;
        let sight = self.native_extended_clips.sight_idle_for(self.weapon_family)?;
        let idle_pose = self.skeleton.sample(idle, 0.0, Wrap::Clamp).ok()?;
        let sight_pose = self
            .skeleton
            .sample(sight, self.native_idle_time, Wrap::Loop)
            .ok()?;
        let (idle_w, sight_w) = match (
            self.weapon_socket_in_camera_space(&idle_pose),
            self.weapon_socket_in_camera_space(&sight_pose),
        ) {
            (Some(iw), Some(sw)) => (iw, sw),
            _ => {
                let bone_idx = self
                    .weapon_socket
                    .as_ref()
                    .and_then(|s| self.mesh.bone_index(&s.bone_name))
                    .or_else(|| {
                        WEAPON_ATTACH_BONES
                            .iter()
                            .find_map(|name| self.mesh.bone_index(name))
                    })?;
                if self.has_native_clips() && !self.unarmed {
                    let bind_cam = self.skeleton.bind_model.get(self.camera_bone)?;
                    if !bind_cam.is_finite() {
                        return None;
                    }
                    let inv_bind = rigid_inverse(bind_cam);
                    (
                        idle_pose.model.get(bone_idx)?.then(&inv_bind),
                        sight_pose.model.get(bone_idx)?.then(&inv_bind),
                    )
                } else {
                    let idle_cam = idle_pose.model.get(self.camera_bone)?;
                    let sight_cam = sight_pose.model.get(self.camera_bone)?;
                    if !(idle_cam.is_finite() && sight_cam.is_finite()) {
                        return None;
                    }
                    (
                        idle_pose.model.get(bone_idx)?.then(&rigid_inverse(idle_cam)),
                        sight_pose.model.get(bone_idx)?.then(&rigid_inverse(sight_cam)),
                    )
                }
            }
        };
        if !(idle_w.is_finite() && sight_w.is_finite()) {
            return None;
        }
        let delta = [
            crate::frame::to_f32(sight_w.translation[0] - idle_w.translation[0]),
            crate::frame::to_f32(sight_w.translation[1] - idle_w.translation[1]),
            crate::frame::to_f32(sight_w.translation[2] - idle_w.translation[2]),
        ];
        delta.iter().all(|c| c.is_finite()).then_some(delta)
    }

    /// Evaluates the weapon attachment socket (`Weapon` on `R_Weapon_Bone`) in camera space (before adding
    /// `PlayerViewOffset + CAMERA_BONE_OFFSET_UU`) for `pose`:
    /// - Weapon-equipped native clips (`has_native_clips() && !unarmed`): anchored via the static bind-pose
    ///   `rigid_inverse(skeleton.bind_model[Camera])` so `Hands_Siren`'s character-space root (`Z = -167 uu`
    ///   below eye) maps cleanly to eye height WITHOUT counter-rotating when clips animate the `Camera` bone.
    /// - Unarmed / procedural / legacy PSA clips: relative to the per-frame posed `Camera` bone via `rigid_inverse(cam)`.
    pub fn weapon_socket_in_camera_space(&self, pose: &Pose) -> Option<Affine> {
        let cam = if self.has_native_clips() && !self.unarmed {
            self.skeleton.bind_model.get(self.camera_bone)?
        } else {
            pose.model.get(self.camera_bone)?
        };
        if !cam.is_finite() {
            return None;
        }
        let base_cam = rigid_inverse(cam);
        if let Some(socket) = self.weapon_socket.as_ref() {
            let relative = socket.placement();
            if let Some(local) = socket_world_affine(
                &self.skeleton,
                pose,
                &base_cam,
                &socket.bone_name,
                &relative,
            ) {
                return Some(local);
            }
            for bone in WEAPON_ATTACH_BONES {
                if let Some(local) =
                    socket_world_affine(&self.skeleton, pose, &base_cam, bone, &relative)
                {
                    return Some(local);
                }
            }
            return None;
        }
        let fallback_local = if self.has_native_clips() {
            Placement::new([0.0; 3], Rotator::new(0, 16384, 0), 1.0, [1.0; 3])
        } else {
            Placement::default()
        };
        for bone in WEAPON_ATTACH_BONES {
            if let Some(local) =
                socket_world_affine(&self.skeleton, pose, &base_cam, bone, &fallback_local)
            {
                return Some(local);
            }
        }
        None
    }

    /// Smooth fade-out weight (`1.0` during Idle/Fire, `1.0 - action_envelope` during Reload/Equip/Melee/Phaselock)
    /// so weapon orientation straightening never fights full-body reload, melee, or Siren cast animations.
    fn alignment_action_fade(&self) -> f64 {
        match self.active_action {
            ArmsAction::Idle | ArmsAction::Fire => 1.0,
            ArmsAction::Reload | ArmsAction::Equip | ArmsAction::Melee => {
                let w = oneshot_envelope(
                    self.native_action_elapsed,
                    self.native_action_duration,
                    self.native_blend_in,
                    self.native_blend_out,
                );
                (1.0 - w).clamp(0.0, 1.0)
            }
            ArmsAction::PhaselockCast | ArmsAction::PhaselockMiss => {
                let w = phaselock_cast_envelope(
                    self.native_action_elapsed,
                    self.native_action_duration,
                    self.native_blend_in,
                    self.native_blend_out,
                );
                (1.0 - w).clamp(0.0, 1.0)
            }
        }
    }

    /// Computes a rigid camera-space rotation pivoted around the resting weapon origin that aligns the cooked
    /// `R_Weapon_Bone` cant ONLY as `ads_blend` blends into ADS:
    /// - Hipfire (`ads_blend <= 1e-4`): returns `None` so native `Hands_Siren` preserves BL2's authentic
    ///   cooked hipfire cant and never levers `L_Upperarm` upward from `R_Weapon_Bone`.
    /// - Full ADS (`ads_blend == 1.0`): samples the active ADS clip (including `Sight_Walk_F` when moving) and
    ///   removes `100%` of yaw, pitch, and roll so weapon barrel `-Y` aligns straight down camera `+X` (`< 0.1°`).
    /// - Reload/Equip/Melee/Phaselock: fades smoothly to identity (`None`) via [`Arms::alignment_action_fade`].
    /// - Keeps Maya's hands rigidly welded to the weapon (0.00 uu detachment). **UNVERIFIED** host calibration.
    fn weapon_alignment_camera_affine(&self, origin_offset: [f32; 3]) -> Option<Affine> {
        if self.unarmed || !self.has_native_clips() {
            return None;
        }
        let ads = f64::from(self.ads_blend.clamp(0.0, 1.0));
        if ads <= 1e-4 {
            return None;
        }
        let fade = self.alignment_action_fade();
        if fade <= 1e-6 {
            return None;
        }
        let native = self.native_clips.as_ref()?;
        let idle = native.idle_for(self.weapon_family)?;
        let hip_locals = self.skeleton.sample(idle, 0.0, Wrap::Clamp).ok()?.locals;
        let walk_w = f64::from(self.walk_blend.clamp(0.0, 1.0));
        let ref_locals = if let Some(sight_idle) =
            self.native_extended_clips.sight_idle_for(self.weapon_family)
        {
            let mut sight_locals = self
                .skeleton
                .sample(sight_idle, self.native_idle_time, Wrap::Loop)
                .ok()?
                .locals;
            if walk_w > 1e-4
                && let Some(sight_walk) = self.native_extended_clips.sight_walk_f_for(self.weapon_family)
                && let Ok(walk_pose) =
                    self.skeleton.sample(sight_walk, self.native_idle_time, Wrap::Loop)
            {
                sight_locals = sight_locals
                    .iter()
                    .zip(walk_pose.locals)
                    .map(|(&s, wk)| blend_local(s, wk, walk_w))
                    .collect();
            }
            hip_locals
                .iter()
                .zip(sight_locals)
                .map(|(&h, s)| blend_local(h, s, ads))
                .collect()
        } else {
            hip_locals
        };
        let ref_pose = self.skeleton.pose_from_locals(ref_locals).ok()?;
        let w_raw = self.weapon_socket_in_camera_space(&ref_pose)?;

        // Extract weapon semantic axes in camera space: Forward = local -Y, Right = local +X, Up = local +Z.
        let f_cur = v3_norm(w_raw.direction([0.0, -1.0, 0.0]))?;
        // Guard against unusual/reversed synthetic rigs (> 60 deg away from +X forward).
        if f_cur[0] < 0.5 {
            return None;
        }
        let r_raw = w_raw.direction([1.0, 0.0, 0.0]);
        let u_raw = w_raw.direction([0.0, 0.0, 1.0]);
        let r_dot_f = v3_dot(r_raw, f_cur);
        let r_ortho = v3_norm([
            r_raw[0] - f_cur[0] * r_dot_f,
            r_raw[1] - f_cur[1] * r_dot_f,
            r_raw[2] - f_cur[2] * r_dot_f,
        ])?;
        let u_ortho = v3_norm(v3_cross(f_cur, r_ortho))?;
        if v3_dot(u_ortho, u_raw) <= 0.0 {
            return None;
        }

        // Row-vector matrix mapping (f_cur, r_ortho, u_ortho) -> (+X, +Y, +Z), blended strictly by `ads`.
        let rows_full = [
            [f_cur[0], r_ortho[0], u_ortho[0]],
            [f_cur[1], r_ortho[1], u_ortho[1]],
            [f_cur[2], r_ortho[2], u_ortho[2]],
        ];
        let q_full = quat_from_rows_shortest(rows_full)?;
        let q_id = [0.0, 0.0, 0.0, 1.0];
        let q_stance = nlerp(q_id, q_full, ads)?;
        let q_final = nlerp(q_id, q_stance, fade)?;

        // Fast-path identity when resting weapon bone already points straight ahead.
        if (1.0 - q_final[3].abs()) < 1e-12 {
            return None;
        }
        let rot_aff = quat_affine(q_final, [0.0; 3])?;
        let pivot = [
            w_raw.translation[0] + f64::from(origin_offset[0]),
            w_raw.translation[1] + f64::from(origin_offset[1]),
            w_raw.translation[2] + f64::from(origin_offset[2]),
        ];
        let to_pivot = Affine {
            rows: Affine::IDENTITY.rows,
            translation: [-pivot[0], -pivot[1], -pivot[2]],
        };
        let from_pivot = Affine {
            rows: Affine::IDENTITY.rows,
            translation: pivot,
        };
        let aligned = to_pivot.then(&rot_aff).then(&from_pivot);
        aligned.is_finite().then_some(aligned)
    }

    /// Synchronizes the cooked unarmed opening intro clip (`ClaptrapIntro`) directly to `elapsed_sec` so callers
    /// (such as `PlayDrawer::snapshot`) can advance the intro clock BEFORE querying
    /// [`Arms::active_intro_camera_delta`] / [`Arms::active_intro_camera_delta_6dof`], eliminating 1-frame
    /// camera-vs-arms lag (**UNVERIFIED** live).
    pub fn sync_unarmed_intro_time(&mut self, elapsed_sec: f32) {
        if !(elapsed_sec.is_finite() && elapsed_sec >= 0.0) {
            return;
        }
        let Some(intro) = self.unarmed_intro.as_ref() else {
            return;
        };
        let duration = clip_duration_secs(intro);
        if !(duration.is_finite() && duration > 0.0) {
            return;
        }
        let t = f64::from(elapsed_sec);
        if self.unarmed && !self.unarmed_intro_played && t < duration {
            self.unarmed_intro_played = true;
            self.native_idle_time = 0.0;
            self.native_transition_from = None;
            self.native_transition_elapsed = 0.0;
            self.native_transition_duration = 0.0;
            self.active_action = ArmsAction::Equip;
            self.active_slot = Some("native_unarmed_intro".to_string());
            self.active_clip = Some(intro.name.clone());
            self.native_action_elapsed = t;
            self.native_action_duration = duration;
            self.native_action_rate = 1.0;
            self.native_blend_in = 0.0;
            self.native_blend_out = UNARMED_INTRO_BLEND_OUT_SECS;
            self.native_unarmed_intro_synced_this_frame = true;
            return;
        }
        if self.unarmed
            && self.active_action == ArmsAction::Equip
            && self.active_slot.as_deref() == Some("native_unarmed_intro")
        {
            if t >= self.native_action_duration {
                self.active_action = ArmsAction::Idle;
                self.active_slot = None;
                self.active_clip = None;
                self.native_action_elapsed = 0.0;
                self.native_action_duration = 0.0;
                self.native_action_rate = 1.0;
                self.native_unarmed_intro_synced_this_frame = false;
            } else {
                self.native_action_elapsed = t;
                self.native_unarmed_intro_synced_this_frame = true;
            }
        }
    }

    /// Duration in seconds of the bound unarmed opening intro clip (`ClaptrapIntro`), if present.
    pub fn unarmed_intro_duration_secs(&self) -> Option<f32> {
        let intro = self.unarmed_intro.as_ref()?;
        let dur = clip_duration_secs(intro);
        (dur.is_finite() && dur > 0.0).then_some(dur as f32)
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
            } else if self.active_action == ArmsAction::Idle
                && ((self.unarmed
                    && self
                        .native_clips
                        .as_ref()
                        .is_some_and(|n| n.unarmed_sprint.is_some()))
                    || (!self.unarmed
                        && self.ads_blend <= 1e-4
                        && self.native_extended_clips.sprint_for(self.weapon_family).is_some()))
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

    /// Whether Maya's arms are currently in the sprint locomotion state.
    pub fn is_sprinting(&self) -> bool {
        self.sprinting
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

    /// Returns `(active_action, elapsed_sec, duration_sec)` for the currently playing first-person arms action
    /// (`(ArmsAction::Idle, 0.0, 0.0)` when idle or when unarmed suppresses weapon actions), so
    /// [`crate::viewmodel::LoadoutVisuals::sync_action_animation`] can sample synchronized cooked weapon bone
    /// clips in lockstep with Maya's arms.
    pub fn active_action_anim_state(&self) -> (ArmsAction, f64, f64) {
        if self.active_action == ArmsAction::Idle
            || (self.unarmed && matches!(self.active_action, ArmsAction::Fire | ArmsAction::Reload))
        {
            return (ArmsAction::Idle, 0.0, 0.0);
        }
        let (elapsed, duration) = if self.native_clips.is_some() {
            (self.native_action_elapsed, self.native_action_duration)
        } else if self.procedural {
            (self.proc_action_elapsed, self.proc_action_duration)
        } else {
            (self.tree_action_elapsed, self.tree_action_duration)
        };
        let clean_elapsed = if elapsed.is_finite() && elapsed >= 0.0 {
            elapsed
        } else {
            0.0
        };
        let clean_duration = if duration.is_finite() && duration > 0.0 {
            duration
        } else {
            0.0
        };
        (self.active_action, clean_elapsed, clean_duration)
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
                self.native_action_rate = 1.0;
                self.active_reload_use_fast = false;
                return Ok(self.active_action());
            }
            let mut action_rate = 1.0_f64;
            let mut chosen_reload_mfr: Option<String> = None;
            let mut chosen_reload_fast = false;
            let (clip_name, duration, blend_in, blend_out, slot_label) = match action {
                ArmsAction::Idle => return Ok(self.active_action()),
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
                ArmsAction::Reload => {
                    let chosen = self
                        .native_extended_clips
                        .reload_for_manufacturer(
                            self.weapon_family,
                            self.weapon_manufacturer.as_deref(),
                            self.reload_duration_secs,
                        )
                        .or_else(|| native.reload_for(self.weapon_family).map(|c| (c, false)));
                    match chosen {
                        Some((c, used_fast)) => {
                            let raw_dur = clip_duration_secs(c);
                            let (rate, effective_dur) = match self.reload_duration_secs {
                                Some(target) if target.is_finite() && target > 0.0 && raw_dur > 0.0 => {
                                    let r = (raw_dur / target)
                                        .clamp(NATIVE_RELOAD_MIN_RATE, NATIVE_RELOAD_MAX_RATE);
                                    (r, raw_dur / r)
                                }
                                _ => (1.0, raw_dur),
                            };
                            action_rate = rate;
                            chosen_reload_mfr = self.weapon_manufacturer.clone();
                            chosen_reload_fast = used_fast;
                            let bi = 0.10_f64.min(effective_dur * 0.2);
                            let bo = 0.12_f64.min(effective_dur * 0.2);
                            (c.name.clone(), effective_dur, bi, bo, "native_reload")
                        }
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
                    }
                }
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
            } else if self.active_action != ArmsAction::Idle
                && self.active_action != action
                && let Some(prev) = self.native_last_locals.clone()
            {
                // Smoothly cross-fade when interrupting one active action with another (e.g.
                // Reload -> Melee/Equip/Fire) so arms never pop on frame 0 (UNVERIFIED).
                self.native_transition_from = Some(prev);
                self.native_transition_elapsed = 0.0;
                self.native_transition_duration = 0.05;
            }
            self.active_action = action;
            self.active_slot = Some(slot_label.to_string());
            self.active_clip = Some(clip_name);
            self.native_action_elapsed = 0.0;
            self.native_action_duration = duration;
            self.native_action_rate = action_rate;
            self.active_reload_manufacturer = chosen_reload_mfr;
            self.active_reload_use_fast = chosen_reload_fast;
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
                ArmsAction::Reload => self.reload_duration_secs.unwrap_or(1.25),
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

    /// Graceful fallback wrapper around [`Arms::trigger_action`] for `--play` callers:
    /// - When the requested clip/slot is present, starts it identically to [`Arms::trigger_action`]
    ///   and returns `degraded_to_fallback: false`.
    /// - When an optional weapon/arms clip is absent (`ArmsActionError::MissingClip`), degrades
    ///   cleanly to a timed idle/generic action state (so reload cadence, Phaselock hand-FX timing,
    ///   and weapon bone fallback keep running without aborting gameplay) with an explicit
    ///   diagnostic string (**UNVERIFIED** host fallback).
    /// - When an AnimTree slot or binding fails, preserves the current valid pose and reports
    ///   `degraded_to_fallback: true` with the diagnostic string.
    pub fn trigger_action_or_fallback(&mut self, action: ArmsAction) -> ArmsActionFallbackOutcome {
        match self.trigger_action(action) {
            Ok(active) => ArmsActionFallbackOutcome {
                active,
                degraded_to_fallback: false,
                diagnostic: None,
            },
            Err(err) => {
                let diag = err.to_string();
                if self.native_clips.is_some()
                    && matches!(err, ArmsActionError::MissingClip { .. })
                    && action != ArmsAction::Idle
                    && !(self.unarmed && matches!(action, ArmsAction::Fire | ArmsAction::Reload))
                {
                    let fallback_dur = match action {
                        ArmsAction::Idle => 0.0,
                        ArmsAction::Fire => 0.14,
                        ArmsAction::Reload => self.reload_duration_secs.unwrap_or(1.25),
                        ArmsAction::Equip => 0.35,
                        ArmsAction::Melee => 0.55,
                        ArmsAction::PhaselockCast => PHASELOCK_CAST_CLIP_DURATION_SECS,
                        ArmsAction::PhaselockMiss => PHASELOCK_MISS_CLIP_DURATION_SECS,
                    };
                    if fallback_dur.is_finite() && fallback_dur > 0.0 {
                        if self.active_action != ArmsAction::Idle
                            && self.active_action != action
                            && let Some(prev) = self.native_last_locals.clone()
                        {
                            self.native_transition_from = Some(prev);
                            self.native_transition_elapsed = 0.0;
                            self.native_transition_duration = if matches!(
                                action,
                                ArmsAction::PhaselockCast | ArmsAction::PhaselockMiss
                            ) {
                                PHASELOCK_INTERRUPT_CROSSFADE_SECS
                            } else {
                                0.05
                            };
                        }
                        self.active_action = action;
                        self.active_slot = Some("fallback_generic".to_string());
                        self.active_clip = Some(format!("fallback_{}", action.label()));
                        self.native_action_elapsed = 0.0;
                        self.native_action_duration = fallback_dur;
                        self.native_action_rate = 1.0;
                        self.active_reload_manufacturer = self.weapon_manufacturer.clone();
                        self.active_reload_use_fast = false;
                        self.native_blend_in = 0.06_f64.min(fallback_dur * 0.2);
                        self.native_blend_out = 0.08_f64.min(fallback_dur * 0.2);
                    }
                }
                ArmsActionFallbackOutcome {
                    active: self.active_action(),
                    degraded_to_fallback: true,
                    diagnostic: Some(diag),
                }
            }
        }
    }

    /// Graceful fallback wrapper around [`Arms::trigger_reload_with_duration`] that never aborts
    /// reload playback when a weapon family lacks a cooked reload clip (**UNVERIFIED** host fallback).
    pub fn trigger_reload_or_fallback(&mut self, duration_secs: f32) -> ArmsActionFallbackOutcome {
        let prev = self.reload_duration_secs;
        if duration_secs.is_finite() && duration_secs > 0.0 {
            self.reload_duration_secs = Some(f64::from(duration_secs));
        }
        let outcome = self.trigger_action_or_fallback(ArmsAction::Reload);
        self.reload_duration_secs = prev;
        outcome
    }

    /// Advances the arms animation smoothly by a continuous frame delta `dt_sec` (clamped to
    /// [`MAX_CONTINUOUS_FRAME_DT_SECS`] on huge hitches), eliminating 60 Hz step-quantization
    /// viewmodel judder on 144/240/360+ Hz displays while respecting [`Self::sync_unarmed_intro_time`]
    /// so wake-up hands advance at true 1× speed without double-advancing.
    pub fn advance_dt(&mut self, dt_sec: f64) -> Result<Pose, String> {
        if !dt_sec.is_finite() || dt_sec < 0.0 {
            return Err(EvalError::BadStep.to_string());
        }
        let clamped_dt = dt_sec.min(MAX_CONTINUOUS_FRAME_DT_SECS);
        if self.draw_raise_blend < 1.0 {
            self.step_draw_raise(clamped_dt);
        }
        if self.native_clips.is_some() || self.procedural {
            return self.advance_steps_inner(1, clamped_dt);
        }
        // AnimTree mode: subdivide large frames into <= 1/60 s chunks and tick the exact
        // continuous remainder so high-refresh frames advance smoothly every single render tick.
        let max_chunk = crate::play::step_seconds();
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
        let mut rem = clamped_dt;
        let max_iters = MAX_POSE_STEPS.max(1);
        if max_chunk.is_finite() && max_chunk > 0.0 {
            let mut iters = 0u32;
            while rem > 1e-9 && iters < max_iters {
                let chunk = rem.min(max_chunk);
                if let Err(e) = d.tick(chunk) {
                    self.state = saved;
                    return Err(e.to_string());
                }
                rem -= chunk;
                iters = iters.saturating_add(1);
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
            self.tree_action_elapsed += clamped_dt;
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
        d.log.notifies.clear();
        self.state = Some(d.into_state());
        self.skeleton
            .pose_from_locals(locals)
            .map_err(|e| e.to_string())
    }

    /// Ticks the tree `steps` times by `step` seconds and returns the pose.
    /// Automatically returns [`Arms::action`] to [`ArmsAction::Idle`] when an active action clip finishes.
    pub fn advance_steps(&mut self, steps: u32, step: f64) -> Result<Pose, String> {
        self.advance_steps_inner(steps, step)
    }

    fn advance_steps_inner(&mut self, steps: u32, step: f64) -> Result<Pose, String> {
        if !step.is_finite() || step < 0.0 {
            return Err(EvalError::BadStep.to_string());
        }
        if self.native_clips.is_some() {
            let dt = f64::from(steps) * step;
            if !dt.is_finite() {
                return Err(EvalError::BadStep.to_string());
            }
            self.native_idle_time = if (self.native_idle_time + dt).is_finite() {
                self.native_idle_time + dt
            } else {
                0.0
            };
            if self.native_transition_from.is_some() {
                self.native_transition_elapsed += dt;
                if !self.native_transition_elapsed.is_finite()
                    || !self.native_transition_duration.is_finite()
                    || self.native_transition_elapsed >= self.native_transition_duration
                {
                    self.native_transition_from = None;
                    self.native_transition_elapsed = 0.0;
                    self.native_transition_duration = 0.0;
                }
            }
            let intro_synced = self.active_slot.as_deref() == Some("native_unarmed_intro")
                && self.native_unarmed_intro_synced_this_frame;
            self.native_unarmed_intro_synced_this_frame = false;
            if self.active_action != ArmsAction::Idle && !intro_synced {
                self.native_action_elapsed += dt;
                if !self.native_action_elapsed.is_finite()
                    || !self.native_action_duration.is_finite()
                    || self.native_action_elapsed >= self.native_action_duration
                {
                    self.active_action = ArmsAction::Idle;
                    self.active_slot = None;
                    self.active_clip = None;
                    self.native_action_elapsed = 0.0;
                    self.native_action_duration = 0.0;
                    self.native_action_rate = 1.0;
                    self.active_reload_use_fast = false;
                }
            }
            if let Some(native) = self.native_clips.as_ref() {
                let idle_clip = if self.unarmed {
                if self.sprinting {
                    native.unarmed_sprint.as_ref().or(native.unarmed_idle.as_ref())
                } else {
                    native.unarmed_idle.as_ref()
                }
            } else if self.sprinting && self.ads_blend <= 1e-4 {
                self.native_extended_clips
                    .sprint_for(self.weapon_family)
                    .or_else(|| native.idle_for(self.weapon_family))
            } else {
                native.idle_for(self.weapon_family)
            };
            let hip_base = match idle_clip {
                Some(idle_clip) => self
                    .skeleton
                    .sample(idle_clip, self.native_idle_time, Wrap::Loop)
                    .map_err(|e| e.to_string())?
                    .locals,
                None => self.skeleton.bind.clone(),
            };
            // Smoothly blend native `Sight_Idle` / `Sight_Walk_F` clips into the armed upper-body/locomotion pose
            // by `self.ads_blend` (and `self.walk_blend` while moving in ADS; **UNVERIFIED** live).
            let base = if !self.unarmed
                && self.ads_blend > 1e-4
                && let Some(sight_idle) = self.native_extended_clips.sight_idle_for(self.weapon_family)
            {
                let mut sight_locals = self
                    .skeleton
                    .sample(sight_idle, self.native_idle_time, Wrap::Loop)
                    .map_err(|e| e.to_string())?
                    .locals;
                if self.walk_blend > 1e-4
                    && let Some(sight_walk) = self.native_extended_clips.sight_walk_f_for(self.weapon_family)
                {
                    let walk_locals = self
                        .skeleton
                        .sample(sight_walk, self.native_idle_time, Wrap::Loop)
                        .map_err(|e| e.to_string())?
                        .locals;
                    let walk_w = f64::from(self.walk_blend);
                    sight_locals = sight_locals
                        .iter()
                        .zip(walk_locals)
                        .map(|(&s, wk)| blend_local(s, wk, walk_w))
                        .collect();
                }
                let ads_w = f64::from(self.ads_blend);
                hip_base
                    .iter()
                    .zip(sight_locals)
                    .map(|(&hip, sight)| blend_local(hip, sight, ads_w))
                    .collect()
            } else {
                hip_base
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
                    let reload_clip = self
                        .native_extended_clips
                        .reload_exact(
                            self.weapon_family,
                            self.active_reload_manufacturer.as_deref(),
                            self.active_reload_use_fast,
                        )
                        .or_else(|| native.reload_for(self.weapon_family));
                    match reload_clip {
                        Some(clip) if w > 1e-6 => {
                            let raw_dur = clip_duration_secs(clip);
                            let rate = if self.native_action_rate.is_finite()
                                && self.native_action_rate > 0.0
                            {
                                self.native_action_rate
                            } else {
                                1.0
                            };
                            let sample_t = (self.native_action_elapsed * rate)
                                .clamp(0.0, raw_dur.max(0.0));
                            let act = self
                                .skeleton
                                .sample(clip, sample_t, Wrap::Clamp)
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
        }
        if self.procedural {
            let dt = f64::from(steps) * step;
            if !dt.is_finite() {
                return Err(EvalError::BadStep.to_string());
            }
            self.proc_time = if (self.proc_time + dt).is_finite() {
                self.proc_time + dt
            } else {
                0.0
            };
            if self.active_action != ArmsAction::Idle {
                self.proc_action_elapsed += dt;
                if !self.proc_action_elapsed.is_finite()
                    || !self.proc_action_duration.is_finite()
                    || self.proc_action_elapsed >= self.proc_action_duration
                {
                    self.active_action = ArmsAction::Idle;
                    self.active_slot = None;
                    self.active_clip = None;
                    self.proc_action_elapsed = 0.0;
                    self.proc_action_duration = 0.0;
                }
            }
            let progress = if self.proc_action_duration.is_finite() && self.proc_action_duration > 0.0 {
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

    /// Computes the posed `Camera` bone's full 6-DOF displacement `([dX, dY, dZ], Rotator(dPitch, dYaw, dRoll))`
    /// relative to the `ClaptrapIntro` clip's own standing end pose (`t = clip_duration`, key `k = 643`, eliminating
    /// static pitch bias against `unarmed_idle` frame 0), with smooth 1.0 s blend-out at the end of the clip.
    ///
    /// For degenerate constant-frame synthetic clips where start/mid/end `Camera` bone transforms are identical,
    /// `force_end_pose_reference == false` falls back to `unarmed_idle(0)` / bind pose for backward compatibility.
    fn compute_intro_camera_delta(&self, force_end_pose_reference: bool) -> Option<([f32; 3], Rotator)> {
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
        let end_pose = self
            .skeleton
            .sample(intro, self.native_action_duration, Wrap::Clamp)
            .ok()?;
        let end_cam = end_pose.model.get(self.camera_bone)?;
        if !end_cam.is_finite() {
            return None;
        }
        let use_end_pose = if force_end_pose_reference {
            true
        } else {
            let start_pose = self.skeleton.sample(intro, 0.0, Wrap::Clamp).ok()?;
            let mid_pose = self
                .skeleton
                .sample(intro, self.native_action_duration * 0.5, Wrap::Clamp)
                .ok()?;
            let differs = |p: &Pose| -> bool {
                let Some(c) = p.model.get(self.camera_bone) else {
                    return false;
                };
                if !c.is_finite() {
                    return false;
                }
                let dt = (0..3).any(|k| (c.translation[k] - end_cam.translation[k]).abs() > 1e-3);
                let dr = (0..3)
                    .any(|i| (0..3).any(|j| (c.rows[i][j] - end_cam.rows[i][j]).abs() > 1e-4));
                dt || dr
            };
            differs(&start_pose) || differs(&mid_pose)
        };
        // Avoid double tail blend-out: when referencing the clip's own standing `end_pose`, the
        // clip's `Camera` track already converges smoothly to 0 at `t = duration` and callers
        // apply a single `UNARMED_INTRO_BLEND_OUT_SECS` tail envelope (only constant-frame
        // fallback clips with `!use_end_pose` need `oneshot_envelope` here).
        let w = if use_end_pose {
            1.0
        } else {
            oneshot_envelope(
                self.native_action_elapsed,
                self.native_action_duration,
                self.native_blend_in,
                self.native_blend_out,
            )
        };
        if !(w.is_finite() && w > 0.0) {
            return None;
        }
        let rest_locals = if use_end_pose {
            end_pose.locals
        } else {
            self.native_clips
                .as_ref()
                .and_then(|n| n.unarmed_idle.as_ref())
                .and_then(|idle| self.skeleton.sample(idle, 0.0, Wrap::Clamp).ok())
                .map(|p| p.locals)
                .unwrap_or_else(|| self.skeleton.bind.clone())
        };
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
        let inv_rest = rigid_inverse(rest_cam);
        let delta_rot_affine = cur_cam.then(&inv_rest);
        if !delta_rot_affine.is_finite() {
            return None;
        }
        // Express pure model-space `Camera` displacement `(t_cur - t_rest)` directly in `rest_cam`'s
        // orthonormal basis (`(t_cur - t_rest) * R_rest^T`), so standing `Camera` height (~144-167 uu
        // above `Root`) is never rotated by `cur_cam`'s pitched/rolled lying orientation and avoids
        // subtracting two large rotated height vectors near clip end.
        let disp_model = [
            cur_cam.translation[0] - rest_cam.translation[0],
            cur_cam.translation[1] - rest_cam.translation[1],
            cur_cam.translation[2] - rest_cam.translation[2],
        ];
        let disp_rest = inv_rest.direction(disp_model);
        let delta_pos = [
            crate::frame::to_f32(disp_rest[0]),
            crate::frame::to_f32(disp_rest[1]),
            crate::frame::to_f32(disp_rest[2]),
        ];
        if !delta_pos.iter().all(|c| c.is_finite()) {
            return None;
        }
        let raw_rot = crate::frame::rotator_from_engine(&delta_rot_affine.to_engine())?;
        let delta_rot = Rotator::new(
            horizon_limit_intro_camera_pitch(raw_rot.pitch),
            raw_rot.yaw,
            raw_rot.roll,
        );
        Some((delta_pos, delta_rot))
    }

    /// Computes the posed `Camera` bone's full 6-DOF displacement `([dX, dY, dZ], Rotator(dPitch, dYaw, dRoll))`
    /// relative to the `ClaptrapIntro` clip's standing end pose (`t = clip_duration`) while the cooked unarmed
    /// opening intro clip is actively playing (`None` once finished or cancelled, strictly finite-guarded;
    /// **UNVERIFIED** sign/scale until live verified in `Borderlands2.exe`).
    pub fn active_intro_camera_delta(&self) -> Option<([f32; 3], Rotator)> {
        self.compute_intro_camera_delta(false)
    }

    /// Computes the posed `Camera` bone's full 6-DOF displacement `([dX, dY, dZ], Rotator(dPitch, dYaw, dRoll))`
    /// strictly relative to the intro clip's standing end pose (`t = clip_duration`, key `k = 643`) with smooth
    /// 1.0 s blend-out at clip end (**UNVERIFIED** live).
    pub fn active_intro_camera_delta_6dof(&self) -> Option<([f32; 3], Rotator)> {
        self.compute_intro_camera_delta(true)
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
    /// Camera-space weapon/arms feel offset `(pos_uu, [pitch, yaw, roll]_rad)` from `PlayWorld` (`WeaponFeel` +
    /// single ADS-damped `ViewModelSway`).
    feel_offset: ([f32; 3], [f32; 3]),
    /// Retained for API compatibility (`viewmodel_sway` / `viewmodel_sway_mut`); NOT stepped or added in
    /// [`ArmsLayer::encode`] because `PlayWorld` owns the single ADS-damped `ViewModelSway` baked into `feel_offset`.
    viewmodel_sway: ViewModelSway,
    /// Last evaluated pose and world placement, retained for rigid bone attachment (`weapon_attachment`).
    last_pose: Option<Pose>,
    last_placement: Option<Affine>,
    /// Last view-projection matrix used to draw the arms (`ForegroundFOV` + `ARMS_NEAR`).
    last_view_proj: Option<Mat4>,
    /// The palette of the last frame, its allocation reused.
    palette: Vec<Mat4>,
    gpu: Option<SkinnedMesh>,
    /// Eye-anchored directional sun shadow matrix and parameters (`[strength, bias, inv_dim, active]`).
    directional_shadow: (Mat4, [f32; 4]),
    /// True once a live directional sun shadow map has been bound on `self.gpu`.
    directional_shadow_map_bound: bool,
    /// Last GPU emissive scale multiplier uploaded onto Maya's first-person arms `SkinnedMesh`.
    last_emissive_scale: f32,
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
            last_pose: None,
            last_placement: None,
            last_view_proj: None,
            palette: Vec::new(),
            gpu: None,
            directional_shadow: (Mat4::IDENTITY, [0.0; 4]),
            directional_shadow_map_bound: false,
            last_emissive_scale: 1.0,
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
            None => player_view_offset_for_weapon(
                self.arms.weapon_family(),
                self.arms.weapon_manufacturer(),
            ),
        }
    }

    /// Combined camera-space arms origin offset (`PlayerViewOffset + CAMERA_BONE_OFFSET_UU`) applied to native clips.
    pub fn effective_arms_origin_offset(&self) -> [f32; 3] {
        arms_origin_offset_for_weapon(
            self.arms.weapon_family(),
            self.arms.weapon_manufacturer(),
            self.arms.is_unarmed(),
            self.player_view_offset_override,
        )
    }

    /// Smooth camera-space framing lift `[dx_fwd, dy_right, dz_up]` uu during [`ArmsAction::Reload`]
    /// (zero `[0.0; 3]` on native `Hands_Siren` clips and when unarmed because BL2's cooked `Reload_*`
    /// clips already frame the tilted weapon and magazine swap at `PlayerViewOffset`;
    /// **UNVERIFIED** host framing calibration).
    pub fn active_reload_framing_lift(&self) -> [f32; 3] {
        if self.arms.is_unarmed() || self.arms.has_native_clips() {
            return [0.0; 3];
        }
        let ads_damp = (1.0 - self.arms.ads_blend()).clamp(0.0, 1.0);
        if ads_damp <= 1e-6 {
            return [0.0; 3];
        }
        match self.arms.active_reload_progress() {
            Some(frac) => {
                let raw = reload_framing_lift_offset(frac);
                [raw[0] * ads_damp, raw[1] * ads_damp, raw[2] * ads_damp]
            }
            None => [0.0; 3],
        }
    }

    /// Combined camera-space `(pos_uu, [pitch, yaw, roll]_rad)` offset applied by [`ArmsLayer::encode`]:
    /// `origin_offset + reload_framing_lift + self.feel_offset` (NO duplicate undamped `ViewModelSway`;
    /// `PlayWorld` owns the single ADS-damped sway baked into `feel_offset`).
    pub fn combined_camera_offset(&self) -> ([f32; 3], [f32; 3]) {
        let origin_offset = if self.arms.has_native_clips() || self.player_view_offset_override.is_some()
        {
            self.effective_arms_origin_offset()
        } else {
            [0.0; 3]
        };
        let reload_lift = self.active_reload_framing_lift();
        let clean = |v: f32| if v.is_finite() { v } else { 0.0 };
        let feel_rot = self.guarded_feel_rot(self.feel_offset.1);
        (
            [
                origin_offset[0] + reload_lift[0] + clean(self.feel_offset.0[0]),
                origin_offset[1] + reload_lift[1] + clean(self.feel_offset.0[1]),
                origin_offset[2] + reload_lift[2] + clean(self.feel_offset.0[2]),
            ],
            feel_rot,
        )
    }

    /// Returns `true` when these arms are currently ADS-driven (`ads_blend > 1e-4` while idle or
    /// firing) and therefore allowed to apply coaxial sight-alignment pitch below
    /// [`NATIVE_ARMS_MIN_NON_ADS_FEEL_PITCH_RAD`].
    fn is_ads_driven_for_feel(&self) -> bool {
        self.arms.ads_blend() > 1e-4
            && matches!(self.arms.action(), ArmsAction::Idle | ArmsAction::Fire)
    }

    /// Sanitizes rotational feel `[pitch, yaw, roll]_rad`, tightly clamping non-ADS feel rotation
    /// (`pitch >= -0.10`, `|yaw| <= 0.08`, `|roll| <= 0.08` rad) whenever native `Hands_Siren`
    /// clips are active outside ADS so residual kick/sway can never lever `L_Upperarm`/`R_Upperarm`
    /// into the viewport (**UNVERIFIED** host framing guard).
    fn guarded_feel_rot(&self, rot: [f32; 3]) -> [f32; 3] {
        let clean = |v: f32| if v.is_finite() { v } else { 0.0 };
        let mut pitch = clean(rot[0]);
        let mut yaw = clean(rot[1]);
        let mut roll = clean(rot[2]);
        if self.arms.has_native_clips() && !self.is_ads_driven_for_feel() {
            pitch = pitch.max(NATIVE_ARMS_MIN_NON_ADS_FEEL_PITCH_RAD);
            yaw = yaw.clamp(
                -NATIVE_ARMS_MAX_NON_ADS_FEEL_YAW_RAD,
                NATIVE_ARMS_MAX_NON_ADS_FEEL_YAW_RAD,
            );
            roll = roll.clamp(
                -NATIVE_ARMS_MAX_NON_ADS_FEEL_ROLL_RAD,
                NATIVE_ARMS_MAX_NON_ADS_FEEL_ROLL_RAD,
            );
        }
        [pitch, yaw, roll]
    }

    /// Retained viewmodel look-lead sway accessor for API compatibility (`PlayWorld` owns the single active
    /// ADS-damped `ViewModelSway` baked into `feel_offset`; [`ArmsLayer::encode`] does not step or add this copy).
    pub fn viewmodel_sway(&self) -> &ViewModelSway {
        &self.viewmodel_sway
    }

    /// Retained mutable viewmodel look-lead sway accessor for API compatibility.
    pub fn viewmodel_sway_mut(&mut self) -> &mut ViewModelSway {
        &mut self.viewmodel_sway
    }

    /// Sets the active camera-space feel offset `(pos_uu, [pitch, yaw, roll]_rad)` applied to both the arms and the
    /// attached weapon bone (non-finite components are sanitized to `0.0`, and extreme downward pitch `< -0.10 rad`
    /// is guarded when native `Hands_Siren` clips are active outside ADS; **UNVERIFIED** host approximation).
    pub fn set_feel_offset(&mut self, offset: ([f32; 3], [f32; 3])) {
        let clean = |v: f32| if v.is_finite() { v } else { 0.0 };
        self.feel_offset = (
            [clean(offset.0[0]), clean(offset.0[1]), clean(offset.0[2])],
            self.guarded_feel_rot(offset.1),
        );
    }

    /// Attaches extended per-family native clips (`Sight_Idle`, `Sight_Walk_F`, and per-manufacturer
    /// `Reload_<Manufacturer>` + `_Fast` variants; **UNVERIFIED** live).
    pub fn with_native_extended_clips(mut self, extended: NativeHandsExtendedClips) -> Self {
        self.arms.set_native_extended_clips(extended);
        self
    }

    /// Replaces the extended per-family native sight & per-manufacturer reload clips.
    pub fn set_native_extended_clips(&mut self, extended: NativeHandsExtendedClips) {
        self.arms.set_native_extended_clips(extended);
    }

    /// Read-only access to the extended per-family native sight & per-manufacturer reload clips.
    pub fn native_extended_clips(&self) -> &NativeHandsExtendedClips {
        self.arms.native_extended_clips()
    }

    /// Updates the held weapon family for native `.upk` per-family clips or procedural arm grip stances.
    pub fn set_weapon_family(&mut self, family: WeaponFamily) {
        self.arms.set_weapon_family(family);
    }

    /// Sets the active weapon manufacturer for per-manufacturer `Reload_<Manufacturer>` clip selection and
    /// cooked `PlayerViewOffset` lookup (**UNVERIFIED** live).
    pub fn set_weapon_manufacturer(&mut self, manufacturer: Option<&str>) {
        self.arms.set_weapon_manufacturer(manufacturer);
    }

    /// Canonical lowercase manufacturer key of the active weapon, if configured.
    pub fn weapon_manufacturer(&self) -> Option<&str> {
        self.arms.weapon_manufacturer()
    }

    /// Sets the target reload duration in seconds (`gun.reload_duration`) used to time-scale reload clips.
    pub fn set_reload_duration_secs(&mut self, secs: Option<f32>) {
        self.arms.set_reload_duration_secs(secs);
    }

    /// Configured target reload duration in seconds, if any.
    pub fn reload_duration_secs(&self) -> Option<f32> {
        self.arms.reload_duration_secs()
    }

    /// Triggers [`ArmsAction::Reload`] time-scaled to `duration_secs` using the matching per-manufacturer clip.
    pub fn trigger_reload_with_duration(
        &mut self,
        duration_secs: f32,
    ) -> Result<ActiveArmsAction, ArmsActionError> {
        self.arms.trigger_reload_with_duration(duration_secs)
    }

    /// Alias for [`ArmsLayer::trigger_reload_with_duration`].
    pub fn trigger_reload(&mut self, duration_secs: f32) -> Result<ActiveArmsAction, ArmsActionError> {
        self.arms.trigger_reload(duration_secs)
    }

    /// Normalized progress in `0.0..=1.0` of an active reload clip, or `None` when not reloading.
    pub fn active_reload_progress(&self) -> Option<f32> {
        self.arms.active_reload_progress()
    }

    /// Sets continuous ADS blend in `0.0..=1.0` driving native `Sight_Idle` / `Sight_Walk_F` pose blending.
    pub fn set_ads_blend(&mut self, blend: f32) {
        self.arms.set_ads_blend(blend);
    }

    /// Current continuous ADS blend in `0.0..=1.0`.
    pub fn ads_blend(&self) -> f32 {
        self.arms.ads_blend()
    }

    /// Sets continuous grounded walk blend in `0.0..=1.0` driving `Sight_Idle` -> `Sight_Walk_F` while aiming.
    pub fn set_walk_blend(&mut self, blend: f32) {
        self.arms.set_walk_blend(blend);
    }

    /// Current grounded walk blend in `0.0..=1.0`.
    pub fn walk_blend(&self) -> f32 {
        self.arms.walk_blend()
    }

    /// Current weapon draw/raise blend in `0.0..=1.0` (`0.0 = stowed`, `1.0 = ready`; `UNVERIFIED`).
    pub fn draw_raise_blend(&self) -> f32 {
        self.arms.draw_raise_blend()
    }

    /// Sets `draw_raise_blend` clamped to `0.0..=1.0` (non-finite maps to `1.0`).
    pub fn set_draw_raise_blend(&mut self, blend: f32) {
        self.arms.set_draw_raise_blend(blend);
    }

    /// Starts a fresh draw/raise from stowed (`draw_raise_blend = 0.0`).
    pub fn begin_draw_raise(&mut self) {
        self.arms.begin_draw_raise();
    }

    /// Steps `draw_raise_blend` frame-rate-independently toward `1.0` (`UNVERIFIED`).
    pub fn step_draw_raise(&mut self, dt_sec: f64) -> f32 {
        self.arms.step_draw_raise(dt_sec)
    }

    /// Evaluates the active four-beat procedural [`ReloadCadencePose`], or `None` when not reloading (`UNVERIFIED`).
    pub fn reload_cadence_pose(&self) -> Option<ReloadCadencePose> {
        self.arms.reload_cadence_pose()
    }

    /// Whether a native `Sight_Idle` clip is bound for the active weapon family while armed.
    pub fn has_native_sight_idle(&self) -> bool {
        self.arms.has_native_sight_idle()
    }

    /// Camera-space translation delta that native `Sight_Idle` already applies to `R_Weapon_Bone` relative to `Idle`.
    pub fn native_sight_idle_weapon_delta(&self) -> Option<[f32; 3]> {
        self.arms.native_sight_idle_weapon_delta()
    }

    /// Evaluates the active weapon socket's camera-space [`Affine`] at hip rest (`Idle` `t = 0`) with
    /// ADS origin offset and full barrel-forward alignment (`-Y -> +X`, `+X -> +Y`, `+Z -> +Z`), for
    /// exact cooked `EyeSocket` / iron-sight centering in [`crate::viewmodel::compute_eye_socket_camera_pos_uu`]
    /// (**UNVERIFIED** host calibration).
    pub fn ads_reference_weapon_in_camera_space(&self) -> Option<Affine> {
        if self.arms.is_unarmed() || !self.arms.has_native_clips() {
            return None;
        }
        let idle = self
            .arms
            .native_clips
            .as_ref()?
            .idle_for(self.arms.weapon_family())?;
        let (idle_t, idle_wrap) = if self.arms.has_native_sight_idle() {
            // Keep `Idle(0)` anchor so `ads_reference + native_sight_idle_weapon_delta()` cancels
            // `w_idle(0)` identically to `w_sight(native_idle_time) + origin_offset`.
            (0.0, Wrap::Clamp)
        } else {
            (self.arms.native_idle_time, Wrap::Loop)
        };
        let idle_pose = self.arms.skeleton.sample(idle, idle_t, idle_wrap).ok()?;
        let w_raw = self.arms.weapon_socket_in_camera_space(&idle_pose)?;
        let origin_offset = if self.player_view_offset_override.is_some() {
            self.effective_arms_origin_offset()
        } else {
            arms_origin_offset(self.arms.weapon_family(), false, None)
        };
        let aligned = Affine {
            rows: [
                [0.0, 1.0, 0.0],
                [-1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0],
            ],
            translation: [
                w_raw.translation[0] + f64::from(origin_offset[0]),
                w_raw.translation[1] + f64::from(origin_offset[1]),
                w_raw.translation[2] + f64::from(origin_offset[2]),
            ],
        };
        aligned.is_finite().then_some(aligned)
    }

    /// Toggles Maya's unarmed hands stance (`1st_Person_Unarmed` idle clip; suppresses weapon fire/reload clips).
    pub fn set_unarmed(&mut self, unarmed: bool) {
        self.arms.set_unarmed(unarmed);
    }

    /// Whether Maya's first-person arms are currently in the unarmed stance (`1st_Person_Unarmed`).
    pub fn is_unarmed(&self) -> bool {
        self.arms.is_unarmed()
    }

    /// Updates whether the player is actively sprinting (drives armed `Hands_Siren.Sprint` and unarmed `Sprint`
    /// locomotion clips).
    pub fn set_sprinting(&mut self, sprinting: bool) {
        self.arms.set_sprinting(sprinting);
    }

    /// Whether Maya's first-person arms are currently in the sprint locomotion state.
    pub fn is_sprinting(&self) -> bool {
        self.arms.is_sprinting()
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

    /// Posed `Camera` bone displacement `(pos - rest_pos, relative_rotator)` relative to the intro clip's
    /// standing end pose while the cooked unarmed opening intro clip (`ClaptrapIntro`) is actively playing
    /// (`None` once finished or cancelled, strictly finite-guarded; **UNVERIFIED** sign/scale until live verified).
    pub fn active_intro_camera_delta(&self) -> Option<([f32; 3], Rotator)> {
        self.arms.active_intro_camera_delta()
    }

    /// Full 6-DOF `Camera` bone displacement `([dX, dY, dZ], Rotator(dPitch, dYaw, dRoll))` strictly relative
    /// to the intro clip's standing end pose (`t = clip_duration`, key `k = 643`) with smooth 1.0 s blend-out.
    pub fn active_intro_camera_delta_6dof(&self) -> Option<([f32; 3], Rotator)> {
        self.arms.active_intro_camera_delta_6dof()
    }

    /// Synchronizes the unarmed opening intro clip clock directly to `elapsed_sec` before querying
    /// [`ArmsLayer::active_intro_camera_delta`] / [`ArmsLayer::active_intro_camera_delta_6dof`], eliminating
    /// 1-frame camera-vs-arms lag.
    pub fn sync_unarmed_intro_time(&mut self, elapsed_sec: f32) {
        self.arms.sync_unarmed_intro_time(elapsed_sec);
    }

    /// Duration in seconds of the bound unarmed opening intro clip (`ClaptrapIntro`), if present.
    pub fn unarmed_intro_duration_secs(&self) -> Option<f32> {
        self.arms.unarmed_intro_duration_secs()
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

    /// Computes the current GPU emissive scale multiplier for Maya's first-person arms from her
    /// active `Phaselock_TatooGlow` state (`1.0` when idle or on miss; **UNVERIFIED** live).
    pub fn current_arms_emissive_scale(&self) -> f32 {
        let glow = self
            .phaselock_hand_fx_state()
            .map_or(0.0, |fx| fx.tattoo_glow);
        phaselock_arms_emissive_scale(glow)
    }

    /// Last GPU emissive scale multiplier uploaded onto Maya's first-person arms `SkinnedMesh`
    /// inside [`ArmsLayer::encode`] (baseline `1.0`; **UNVERIFIED** live).
    pub fn last_emissive_scale(&self) -> f32 {
        self.last_emissive_scale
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

    /// Returns `(active_action, elapsed_sec, duration_sec)` for the currently playing first-person arms action
    /// so `drawer.rs` can forward it directly into [`crate::viewmodel::LoadoutVisuals::sync_action_animation`].
    pub fn active_action_anim_state(&self) -> (ArmsAction, f64, f64) {
        self.arms.active_action_anim_state()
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

    /// Graceful fallback wrapper around [`ArmsLayer::trigger_action`] for `--play` callers: missing optional
    /// clips degrade cleanly to a timed idle/generic state with an explicit diagnostic instead of aborting
    /// (**UNVERIFIED** host fallback).
    pub fn trigger_action_or_fallback(&mut self, action: ArmsAction) -> ArmsActionFallbackOutcome {
        self.arms.trigger_action_or_fallback(action)
    }

    /// Graceful fallback wrapper around [`ArmsLayer::trigger_reload_with_duration`] (**UNVERIFIED** host fallback).
    pub fn trigger_reload_or_fallback(&mut self, duration_secs: f32) -> ArmsActionFallbackOutcome {
        self.arms.trigger_reload_or_fallback(duration_secs)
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
        self.directional_shadow_map_bound = false;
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
            self.directional_shadow_map_bound = false;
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
        self.directional_shadow_map_bound = false;
        Ok(())
    }

    /// Whether the GPU [`SkinnedMesh`] backing Maya's first-person arms has been uploaded.
    pub fn is_attached(&self) -> bool {
        self.gpu.is_some()
    }

    /// Uploads merged frame dynamic point/spot lights (static map lamps/fire barrels + transient
    /// muzzle flash / explosion / Phaselock lights) to the arms' GPU light buffer. Returns the
    /// active light count packed (`0` when not yet attached). Invalid/non-finite lights are
    /// sanitized away cleanly without panicking (**UNVERIFIED**).
    pub fn set_dynamic_lights(
        &self,
        queue: &wgpu::Queue,
        lights: &[crate::lighting::DynamicLight],
        max_lights: usize,
    ) -> usize {
        self.gpu
            .as_ref()
            .map_or(0, |gpu| gpu.set_dynamic_lights(queue, lights, max_lights))
    }

    /// Number of active dynamic point/spot lights currently uploaded to the arms' GPU light buffer.
    pub fn dynamic_light_count(&self) -> usize {
        self.gpu.as_ref().map_or(0, SkinnedMesh::dynamic_light_count)
    }

    /// Binds the scene's directional sun shadow depth map and comparison sampler to the arms'
    /// globals bind group (zero GPU allocations after the first bind when the view pointer is
    /// unchanged) and applies any pending eye-anchored directional shadow parameters (**UNVERIFIED**).
    pub fn set_directional_shadow_map(
        &mut self,
        device: &wgpu::Device,
        view: &wgpu::TextureView,
        sampler: &wgpu::Sampler,
    ) {
        if let Some(gpu) = self.gpu.as_mut() {
            gpu.set_directional_shadow_map(device, view, sampler);
            self.directional_shadow_map_bound = true;
            gpu.set_directional_shadow(self.directional_shadow.0, self.directional_shadow.1);
        }
    }

    /// Updates the arms' eye-anchored directional sun shadow lookup from the world frame's
    /// `(shadow_vp, shadow_params)` at `eye`. Degrades safely to `1.0` sunlit when `eye`/inputs
    /// are non-finite or when no directional shadow map has been bound via
    /// [`Self::set_directional_shadow_map`] (**UNVERIFIED**).
    pub fn set_directional_shadow(
        &mut self,
        shadow_vp: Mat4,
        shadow_params: [f32; 4],
        eye: [f32; 3],
    ) {
        let anchored = eye_anchored_viewmodel_shadow(shadow_vp, shadow_params, eye);
        self.directional_shadow = anchored;
        if let Some(gpu) = self.gpu.as_mut() {
            if self.directional_shadow_map_bound {
                gpu.set_directional_shadow(anchored.0, anchored.1);
            } else {
                gpu.set_directional_shadow(Mat4::IDENTITY, [0.0; 4]);
            }
        }
    }

    /// Clears directional sun shadow occlusion on the arms back to `1.0` sunlit fallback.
    pub fn clear_directional_shadow(&mut self) {
        self.directional_shadow = (Mat4::IDENTITY, [0.0; 4]);
        if let Some(gpu) = self.gpu.as_mut() {
            gpu.set_directional_shadow(Mat4::IDENTITY, [0.0; 4]);
        }
    }

    /// Active directional shadow parameters `[strength, bias, inv_dim, active]` currently pushed
    /// to the GPU (`[0.0; 4]` when unbound or cleared).
    pub fn directional_shadow_params(&self) -> [f32; 4] {
        if self.directional_shadow_map_bound {
            self.directional_shadow.1
        } else {
            [0.0; 4]
        }
    }

    /// The snapshot's view and clock. A fly-camera view hides nothing: the arms follow whatever view is drawn.
    pub fn snapshot(&mut self, view: Option<ViewPose>, sim_time: Duration) {
        if view.is_some() {
            self.view = view;
        }
        self.sim_time = sim_time;
    }

    /// Continuous frame `dt` (seconds, clamped to [`MAX_CONTINUOUS_FRAME_DT_SECS`]) due since the
    /// last draw so high-refresh displays (144/240/360+ Hz) animate silky-smooth every frame
    /// without 60 Hz step quantization.
    fn frame_dt_due(&mut self) -> f64 {
        let delta = self.sim_time.saturating_sub(self.drawn_at).as_secs_f64();
        self.drawn_at = self.sim_time;
        self.carry = 0.0;
        if delta.is_finite() && delta > 0.0 {
            delta.min(MAX_CONTINUOUS_FRAME_DT_SECS)
        } else {
            0.0
        }
    }

    /// Advances the viewmodel pose directly by continuous frame delta `dt_sec` (safe-clamped).
    pub fn advance_for_render_dt(&mut self, dt_sec: f64) -> Result<Pose, String> {
        self.arms.advance_dt(dt_sec)
    }

    /// First-person arms view-projection for an explicit **vertical** FOV in degrees (`10.0..=120.0`)
    /// with the [`ARMS_NEAR`] (`1.0 uu`) near plane via [`viewmodel_projection_matrix`].
    pub fn view_projection_with_vfov(
        view: &ViewPose,
        size: (u32, u32),
        vfov_deg: f64,
    ) -> Option<Mat4> {
        if !vfov_deg.is_finite() {
            return None;
        }
        let projection = viewmodel_projection_matrix(size, vfov_deg as f32)?;
        Some(projection.mul(&crate::frame::view_matrix(view.eye, view.rotation)?))
    }

    /// First-person arms view-projection for an explicit foreground **horizontal** `FirstPersonMeshFOV` in
    /// degrees (`10.0..=120.0`, e.g. `45.0°` HFOV -> `26.2313°` 16:9 VFOV, strictly decoupled from world sprint
    /// FOV kick) with the [`ARMS_NEAR`] near plane via [`viewmodel_projection_matrix_hfov`].
    pub fn view_projection_with_fov(
        view: &ViewPose,
        size: (u32, u32),
        hfov_deg: f64,
    ) -> Option<Mat4> {
        if !hfov_deg.is_finite() {
            return None;
        }
        let projection = viewmodel_projection_matrix_hfov(size, hfov_deg as f32)?;
        Some(projection.mul(&crate::frame::view_matrix(view.eye, view.rotation)?))
    }

    /// The arms' default view-projection: `45.0°` horizontal `FirstPersonMeshFOV` (`26.2313°` 16:9 VFOV,
    /// [`DEFAULT_FOREGROUND_FOV_DEG`]) with the [`ARMS_NEAR`] plane. `None` for a zero size or an invalid view.
    pub fn view_projection(view: &ViewPose, size: (u32, u32)) -> Option<Mat4> {
        Self::view_projection_with_fov(view, size, f64::from(DEFAULT_FOREGROUND_FOV_DEG))
    }

    /// View-projection matrix for this [`ArmsLayer`]'s active stance (`45°` HFOV Pistol/Shotgun/AR/Sniper/Launcher,
    /// `50°` HFOV SMG, `60°` HFOV Unarmed, or explicit [`ArmsLayer::set_viewmodel_fov_deg`] override) — strictly
    /// decoupled from world sprint FOV kick.
    pub fn active_view_projection(&self, view: &ViewPose, size: (u32, u32)) -> Option<Mat4> {
        Self::view_projection_with_fov(view, size, f64::from(self.effective_viewmodel_fov_deg()))
    }

    /// Computes the world placement [`Affine`] for `pose` seen from `view`, applying:
    /// 1. For weapon-equipped native `Hands_Siren` clips (`has_native_clips() && !is_unarmed()`):
    ///    static bind-pose anchor `rigid_inverse(skeleton.bind_model[Camera])` + `PlayerViewOffset +
    ///    CAMERA_BONE_OFFSET_UU`, which equals BL2's exact constant mesh-to-eye offset `[+40, 0, -167] +
    ///    PlayerViewOffset` (`Root_cam_local = [55, 4, -165]`, `Translation_cam_local = PlayerViewOffset`,
    ///    `Rotation = view.rotation` confirmed in `sprint_viewmodel_truth.json`), WITHOUT per-frame
    ///    `rigid_inverse(pose.model[Camera])` counter-rotating the 47-bone skeleton whenever `Reload_Dahl`,
    ///    `Sprint`, `Melee`, or `Phase_Lock_Lift` animates the `Camera` bone. Unarmed (`ClaptrapIntro`),
    ///    procedural, and legacy PSA clips keep per-frame `rigid_inverse(pose.model[Camera])`.
    /// 2. ADS-only weapon-origin-pivoted straightening from [`Arms::weapon_alignment_camera_affine`]
    ///    (identity in hipfire so BL2's authentic cant is preserved; 100% aligned along `+X` in ADS
    ///    with zero hand detachment).
    /// 3. `self.feel_offset` (pivoted around camera origin `[0, 0, 0]` outside ADS on native arms so
    ///    residual kick/sway never levers `L_Upperarm`/`R_Upperarm` upward; weapon-pivoted in ADS for
    ///    coaxial sight centering).
    ///
    /// **UNVERIFIED** host calibration (`AGENTS.md` rule 7).
    pub fn compute_placement_for_pose(&self, pose: &Pose, view: &ViewPose) -> Option<Affine> {
        let eye = Placement::new(view.eye, view.rotation, 1.0, [1.0; 3]).affine()?;
        let direct_native_armed = self.arms.has_native_clips() && !self.arms.is_unarmed();
        let cam = if direct_native_armed {
            self.arms.skeleton.bind_model.get(self.arms.camera_bone)?
        } else {
            pose.model.get(self.arms.camera_bone)?
        };
        let base_cam = rigid_inverse(cam);
        let base_placement = base_cam.then(&eye);
        if !base_placement.is_finite() {
            return None;
        }

        let base_origin_offset =
            if self.arms.has_native_clips() || self.player_view_offset_override.is_some() {
                let mut off = self.effective_arms_origin_offset();
                let ads = self.arms.ads_blend();
                if !self.arms.is_unarmed()
                    && ads > 1e-4
                    && self.player_view_offset_override.is_none()
                {
                    let fam_off = arms_origin_offset(self.arms.weapon_family(), false, None);
                    let inv_ads = 1.0 - ads;
                    for axis in 0..3 {
                        off[axis] = fam_off[axis] + (off[axis] - fam_off[axis]) * inv_ads;
                    }
                }
                off
            } else {
                [0.0; 3]
            };
        let reload_lift = self.active_reload_framing_lift();
        let origin_offset = [
            base_origin_offset[0] + reload_lift[0],
            base_origin_offset[1] + reload_lift[1],
            base_origin_offset[2] + reload_lift[2],
        ];

        let align_aff = self.arms.weapon_alignment_camera_affine(origin_offset);
        let feel_rot = self.guarded_feel_rot(self.feel_offset.1);
        let has_origin = origin_offset != [0.0; 3];
        let has_feel = self.feel_offset.0 != [0.0; 3] || feel_rot != [0.0; 3];

        if !has_origin && align_aff.is_none() && !has_feel {
            return Some(base_placement);
        }

        let mut cam_space = base_cam;
        if has_origin {
            let origin_aff = Affine {
                rows: Affine::IDENTITY.rows,
                translation: origin_offset.map(f64::from),
            };
            cam_space = cam_space.then(&origin_aff);
        }
        if let Some(align) = align_aff {
            cam_space = cam_space.then(&align);
        }
        if has_feel
            && self.feel_offset.0.iter().all(|c| c.is_finite())
            && feel_rot.iter().all(|c| c.is_finite())
        {
            let has_feel_rot = feel_rot.iter().any(|&a| a.abs() > 1e-6);
            let pivot_on_weapon = !self.arms.has_native_clips() || self.is_ads_driven_for_feel();
            let feel_aff = if has_feel_rot && pivot_on_weapon {
                // Pivot rotational feel around the weapon's bone/socket in camera space (or fallback grip origin)
                // during ADS coaxial alignment or on procedural/legacy rigs (**UNVERIFIED** host calibration).
                let pivot = self
                    .arms
                    .weapon_socket_in_camera_space(pose)
                    .map(|mut w_cam| {
                        if has_origin {
                            let origin_aff = Affine {
                                rows: Affine::IDENTITY.rows,
                                translation: origin_offset.map(f64::from),
                            };
                            w_cam = w_cam.then(&origin_aff);
                        }
                        if let Some(align) = align_aff {
                            w_cam = w_cam.then(&align);
                        }
                        w_cam.translation
                    })
                    .filter(|t| t.iter().all(|c| c.is_finite()))
                    .unwrap_or(FALLBACK_FEEL_PIVOT_CAM_UU);
                let rot_only = feel_local_affine([0.0; 3], feel_rot);
                let to_pivot = Affine {
                    rows: Affine::IDENTITY.rows,
                    translation: [-pivot[0], -pivot[1], -pivot[2]],
                };
                let from_pivot = Affine {
                    rows: Affine::IDENTITY.rows,
                    translation: [
                        pivot[0] + f64::from(self.feel_offset.0[0]),
                        pivot[1] + f64::from(self.feel_offset.0[1]),
                        pivot[2] + f64::from(self.feel_offset.0[2]),
                    ],
                };
                to_pivot.then(&rot_only).then(&from_pivot)
            } else {
                // Non-ADS native arms (and zero-rotation feel): pivot around camera/origin `[0, 0, 0]`
                // so residual kick/sway never levers L_Upperarm/R_Upperarm upward from 44 uu forward.
                feel_local_affine(self.feel_offset.0, feel_rot)
            };
            cam_space = cam_space.then(&feel_aff);
        }
        let shifted = cam_space.then(&eye);
        if shifted.is_finite() {
            Some(shifted)
        } else {
            Some(base_placement)
        }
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
        let dt = self.frame_dt_due();

        let pose = self.arms.advance_dt(dt)?;
        // `PlayWorld` owns the single ADS-damped `ViewModelSway` and bakes it into `Snapshot::weapon_feel_offset`
        // -> `self.feel_offset`. Do NOT step or add a second undamped `ViewModelSway` here.
        let placement = self
            .compute_placement_for_pose(&pose, &view)
            .ok_or("the arms' placement is not finite")?;
        let view_proj = self
            .active_view_projection(&view, size)
            .ok_or("the arms' view matrices are not finite")?;
        self.arms.palette_into(&pose, &mut self.palette);
        self.last_pose = Some(pose);
        self.last_placement = Some(placement);
        self.last_view_proj = Some(view_proj);
        let emissive_scale = self.current_arms_emissive_scale();
        self.last_emissive_scale = emissive_scale;
        let gpu = self.gpu.as_mut().ok_or("the arms are not attached")?;
        gpu.set_emissive_scale(emissive_scale);
        gpu.skin(queue, encoder, &self.palette, &placement.to_engine())?;
        gpu.draw(device, queue, encoder, target, size, &view_proj, lighting);
        Ok(())
    }
}

/// Adds `delta` seconds to `carry` and takes the whole `step`s out of it: their count, at most [`MAX_POSE_STEPS`]
/// (steps past that are dropped with the carry). The carry is left in `0..step`, also after a huge jump, where
/// `carry - whole * step` could round to a value outside it.
pub fn whole_steps(carry: &mut f64, delta: f64, step: f64) -> u32 {
    if !carry.is_finite() || *carry < 0.0 {
        *carry = 0.0;
    }
    if !(step.is_finite() && step > 0.0) {
        return 0;
    }
    if delta.is_finite() && delta > 0.0 {
        let next = *carry + delta;
        if next.is_finite() {
            *carry = next;
        } else {
            *carry = 0.0;
            return MAX_POSE_STEPS;
        }
    }
    let whole = (*carry / step).floor();
    if !whole.is_finite() {
        *carry = 0.0;
        return MAX_POSE_STEPS;
    }
    if whole < 1.0 {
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

    #[test]
    fn native_reload_scales_playback_duration_to_weapon_reload_time() {
        let id = [0.0f32, 0.0, 0.0, 1.0];
        let mesh = SkeletalMesh::new(
            vec![
                Bone::new("Camera", None, BoneTransform::new(id, [0.0; 3])),
                Bone::new("R_Weapon_Bone", Some(0), BoneTransform::new(id, [20.0, 8.0, -4.0])),
            ],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
        );
        let skeleton = Skeleton::new(&mesh).expect("skeleton");
        // Synthetic 4.367 s Dahl SMG reload clip (131 frames @ 30 fps) moving R_Weapon_Bone X linearly 20 -> 60.
        let make_ramp_clip = |name: &str, frames: usize, end_x: f32| -> BoundClip {
            let cam = vec![BoneTransform::new(id, [0.0; 3]); frames];
            let weap = (0..frames)
                .map(|i| {
                    let u = if frames > 1 { i as f32 / (frames - 1) as f32 } else { 1.0 };
                    BoneTransform::new(id, [20.0 + (end_x - 20.0) * u, 8.0, -4.0])
                })
                .collect();
            BoundClip::new(name, 30.0, frames, vec![Some(cam), Some(weap)])
        };
        let make_const_clip = |name: &str, pos: [f32; 3]| -> BoundClip {
            BoundClip::new(
                name,
                30.0,
                4,
                vec![
                    Some(vec![BoneTransform::new(id, [0.0; 3]); 4]),
                    Some(vec![BoneTransform::new(id, pos); 4]),
                ],
            )
        };
        let mut by_family = DetMap::new();
        by_family.insert(
            WeaponFamily::Smg,
            NativeWeaponClips {
                idle: Some(make_const_clip("SMG_Idle", [20.0, 8.0, -4.0])),
                reload: Some(make_ramp_clip("Reload_Fallback", 90, 40.0)),
                ..NativeWeaponClips::default()
            },
        );
        let native_clips = NativeHandsClips {
            by_family,
            anim_set_count: 1,
            sequence_count: 2,
            ..NativeHandsClips::default()
        };
        let mut ext_by_family = DetMap::new();
        let mut smg_ext = NativeWeaponExtendedClips {
            sight_idle: Some(make_const_clip("Sight_Idle", [18.0, 0.0, 0.0])),
            sight_walk_f: Some(make_const_clip("Sight_Walk_F", [18.0, 0.5, 0.25])),
            ..NativeWeaponExtendedClips::default()
        };
        smg_ext
            .reload_by_manufacturer
            .insert("dahl".to_string(), make_ramp_clip("Reload_Dahl", 131, 60.0));
        smg_ext
            .reload_by_manufacturer
            .insert("bandit".to_string(), make_ramp_clip("Reload_BanditMade", 171, 75.0));
        ext_by_family.insert(WeaponFamily::Smg, smg_ext);

        let arms = Arms::from_native_clips(
            mesh,
            skeleton,
            TreeDef::empty("Syn.ScaledReload"),
            ClipLibrary::new(),
            Vec::new(),
            0,
            native_clips,
        )
        .expect("native arms");
        let mut layer = ArmsLayer::new(arms)
            .with_native_extended_clips(NativeHandsExtendedClips {
                by_family: ext_by_family,
            });
        layer.set_weapon_family(WeaponFamily::Smg);
        layer.set_weapon_manufacturer(Some("Dahl"));

        // Per-manufacturer PlayerViewOffset lookup covers all cooked Startup.upk variants.
        assert_eq!(player_view_offset_for_weapon(WeaponFamily::AssaultRifle, Some("Bandit")), [12.0, 4.0, 3.0]);
        assert_eq!(player_view_offset_for_weapon(WeaponFamily::Launcher, Some("Bandit")), [20.0, 0.0, 2.0]);
        assert_eq!(player_view_offset_for_weapon(WeaponFamily::Launcher, Some("Maliwan")), [15.0, 4.0, 2.0]);
        assert_eq!(player_view_offset_for_weapon(WeaponFamily::SniperRifle, Some("Jakobs")), [12.5, 4.0, 2.0]);

        // Trigger Reload_Dahl (raw 4.367 s) time-scaled to target weapon reload_time = 2.3 s.
        let active = layer.trigger_reload_with_duration(2.3).expect("trigger Dahl reload");
        assert_eq!(active.clip.as_deref(), Some("Reload_Dahl"));
        let expected_rate = (131.0 / 30.0) / 2.3;
        assert!(
            (layer.arms().native_action_rate() - expected_rate).abs() < 1e-4,
            "rate must equal raw/target ({expected_rate}), got {}",
            layer.arms().native_action_rate()
        );

        // At t = 1.15 s (half of 2.3 s): normalized progress ~0.50 and R_Weapon_Bone X ~40.0.
        let mid = layer.arms_mut().advance_steps(69, 1.0 / 60.0).expect("mid reload"); // 1.15 s
        let prog_mid = layer.active_reload_progress().expect("still reloading at 1.15 s");
        assert!((prog_mid - 0.5).abs() < 0.02, "expected progress ~0.5 at 1.15 s, got {prog_mid}");
        assert!(
            (mid.model[1].translation[0] - 40.0).abs() < 1.5,
            "mid-reload bone X should be near 40.0, got {}",
            mid.model[1].translation[0]
        );

        // At t = 2.283 s (1 tick before 2.3 s): still reloading near progress 1.0.
        let _ = layer.arms_mut().advance_steps(68, 1.0 / 60.0).expect("near end"); // 2.283 s
        assert_eq!(layer.action(), ArmsAction::Reload);
        assert!(layer.active_reload_progress().unwrap() > 0.98);

        // One more tick crosses 2.3 s -> returns cleanly to ArmsAction::Idle!
        let _ = layer.arms_mut().advance_steps(2, 1.0 / 60.0).expect("finish reload"); // 2.317 s
        assert_eq!(layer.action(), ArmsAction::Idle);
        assert_eq!(layer.active_reload_progress(), None);

        // Switching manufacturer selects Reload_BanditMade.
        layer.set_weapon_manufacturer(Some("Bandit"));
        let bandit_act = layer.trigger_reload(3.0).expect("Bandit reload");
        assert_eq!(bandit_act.clip.as_deref(), Some("Reload_BanditMade"));
        let _ = layer.trigger_action(ArmsAction::Idle);

        // Native Sight_Idle / Sight_Walk_F blend smoothly by ads_blend and walk_blend.
        layer.set_ads_blend(1.0);
        let sight_pose = layer.arms_mut().advance_steps(1, 1.0 / 60.0).expect("sight idle");
        assert!(
            sight_pose.model[1].translation[1].abs() < 1e-3 && sight_pose.model[1].translation[2].abs() < 1e-3,
            "full ads_blend must blend cleanly to Sight_Idle [18, 0, 0], got {:?}",
            sight_pose.model[1].translation
        );
        let sight_delta = layer
            .native_sight_idle_weapon_delta()
            .expect("native sight delta");
        assert!((sight_delta[1] - (-8.0)).abs() < 1e-3 && (sight_delta[2] - 4.0).abs() < 1e-3);
        layer.set_walk_blend(1.0);
        let sight_walk_pose = layer.arms_mut().advance_steps(1, 1.0 / 60.0).expect("sight walk");
        assert!((sight_walk_pose.model[1].translation[1] - 0.5).abs() < 1e-3);
    }

    #[test]
    fn intro_camera_delta_relative_to_standing_end_pose_approaches_zero_at_clip_end() {
        let id = [0.0f32, 0.0, 0.0, 1.0];
        // Unarmed idle has a static -30 deg pitch bias (simulating the bias seen when referencing unarmed_idle!).
        let half_neg30 = (-15.0_f64).to_radians();
        let biased_idle_rot = [
            0.0,
            ow_core::num::sin_f64(half_neg30) as f32,
            0.0,
            ow_core::num::cos_f64(half_neg30) as f32,
        ];
        let end_pos = [9.4f32, -2.1, -0.4];
        let start_pos = [3.4f32, -26.1, -125.4];
        // Standing end pose has identity rotation; start pose has +30 deg pitch / +20 deg yaw / -10 deg roll.
        let q_axis = |axis: [f32; 3], deg: f32| -> [f32; 4] {
            let h = f64::from(deg * 0.5).to_radians();
            let s = ow_core::num::sin_f64(h) as f32;
            [
                axis[0] * s,
                axis[1] * s,
                axis[2] * s,
                ow_core::num::cos_f64(h) as f32,
            ]
        };
        let q_mul_f32 = |a: [f32; 4], b: [f32; 4]| -> [f32; 4] {
            [
                a[3] * b[0] + a[0] * b[3] + a[1] * b[2] - a[2] * b[1],
                a[3] * b[1] - a[0] * b[2] + a[1] * b[3] + a[2] * b[0],
                a[3] * b[2] + a[0] * b[1] - a[1] * b[0] + a[2] * b[3],
                a[3] * b[3] - a[0] * b[0] - a[1] * b[1] - a[2] * b[2],
            ]
        };
        let start_rot = q_mul_f32(q_axis([0.0, 0.0, 1.0], 20.0), q_axis([0.0, -1.0, 0.0], 30.0));

        let mesh = SkeletalMesh::new(
            vec![
                Bone::new("Camera", None, BoneTransform::new(biased_idle_rot, [0.0; 3])),
                Bone::new("R_Hand", Some(0), BoneTransform::new(id, [10.0, 0.0, 0.0])),
            ],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
        );
        let skeleton = Skeleton::new(&mesh).expect("skeleton");
        // 301 frames @ 10 fps = 30.1 s clip transitioning linearly from lying-in-snow to standing end pose.
        let frames = 301usize;
        let cam_track: Vec<BoneTransform> = (0..frames)
            .map(|i| {
                let u = i as f32 / (frames - 1) as f32;
                let pos = [
                    start_pos[0] + (end_pos[0] - start_pos[0]) * u,
                    start_pos[1] + (end_pos[1] - start_pos[1]) * u,
                    start_pos[2] + (end_pos[2] - start_pos[2]) * u,
                ];
                let rot = if u >= 0.99 {
                    id
                } else {
                    let dot = start_rot[3];
                    let raw = [
                        start_rot[0] * (1.0 - u),
                        start_rot[1] * (1.0 - u),
                        start_rot[2] * (1.0 - u),
                        dot * (1.0 - u) + u,
                    ];
                    let len = ow_core::num::sqrt_f64(f64::from(
                        raw[0] * raw[0] + raw[1] * raw[1] + raw[2] * raw[2] + raw[3] * raw[3],
                    )) as f32;
                    [raw[0] / len, raw[1] / len, raw[2] / len, raw[3] / len]
                };
                BoneTransform::new(rot, pos)
            })
            .collect();
        let hand_track = vec![BoneTransform::new(id, [10.0, 0.0, 0.0]); frames];
        let intro_clip = BoundClip::new("ClaptrapIntro", 10.0, frames, vec![Some(cam_track), Some(hand_track)]);
        let idle_clip = BoundClip::new(
            "1st_Person_Unarmed_Idle",
            10.0,
            4,
            vec![
                Some(vec![BoneTransform::new(biased_idle_rot, [0.0; 3]); 4]),
                Some(vec![BoneTransform::new(id, [10.0, 0.0, 0.0]); 4]),
            ],
        );
        let native_clips = NativeHandsClips {
            unarmed_idle: Some(idle_clip),
            anim_set_count: 1,
            sequence_count: 1,
            ..NativeHandsClips::default()
        };
        let arms = Arms::from_native_clips(
            mesh,
            skeleton,
            TreeDef::empty("Syn.Intro6Dof"),
            ClipLibrary::new(),
            Vec::new(),
            0,
            native_clips,
        )
        .expect("native arms");
        let mut layer = ArmsLayer::new(arms).with_unarmed_intro_clip(Some(intro_clip));
        layer.set_unarmed(true);

        // Sync directly to t = 0.0 -> full 6-DOF delta relative to standing end pose (NO -30 deg idle bias!).
        layer.sync_unarmed_intro_time(0.0);
        let (d0, r0) = layer
            .active_intro_camera_delta()
            .expect("intro camera delta at t=0");
        assert_eq!(layer.active_intro_camera_delta_6dof(), Some((d0, r0)));
        assert!((d0[0] - (start_pos[0] - end_pos[0])).abs() < 1e-2, "dX={}", d0[0]);
        assert!((d0[1] - (start_pos[1] - end_pos[1])).abs() < 1e-2, "dY={}", d0[1]);
        assert!((d0[2] - (start_pos[2] - end_pos[2])).abs() < 1e-2, "dZ={}", d0[2]);
        assert!(r0.pitch.abs() > 2000 && r0.yaw.abs() > 2000, "must preserve 6-DOF pitch+yaw: {r0:?}");

        // Sync near clip end (within final 1.0 s blend-out at t = 29.95 s of 30.1 s) -> approaches exact zero!
        layer.sync_unarmed_intro_time(29.95);
        let (dend, rend) = layer
            .active_intro_camera_delta_6dof()
            .expect("intro camera delta near clip end");
        assert!(
            dend[0].abs() < 0.5 && dend[1].abs() < 0.5 && dend[2].abs() < 0.5,
            "translation delta must approach 0 near clip end, got {dend:?}"
        );
        assert!(
            rend.pitch.abs() < 100 && rend.yaw.abs() < 100 && rend.roll.abs() < 100,
            "rotation delta must approach 0 near clip end (no static unarmed_idle pitch bias!), got {rend:?}"
        );

        // Syncing past clip duration finishes cleanly to Idle and clears camera delta to None.
        layer.sync_unarmed_intro_time(30.2);
        assert_eq!(layer.action(), ArmsAction::Idle);
        assert_eq!(layer.active_intro_camera_delta(), None);
        assert_eq!(layer.active_intro_camera_delta_6dof(), None);
    }

    #[test]
    fn intro_camera_delta_6dof_is_pure_displacement_uncorrupted_by_standing_height_and_lying_rotation() {
        let id = [0.0f32, 0.0, 0.0, 1.0];
        let rest_pos = [0.0f32, 0.0, 144.0];
        let cur_pos = [0.0f32, 0.0, 30.0];
        // In ow-host's Hamilton quat -> UE3 row-vector convention:
        //   +pitch rotates around -Y; +roll rotates around -X; roll-then-pitch = quat_mul(q_pitch, q_roll).
        let q_axis = |axis: [f64; 3], deg: f64| -> [f64; 4] {
            let h = (deg * 0.5).to_radians();
            let s = ow_core::num::sin_f64(h);
            [axis[0] * s, axis[1] * s, axis[2] * s, ow_core::num::cos_f64(h)]
        };
        let q_pitch_pos45 = q_axis([0.0, -1.0, 0.0], 45.0);
        let q_roll_neg12 = q_axis([-1.0, 0.0, 0.0], -12.0);
        let q_lying_f64 = quat_mul(q_pitch_pos45, q_roll_neg12);
        let cur_rot = [
            q_lying_f64[0] as f32,
            q_lying_f64[1] as f32,
            q_lying_f64[2] as f32,
            q_lying_f64[3] as f32,
        ];

        let mesh = SkeletalMesh::new(
            vec![
                Bone::new("Camera", None, BoneTransform::new(id, rest_pos)),
                Bone::new("R_Hand", Some(0), BoneTransform::new(id, [20.0, 8.0, -10.0])),
            ],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
        );
        let skeleton = Skeleton::new(&mesh).expect("skeleton");
        // 100 frames @ 10 fps = 10.0 s; frames 0..99 hold pitched+rolled lying pose at z=30,
        // final frame (standing end pose) sits upright at z=144.
        let frames = 100usize;
        let mut cam_track = vec![BoneTransform::new(cur_rot, cur_pos); frames];
        cam_track[frames - 1] = BoneTransform::new(id, rest_pos);
        let hand_track = vec![BoneTransform::new(id, [20.0, 8.0, -10.0]); frames];
        let intro_clip = BoundClip::new("ClaptrapIntro", 10.0, frames, vec![Some(cam_track), Some(hand_track)]);
        let idle_clip = BoundClip::new(
            "1st_Person_Unarmed_Idle",
            10.0,
            4,
            vec![
                Some(vec![BoneTransform::new(id, rest_pos); 4]),
                Some(vec![BoneTransform::new(id, [20.0, 8.0, -10.0]); 4]),
            ],
        );
        let native_clips = NativeHandsClips {
            unarmed_idle: Some(idle_clip),
            anim_set_count: 1,
            sequence_count: 1,
            ..NativeHandsClips::default()
        };
        let arms = Arms::from_native_clips(
            mesh,
            skeleton,
            TreeDef::empty("Syn.PureDisp6Dof"),
            ClipLibrary::new(),
            Vec::new(),
            0,
            native_clips,
        )
        .expect("native arms");
        let mut layer = ArmsLayer::new(arms).with_unarmed_intro_clip(Some(intro_clip));
        layer.set_unarmed(true);
        layer.sync_unarmed_intro_time(1.0);

        let (dpos, drot) = layer
            .active_intro_camera_delta_6dof()
            .expect("6-DOF intro delta");
        assert!(
            dpos[0].abs() < 1e-3 && dpos[1].abs() < 1e-3 && (dpos[2] - (-114.0)).abs() < 1e-3,
            "dpos must be pure [0, 0, -114] displacement (not rotated by cur_cam pitch/roll), got {dpos:?}"
        );
        let expected_pitch = (45.0 * ow_core::units::ROTATOR_UNITS_PER_DEGREE).round() as i32;
        let expected_roll = (-12.0 * ow_core::units::ROTATOR_UNITS_PER_DEGREE).round() as i32;
        assert!(
            (drot.pitch - expected_pitch).abs() <= 2
                && drot.yaw.abs() <= 2
                && (drot.roll - expected_roll).abs() <= 2,
            "expected pitch={expected_pitch} (+45 deg), yaw=0, roll={expected_roll} (-12 deg), got {drot:?}"
        );

        // Verify arms.placement(pose, view) keeps the Camera bone anchored exactly at `view.eye`.
        let pose = layer.arms_mut().advance_steps(1, 1.0 / 60.0).expect("pose");
        let view = ViewPose {
            eye: [10.0, -5.0, 30.0],
            rotation: drot,
            fly: false,
        };
        let placed = layer.arms().placement(&pose, &view).expect("placement");
        let cam_world = pose.model[0].then(&placed);
        assert!(
            (cam_world.translation[0] - 10.0).abs() < 1e-3
                && (cam_world.translation[1] - (-5.0)).abs() < 1e-3
                && (cam_world.translation[2] - 30.0).abs() < 1e-3,
            "Camera bone must map exactly to view.eye, got {:?}",
            cam_world.translation
        );
    }

    #[test]
    fn weapon_alignment_straightens_canted_weapon_bone_in_ads_and_hipfire_and_yields_during_reload() {
        use ow_core::num::{atan2_f64, cos_f64, sin_f64, sqrt_f64};

        let id = [0.0f32, 0.0, 0.0, 1.0];
        let q_axis = |axis: [f64; 3], deg: f64| -> [f64; 4] {
            let h = (deg * 0.5).to_radians();
            let s = sin_f64(h);
            [axis[0] * s, axis[1] * s, axis[2] * s, cos_f64(h)]
        };
        // Synthetic canted R_Weapon_Bone: -12 deg leftward yaw, +5 deg upward pitch, +3 deg roll.
        let q_yaw = q_axis([0.0, 0.0, 1.0], -12.0);
        let q_pitch = q_axis([0.0, -1.0, 0.0], 5.0);
        let q_roll = q_axis([-1.0, 0.0, 0.0], 3.0);
        let q_cant64 = quat_norm(quat_mul(q_yaw, quat_mul(q_pitch, q_roll))).unwrap();
        let q_cant = [
            q_cant64[0] as f32,
            q_cant64[1] as f32,
            q_cant64[2] as f32,
            q_cant64[3] as f32,
        ];
        // Synthetic reload pose tilts weapon upward/right for clear reload motion.
        let q_rel64 = q_axis([0.0, -1.0, 0.0], 25.0);
        let q_rel = [
            q_rel64[0] as f32,
            q_rel64[1] as f32,
            q_rel64[2] as f32,
            q_rel64[3] as f32,
        ];

        let mesh = SkeletalMesh::new(
            vec![
                Bone::new("Camera", None, BoneTransform::new(id, [0.0; 3])),
                Bone::new("R_Hand", Some(0), BoneTransform::new(q_cant, [58.0, 11.0, -18.0])),
                Bone::new("R_Weapon_Bone", Some(0), BoneTransform::new(q_cant, [62.0, 10.5, -16.0])),
            ],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
        );
        let skeleton = Skeleton::new(&mesh).expect("skeleton");
        let make_const = |name: &str, frames: usize, rot: [f32; 4], pos: [f32; 3]| -> BoundClip {
            BoundClip::new(
                name,
                30.0,
                frames,
                vec![
                    Some(vec![BoneTransform::new(id, [0.0; 3]); frames]),
                    Some(vec![BoneTransform::new(rot, [pos[0] - 4.0, pos[1] + 0.5, pos[2] - 2.0]); frames]),
                    Some(vec![BoneTransform::new(rot, pos); frames]),
                ],
            )
        };
        let mut by_family = DetMap::new();
        by_family.insert(
            WeaponFamily::Pistol,
            NativeWeaponClips {
                idle: Some(make_const("Pistol_Idle", 4, q_cant, [62.0, 10.5, -16.0])),
                reload: Some(make_const("Pistol_Reload", 30, q_rel, [56.0, 12.0, -10.0])),
                ..NativeWeaponClips::default()
            },
        );
        let native_clips = NativeHandsClips {
            by_family,
            anim_set_count: 1,
            sequence_count: 2,
            ..NativeHandsClips::default()
        };
        let mut ext_by_family = DetMap::new();
        ext_by_family.insert(
            WeaponFamily::Pistol,
            NativeWeaponExtendedClips {
                sight_idle: Some(make_const("Sight_Idle", 4, q_cant, [62.0, 10.5, -16.0])),
                ..NativeWeaponExtendedClips::default()
            },
        );
        let sock = WeaponSocketTransform::new(
            "R_Weapon_Bone",
            [-0.25, -0.30, -0.60],
            Rotator::new(0, 16384, 0),
            [1.0; 3],
        )
        .expect("weapon socket");
        let arms = Arms::from_native_clips(
            mesh,
            skeleton,
            TreeDef::empty("Syn.Align"),
            ClipLibrary::new(),
            Vec::new(),
            0,
            native_clips,
        )
        .expect("native arms");
        let mut layer = ArmsLayer::new(arms)
            .with_weapon_socket(Some(sock.clone()))
            .with_native_extended_clips(NativeHandsExtendedClips {
                by_family: ext_by_family,
            });
        let view = ViewPose {
            eye: [50.0, -20.0, 100.0],
            rotation: Rotator::new(1500, -8192, 0),
            fly: false,
        };
        let eye_aff = Placement::new(view.eye, view.rotation, 1.0, [1.0; 3]).affine().unwrap();
        let eye_inv = rigid_inverse(&eye_aff);
        let dist3 = |a: [f64; 3], b: [f64; 3]| -> f64 {
            let dx = a[0] - b[0];
            let dy = a[1] - b[1];
            let dz = a[2] - b[2];
            sqrt_f64(dx * dx + dy * dy + dz * dz)
        };

        // 1. Hipfire: preserves BL2's authentic cooked -12 deg cant (no hipfire R_Weapon_Bone-pivoted
        //    straightening that levers L_Upperarm into the viewport).
        layer.set_ads_blend(0.0);
        let hip_pose = layer.arms_mut().advance_steps(1, 1.0 / 60.0).unwrap();
        let hip_place = layer.compute_placement_for_pose(&hip_pose, &view).unwrap();
        let hip_w_world = socket_world_affine(
            &layer.arms().skeleton,
            &hip_pose,
            &hip_place,
            &sock.bone_name,
            &sock.placement(),
        )
        .unwrap();
        let hip_w_cam = hip_w_world.then(&eye_inv);
        let hip_fwd = hip_w_cam.direction([0.0, -1.0, 0.0]);
        let hip_yaw = atan2_f64(hip_fwd[1], hip_fwd[0]).to_degrees();
        assert!(
            (hip_yaw - (-12.0)).abs() < 0.25,
            "hipfire must preserve authentic cooked -12 deg cant without levering shoulders, got yaw={hip_yaw:?}"
        );
        let hip_hand_sep = dist3(
            hip_pose.model[1].then(&hip_place).translation,
            hip_w_world.translation,
        );

        // 2. Full ADS: barrel points straight along camera forward (< 0.05 deg yaw, pitch, roll),
        //    and R_Hand stays rigidly locked to R_Weapon_Bone.
        layer.set_ads_blend(1.0);
        let ads_pose = layer.arms_mut().advance_steps(1, 1.0 / 60.0).unwrap();
        let ads_place = layer.compute_placement_for_pose(&ads_pose, &view).unwrap();
        let ads_w_world = socket_world_affine(
            &layer.arms().skeleton,
            &ads_pose,
            &ads_place,
            &sock.bone_name,
            &sock.placement(),
        )
        .unwrap();
        let ads_w_cam = ads_w_world.then(&eye_inv);
        let ads_fwd = ads_w_cam.direction([0.0, -1.0, 0.0]);
        let ads_right = ads_w_cam.direction([1.0, 0.0, 0.0]);
        let ads_up = ads_w_cam.direction([0.0, 0.0, 1.0]);
        let ads_horiz = sqrt_f64(ads_fwd[0] * ads_fwd[0] + ads_fwd[1] * ads_fwd[1]);
        let ads_yaw = atan2_f64(ads_fwd[1], ads_fwd[0]).to_degrees();
        let ads_pitch = atan2_f64(ads_fwd[2], ads_horiz).to_degrees();
        let ads_roll = atan2_f64(ads_right[2], ads_up[2]).to_degrees();
        assert!(
            ads_yaw.abs() < 0.05 && ads_pitch.abs() < 0.05 && ads_roll.abs() < 0.05,
            "ADS must align barrel dead straight: yaw={ads_yaw:?} pitch={ads_pitch:?} roll={ads_roll:?}"
        );
        let ads_hand_sep = dist3(
            ads_pose.model[1].then(&ads_place).translation,
            ads_w_world.translation,
        );
        assert!(
            (ads_hand_sep - hip_hand_sep).abs() < 1e-5,
            "hand-to-weapon separation must stay rigid: hip={hip_hand_sep:?} ads={ads_hand_sep:?}"
        );

        // 3. Reload: alignment yields cleanly so the +25 deg reload tilt plays without fighting the clip.
        layer.set_ads_blend(0.0);
        layer.trigger_action(ArmsAction::Reload).unwrap();
        let rel_pose = layer.arms_mut().advance_steps(30, 1.0 / 60.0).unwrap(); // t=0.5s mid-reload
        let rel_place = layer.compute_placement_for_pose(&rel_pose, &view).unwrap();
        let rel_w_cam = socket_world_affine(
            &layer.arms().skeleton,
            &rel_pose,
            &rel_place,
            &sock.bone_name,
            &sock.placement(),
        )
        .unwrap()
        .then(&eye_inv);
        let rel_fwd = rel_w_cam.direction([0.0, -1.0, 0.0]);
        let rel_horiz = sqrt_f64(rel_fwd[0] * rel_fwd[0] + rel_fwd[1] * rel_fwd[1]);
        let rel_pitch = atan2_f64(rel_fwd[2], rel_horiz).to_degrees();
        assert!(
            (rel_pitch - 25.0).abs() < 0.5,
            "mid-reload must preserve animated +25 deg pitch motion, got {rel_pitch:?}"
        );
    }

    #[test]
    fn hipfire_levels_roll_feel_rotates_around_weapon_pivot_and_sight_walk_stays_straight() {
        use ow_core::num::{atan2_f64, cos_f64, sin_f64, sqrt_f64};

        let q_mul = |a: [f32; 4], b: [f32; 4]| -> [f32; 4] {
            [
                a[3] * b[0] + a[0] * b[3] + a[1] * b[2] - a[2] * b[1],
                a[3] * b[1] - a[0] * b[2] + a[1] * b[3] + a[2] * b[0],
                a[3] * b[2] + a[0] * b[1] - a[1] * b[0] + a[2] * b[3],
                a[3] * b[3] - a[0] * b[0] - a[1] * b[1] - a[2] * b[2],
            ]
        };
        let q_axis = |axis: [f64; 3], deg: f64| -> [f32; 4] {
            let half = 0.5 * deg.to_radians();
            let s = sin_f64(half);
            let c = cos_f64(half);
            [(axis[0] * s) as f32, (axis[1] * s) as f32, (axis[2] * s) as f32, c as f32]
        };
        let id = [0.0f32, 0.0, 0.0, 1.0];
        // Heavy +10 deg static roll cant on hip idle, plus +8 deg yaw / -6 deg roll swing on Sight_Walk_F.
        let q_hip_roll = q_axis([1.0, 0.0, 0.0], 10.0);
        let q_sight_walk = q_mul(q_axis([0.0, 0.0, 1.0], 8.0), q_axis([1.0, 0.0, 0.0], -6.0));
        let mesh = SkeletalMesh::new(
            vec![
                Bone::new("Camera", None, BoneTransform::new(id, [0.0; 3])),
                Bone::new("R_Weapon_Bone", Some(0), BoneTransform::new(q_hip_roll, [36.0, 10.0, -12.0])),
            ],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
        );
        let skeleton = Skeleton::new(&mesh).expect("skeleton");
        let make_const = |name: &str, rot: [f32; 4], pos: [f32; 3]| -> BoundClip {
            BoundClip::new(
                name,
                30.0,
                4,
                vec![
                    Some(vec![BoneTransform::new(id, [0.0; 3]); 4]),
                    Some(vec![BoneTransform::new(rot, pos); 4]),
                ],
            )
        };
        let mut by_family = DetMap::new();
        by_family.insert(
            WeaponFamily::Pistol,
            NativeWeaponClips {
                idle: Some(make_const("Pistol_Idle", q_hip_roll, [36.0, 10.0, -12.0])),
                ..NativeWeaponClips::default()
            },
        );
        let mut ext_by_family = DetMap::new();
        ext_by_family.insert(
            WeaponFamily::Pistol,
            NativeWeaponExtendedClips {
                sight_idle: Some(make_const("Sight_Idle", q_hip_roll, [36.0, 2.0, -4.0])),
                sight_walk_f: Some(make_const("Sight_Walk_F", q_sight_walk, [36.0, 2.2, -3.8])),
                ..NativeWeaponExtendedClips::default()
            },
        );
        let sock = WeaponSocketTransform::new(
            "R_Weapon_Bone",
            [0.0; 3],
            Rotator::new(0, 16384, 0),
            [1.0; 3],
        )
        .expect("weapon socket");
        let arms = Arms::from_native_clips(
            mesh,
            skeleton,
            TreeDef::empty("Syn.W73"),
            ClipLibrary::new(),
            Vec::new(),
            0,
            NativeHandsClips {
                by_family,
                anim_set_count: 1,
                sequence_count: 1,
                ..NativeHandsClips::default()
            },
        )
        .expect("arms");
        let mut layer = ArmsLayer::new(arms)
            .with_weapon_socket(Some(sock.clone()))
            .with_native_extended_clips(NativeHandsExtendedClips {
                by_family: ext_by_family,
            });
        let view = ViewPose {
            eye: [0.0; 3],
            rotation: Rotator::default(),
            fly: false,
        };

        // 1. Hipfire preserves cooked +10 deg roll cant without R_Weapon_Bone-pivoted levering.
        layer.set_ads_blend(0.0);
        layer.set_feel_offset(([0.0; 3], [0.0; 3]));
        let hip_pose = layer.arms_mut().advance_steps(1, 1.0 / 60.0).unwrap();
        let hip_place = layer.compute_placement_for_pose(&hip_pose, &view).unwrap();
        let hip_w = socket_world_affine(
            &layer.arms().skeleton,
            &hip_pose,
            &hip_place,
            &sock.bone_name,
            &sock.placement(),
        )
        .unwrap();
        let hip_right = hip_w.direction([1.0, 0.0, 0.0]);
        let hip_up = hip_w.direction([0.0, 0.0, 1.0]);
        let hip_roll = atan2_f64(hip_right[2], hip_up[2]).to_degrees();
        assert!(
            (hip_roll - 10.0).abs() < 0.25,
            "hipfire must preserve cooked +10 deg roll without weapon-pivoted levering, got hip_roll={hip_roll:?}"
        );

        // 2. Outside ADS on native arms, feel_rot pivots around the camera/origin (NOT 44 uu forward at
        //    R_Weapon_Bone), and during ADS it pivots around the weapon grip with zero diagonal swing.
        layer.set_feel_offset(([0.0; 3], [-0.14, -0.06, 0.03]));
        let non_ads_rot_place = layer.compute_placement_for_pose(&hip_pose, &view).unwrap();
        let non_ads_rot_w = socket_world_affine(
            &layer.arms().skeleton,
            &hip_pose,
            &non_ads_rot_place,
            &sock.bone_name,
            &sock.placement(),
        )
        .unwrap();
        // Pitching downward (-0.10 clamped) around camera origin lowers the forward weapon (+Z drops)
        // instead of lifting shoulders behind the pivot.
        assert!(
            non_ads_rot_w.translation[2] < hip_w.translation[2] - 2.0,
            "camera-origin downward pitch must lower forward weapon (not lever rear shoulder up): hip_z={:?} rot_z={:?}",
            hip_w.translation[2],
            non_ads_rot_w.translation[2]
        );

        // 3. Walking in full ADS (`Sight_Walk_F`) keeps barrel dead-straight (< 0.05 deg yaw, pitch, roll),
        //    and ADS feel_rot still pivots around the weapon grip with zero diagonal swing.
        layer.set_feel_offset(([0.0; 3], [0.0; 3]));
        layer.set_ads_blend(1.0);
        layer.set_walk_blend(1.0);
        let walk_pose = layer.arms_mut().advance_steps(5, 1.0 / 60.0).unwrap();
        let walk_place = layer.compute_placement_for_pose(&walk_pose, &view).unwrap();
        let walk_w = socket_world_affine(
            &layer.arms().skeleton,
            &walk_pose,
            &walk_place,
            &sock.bone_name,
            &sock.placement(),
        )
        .unwrap();
        let wf = walk_w.direction([0.0, -1.0, 0.0]);
        let wr = walk_w.direction([1.0, 0.0, 0.0]);
        let wu = walk_w.direction([0.0, 0.0, 1.0]);
        let wh = sqrt_f64(wf[0] * wf[0] + wf[1] * wf[1]);
        let wyaw = atan2_f64(wf[1], wf[0]).to_degrees();
        let wpitch = atan2_f64(wf[2], wh).to_degrees();
        let wroll = atan2_f64(wr[2], wu[2]).to_degrees();
        assert!(
            wyaw.abs() < 0.05 && wpitch.abs() < 0.05 && wroll.abs() < 0.05,
            "ADS Sight_Walk_F must stay dead-straight: yaw={wyaw:?} pitch={wpitch:?} roll={wroll:?}"
        );
        layer.set_feel_offset(([0.0; 3], [-0.08, -0.05, 0.03]));
        let ads_rot_place = layer.compute_placement_for_pose(&walk_pose, &view).unwrap();
        let ads_rot_w = socket_world_affine(
            &layer.arms().skeleton,
            &walk_pose,
            &ads_rot_place,
            &sock.bone_name,
            &sock.placement(),
        )
        .unwrap();
        let dx = ads_rot_w.translation[0] - walk_w.translation[0];
        let dy = ads_rot_w.translation[1] - walk_w.translation[1];
        let dz = ads_rot_w.translation[2] - walk_w.translation[2];
        let drift = sqrt_f64(dx * dx + dy * dy + dz * dz);
        assert!(
            drift < 1e-4,
            "ADS rotational feel must pivot on weapon grip with zero diagonal swing, drift={drift:?}"
        );
    }

    #[test]
    fn reload_framing_lift_peaks_mid_reload_zeros_at_ends_and_is_nan_safe() {
        assert_eq!(RELOAD_FRAMING_LIFT_FORWARD_UU, 0.0);
        assert_eq!(RELOAD_FRAMING_LIFT_UP_UU, 0.0);
        for frac in [0.0, 0.2, 0.5, 0.8, 1.0, -0.25, 1.25, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            assert_eq!(
                reload_framing_lift_offset(frac),
                [0.0; 3],
                "BL2 applies zero artificial reload camera lift for frac={frac:?}"
            );
        }
    }

    #[test]
    fn arms_layer_reload_framing_lift_and_active_action_anim_state_lifecycle() {
        use ow_core::num::sqrt_f64;

        let id = [0.0f32, 0.0, 0.0, 1.0];
        let mesh = SkeletalMesh::new(
            vec![
                Bone::new("Camera", None, BoneTransform::new(id, [0.0; 3])),
                Bone::new("L_Hand", Some(0), BoneTransform::new(id, [28.0, -4.0, -14.0])),
                Bone::new("R_Weapon_Bone", Some(0), BoneTransform::new(id, [34.0, 6.0, -10.0])),
            ],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
        );
        let skeleton = Skeleton::new(&mesh).expect("skeleton");
        let make_const = |name: &str, frames: usize| -> BoundClip {
            BoundClip::new(
                name,
                30.0,
                frames,
                vec![
                    Some(vec![BoneTransform::new(id, [0.0; 3]); frames]),
                    Some(vec![BoneTransform::new(id, [28.0, -4.0, -14.0]); frames]),
                    Some(vec![BoneTransform::new(id, [34.0, 6.0, -10.0]); frames]),
                ],
            )
        };
        let mut by_family = DetMap::new();
        by_family.insert(
            WeaponFamily::Pistol,
            NativeWeaponClips {
                idle: Some(make_const("Pistol_Idle", 4)),
                fire: Some(NativeFireClip::Full(make_const("Pistol_Fire", 9))),
                reload: Some(make_const("Pistol_Reload", 37)),
                ..NativeWeaponClips::default()
            },
        );
        let arms = Arms::from_native_clips(
            mesh,
            skeleton,
            TreeDef::empty("Syn.WA6"),
            ClipLibrary::new(),
            Vec::new(),
            0,
            NativeHandsClips {
                by_family,
                anim_set_count: 1,
                sequence_count: 3,
                ..NativeHandsClips::default()
            },
        )
        .expect("native arms");
        let mut layer = ArmsLayer::new(arms);
        let view = ViewPose {
            eye: [0.0; 3],
            rotation: Rotator::default(),
            fly: false,
        };

        // 1. Idle: zero anim state and zero reload lift.
        assert_eq!(layer.active_action_anim_state(), (ArmsAction::Idle, 0.0, 0.0));
        assert_eq!(layer.active_reload_framing_lift(), [0.0; 3]);
        let idle_pose = layer.arms_mut().advance_steps(1, 1.0 / 60.0).unwrap();
        let idle_place = layer.compute_placement_for_pose(&idle_pose, &view).unwrap();
        let idle_l_hand = idle_pose.model[1].then(&idle_place).translation;
        let idle_weap = idle_pose.model[2].then(&idle_place).translation;

        // 2. Fire: reports Fire elapsed/duration cleanly and applies ZERO reload framing lift.
        let _ = layer.trigger_action(ArmsAction::Fire).unwrap();
        let _ = layer.arms_mut().advance_steps(6, 1.0 / 60.0).unwrap();
        let (act, elapsed, duration) = layer.active_action_anim_state();
        assert_eq!(act, ArmsAction::Fire);
        assert!(elapsed > 0.05 && duration > elapsed);
        assert_eq!(layer.active_reload_framing_lift(), [0.0; 3]);

        // 3. Reload: mid-reload reports (Reload, elapsed, duration) and applies ZERO artificial camera lift
        //    on native arms so Reload_* plays at authentic PlayerViewOffset without intruding shoulders.
        let _ = layer.trigger_reload_with_duration(1.2).unwrap();
        assert_eq!(layer.active_reload_framing_lift(), [0.0; 3]);
        let rel_pose = layer.arms_mut().advance_steps(36, 1.0 / 60.0).unwrap(); // t = 0.6s -> frac = 0.5
        let (ract, relapsed, rdur) = layer.active_action_anim_state();
        assert_eq!(ract, ArmsAction::Reload);
        assert!((relapsed - 0.6).abs() < 1e-3 && (rdur - 1.2).abs() < 1e-3);
        assert_eq!(
            layer.active_reload_framing_lift(),
            [0.0; 3],
            "native arms mid-reload must apply ZERO reload framing lift"
        );
        let rel_place = layer.compute_placement_for_pose(&rel_pose, &view).unwrap();
        let rel_l_hand = rel_pose.model[1].then(&rel_place).translation;
        let rel_weap = rel_pose.model[2].then(&rel_place).translation;
        assert!(
            (rel_l_hand[2] - idle_l_hand[2]).abs() < 1e-4
                && (rel_l_hand[0] - idle_l_hand[0]).abs() < 1e-4,
            "native arms reload must NOT add artificial camera lift: idle={idle_l_hand:?} rel={rel_l_hand:?}"
        );
        let dist = |a: [f64; 3], b: [f64; 3]| {
            let dx = a[0] - b[0];
            let dy = a[1] - b[1];
            let dz = a[2] - b[2];
            sqrt_f64(dx * dx + dy * dy + dz * dz)
        };
        assert!(
            (dist(idle_l_hand, idle_weap) - dist(rel_l_hand, rel_weap)).abs() < 1e-5,
            "reload placement must keep arms and weapon rigid with zero detachment"
        );

        // 4. Reload end: returns cleanly to Idle with zero lift.
        let _ = layer.arms_mut().advance_steps(45, 1.0 / 60.0).unwrap();
        assert_eq!(layer.active_action_anim_state(), (ArmsAction::Idle, 0.0, 0.0));
        assert_eq!(layer.active_reload_framing_lift(), [0.0; 3]);
    }

    #[test]
    fn foreground_viewmodel_vfov_locks_at_45_deg_for_hipfire_and_sprint_keeping_shoulders_offscreen() {
        // 1. Canonical FirstPersonMeshFOV stays strictly locked at 45.0 deg VFOV during hipfire and sprint,
        //    never inheriting widened world sprint FOV (76.7834 deg VFOV), and only narrows on ADS zoom.
        assert_eq!(FIRST_PERSON_MESH_VFOV_DEG, 45.0);
        assert_eq!(DEFAULT_FOREGROUND_FOV_DEG, 45.0);
        assert_eq!(foreground_viewmodel_vfov_deg(0.0, None), 45.0);
        assert_eq!(foreground_viewmodel_vfov_deg(0.0, Some(76.7834)), 45.0);
        assert_eq!(foreground_viewmodel_vfov_deg(1.0, Some(76.7834)), 45.0);
        assert_eq!(foreground_viewmodel_vfov_deg(0.0, Some(25.0)), 45.0);
        assert_eq!(foreground_viewmodel_vfov_deg(0.5, Some(25.0)), 35.0);
        assert_eq!(foreground_viewmodel_vfov_deg(1.0, Some(25.0)), 25.0);
        assert_eq!(foreground_viewmodel_vfov_deg(f32::NAN, Some(f32::NAN)), 45.0);
        assert_eq!(
            foreground_viewmodel_vfov_deg_for_stance(WeaponFamily::Smg, false, 0.0, Some(76.78)),
            50.0
        );
        assert_eq!(
            foreground_viewmodel_vfov_deg_for_stance(WeaponFamily::Pistol, true, 1.0, Some(25.0)),
            60.0
        );
        assert!(viewmodel_projection_matrix((0, 720), 45.0).is_none());
        assert!(viewmodel_projection_matrix((1280, 0), 45.0).is_none());
        assert!(viewmodel_projection_matrix((1280, 720), f32::NAN).is_none());
        assert!(viewmodel_projection_matrix_hfov((0, 720), 45.0).is_none());
        assert!(viewmodel_projection_matrix_hfov((1280, 0), 45.0).is_none());
        assert!(viewmodel_projection_matrix_hfov((1280, 720), f32::NAN).is_none());

        // 2. Verify locked 45.0 deg horizontal FirstPersonMeshFOV (26.2313 deg 16:9 VFOV) vs widened
        //    world sprint FOV (109.26 deg HFOV / 76.7834 deg VFOV) at 1280x720:
        //    At locked 45.0 deg HFOV, all four clavicle/upper-arm joints match exact expected offscreen
        //    pixel Y values far below y = 720.0, whereas widened world sprint VFOV pulls all four above y = 720.0.
        let view = ViewPose {
            eye: [0.0; 3],
            rotation: Rotator::default(),
            fly: false,
        };
        let vp_fg = ArmsLayer::view_projection(&view, (1280, 720)).expect("45 deg HFOV vp");
        let vp_world_sprint =
            ArmsLayer::view_projection_with_vfov(&view, (1280, 720), 76.783409).expect("sprint world vp");
        let project_y = |vp: &Mat4, cam: [f32; 3]| -> f64 {
            let c = vp.apply([cam[0], cam[1], cam[2], 1.0]);
            let ndc_y = f64::from(c[1]) / f64::from(c[3]);
            (0.5 - ndc_y * 0.5) * 720.0
        };

        let sprint_shoulder_joints: [(&str, [f32; 3], f64); 4] = [
            ("L_Clav", [55.3554, -2.1630, -25.0315], 1058.69),
            ("R_Clav", [49.1235, 6.1221, -24.9945], 1146.16),
            ("R_Upperarm", [37.1581, 16.5426, -23.3243], 1329.86),
            ("L_Upperarm", [43.2435, -12.0092, -28.3327], 1372.33),
        ];
        for (name, cam_pos, expected_fg_y) in sprint_shoulder_joints {
            let fg_y = project_y(&vp_fg, cam_pos);
            let world_y = project_y(&vp_world_sprint, cam_pos);
            assert!(
                fg_y > 720.0,
                "{name} must stay strictly below y=720 at locked 45 deg HFOV, got y={fg_y:?}"
            );
            assert!(
                (fg_y - expected_fg_y).abs() < 0.1,
                "{name} at 45 deg HFOV (26.2313 deg VFOV) must match y={expected_fg_y:?}, got y={fg_y:?}"
            );
            assert!(
                world_y < 720.0,
                "{name} at widened 76.78 deg world sprint VFOV pulls onto screen (y={world_y:?})"
            );
        }

        // 3. Armed `Hands_Siren.Sprint` clip switches cleanly on `set_sprinting(true)` and yields to ADS.
        use crate::anim::tree::{Kind, Node};
        use ow_core::OrderedMap;
        let id = [0.0, 0.0, 0.0, 1.0];
        let mesh = SkeletalMesh::new(
            vec![
                Bone::new("Camera", None, BoneTransform::new(id, [0.0; 3])),
                Bone::new("R_Weapon_Bone", Some(0), BoneTransform::new(id, [70.0, 12.0, -13.0])),
            ],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
        );
        let skeleton = Skeleton::new(&mesh).expect("skeleton");
        let mut nodes: OrderedMap<i32, Node> = OrderedMap::new();
        nodes.insert(
            1,
            Node::new("Syn.Root", "Engine.AnimTree", Kind::Root, Vec::new()),
        );
        let tree = TreeDef::new("Syn.Tree", 1, nodes);
        let make_clip = |name: &str, wb_z: f32| -> BoundClip {
            BoundClip::new(
                name,
                30.0,
                6,
                vec![
                    Some(vec![BoneTransform::new(id, [0.0; 3]); 6]),
                    Some(vec![BoneTransform::new(id, [72.0, 15.0, wb_z]); 6]),
                ],
            )
        };
        let mut by_family = DetMap::new();
        by_family.insert(
            WeaponFamily::Pistol,
            NativeWeaponClips {
                idle: Some(make_clip("Idle", -14.0)),
                fire: None,
                reload: None,
                equip: None,
            },
        );
        let mut ext_by_family = DetMap::new();
        ext_by_family.insert(
            WeaponFamily::Pistol,
            NativeWeaponExtendedClips {
                sprint: Some(make_clip("Sprint", -6.0)),
                ..NativeWeaponExtendedClips::default()
            },
        );
        let arms = Arms::from_native_clips(
            mesh,
            skeleton,
            tree,
            ClipLibrary::new(),
            Vec::new(),
            0,
            NativeHandsClips {
                by_family,
                anim_set_count: 1,
                sequence_count: 2,
                ..NativeHandsClips::default()
            },
        )
        .expect("arms");
        let mut layer = ArmsLayer::new(arms).with_native_extended_clips(NativeHandsExtendedClips {
            by_family: ext_by_family,
        });
        layer.set_unarmed(false);
        layer.set_weapon_family(WeaponFamily::Pistol);

        let idle_pose = layer.arms_mut().advance_steps(10, 1.0 / 60.0).unwrap();
        assert!((idle_pose.model[1].translation[2] - (-14.0)).abs() < 1e-3);
        assert!(!layer.is_sprinting());

        layer.set_sprinting(true);
        assert!(layer.is_sprinting());
        let sprint_pose = layer.arms_mut().advance_steps(15, 1.0 / 60.0).unwrap();
        assert!(
            (sprint_pose.model[1].translation[2] - (-6.0)).abs() < 1e-3,
            "armed sprint must sample bound Sprint clip (z=-6), got {:?}",
            sprint_pose.model[1].translation
        );
        // Active projection stays strictly locked at 45.0 deg VFOV during sprint.
        assert_eq!(layer.effective_viewmodel_fov_deg(), 45.0);
        assert_eq!(
            layer.active_view_projection(&view, (1280, 720)),
            ArmsLayer::view_projection(&view, (1280, 720))
        );

        layer.set_sprinting(false);
        let back_idle = layer.arms_mut().advance_steps(15, 1.0 / 60.0).unwrap();
        assert!((back_idle.model[1].translation[2] - (-14.0)).abs() < 1e-3);
    }

    #[test]
    fn claptrap_intro_wake_camera_pitch_stays_horizon_aligned_and_converges_to_zero() {
        let id = [0.0f32, 0.0, 0.0, 1.0];
        let standing_pos = [0.0f32, 0.0, 144.0];
        let snow_pos = [24.0f32, -2.0, 13.0];
        let q_axis = |axis: [f64; 3], deg: f64| -> [f64; 4] {
            let h = (deg * 0.5).to_radians();
            let s = ow_core::num::sin_f64(h);
            [axis[0] * s, axis[1] * s, axis[2] * s, ow_core::num::cos_f64(h)]
        };
        // Synthetic ClaptrapIntro-like wake clip: dips sharply downward (-35 deg at t = 0..7 s),
        // levels across the snow horizon (-3 deg at t = 12..20 s), dips briefly while rising,
        // and reaches standing neutral (0 deg, z = 144) at clip end (t = 30.0 s).
        let frames = 301usize; // 10 fps -> 30.0 s
        let pitch_at = |t: f64| -> f64 {
            if t <= 7.0 {
                -35.0 + 5.0 * (t / 7.0)
            } else if t <= 12.0 {
                let u = (t - 7.0) / 5.0;
                -30.0 * (1.0 - u) + (-3.0) * u
            } else if t <= 22.0 {
                -3.0 + 3.0 * ((t - 12.0) / 10.0)
            } else if t <= 26.0 {
                let u = (t - 22.0) / 4.0;
                -28.0 * u
            } else {
                let u = ((t - 26.0) / 4.0).clamp(0.0, 1.0);
                -28.0 * (1.0 - u)
            }
        };
        let cam_track: Vec<BoneTransform> = (0..frames)
            .map(|i| {
                let t = i as f64 / 10.0;
                let u_rise = ((t - 22.0) / 8.0).clamp(0.0, 1.0) as f32;
                let pos = [
                    snow_pos[0] + (standing_pos[0] - snow_pos[0]) * u_rise,
                    snow_pos[1] + (standing_pos[1] - snow_pos[1]) * u_rise,
                    snow_pos[2] + (standing_pos[2] - snow_pos[2]) * u_rise,
                ];
                let q = quat_mul(q_axis([0.0, -1.0, 0.0], pitch_at(t)), q_axis([-1.0, 0.0, 0.0], 4.0 * f64::from(1.0 - u_rise)));
                BoneTransform::new([q[0] as f32, q[1] as f32, q[2] as f32, q[3] as f32], pos)
            })
            .collect();
        let hand_track = vec![BoneTransform::new(id, [18.0, 6.0, -10.0]); frames];

        let mesh = SkeletalMesh::new(
            vec![
                Bone::new("Camera", None, BoneTransform::new(id, standing_pos)),
                Bone::new("R_Hand", Some(0), BoneTransform::new(id, [18.0, 6.0, -10.0])),
            ],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
        );
        let skeleton = Skeleton::new(&mesh).expect("skeleton");
        let intro_clip = BoundClip::new(
            "ClaptrapIntro",
            10.0,
            frames,
            vec![Some(cam_track), Some(hand_track)],
        );
        let idle_clip = BoundClip::new(
            "1st_Person_Unarmed_Idle",
            10.0,
            4,
            vec![
                Some(vec![BoneTransform::new(id, standing_pos); 4]),
                Some(vec![BoneTransform::new(id, [18.0, 6.0, -10.0]); 4]),
            ],
        );
        let arms = Arms::from_native_clips(
            mesh,
            skeleton,
            TreeDef::empty("Syn.WakeHorizon"),
            ClipLibrary::new(),
            Vec::new(),
            0,
            NativeHandsClips {
                unarmed_idle: Some(idle_clip),
                anim_set_count: 1,
                sequence_count: 1,
                ..NativeHandsClips::default()
            },
        )
        .expect("arms");
        let mut layer = ArmsLayer::new(arms).with_unarmed_intro_clip(Some(intro_clip));
        layer.set_unarmed(true);

        // Across t = 0..10 s (including t = 6.0 s where raw bone dips ~-30 deg), camera stays low
        // on the snow while pitch remains gently horizon-aligned (strictly above -5.5 deg, never
        // a -30 deg downward stare into the snow!).
        for t in [0.0f32, 4.0, 6.0, 8.0, 10.0] {
            layer.sync_unarmed_intro_time(t);
            let (dpos, drot) = layer
                .active_intro_camera_delta_6dof()
                .expect("active intro camera delta");
            let pitch_deg = f64::from(drot.pitch) / ow_core::units::ROTATOR_UNITS_PER_DEGREE;
            assert!(
                (-INTRO_CAMERA_MAX_DOWNWARD_PITCH_DEG..=2.0).contains(&pitch_deg),
                "wake camera pitch at t={t:?}s must stay horizon-aligned in [-{INTRO_CAMERA_MAX_DOWNWARD_PITCH_DEG:?}, +2.0] deg, got {pitch_deg:?} deg"
            );
            assert!(
                dpos[2] < -100.0,
                "wake camera eye must remain low on the snow at t={t:?}s, got dZ={:?}",
                dpos[2]
            );
        }

        // Converges cleanly to zero near clip end and clears to None after duration.
        layer.sync_unarmed_intro_time(29.95);
        let (dend, rend) = layer
            .active_intro_camera_delta_6dof()
            .expect("blend-out delta");
        let end_pitch_deg = f64::from(rend.pitch) / ow_core::units::ROTATOR_UNITS_PER_DEGREE;
        assert!(
            dend[0].abs() < 1.0 && dend[1].abs() < 1.0 && dend[2].abs() < 2.0,
            "translation must converge to 0 at clip end, got {dend:?}"
        );
        assert!(
            end_pitch_deg.abs() < 0.5 && rend.yaw.abs() < 60 && rend.roll.abs() < 60,
            "rotation must converge to 0 at clip end, got pitch={end_pitch_deg:?} deg, {rend:?}"
        );

        layer.sync_unarmed_intro_time(30.2);
        assert_eq!(layer.active_intro_camera_delta(), None);
        assert_eq!(layer.active_intro_camera_delta_6dof(), None);
    }

    #[test]
    fn reload_framing_lift_attenuates_during_ads_and_all_families_keep_shoulders_offscreen() {
        use crate::anim::tree::{Kind, Node};
        use ow_core::OrderedMap;

        let id = [0.0f32, 0.0, 0.0, 1.0];
        let mesh = SkeletalMesh::new(
            vec![
                Bone::new("Camera", None, BoneTransform::new(id, [0.0; 3])),
                Bone::new("R_Weapon_Bone", Some(0), BoneTransform::new(id, [35.0, 10.0, -10.0])),
            ],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
        );
        let skeleton = Skeleton::new(&mesh).expect("skeleton");
        let mut nodes: OrderedMap<i32, Node> = OrderedMap::new();
        nodes.insert(1, Node::new("Syn.Root", "Engine.AnimTree", Kind::Root, Vec::new()));
        let tree = TreeDef::new("Syn.Tree", 1, nodes);
        let clip = BoundClip::new(
            "Reload_Dahl",
            30.0,
            30,
            vec![
                Some(vec![BoneTransform::new(id, [0.0; 3]); 30]),
                Some(vec![BoneTransform::new(id, [35.0, 10.0, -10.0]); 30]),
            ],
        );
        let mut by_family = DetMap::new();
        by_family.insert(
            WeaponFamily::Pistol,
            NativeWeaponClips {
                idle: Some(clip.clone()),
                fire: None,
                reload: Some(clip),
                equip: None,
            },
        );
        let arms = Arms::from_native_clips(
            mesh,
            skeleton,
            tree,
            ClipLibrary::new(),
            Vec::new(),
            0,
            NativeHandsClips {
                by_family,
                anim_set_count: 1,
                sequence_count: 1,
                ..NativeHandsClips::default()
            },
        )
        .expect("arms");
        let mut layer = ArmsLayer::new(arms);
        layer.trigger_reload_with_duration(1.0).expect("trigger reload");
        let _ = layer.arms_mut().advance_steps(30, 1.0 / 60.0).unwrap();

        layer.set_ads_blend(0.0);
        assert_eq!(layer.active_reload_framing_lift(), [0.0; 3]);

        layer.set_ads_blend(0.5);
        assert_eq!(layer.active_reload_framing_lift(), [0.0; 3]);

        layer.set_ads_blend(1.0);
        assert_eq!(layer.active_reload_framing_lift(), [0.0; 3]);

        // Verify all 6 weapon families keep typical clavicle/upper-arm joints strictly below y = 720
        // under their locked stance foreground FOV in hipfire, sprint, and mid-reload.
        let view = ViewPose {
            eye: [0.0; 3],
            rotation: Rotator::default(),
            fly: false,
        };
        let shoulder_joints: [(&str, [f32; 3]); 4] = [
            ("L_Clav", [55.35, -2.16, -25.03]),
            ("R_Clav", [49.12, 6.12, -24.99]),
            ("R_Upperarm", [37.16, 16.54, -23.32]),
            ("L_Upperarm", [43.24, -12.01, -28.33]),
        ];
        for fam in [
            WeaponFamily::Pistol,
            WeaponFamily::Smg,
            WeaponFamily::Shotgun,
            WeaponFamily::AssaultRifle,
            WeaponFamily::SniperRifle,
            WeaponFamily::Launcher,
        ] {
            let hfov = foreground_fov_for_stance(fam, false);
            let vp = ArmsLayer::view_projection_with_fov(&view, (1280, 720), f64::from(hfov))
                .expect("stance vp");
            let reload_peak = reload_framing_lift_offset(0.5);
            for (name, base) in shoulder_joints {
                for (stance, dz) in [("hip", 0.0f32), ("reload_peak", reload_peak[2])] {
                    let pt = [base[0] + if dz > 0.0 { reload_peak[0] } else { 0.0 }, base[1], base[2] + dz];
                    let c = vp.apply([pt[0], pt[1], pt[2], 1.0]);
                    let ndc_y = f64::from(c[1]) / f64::from(c[3]);
                    let py = (0.5 - ndc_y * 0.5) * 720.0;
                    assert!(
                        py > 720.0,
                        "{fam:?} {stance} {name} must stay strictly offscreen (>720), got y={py:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn native_arms_guard_extreme_downward_feel_pitch_outside_ads() {
        let mut layer = synthetic_siren_native_arms();
        assert!(layer.has_native_clips());

        // Non-ADS hipfire: extreme downward weapon pitch (-0.34 rad) and excessive yaw/roll
        // are tightly clamped (pitch >= -0.10, |yaw| <= 0.08, |roll| <= 0.08) while small
        // yaw/roll & positive pitch remain intact.
        layer.set_ads_blend(0.0);
        layer.set_feel_offset(([0.0; 3], [-0.34, 0.05, -0.04]));
        let (_, rot_hip) = layer.combined_camera_offset();
        assert_eq!(rot_hip[0], NATIVE_ARMS_MIN_NON_ADS_FEEL_PITCH_RAD);
        assert_eq!(rot_hip[1], 0.05);
        assert_eq!(rot_hip[2], -0.04);

        layer.set_feel_offset(([0.0; 3], [-0.32, -0.14, 0.40]));
        let (_, rot_clamped) = layer.combined_camera_offset();
        assert_eq!(rot_clamped[0], NATIVE_ARMS_MIN_NON_ADS_FEEL_PITCH_RAD);
        assert_eq!(rot_clamped[1], -NATIVE_ARMS_MAX_NON_ADS_FEEL_YAW_RAD);
        assert_eq!(rot_clamped[2], NATIVE_ARMS_MAX_NON_ADS_FEEL_ROLL_RAD);

        // Positive recoil pitch passes through untouched.
        layer.set_feel_offset(([0.0; 3], [0.15, 0.0, 0.0]));
        assert_eq!(layer.combined_camera_offset().1[0], 0.15);

        // ADS-driven idle state allows coaxial sight-alignment pitch below -0.10 rad.
        layer.set_ads_blend(1.0);
        layer.set_feel_offset(([0.0; 3], [-0.18, 0.02, 0.0]));
        assert_eq!(layer.combined_camera_offset().1[0], -0.18);

        // Non-ADS action (e.g. Reload) re-engages the downward pitch guard even if residual
        // ads_blend > 0.
        layer.trigger_reload_with_duration(1.0).expect("reload");
        assert_eq!(
            layer.combined_camera_offset().1[0],
            NATIVE_ARMS_MIN_NON_ADS_FEEL_PITCH_RAD
        );

        // Leaving ADS while idle also guards downward pitch immediately.
        let mut idle_layer = synthetic_siren_native_arms();
        idle_layer.set_ads_blend(1.0);
        idle_layer.set_feel_offset(([0.0; 3], [-0.18, 0.0, 0.0]));
        assert_eq!(idle_layer.combined_camera_offset().1[0], -0.18);
        idle_layer.set_ads_blend(0.0);
        assert_eq!(
            idle_layer.combined_camera_offset().1[0],
            NATIVE_ARMS_MIN_NON_ADS_FEEL_PITCH_RAD
        );

        // Verify compute_placement_for_pose applies the guarded pitch (-0.10) identically to
        // passing -0.10 directly.
        let view = ViewPose {
            eye: [0.0; 3],
            rotation: Rotator::default(),
            fly: false,
        };
        let pose = idle_layer.arms_mut().advance_steps(1, 1.0 / 60.0).unwrap();
        idle_layer.set_feel_offset(([0.0; 3], [-0.34, 0.0, 0.0]));
        let clamped_place = idle_layer.compute_placement_for_pose(&pose, &view).unwrap();
        idle_layer.set_feel_offset((
            [0.0; 3],
            [NATIVE_ARMS_MIN_NON_ADS_FEEL_PITCH_RAD, 0.0, 0.0],
        ));
        let ref_place = idle_layer.compute_placement_for_pose(&pose, &view).unwrap();
        for axis in 0..3 {
            assert!(
                (clamped_place.translation[axis] - ref_place.translation[axis]).abs() < 1e-6,
                "guarded downward pitch must match -0.10 rad placement on axis {axis}"
            );
        }
    }

    #[test]
    fn direct_player_view_offset_and_aspect_hfov_keep_skinned_shoulder_vertices_offscreen() {
        use crate::anim::skin::skin;
        use ow_assets::skeletal::{Influence, SkinSection, SkinVertex};
        use ow_core::num::{cos_f64, sin_f64};

        // 1. Verify viewmodel_projection_matrix_hfov honors true 1.0/aspect across 16:9 and 16:10:
        //    Horizontal projection scale (col[0][0] in view space -> col[1][0] in UE-to-NDC) must
        //    match 1 / tan(hfov/2) on BOTH 1280x720 (16:9) AND 1920x1200 (16:10) so 16:10 displays
        //    do not zoom the gun 10% larger horizontally!
        let p_16x9 = viewmodel_projection_matrix_hfov((1280, 720), 45.0).expect("16:9 proj");
        let p_16x10 = viewmodel_projection_matrix_hfov((1920, 1200), 45.0).expect("16:10 proj");
        let expected_hx = 1.0 / ow_core::num::tan_f64(22.5_f64.to_radians());
        assert!(
            (f64::from(p_16x9.cols[0][0]) - expected_hx).abs() < 1e-4,
            "16:9 horizontal focal scale must match 45 deg HFOV ({expected_hx:?}), got {:?}",
            p_16x9.cols[0][0]
        );
        assert!(
            (f64::from(p_16x10.cols[0][0]) - expected_hx).abs() < 1e-4,
            "16:10 horizontal focal scale must match 45 deg HFOV ({expected_hx:?}), got {:?}",
            p_16x10.cols[0][0]
        );
        assert!(
            p_16x10.cols[1][1] < p_16x9.cols[1][1],
            "16:10 vertical focal scale must widen naturally vs 16:9 (keeping exact 45 deg HFOV)"
        );

        // 2. Build a synthetic skinned Hands_Siren rig with L_Clav, R_Clav, L_Upperarm, R_Upperarm,
        //    and an animated Camera bone (simulating Reload_Dahl camera shake/pitch/roll!).
        //    Verify direct PlayerViewOffset anchoring ignores Camera bone animation AND skinned
        //    shoulder vertices stay strictly below y = 720 across Idle, Sprint, Draw, Reload,
        //    Melee, and PhaselockCast — even combined with PlayWorld::step_live_gun_feel_and_viewmodel!
        let id = [0.0f32, 0.0, 0.0, 1.0];
        let q_axis = |axis: [f64; 3], deg: f64| -> [f32; 4] {
            let h = (deg * 0.5).to_radians();
            let s = sin_f64(h);
            [
                (axis[0] * s) as f32,
                (axis[1] * s) as f32,
                (axis[2] * s) as f32,
                cos_f64(h) as f32,
            ]
        };
        let cam_rest = [9.42, -2.15, -0.36];
        let cam_shake_rot = q_axis([0.0, -1.0, 0.0], -18.0);
        let cam_shake_pos = [7.0, -5.0, -6.5];

        let bones = vec![
            Bone::new("Root", None, BoneTransform::new(id, [0.0; 3])),
            Bone::new("Camera", Some(0), BoneTransform::new(id, cam_rest)),
            Bone::new("L_Clav", Some(0), BoneTransform::new(id, [35.5, -6.1, -26.5])),
            Bone::new("R_Clav", Some(0), BoneTransform::new(id, [29.3, 2.1, -26.5])),
            Bone::new("L_Upperarm", Some(0), BoneTransform::new(id, [23.4, -15.9, -29.9])),
            Bone::new("R_Upperarm", Some(0), BoneTransform::new(id, [17.3, 12.6, -24.9])),
            Bone::new("R_Weapon_Bone", Some(0), BoneTransform::new(id, [67.2, 8.7, -15.7])),
        ];
        let verts = vec![
            SkinVertex::new([35.5, -6.1, -24.5], [0.0, 0.0], 0, vec![Influence::new(2, 1.0)]),
            SkinVertex::new([29.3, 2.1, -24.5], [0.0, 0.0], 1, vec![Influence::new(3, 1.0)]),
            SkinVertex::new([23.4, -15.9, -25.5], [0.0, 0.0], 2, vec![Influence::new(4, 1.0)]),
            SkinVertex::new([17.3, 12.6, -21.5], [0.0, 0.0], 3, vec![Influence::new(5, 1.0)]),
        ];
        let mesh = SkeletalMesh::new(
            bones,
            verts,
            vec![0, 1, 2, 1, 2, 3],
            vec![SkinSection::new(0, 0, 2)],
            vec!["Mat0".to_string()],
        );
        let skeleton = Skeleton::new(&mesh).expect("skeleton");
        let make_clip = |name: &str, frames: usize, cam_rot: [f32; 4], cam_pos: [f32; 3]| -> BoundClip {
            BoundClip::new(
                name,
                30.0,
                frames,
                vec![
                    Some(vec![BoneTransform::new(id, [0.0; 3]); frames]),
                    Some(vec![BoneTransform::new(cam_rot, cam_pos); frames]),
                    Some(vec![BoneTransform::new(id, [35.5, -6.1, -26.5]); frames]),
                    Some(vec![BoneTransform::new(id, [29.3, 2.1, -26.5]); frames]),
                    Some(vec![BoneTransform::new(id, [23.4, -15.9, -29.9]); frames]),
                    Some(vec![BoneTransform::new(id, [17.3, 12.6, -24.9]); frames]),
                    Some(vec![BoneTransform::new(id, [67.2, 8.7, -15.7]); frames]),
                ],
            )
        };
        let mut by_family = DetMap::new();
        by_family.insert(
            WeaponFamily::Pistol,
            NativeWeaponClips {
                idle: Some(make_clip("Idle", 6, id, cam_rest)),
                reload: Some(make_clip("Reload_Dahl", 30, cam_shake_rot, cam_shake_pos)),
                equip: Some(make_clip("Draw", 15, cam_shake_rot, cam_shake_pos)),
                ..NativeWeaponClips::default()
            },
        );
        let mut ext_by_family = DetMap::new();
        ext_by_family.insert(
            WeaponFamily::Pistol,
            NativeWeaponExtendedClips {
                sprint: Some(make_clip("Sprint", 18, cam_shake_rot, cam_shake_pos)),
                ..NativeWeaponExtendedClips::default()
            },
        );
        let arms = Arms::from_native_clips(
            mesh,
            skeleton,
            TreeDef::empty("Syn.DirectPVO"),
            ClipLibrary::new(),
            vec![[0.0, 0.0, 1.0]; 4],
            1,
            NativeHandsClips {
                by_family,
                melee: Some(make_clip("Melee", 18, cam_shake_rot, cam_shake_pos)),
                phaselock_cast: Some(make_clip("Phase_Lock_Lift", 26, cam_shake_rot, cam_shake_pos)),
                anim_set_count: 1,
                sequence_count: 6,
                ..NativeHandsClips::default()
            },
        )
        .expect("arms");
        let mut layer = ArmsLayer::new(arms).with_native_extended_clips(NativeHandsExtendedClips {
            by_family: ext_by_family,
        });
        layer.set_unarmed(false);
        layer.set_weapon_family(WeaponFamily::Pistol);
        layer.set_weapon_manufacturer(Some("Dahl"));

        // Pair with live PlayWorld native-arms feel output during reload & sprint.
        use crate::loadout::{FiringRangeElement, PlayLoadout, build_firing_range_elemental_weapon};
        use crate::movement::collide::CollisionWorld;
        use crate::movement::mover::{MovementParams, Mover};
        use crate::sim::{HostCommand, PlayActions, PlayInput, Simulation};

        let frame_60 = Duration::from_secs_f64(1.0 / 60.0);
        let world = CollisionWorld::new(Vec::new());
        let mover = Mover::spawn(
            MovementParams::maya(),
            [0.0, 0.0, 100.0],
            Rotator::default(),
        );
        let stats = std::rc::Rc::new(std::cell::RefCell::new(crate::play::PlayStats::default()));
        let pistol = build_firing_range_elemental_weapon(FiringRangeElement::Fire, 1);
        let mut sim = crate::play::PlayWorld::new(world, mover, None, stats)
            .with_loadout(PlayLoadout::new(vec![pistol]));
        sim.set_native_arms_active(true);

        let view = ViewPose {
            eye: [0.0; 3],
            rotation: Rotator::default(),
            fly: false,
        };
        let vp = layer.active_view_projection(&view, (1280, 720)).expect("vp");
        let project_y = |p: [f64; 3]| -> f64 {
            let c = vp.apply([p[0] as f32, p[1] as f32, p[2] as f32, 1.0]);
            let ndc_y = f64::from(c[1]) / f64::from(c[3]);
            (0.5 - ndc_y * 0.5) * 720.0
        };

        let actions = [
            ("Idle", None, false),
            ("Sprint", None, true),
            ("Draw", Some(ArmsAction::Equip), false),
            ("Reload_Dahl", Some(ArmsAction::Reload), false),
            ("Melee", Some(ArmsAction::Melee), false),
            ("Phase_Lock_Lift", Some(ArmsAction::PhaselockCast), false),
        ];
        for (label, act, sprinting) in actions {
            layer.set_sprinting(sprinting);
            let mut trigger_sim_reload = false;
            if let Some(a) = act {
                if a == ArmsAction::Reload {
                    layer.trigger_reload_with_duration(1.0).expect("reload");
                    // Fire 1 shot so PlayWorld reload triggers cleanly on the first frame.
                    let _ = sim.step(
                        &[HostCommand::Play(PlayInput {
                            fire: true,
                            ..PlayInput::default()
                        })],
                        frame_60,
                    );
                    trigger_sim_reload = true;
                } else {
                    layer.trigger_action(a).expect("trigger");
                }
            } else {
                let _ = layer.trigger_action(ArmsAction::Idle);
            }
            for step in 0..30u32 {
                let mut cmds = vec![HostCommand::Play(PlayInput {
                    forward: sprinting,
                    fast: sprinting,
                    ..PlayInput::default()
                })];
                if trigger_sim_reload && step == 0 {
                    cmds.push(HostCommand::PlayActions(PlayActions::new(false, true, false)));
                }
                let snap = sim.step(&cmds, frame_60).expect("sim step");
                let feel = snap.weapon_feel_offset;
                layer.set_feel_offset(feel);
                let pose = layer.arms_mut().advance_steps(1, 1.0 / 60.0).expect("pose");
                let place = layer.compute_placement_for_pose(&pose, &view).expect("place");
                let mats = skin_matrices(&layer.arms().skeleton, &pose);
                let skinned = skin(&layer.arms().mesh, &mats).expect("skin");
                for (vi, v) in skinned.iter().enumerate() {
                    let wp = place.point(v.map(f64::from));
                    let py = project_y(wp);
                    assert!(
                        py > 720.0,
                        "[{label} step={step} vert={vi}] skinned shoulder vertex intruded above y=720: wp={wp:?} py={py:?}"
                    );
                }
            }
        }
    }

    #[test]
    #[ignore = "requires local Borderlands 2 installation"]
    fn real_install_hands_siren_shoulder_vertices_stay_offscreen_across_all_clips() {
        use std::path::PathBuf;
        use ow_core::ParityMode;
        use ow_defs::identity::IdentityPolicy;
        use crate::anim::skin::skin;
        use crate::loadout::{FiringRangeElement, PlayLoadout, build_firing_range_elemental_weapon};
        use crate::material::MaterialLibrary;
        use crate::movement::collide::CollisionWorld;
        use crate::movement::mover::{MovementParams, Mover};
        use crate::scene::{Scene, SceneAssets};
        use crate::sim::{HostCommand, PlayActions, PlayInput, Simulation};
        use crate::viewmodel::{
            WeaponViewmodelClass, evaluate_reload_cadence_pose, load_native_maya_arms,
        };

        let root = std::env::var_os("OPENWILLOW_BL2")
            .or_else(|| std::env::var_os("OW_BL2_ROOT"))
            .or_else(|| std::env::var_os("OW_GAME_DIR"))
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2")
            });
        let cooked = ow_core::install::cooked_or_join(&root).expect("cooked dir");
        let mut defs = DefStore::open(
            cooked.clone(),
            IdentityPolicy::FirstInScanOrder,
            ParityMode::Off,
        )
        .expect("DefStore");
        let mut space = ObjectSpace::new();
        let scene = Scene::empty("Sanctuary_P", SceneAssets::new(cooked.clone()));
        let mut library = MaterialLibrary::default();
        let (mut arms_layer, _rep) =
            load_native_maya_arms(&cooked, &mut defs, &mut space, &scene, &mut library)
                .expect("load_native_maya_arms");

        let shoulder_names = ["L_Clav", "R_Clav", "L_Upperarm", "R_Upperarm"];
        let shoulder_bone_indices: Vec<(&str, usize)> = shoulder_names
            .iter()
            .map(|&name| {
                (
                    name,
                    arms_layer
                        .arms()
                        .mesh
                        .bone_index(name)
                        .unwrap_or_else(|| panic!("missing Hands_Siren bone {name}")),
                )
            })
            .collect();
        let l_upper_idx = shoulder_bone_indices[2].1;

        // Collect every skinned vertex whose dominant influence (>= 0.5) is on `L_Clav`, `R_Clav`,
        // `L_Upperarm`, or `R_Upperarm`. Distinguish proximal shoulder-cap vertices (closer to the
        // shoulder joint than to the elbow `L_Forearm`/`R_Forearm` in bind pose) from distal
        // elbow/bicep vertices that naturally rise near the bottom edge during full-arm reaches
        // (`Reload_Jakobs`, `Melee`, `Phase_Lock_Lift`).
        let l_forearm_idx = arms_layer
            .arms()
            .mesh
            .bone_index("L_Forearm")
            .or_else(|| arms_layer.arms().mesh.bone_index("L_Lowerarm"))
            .or_else(|| arms_layer.arms().mesh.bone_index("L_LowerArm"));
        let r_forearm_idx = arms_layer
            .arms()
            .mesh
            .bone_index("R_Forearm")
            .or_else(|| arms_layer.arms().mesh.bone_index("R_Lowerarm"))
            .or_else(|| arms_layer.arms().mesh.bone_index("R_LowerArm"));
        println!(
            "HANDS_SIREN bones={:?} l_forearm_idx={l_forearm_idx:?} r_forearm_idx={r_forearm_idx:?}",
            arms_layer
                .arms()
                .mesh
                .bones
                .iter()
                .map(|b| b.name.as_str())
                .collect::<Vec<_>>()
        );
        let bind_model = &arms_layer.arms().skeleton.bind_model;
        let dist3_sq = |a: [f64; 3], b: [f64; 3]| -> f64 {
            let dx = a[0] - b[0];
            let dy = a[1] - b[1];
            let dz = a[2] - b[2];
            dx * dx + dy * dy + dz * dz
        };
        let primary_shoulder_verts: Vec<(usize, &str, bool)> = arms_layer
            .arms()
            .mesh
            .vertices
            .iter()
            .enumerate()
            .filter_map(|(vi, v)| {
                let top = v
                    .influences
                    .iter()
                    .max_by(|a, b| a.weight.total_cmp(&b.weight))?;
                let matched = shoulder_bone_indices
                    .iter()
                    .find(|&&(_, bi)| bi == top.bone && top.weight >= 0.5)?;
                let vp = v.position.map(f64::from);
                let is_proximal_shoulder = match matched.0 {
                    "L_Upperarm" => l_forearm_idx.is_none_or(|fi| {
                        dist3_sq(vp, bind_model[matched.1].translation)
                            <= dist3_sq(vp, bind_model[fi].translation)
                    }),
                    "R_Upperarm" => r_forearm_idx.is_none_or(|fi| {
                        dist3_sq(vp, bind_model[matched.1].translation)
                            <= dist3_sq(vp, bind_model[fi].translation)
                    }),
                    _ => true,
                };
                Some((vi, matched.0, is_proximal_shoulder))
            })
            .collect();
        assert!(
            !primary_shoulder_verts.is_empty(),
            "Hands_Siren must have skinned vertices weighted to shoulder/upperarm bones"
        );
        let l_upper_verts: Vec<usize> = primary_shoulder_verts
            .iter()
            .filter(|&&(_, name, _)| name == "L_Upperarm")
            .map(|&(vi, _, _)| vi)
            .collect();
        assert!(!l_upper_verts.is_empty(), "Hands_Siren must have L_Upperarm vertices");

        let view = ViewPose {
            eye: [0.0; 3],
            rotation: Rotator::default(),
            fly: false,
        };
        let eye_aff = Placement::new(view.eye, view.rotation, 1.0, [1.0; 3])
            .affine()
            .expect("eye");
        let vp = arms_layer
            .active_view_projection(&view, (1280, 720))
            .expect("45 deg HFOV vp");
        let project_px = |p: [f64; 3]| -> (f64, f64) {
            let c = vp.apply([p[0] as f32, p[1] as f32, p[2] as f32, 1.0]);
            let nx = f64::from(c[0]) / f64::from(c[3]);
            let ny = f64::from(c[1]) / f64::from(c[3]);
            ((0.5 + nx * 0.5) * 1280.0, (0.5 - ny * 0.5) * 720.0)
        };

        // --- BEFORE vs AFTER mathematical comparison during Reload_Dahl ---
        let cam_idx = arms_layer.arms().camera_bone;
        let bind_cam = arms_layer.arms().skeleton.bind_model[cam_idx];
        let idle_pistol_clip = arms_layer
            .arms()
            .native_clips
            .as_ref()
            .and_then(|nc| nc.idle_for(WeaponFamily::Pistol))
            .expect("Pistol Idle")
            .clone();
        let idle_pose0 = arms_layer
            .arms()
            .skeleton
            .sample(&idle_pistol_clip, 0.0, Wrap::Clamp)
            .expect("sample Idle0");
        println!(
            "HANDS_SIREN bind_cam={:?} rows={:?}",
            bind_cam.translation, bind_cam.rows
        );
        println!(
            "HANDS_SIREN idle0_cam={:?} rows={:?}",
            idle_pose0.model[cam_idx].translation, idle_pose0.model[cam_idx].rows
        );
        println!(
            "HANDS_SIREN idle0_root={:?} idle0_l_upper={:?} idle0_r_weap={:?}",
            idle_pose0.model[0].translation,
            idle_pose0.model[l_upper_idx].translation,
            arms_layer
                .arms()
                .mesh
                .bone_index("R_Weapon_Bone")
                .map(|i| idle_pose0.model[i].translation)
        );
        let reload_dahl_clip = arms_layer
            .native_extended_clips()
            .reload_exact(WeaponFamily::Pistol, Some("Dahl"), false)
            .expect("Reload_Dahl clip must be bound")
            .clone();
        let dahl_dur = clip_duration_secs(&reload_dahl_clip);
        let dahl_pvo = player_view_offset_for_weapon(WeaponFamily::Pistol, Some("Dahl"));
        let mut before_min_l_upper_joint_y = f64::INFINITY;
        let mut before_min_l_upper_vert_y = f64::INFINITY;
        let mut before_worst_frame = 0usize;
        let mut after_min_l_upper_joint_y = f64::INFINITY;
        let mut after_min_l_upper_vert_y = f64::INFINITY;
        let mut after_worst_frame = 0usize;

        arms_layer.set_unarmed(false);
        arms_layer.set_weapon_family(WeaponFamily::Pistol);
        arms_layer.set_weapon_manufacturer(Some("Dahl"));
        arms_layer.set_ads_blend(0.0);
        arms_layer.set_sprinting(false);
        arms_layer.set_feel_offset(([0.0; 3], [0.0; 3]));

        let weapon_sock = arms_layer.weapon_socket().cloned().expect("weapon socket");
        for f in 0..reload_dahl_clip.frame_count {
            let t = f as f64 / f64::from(reload_dahl_clip.frame_rate);
            let frac = if dahl_dur > 1e-6 {
                (t / dahl_dur).clamp(0.0, 1.0) as f32
            } else {
                0.0
            };
            let pose = arms_layer
                .arms()
                .skeleton
                .sample(&reload_dahl_clip, t, Wrap::Clamp)
                .expect("sample Reload_Dahl");
            let mats = skin_matrices(&arms_layer.arms().skeleton, &pose);
            let skinned = skin(&arms_layer.arms().mesh, &mats).expect("skin Reload_Dahl");

            // BEFORE (legacy buggy pipeline): rigid_inverse(cam) + (PVO + CAMERA_BONE_OFFSET_UU) +
            // old RELOAD_FRAMING_LIFT(2.0, 0, 4.8) + Wave 14 reload_cadence_pose pivoted at R_Weapon_Bone.
            let old_lift_env =
                ow_core::num::sin_f64(std::f64::consts::PI * f64::from(frac)).clamp(0.0, 1.0);
            let old_origin = [
                f64::from(dahl_pvo[0] + CAMERA_BONE_OFFSET_UU[0]) + 2.0 * old_lift_env,
                f64::from(dahl_pvo[1] + CAMERA_BONE_OFFSET_UU[1]),
                f64::from(dahl_pvo[2] + CAMERA_BONE_OFFSET_UU[2]) + 4.8 * old_lift_env,
            ];
            let cam_inv = rigid_inverse(&pose.model[arms_layer.arms().camera_bone]);
            let old_orig_aff = Affine {
                rows: Affine::IDENTITY.rows,
                translation: old_origin,
            };
            let mut old_cam = cam_inv.then(&old_orig_aff);
            let rc = evaluate_reload_cadence_pose(WeaponViewmodelClass::Pistol, frac);
            let old_rot = [
                rc.rot_offset_rad[0].max(NATIVE_ARMS_MIN_NON_ADS_FEEL_PITCH_RAD),
                rc.rot_offset_rad[1],
                rc.rot_offset_rad[2],
            ];
            let old_pivot = socket_world_affine(
                &arms_layer.arms().skeleton,
                &pose,
                &old_cam,
                &weapon_sock.bone_name,
                &weapon_sock.placement(),
            )
            .map_or(FALLBACK_FEEL_PIVOT_CAM_UU, |w| w.translation);
            let old_rot_aff = feel_local_affine([0.0; 3], old_rot);
            let old_to_p = Affine {
                rows: Affine::IDENTITY.rows,
                translation: [-old_pivot[0], -old_pivot[1], -old_pivot[2]],
            };
            let old_from_p = Affine {
                rows: Affine::IDENTITY.rows,
                translation: [
                    old_pivot[0] + f64::from(rc.pos_offset_uu[0]),
                    old_pivot[1] + f64::from(rc.pos_offset_uu[1]),
                    old_pivot[2] + f64::from(rc.pos_offset_uu[2]),
                ],
            };
            old_cam = old_cam.then(&old_to_p.then(&old_rot_aff).then(&old_from_p));
            let old_place = old_cam.then(&eye_aff);
            let old_joint_y = project_px(pose.model[l_upper_idx].then(&old_place).translation).1;
            let old_vert_y = l_upper_verts
                .iter()
                .map(|&vi| project_px(old_place.point(skinned[vi].map(f64::from))).1)
                .fold(f64::INFINITY, f64::min);
            if old_vert_y < before_min_l_upper_vert_y {
                before_worst_frame = f;
            }
            before_min_l_upper_joint_y = before_min_l_upper_joint_y.min(old_joint_y);
            before_min_l_upper_vert_y = before_min_l_upper_vert_y.min(old_vert_y);

            // AFTER (new BL2-accurate direct PlayerViewOffset pipeline, zero reload lift, zero W14 double-stack).
            let new_place = arms_layer
                .compute_placement_for_pose(&pose, &view)
                .expect("new Reload_Dahl placement");
            let new_joint_y = project_px(pose.model[l_upper_idx].then(&new_place).translation).1;
            let new_vert_y = l_upper_verts
                .iter()
                .map(|&vi| project_px(new_place.point(skinned[vi].map(f64::from))).1)
                .fold(f64::INFINITY, f64::min);
            if new_vert_y < after_min_l_upper_vert_y {
                after_worst_frame = f;
            }
            after_min_l_upper_joint_y = after_min_l_upper_joint_y.min(new_joint_y);
            after_min_l_upper_vert_y = after_min_l_upper_vert_y.min(new_vert_y);
        }
        println!(
            "RELOAD_DAHL L_Upperarm BEFORE: min_joint_y={before_min_l_upper_joint_y:?} min_skinned_vert_y={before_min_l_upper_vert_y:?} (frame={before_worst_frame})"
        );
        println!(
            "RELOAD_DAHL L_Upperarm AFTER:  min_joint_y={after_min_l_upper_joint_y:?} min_skinned_vert_y={after_min_l_upper_vert_y:?} (frame={after_worst_frame})"
        );

        // --- Full clip sweep with live PlayWorld::step_live_gun_feel_and_viewmodel ---
        let frame_60 = Duration::from_secs_f64(1.0 / 60.0);
        let world = CollisionWorld::new(Vec::new());
        let mover = Mover::spawn(
            MovementParams::maya(),
            [0.0, 0.0, 100.0],
            Rotator::default(),
        );
        let stats = std::rc::Rc::new(std::cell::RefCell::new(crate::play::PlayStats::default()));
        let pistol = build_firing_range_elemental_weapon(FiringRangeElement::Fire, 1);
        let mut sim = crate::play::PlayWorld::new(world, mover, None, stats)
            .with_loadout(PlayLoadout::new(vec![pistol]));
        sim.set_native_arms_active(true);

        let pistol_clips = arms_layer
            .arms()
            .native_clips
            .as_ref()
            .and_then(|nc| nc.by_family.get(&WeaponFamily::Pistol))
            .expect("Pistol native clips")
            .clone();
        let clips_to_check: Vec<(&str, &str, BoundClip, bool, bool)> = vec![
            (
                "Idle",
                "Dahl",
                pistol_clips.idle.clone().expect("Pistol Idle"),
                false,
                false,
            ),
            (
                "Sprint",
                "Dahl",
                arms_layer
                    .native_extended_clips()
                    .sprint_for(WeaponFamily::Pistol)
                    .expect("Pistol Sprint")
                    .clone(),
                true,
                false,
            ),
            (
                "Draw",
                "Dahl",
                pistol_clips.equip.clone().expect("Pistol Draw"),
                false,
                false,
            ),
            ("Reload_Dahl", "Dahl", reload_dahl_clip, false, true),
            (
                "Reload_Jakobs",
                "Jakobs",
                arms_layer
                    .native_extended_clips()
                    .reload_exact(WeaponFamily::Pistol, Some("Jakobs"), false)
                    .expect("Reload_Jakobs")
                    .clone(),
                false,
                true,
            ),
            (
                "Melee",
                "Dahl",
                arms_layer
                    .arms()
                    .native_clips
                    .as_ref()
                    .and_then(|nc| nc.melee.clone())
                    .expect("Siren Melee"),
                false,
                false,
            ),
            (
                "Phase_Lock_Lift",
                "Dahl",
                arms_layer
                    .arms()
                    .native_clips
                    .as_ref()
                    .and_then(|nc| nc.phaselock_cast.clone())
                    .expect("Phase_Lock_Lift"),
                false,
                false,
            ),
        ];

        for (label, mfr, clip, sprinting, reloading) in clips_to_check {
            arms_layer.set_unarmed(false);
            arms_layer.set_weapon_family(WeaponFamily::Pistol);
            arms_layer.set_weapon_manufacturer(Some(mfr));
            arms_layer.set_ads_blend(0.0);
            arms_layer.set_sprinting(sprinting);
            if reloading {
                // Spend 1 round so PlayWorld reload triggers cleanly on frame 0.
                let _ = sim.step(
                    &[HostCommand::Play(PlayInput {
                        fire: true,
                        ..PlayInput::default()
                    })],
                    frame_60,
                );
            }

            let mut worst_proximal_info: Option<(usize, usize, [f64; 3], f64, f64)> = None;
            let mut min_y_by_bone = [f64::INFINITY; 4];
            let mut min_proximal_y_by_bone = [f64::INFINITY; 4];
            let mut min_joint_y_by_bone = [f64::INFINITY; 4];
            for f in 0..clip.frame_count {
                let mut cmds = vec![HostCommand::Play(PlayInput {
                    forward: sprinting,
                    fast: sprinting,
                    ..PlayInput::default()
                })];
                if reloading && f == 0 {
                    cmds.push(HostCommand::PlayActions(PlayActions::new(false, true, false)));
                }
                let snap = sim.step(&cmds, frame_60).expect("sim step");
                let feel = snap.weapon_feel_offset;
                arms_layer.set_feel_offset(feel);

                let t = f as f64 / f64::from(clip.frame_rate);
                let pose = arms_layer
                    .arms()
                    .skeleton
                    .sample(&clip, t, Wrap::Clamp)
                    .expect("sample clip");
                let place = arms_layer
                    .compute_placement_for_pose(&pose, &view)
                    .expect("placement");
                let mats = skin_matrices(&arms_layer.arms().skeleton, &pose);
                let skinned = skin(&arms_layer.arms().mesh, &mats).expect("skin");

                for (bi_slot, &(bname, bidx)) in shoulder_bone_indices.iter().enumerate() {
                    let jy = project_px(pose.model[bidx].then(&place).translation).1;
                    min_joint_y_by_bone[bi_slot] = min_joint_y_by_bone[bi_slot].min(jy);
                    assert!(
                        jy > 720.0,
                        "[{label} f={f}] joint {bname} projected above y=720: y={jy:?}"
                    );
                }
                for &(vi, bname, is_proximal_shoulder) in &primary_shoulder_verts {
                    let bi_slot = shoulder_names
                        .iter()
                        .position(|&n| n == bname)
                        .expect("slot");
                    let wp = place.point(skinned[vi].map(f64::from));
                    let (px, py) = project_px(wp);
                    min_y_by_bone[bi_slot] = min_y_by_bone[bi_slot].min(py);
                    if is_proximal_shoulder {
                        if py < min_proximal_y_by_bone[bi_slot] {
                            min_proximal_y_by_bone[bi_slot] = py;
                            if bi_slot == 2 {
                                worst_proximal_info = Some((f, vi, wp, px, py));
                            }
                        }
                    }
                }
            }
            println!(
                "CLIP [{label}] ({} frames): proximal_shoulder_min_y=[L_Upper:{:?}, R_Upper:{:?}] all_upper_min_y=[L_Upper:{:?}, R_Upper:{:?}] joint_min_y=[L_Clav:{:?}, R_Clav:{:?}, L_Upper:{:?}, R_Upper:{:?}] worst_L={worst_proximal_info:?}",
                clip.frame_count,
                min_proximal_y_by_bone[2],
                min_proximal_y_by_bone[3],
                min_y_by_bone[2],
                min_y_by_bone[3],
                min_joint_y_by_bone[0],
                min_joint_y_by_bone[1],
                min_joint_y_by_bone[2],
                min_joint_y_by_bone[3]
            );
            // Every shoulder/clavicle/upper-arm joint stays strictly off-screen (> 720) across all
            // 7 clips, and for Idle/Sprint/Draw/Reload_Dahl ALL skinned L_Upperarm/R_Upperarm
            // vertices stay completely below y = 720.
            if matches!(label, "Idle" | "Sprint" | "Draw" | "Reload_Dahl") {
                for (bi_slot, &bname) in shoulder_names.iter().enumerate() {
                    if min_y_by_bone[bi_slot].is_finite() {
                        assert!(
                            min_y_by_bone[bi_slot] > 720.0,
                            "[{label}] upperarm vertex ({bname}) projected onto screen (<=720): min_y={:?}",
                            min_y_by_bone[bi_slot]
                        );
                    }
                }
            }
        }
    }
}
