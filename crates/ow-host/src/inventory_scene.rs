//! Owner: lane P4-SCENE-MAYA-GLASS (`lane/p4-inventory-maya-backdrop-glass`), extended by
//! T1-MAYA-ECHO (`lane/t1-maya-echo-world-lighting-async`) and lane WC-2
//! (`lane/wc-2-deployed-skills-3d-inspect`). Strictly lazy / async-prewarmable 3rd-person Maya ECHO
//! display actor renderer for Borderlands 2's Inventory screen, plus smooth damped 3D Inspect/Vendor
//! turntable orbit inertia (`InspectOrbitController`) and rarity-tuned 3-point studio rim-lighting
//! presets (`InspectRarityTier`, `InspectStudioLightingPreset`).
//!
//! AI-assisted (Antigravity / Gemini 4 Neon).
//!
//! ## Verification status (`AGENTS.md` rule 7)
//! Every host presentation rule in this module is a clean-room approximation and remains
//! **UNVERIFIED** in the running game (no live `bl-sdk` session was run on this lane):
//! - Native `.upk` decoding of Maya's 3rd-person body (`Char_Siren.Mesh.Skel_SirenBody` from
//!   `GD_Siren_Streaming_SF.upk`) and default head (`CD_Heads_Siren_MainGame.Skel_Siren000` from
//!   `CD_Siren_Head_Default_SF.upk`) via `ow_assets::skeletal_lods::lod0_to_skeletal_mesh`.
//! - Native `.upk` `StaticMesh` decoding of the held 3D ECHO communicator
//!   (`prop_interactive.Meshes.Echo_Communicator` from `Sanctuary_Dynamic.upk`, falling back to
//!   `prop_interactive.Meshes.DataRecorder_01_Active` from `Startup.upk`) via
//!   `ow_assets::mesh::read_mesh`, converted to a 1-bone `SkeletalMesh` and attached to Maya's
//!   posed hand bone with subtle cyan holographic glow (`UNVERIFIED`).
//! - Native `.upk` `AnimSequence` pose decoding (`Anim_Siren.Base_Siren` -> `Idle_Inventory`, with
//!   graceful fallback through `Anim_Siren.Rifle_Siren` -> `Idle_Inventory`, `Idle_var1`, and bind
//!   pose) via `ow_assets::anim_seq::load_anim_set`, plus master-pose bone-name transfer onto
//!   `Skel_Siren000`.
//! - Native `Texture2D` diffuse + tangent-space normal-map decoding (`SirenBody_Dif`/`_Nrm`,
//!   `SirenHead_Dif`/`_Nrm`, and `Echo_Communicator_DIF`/`_NRM`) from the installed game's cooked
//!   packages and `CharTextures.tfc` / `Textures.tfc`.
//! - Closer knees/thighs-up framing at `ScreenX = 0.865`, `HeadTopScreenY = 0.125`,
//!   `DistanceCm = 220.0`, `YawDeg = 204.0` (`UNVERIFIED`), dedicated reverse-Z depth buffer via
//!   [`SkinnedMesh::draw`] + [`SkinnedMesh::draw_into_depth`], Sanctuary-matched world lighting
//!   blended with a cyan ECHO holographic key/rim (`echo_maya_lighting_with_world`), and BL2 comic
//!   silhouette ink contours (`UNVERIFIED`).
//! - 3D Inventory & Vendor `[F]` Inspect smooth damped turntable inertia (`InspectOrbitController`:
//!   yaw wrap `[0, 360)`, pitch clamp `[-70, 70] deg`, zoom clamp `[0.55, 2.2]`, idle auto-turntable
//!   resume, NaN-safe) and rarity-tuned 3-point studio rim-lighting presets across all 7 rarity tiers
//!   (`InspectRarityTier`, `InspectStudioLightingPreset`, `inspect_studio_lighting_for_rarity`,
//!   `inspect_studio_lighting_for_basis_and_rarity`): clean-room host visual tuning, **UNVERIFIED**.
//!
//! ## Zero-overhead & zero-stall guarantee
//! [`InventoryMayaStage::new`] allocates zero GPU buffers, zero textures, and reads zero package
//! files. Calling [`InventoryMayaStage::encode`], [`InventoryMayaStage::encode_into`], or
//! [`InventoryMayaStage::encode_into_with_lighting`] with `visible == false` (closed inventory,
//! Compare mode, or Inspect mode) is a pure O(1) no-op. Heavy CPU `.upk`/TFC decoding and
//! `Master_Player` skin baking run off-thread via [`PreparedMayaAssets::load_cpu`] (`Send`), and
//! [`InventoryMayaStage::install_prepared`] uploads buffers into shared [`SkinnedSharedPipelines`]
//! in a few milliseconds without recompiling the skinned WGSL shader.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use ow_assets::anim_seq::load_anim_set;
use ow_assets::animation::BoundClip;
use ow_assets::mesh::{MeshLod, read_mesh};
use ow_assets::skeletal::{Bone, BoneTransform, Influence, SkinSection, SkinVertex, SkeletalMesh};
use ow_assets::skeletal_lods::lod0_to_skeletal_mesh;
#[cfg(test)]
use ow_assets::tfc::TfcStore;
use ow_assets::texture::{GpuTexture, TextureAsset, read_texture_for_gpu};
#[cfg(test)]
use ow_assets::texture::read_texture;
use ow_core::install;
use ow_core::num::{exp_f64, pow_f32, sqrt_f64, tan_f64, trunc_i32_f64};
use ow_core::units::Rotator;
use ow_package::package::Package;
use ow_package::props::{self, ArrayScope, ArrayTyper, ElementType, NoArrayTypes, PropEntry, PropValue};

use crate::anim::gpu::{
    SKIN_COLOR, SkinnedMaterialInput, SkinnedMaterialSpec, SkinnedMesh, SkinnedSharedPipelines,
    socket_world_affine,
};
use crate::anim::math::affine as local_affine;
use crate::anim::pose::{Pose, Skeleton, Wrap};
use crate::anim::skin::skin_matrices;
use crate::frame::{Affine, Mat4, Placement, ToEngine, perspective_reverse_z_infinite, view_matrix};
use crate::inventory_thumbs::InspectViewParams;
use crate::material::{RemasterTextureIndex, cap_gpu_texture_mips};
use crate::render::{FogParams, Lighting};
use crate::world::maya_preload::MAYA_MESH_PATH;

// ---------------------------------------------------------------------------------------------------------------
// Constants (asset paths and verified Inventory Maya framing targets)
// ---------------------------------------------------------------------------------------------------------------

/// Installed cooked package holding Maya's 3rd-person body mesh, body textures, and Siren AnimSets.
pub const SIREN_STREAMING_PACKAGE: &str = "GD_Siren_Streaming_SF.upk";
/// Installed cooked package holding Maya's default 3rd-person head mesh and head textures.
pub const SIREN_HEAD_DEFAULT_PACKAGE: &str = "CD_Siren_Head_Default_SF.upk";
/// Installed cooked package holding Maya's default skin textures (fallback texture source).
pub const SIREN_SKIN_DEFAULT_PACKAGE: &str = "CD_Siren_Skin_Default_SF.upk";
/// Primary installed cooked package holding the 3D ECHO communicator static mesh (`Sanctuary_Dynamic.upk`).
pub const ECHO_PRIMARY_PACKAGE: &str = "Sanctuary_Dynamic.upk";
/// Universal fallback installed cooked package holding `DataRecorder_01_Active` on every map (`Startup.upk`).
pub const ECHO_FALLBACK_PACKAGE: &str = "Startup.upk";

/// Maya's 3rd-person skeletal body mesh export path (`"Char_Siren.Mesh.Skel_SirenBody"`).
pub const MAYA_BODY_MESH_PATH: &str = MAYA_MESH_PATH;
/// Maya's default 3rd-person skeletal head mesh export path inside `CD_Siren_Head_Default_SF.upk`.
pub const MAYA_HEAD_MESH_PATH: &str = "CD_Heads_Siren_MainGame.Skel_Siren000";
/// Default body skin `MaterialInstanceConstant` inside `CD_Siren_Skin_Default_SF.upk`.
pub const MAYA_DEFAULT_BODY_SKIN_PATH: &str = "CD_Skins_Siren_MainGame.Mati_Default_Body";
/// Default head skin `MaterialInstanceConstant` inside `CD_Siren_Skin_Default_SF.upk`.
pub const MAYA_DEFAULT_HEAD_SKIN_PATH: &str = "CD_Skins_Siren_MainGame.Mati_Default_Head";
/// Primary 3D ECHO communicator `StaticMesh` export path inside `Sanctuary_Dynamic.upk`.
pub const ECHO_PRIMARY_MESH_PATH: &str = "prop_interactive.Meshes.Echo_Communicator";
/// Primary 3D ECHO communicator diffuse texture path (`Echo_Communicator_DIF`).
pub const ECHO_PRIMARY_DIFFUSE_PATH: &str = "prop_interactive.Textures.Echo_Communicator_DIF";
/// Primary 3D ECHO communicator normal map texture path (`Echo_Communicator_NRM`).
pub const ECHO_PRIMARY_NORMAL_PATH: &str = "prop_interactive.Textures.Echo_Communicator_NRM";
/// Universal fallback 3D ECHO data-recorder `StaticMesh` export path inside `Startup.upk`.
pub const ECHO_FALLBACK_MESH_PATH: &str = "prop_interactive.Meshes.DataRecorder_01_Active";
/// Universal fallback 3D ECHO data-recorder diffuse texture path (`DataRecorderStandard_Dif`).
pub const ECHO_FALLBACK_DIFFUSE_PATH: &str = "prop_interactive.Textures.DataRecorderStandard_Dif";
/// Universal fallback 3D ECHO data-recorder normal texture path (`DataRecorderStandard_Nrm`).
pub const ECHO_FALLBACK_NORMAL_PATH: &str = "prop_interactive.Textures.DataRecorderStandard_Nrm";

/// Candidate `(AnimSet path, SequenceName)` pairs tried in order for Maya's ECHO inventory idle pose.
///
/// `Anim_Siren.Base_Siren` / `Idle_Inventory` (271 frames) is Maya's unarmed inventory ECHO-viewing
/// idle; `Anim_Siren.Rifle_Siren` / `Idle_Inventory` (381 frames) and `Idle_var1` are graceful
/// fallbacks (**UNVERIFIED** in the running game).
pub const MAYA_INVENTORY_POSE_CANDIDATES: [(&str, &str); 4] = [
    ("Anim_Siren.Base_Siren", "Idle_Inventory"),
    ("Anim_Siren.Rifle_Siren", "Idle_Inventory"),
    ("Anim_Siren.Base_Siren", "Idle_var1"),
    ("Anim_Siren.Unarmed_Siren", "Idle_var1"),
];

/// Candidate hand/weapon bones tried in priority order for attaching the held 3D ECHO device
/// (**UNVERIFIED** host bone preference; matched ASCII case-insensitively on `Skel_SirenBody`).
///
/// In `Anim_Siren.Base_Siren:Idle_Inventory`, Maya rests her left hand (`L_Hand`) on her hip while
/// her gloved right hand (`R_Weapon_Bone` / `R_Hand`) sits free on the viewer's left next to the
/// ECHO panel, making `R_Weapon_Bone` the natural grip bone with zero hip/torso clipping.
const ECHO_HAND_BONE_CANDIDATES: [&str; 6] = [
    "R_Weapon_Bone",
    "R_Hand",
    "RightHand",
    "L_Weapon_Bone",
    "L_Hand",
    "LeftHand",
];

/// Normalized horizontal screen center for Maya in Inventory mode, framing her cleanly in the right
/// ~25% of the viewport with zero right-elbow clipping (`UNVERIFIED`).
pub const DEFAULT_MAYA_SCREEN_X: f32 = 0.855;
/// Normalized top-of-head vertical screen position (0 = top, 1 = bottom) for closer BL2 Inventory
/// knees/thighs-up framing (`UNVERIFIED`).
pub const DEFAULT_MAYA_HEAD_TOP_SCREEN_Y: f32 = 0.125;
/// Camera-to-Maya distance in cm / uu tuned for closer BL2 Inventory knees/thighs-up framing in
/// the right ~25% without overlapping the Backpack or clipping her right elbow (`UNVERIFIED`).
pub const DEFAULT_MAYA_DISTANCE_CM: f32 = 200.0;
/// Stage vertical FOV in degrees (matches BL2's stock 70 deg horizontal FOV at 16:9; `UNVERIFIED`).
pub const DEFAULT_MAYA_VFOV_DEG: f32 = 43.0;
/// Maya's yaw in degrees facing the camera (`180` faces `-X` directly toward the camera; `204` turns
/// her subtly toward the tilted ECHO inventory panel on the viewer's left; `UNVERIFIED`).
pub const DEFAULT_MAYA_YAW_DEG: f32 = 204.0;
/// Reverse-Z near plane for Maya's dedicated depth buffer (uu; `UNVERIFIED`).
pub const MAYA_STAGE_NEAR_UU: f32 = 10.0;
/// Default crown height (uu) fallback when no head/body vertices are available.
const DEFAULT_MAYA_HEAD_TOP_Z_UU: f32 = 172.4;

/// Comic ink silhouette outline strength on Maya's 3rd-person ECHO display actor (`UNVERIFIED`).
const MAYA_ECHO_INK_STRENGTH: f32 = 0.62;
/// Cyan ECHO silhouette rim light strength (`UNVERIFIED`).
const MAYA_ECHO_RIM_STRENGTH: f32 = 0.45;
/// Soft satin specular intensity for Maya's skin, hair, and outfit (`UNVERIFIED`).
const MAYA_ECHO_SPEC_INTENSITY: f32 = 0.16;
/// Soft satin specular exponent (`UNVERIFIED`).
const MAYA_ECHO_SPEC_POWER: f32 = 20.0;
/// Weight of live world (Sanctuary) directional + hemisphere lighting in [`echo_maya_lighting_with_world`]
/// (`UNVERIFIED`; remaining `1.0 - WORLD_LIGHT_BLEND` comes from the cyan ECHO holographic display so
/// Sanctuary tints Maya naturally while keeping her golden Siren vest bright and readable).
const WORLD_LIGHT_BLEND: f32 = 0.55;
/// Cyan holographic emissive glow applied through the ECHO screen/keypad mask (`UNVERIFIED`).
const ECHO_DEVICE_EMISSIVE_COLOR: [f32; 3] = [0.14, 0.96, 1.40];
/// Fallback cyan emissive tint when no diffuse/emissive mask texture is available (`UNVERIFIED`).
const ECHO_DEVICE_UNMASKED_EMISSIVE_COLOR: [f32; 3] = [0.03, 0.14, 0.20];
/// Uniform handheld scale applied to the world-pickup `Echo_Communicator` mesh (`35.8 uu` raw ->
/// `~20.8 uu` handheld palm size; `UNVERIFIED`).
const ECHO_DEVICE_HANDHELD_SCALE: f32 = 0.58;
/// Metallic Fresnel weight on the held 3D ECHO communicator casing (`UNVERIFIED`).
const ECHO_DEVICE_METALLIC: f32 = 0.30;
/// Specular intensity on the held 3D ECHO communicator (`UNVERIFIED`).
const ECHO_DEVICE_SPEC_INTENSITY: f32 = 0.34;
/// Specular power on the held 3D ECHO communicator (`UNVERIFIED`).
const ECHO_DEVICE_SPEC_POWER: f32 = 28.0;
/// Maximum uploaded texture dimension for Maya's 3rd-person body in the Inventory portrait (`4096`
/// preserves `DLC/Mancana` Ultra HD `4096x4096` `Remaster_Char_Siren.Texture.SirenBody_Dif`/`_Nrm`
/// decoded off-thread in [`PreparedMayaAssets`], falling back cleanly to base `2048x2048`; `UNVERIFIED`).
const MAYA_BODY_MAX_MIP_DIM: u32 = 4096;
/// Maximum uploaded texture dimension for Maya's 3rd-person head (`2048` preserves `DLC/Mancana` Ultra HD
/// `2048x2048` `Remaster_Char_Siren.Texture.SirenHead_Dif`/`_Nrm`, falling back cleanly to base `1024x1024`;
/// `UNVERIFIED`).
const MAYA_HEAD_MAX_MIP_DIM: u32 = 2048;
/// Maximum uploaded texture dimension for the handheld 3D ECHO device (`2048` preserves UHD remaster
/// `Echo_Communicator_DIF`/`_NRM` as native GPU BC1/BC3, falling back cleanly to base `1024x1024`; `UNVERIFIED`).
const ECHO_DEVICE_MAX_MIP_DIM: u32 = 2048;
/// Maximum mip dimension used when deriving the CPU cyan screen/keypad emissive mask from `Echo_Communicator_DIF`
/// (keeps CPU emissive mask derivation sub-millisecond while the main diffuse & normal upload as native BC1/BC3;
/// `UNVERIFIED`).
const ECHO_EMISSIVE_DERIVE_MAX_DIM: u32 = 512;
/// Fallback solid colour for the held 3D ECHO device if no diffuse texture decodes.
const ECHO_DEVICE_FALLBACK_COLOR: [f32; 3] = [0.18, 0.24, 0.28];

// ---------------------------------------------------------------------------------------------------------------
// Configuration, framing math, and Sanctuary-matched ECHO lighting
// ---------------------------------------------------------------------------------------------------------------

/// Framing configuration for [`InventoryMayaStage`] (**UNVERIFIED** host visual approximation).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MayaStageConfig {
    /// Normalized horizontal screen position (`0.0` = left edge, `1.0` = right edge; default
    /// [`DEFAULT_MAYA_SCREEN_X`] = `0.855`).
    pub screen_x: f32,
    /// Normalized vertical screen position of the top of Maya's head (`0.0` = top, `1.0` = bottom;
    /// default [`DEFAULT_MAYA_HEAD_TOP_SCREEN_Y`] = `0.125`).
    pub head_top_screen_y: f32,
    /// Camera-to-Maya distance in cm / uu (default [`DEFAULT_MAYA_DISTANCE_CM`] = `200.0`).
    pub distance_cm: f32,
    /// Vertical field of view of the dedicated Maya stage camera in degrees (default
    /// [`DEFAULT_MAYA_VFOV_DEG`] = `43.0`).
    pub vfov_deg: f32,
    /// Yaw angle in degrees (`180.0` = facing directly toward camera; default
    /// [`DEFAULT_MAYA_YAW_DEG`] = `204.0`).
    pub yaw_deg: f32,
    /// Grazing-angle BL2 comic ink outline strength in `0.0..=1.0`.
    pub ink_strength: f32,
    /// Cyan ECHO silhouette rim light strength in `0.0..=1.0`.
    pub rim_strength: f32,
}

impl Default for MayaStageConfig {
    fn default() -> Self {
        Self {
            screen_x: DEFAULT_MAYA_SCREEN_X,
            head_top_screen_y: DEFAULT_MAYA_HEAD_TOP_SCREEN_Y,
            distance_cm: DEFAULT_MAYA_DISTANCE_CM,
            vfov_deg: DEFAULT_MAYA_VFOV_DEG,
            yaw_deg: DEFAULT_MAYA_YAW_DEG,
            ink_strength: MAYA_ECHO_INK_STRENGTH,
            rim_strength: MAYA_ECHO_RIM_STRENGTH,
        }
    }
}

impl MayaStageConfig {
    /// Returns a clamped, finite copy safe for camera/projection math.
    pub fn sanitized(self) -> Self {
        let finite = |v: f32, fb: f32| if v.is_finite() { v } else { fb };
        Self {
            screen_x: finite(self.screen_x, DEFAULT_MAYA_SCREEN_X).clamp(0.05, 0.98),
            head_top_screen_y: finite(self.head_top_screen_y, DEFAULT_MAYA_HEAD_TOP_SCREEN_Y)
                .clamp(0.02, 0.85),
            distance_cm: finite(self.distance_cm, DEFAULT_MAYA_DISTANCE_CM).clamp(80.0, 1200.0),
            vfov_deg: finite(self.vfov_deg, DEFAULT_MAYA_VFOV_DEG).clamp(15.0, 90.0),
            yaw_deg: finite(self.yaw_deg, DEFAULT_MAYA_YAW_DEG).rem_euclid(360.0),
            ink_strength: finite(self.ink_strength, MAYA_ECHO_INK_STRENGTH).clamp(0.0, 1.0),
            rim_strength: finite(self.rim_strength, MAYA_ECHO_RIM_STRENGTH).clamp(0.0, 1.0),
        }
    }
}

/// Computed camera matrix and Maya world placement for one viewport size.
#[derive(Debug, Clone)]
pub struct MayaStageFraming {
    pub view_proj: Mat4,
    pub placement: Affine,
    pub world_origin: [f32; 3],
    pub projected_head_top_screen: [f32; 2],
}

/// Diagnostic report captured once when [`InventoryMayaStage`] lazily initializes.
#[non_exhaustive]
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MayaStageReport {
    pub body_mesh_path: String,
    pub body_bones: usize,
    pub body_vertices: usize,
    pub body_triangles: usize,
    pub body_has_diffuse: bool,
    pub body_has_normal: bool,
    pub body_skin_baked: bool,
    pub body_uhd_remaster: bool,
    pub body_diffuse_dims: [u32; 2],
    pub body_normal_dims: [u32; 2],
    pub head_loaded: bool,
    pub head_bones: usize,
    pub head_vertices: usize,
    pub head_has_diffuse: bool,
    pub head_has_normal: bool,
    pub head_skin_baked: bool,
    pub head_uhd_remaster: bool,
    pub head_diffuse_dims: [u32; 2],
    pub head_normal_dims: [u32; 2],
    pub head_mapped_bones: usize,
    pub echo_device_loaded: bool,
    pub echo_device_source: String,
    pub echo_device_vertices: usize,
    pub echo_device_has_diffuse: bool,
    pub echo_device_has_normal: bool,
    pub echo_attach_bone: String,
    pub pose_source: String,
    pub pose_frames: usize,
}

fn deg_to_ru(deg: f64) -> i32 {
    trunc_i32_f64(deg * (65536.0 / 360.0) + if deg >= 0.0 { 0.5 } else { -0.5 })
}

fn normalize3_f32(v: [f32; 3]) -> [f32; 3] {
    let len = sqrt_f64(
        f64::from(v[0]) * f64::from(v[0])
            + f64::from(v[1]) * f64::from(v[1])
            + f64::from(v[2]) * f64::from(v[2]),
    );
    if len.is_finite() && len > 1e-8 {
        [
            (f64::from(v[0]) / len) as f32,
            (f64::from(v[1]) / len) as f32,
            (f64::from(v[2]) / len) as f32,
        ]
    } else {
        [0.0, 0.0, 1.0]
    }
}

/// Subtle warm key + cyan ECHO rim lighting preset for Maya's 3rd-person Inventory backdrop stage
/// (**UNVERIFIED** host visual approximation calibrated to avoid overlighting Maya's face while
/// giving her shoulders, hair, and outline a crisp holographic ECHO rim glow).
pub fn echo_maya_lighting() -> Lighting {
    Lighting {
        // Warm key shining from front-upper-left (from the ECHO holographic display onto Maya).
        sun_direction: normalize3_f32([-0.74, -0.44, 0.51]),
        sun: [1.18, 1.12, 1.02],
        // Cool cyan ECHO upper hemisphere -> drives SkinnedMesh's BL2 comic rim along silhouette.
        sky_upper: [0.38, 0.74, 0.94],
        // Grounded dark slate-blue lower bounce so Maya's dark pants/boots retain clear form.
        sky_lower: [0.20, 0.26, 0.34],
        exposure: 1.10,
        ..Lighting::viewer()
    }
}

/// Blends ~55% of the live world [`Lighting`] (e.g. Sanctuary's directional sun, sky upper, and
/// ground bounce, exposure-normalized so world exposure scales never blow out Maya) with ~45% of
/// the cyan ECHO holographic key/rim from screen-left (`[-0.74, -0.44, 0.51]`), so Maya looks
/// physically lit by Sanctuary while keeping her golden Siren vest bright and readable (**UNVERIFIED**
/// host approximation).
///
/// When `world` is `None`, returns [`echo_maya_lighting()`] verbatim.
pub fn echo_maya_lighting_with_world(world: Option<&Lighting>) -> Lighting {
    let echo = echo_maya_lighting();
    let Some(w) = world else {
        return echo;
    };

    let scale3 = |c: [f32; 3], s: f32| [c[0] * s, c[1] * s, c[2] * s];
    let lerp3 = |a: [f32; 3], b: [f32; 3], t: f32| {
        let inv = 1.0 - t;
        [
            a[0] * inv + b[0] * t,
            a[1] * inv + b[1] * t,
            a[2] * inv + b[2] * t,
        ]
    };

    let e_exp = echo.exposure;
    let e_sun = scale3(echo.sun, e_exp);
    let e_up = scale3(echo.sky_upper, e_exp);
    let e_lo = scale3(echo.sky_lower, e_exp);

    let w_exp = if w.exposure.is_finite() && w.exposure > 0.0 {
        w.exposure
    } else {
        1.0
    };
    let sanitize_eff = |c: [f32; 3], fb: [f32; 3], max_c: f32| -> [f32; 3] {
        if c.iter().all(|v| v.is_finite() && *v >= 0.0) {
            [
                (c[0] * w_exp).clamp(0.0, max_c),
                (c[1] * w_exp).clamp(0.0, max_c),
                (c[2] * w_exp).clamp(0.0, max_c),
            ]
        } else {
            fb
        }
    };

    let w_sun = sanitize_eff(w.sun, e_sun, 2.2);
    let w_up = sanitize_eff(w.sky_upper, e_up, 1.5);
    let w_lo = sanitize_eff(w.sky_lower, e_lo, 1.2);

    let w_dir_len_sq = if w.sun_direction.iter().all(|v| v.is_finite()) {
        f64::from(w.sun_direction[0]) * f64::from(w.sun_direction[0])
            + f64::from(w.sun_direction[1]) * f64::from(w.sun_direction[1])
            + f64::from(w.sun_direction[2]) * f64::from(w.sun_direction[2])
    } else {
        0.0
    };
    let sun_direction = if w_dir_len_sq > 1e-8 && w_dir_len_sq.is_finite() {
        let w_dir = normalize3_f32(w.sun_direction);
        let blended = lerp3(echo.sun_direction, w_dir, WORLD_LIGHT_BLEND);
        let b_len = sqrt_f64(
            f64::from(blended[0]) * f64::from(blended[0])
                + f64::from(blended[1]) * f64::from(blended[1])
                + f64::from(blended[2]) * f64::from(blended[2]),
        );
        if b_len.is_finite() && b_len > 1e-4 {
            [
                (f64::from(blended[0]) / b_len) as f32,
                (f64::from(blended[1]) / b_len) as f32,
                (f64::from(blended[2]) / b_len) as f32,
            ]
        } else {
            echo.sun_direction
        }
    } else {
        echo.sun_direction
    };

    Lighting {
        sun_direction,
        sun: lerp3(e_sun, w_sun, WORLD_LIGHT_BLEND),
        sky_upper: lerp3(e_up, w_up, WORLD_LIGHT_BLEND),
        sky_lower: lerp3(e_lo, w_lo, WORLD_LIGHT_BLEND),
        exposure: 1.0,
        fog: FogParams::disabled(),
    }
}

/// Computes the exact perspective `view_proj` and model-to-world [`Affine`] placing Maya's crown at
/// `(config.screen_x, config.head_top_screen_y)` at `config.distance_cm` in front of the stage
/// camera (which sits at the world origin looking along `+X`, right `+Y`, up `+Z`).
pub fn compute_maya_framing(
    config: &MayaStageConfig,
    width: u32,
    height: u32,
    head_top_model_z: f32,
    anchor_model_xy: [f32; 2],
) -> Result<MayaStageFraming, String> {
    if width == 0 || height == 0 {
        return Err("Maya stage viewport dimensions must be non-zero".into());
    }
    let cfg = config.sanitized();
    let head_z = if head_top_model_z.is_finite() && head_top_model_z > 10.0 {
        f64::from(head_top_model_z)
    } else {
        f64::from(DEFAULT_MAYA_HEAD_TOP_Z_UU)
    };
    let anchor_x = if anchor_model_xy[0].is_finite() {
        f64::from(anchor_model_xy[0])
    } else {
        0.0
    };
    let anchor_y = if anchor_model_xy[1].is_finite() {
        f64::from(anchor_model_xy[1])
    } else {
        0.0
    };

    let aspect = f64::from(width) / f64::from(height);
    let proj = perspective_reverse_z_infinite(cfg.vfov_deg, aspect as f32, MAYA_STAGE_NEAR_UU)
        .ok_or_else(|| "invalid Maya stage perspective projection".to_string())?;
    let view = view_matrix([0.0, 0.0, 0.0], Rotator::default())
        .ok_or_else(|| "invalid Maya stage view matrix".to_string())?;
    let view_proj = proj.mul(&view);

    let half_vfov_rad = f64::from(cfg.vfov_deg) * (std::f64::consts::PI / 360.0);
    let tan_y = tan_f64(half_vfov_rad);
    let tan_x = tan_y * aspect;

    // Target NDC for Maya's crown: x = 2*screen_x - 1, y = 1 - 2*head_top_screen_y.
    let ndc_x = 2.0 * f64::from(cfg.screen_x) - 1.0;
    let ndc_y_head = 1.0 - 2.0 * f64::from(cfg.head_top_screen_y);

    let dist = f64::from(cfg.distance_cm);
    let target_y = ndc_x * dist * tan_x;
    let target_head_z = ndc_y_head * dist * tan_y;

    // First center the actor's model-space XY anchor at origin, then rotate by yaw, then translate
    // so the model point (anchor_x, anchor_y, head_z) lands at (dist, target_y, target_head_z).
    let recenter = Affine {
        rows: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        translation: [-anchor_x, -anchor_y, 0.0],
    };
    let yaw_place = Placement::new(
        [dist as f32, target_y as f32, (target_head_z - head_z) as f32],
        Rotator::new(0, deg_to_ru(f64::from(cfg.yaw_deg)), 0),
        1.0,
        [1.0, 1.0, 1.0],
    )
    .affine()
    .ok_or_else(|| "invalid Maya stage yaw placement".to_string())?;
    let placement = recenter.then(&yaw_place);
    if !placement.is_finite() {
        return Err("computed Maya stage placement is not finite".into());
    }

    // Verify projected screen coordinates of Maya's crown point.
    let crown_world = placement.point([anchor_x, anchor_y, head_z]);
    let clip = view_proj.apply([
        crown_world[0] as f32,
        crown_world[1] as f32,
        crown_world[2] as f32,
        1.0,
    ]);
    let inv_w = if clip[3].abs() > 1e-6 { 1.0 / clip[3] } else { 0.0 };
    let proj_sx = 0.5 + 0.5 * (clip[0] * inv_w);
    let proj_sy = 0.5 - 0.5 * (clip[1] * inv_w);

    Ok(MayaStageFraming {
        view_proj,
        placement,
        world_origin: [dist as f32, target_y as f32, (target_head_z - head_z) as f32],
        projected_head_top_screen: [proj_sx, proj_sy],
    })
}

// ---------------------------------------------------------------------------------------------------------------
// Master-pose bone transfer (body skeleton -> head skeleton)
// ---------------------------------------------------------------------------------------------------------------

/// Builds a mapping from each bone index in `child` (Maya's head `Skel_Siren000`) to the matching
/// bone index in `master` (Maya's body `Skel_SirenBody`), matching exact names first and then ASCII
/// case-insensitively.
pub fn build_master_pose_map(master: &Skeleton, child: &Skeleton) -> Vec<Option<usize>> {
    child
        .names
        .iter()
        .map(|name| {
            master
                .names
                .iter()
                .position(|m| m == name)
                .or_else(|| master.names.iter().position(|m| m.eq_ignore_ascii_case(name)))
        })
        .collect()
}

/// Evaluates `child`'s model-space [`Pose`] driven by `master_pose` (UE3 `ParentAnimComponent`
/// master-pose transfer; **UNVERIFIED**). Bones present in `master` copy `master_pose.model[idx]`;
/// extra child-only bones (such as hair strands) compose their bind local transform onto their
/// parent's evaluated model transform.
pub fn evaluate_master_pose(
    child: &Skeleton,
    map: &[Option<usize>],
    master_pose: &Pose,
) -> Pose {
    let mut model = Vec::with_capacity(child.bone_count());
    for i in 0..child.bone_count() {
        let m = if let Some(master_idx) = map.get(i).copied().flatten()
            && let Some(&master_m) = master_pose.model.get(master_idx)
        {
            master_m
        } else if let Some(parent_idx) = child.parents[i]
            && let Some(&parent_m) = model.get(parent_idx)
        {
            let local = child.bind[i];
            local_affine(local.rotation, local.translation)
                .map(|a| a.then(&parent_m))
                .filter(Affine::is_finite)
                .unwrap_or(child.bind_model[i])
        } else {
            child.bind_model[i]
        };
        model.push(m);
    }
    Pose {
        locals: child.bind.clone(),
        model,
    }
}

/// Computes the posed crown Z height and torso/head horizontal center `(x, y)` in model space from
/// the skinned vertices of `body` (and optional `head`) at a reference pose.
fn measure_posed_bounds(
    body_mesh: &SkeletalMesh,
    body_palette: &[Mat4],
    head_mesh: Option<&SkeletalMesh>,
    head_palette: &[Mat4],
) -> (f32, [f32; 2]) {
    let eval_vertex = |v: &ow_assets::skeletal::SkinVertex, pal: &[Mat4]| -> Option<[f32; 3]> {
        if v.influences.is_empty() || pal.is_empty() {
            return v.position.iter().all(|c| c.is_finite()).then_some(v.position);
        }
        let mut acc = [0.0f64; 3];
        let mut any = false;
        for inf in v.influences.iter().take(4) {
            if inf.weight == 0.0 || !inf.weight.is_finite() {
                continue;
            }
            let Some(m) = pal.get(inf.bone) else {
                continue;
            };
            let p = m.apply([v.position[0], v.position[1], v.position[2], 1.0]);
            let w = f64::from(inf.weight);
            acc[0] += w * f64::from(p[0]);
            acc[1] += w * f64::from(p[1]);
            acc[2] += w * f64::from(p[2]);
            any = true;
        }
        if any && acc.iter().all(|c| c.is_finite()) {
            Some([acc[0] as f32, acc[1] as f32, acc[2] as f32])
        } else {
            None
        }
    };

    let mut max_z = f32::NEG_INFINITY;
    let mut sum_x = 0.0f64;
    let mut sum_y = 0.0f64;
    let mut count = 0u64;

    if let Some(hm) = head_mesh {
        for v in &hm.vertices {
            if let Some(p) = eval_vertex(v, head_palette) {
                if p[2] > max_z {
                    max_z = p[2];
                }
                sum_x += f64::from(p[0]);
                sum_y += f64::from(p[1]);
                count += 1;
            }
        }
    }
    for v in &body_mesh.vertices {
        if let Some(p) = eval_vertex(v, body_palette) {
            if head_mesh.is_none() && p[2] > max_z {
                max_z = p[2];
            }
            if count == 0 {
                // Only use body vertices for XY center if head wasn't present.
                sum_x += f64::from(p[0]);
                sum_y += f64::from(p[1]);
            }
        }
    }
    if count == 0 && !body_mesh.vertices.is_empty() {
        count = body_mesh.vertices.len() as u64;
    }

    let head_top_z = if max_z.is_finite() && max_z > 10.0 {
        max_z
    } else {
        DEFAULT_MAYA_HEAD_TOP_Z_UU
    };
    let anchor_xy = if count > 0 {
        [(sum_x / count as f64) as f32, (sum_y / count as f64) as f32]
    } else {
        [0.0, 0.0]
    };
    (head_top_z, anchor_xy)
}

// ---------------------------------------------------------------------------------------------------------------
// Package asset helpers (strictly local installed game packages)
// ---------------------------------------------------------------------------------------------------------------

fn load_package_if_present(cooked: &Path, filename: &str) -> Result<Arc<Package>, String> {
    let path = install::resolve_or_join(cooked, filename)
        .map_err(|e| format!("locating {filename}: {e}"))?;
    if !path.is_file() {
        return Err(format!("missing {}", path.display()));
    }
    Package::load(&path).map_err(|e| format!("loading {filename}: {e}"))
}

fn find_export_by_class_and_path(pkg: &Package, class_suffix: &str, wanted_path: &str) -> Option<i32> {
    let wanted_leaf = wanted_path.rsplit('.').next().unwrap_or(wanted_path);
    let mut leaf_fallback = None;
    for idx in 1..=pkg.exports.len() {
        let Ok(exp) = i32::try_from(idx) else { break };
        let Ok(obj) = pkg.object(exp) else { continue };
        if obj.class == 0 {
            continue;
        }
        let Ok(cls) = pkg.path_of(obj.class) else { continue };
        if !cls.ends_with(class_suffix) {
            continue;
        }
        let Ok(path) = pkg.path_of(exp) else { continue };
        if path.eq_ignore_ascii_case(wanted_path) {
            return Some(exp);
        }
        let leaf = path.rsplit('.').next().unwrap_or(&path);
        if leaf_fallback.is_none() && leaf.eq_ignore_ascii_case(wanted_leaf) {
            leaf_fallback = Some(exp);
        }
    }
    leaf_fallback
}

/// Builds a multi-root [`TfcStore`] anchored at `cooked` with discovered sibling DLC texture roots
/// (`ow_core::install::dlc_tfc_roots`, including `DLC/Mancana/Lic/Textures` and `Compat/Content/Patch`).
#[cfg(test)]
fn build_maya_tfc_store(cooked: &Path) -> TfcStore {
    TfcStore::new(cooked).with_extra_roots(install::dlc_tfc_roots(cooked))
}

/// Extracts RGBA pixels for `Master_Player` skin baking without discarding an already-decoded compressed
/// `GpuTexture` if `to_rgba()` fails (preserves unbaked diffuse fallback instead of dropping to `None`).
fn take_or_decode_rgba_for_bake(tex: &mut Option<GpuTexture>) -> Option<TextureAsset> {
    match tex {
        Some(GpuTexture::Rgba(_)) => match tex.take() {
            Some(GpuTexture::Rgba(rgba)) => Some(rgba),
            _ => None,
        },
        Some(other) => other.clone().to_rgba().ok(),
        None => None,
    }
}

fn gpu_texture_top_dims(tex: Option<&GpuTexture>) -> [u32; 2] {
    match tex {
        Some(GpuTexture::Compressed(c)) => c
            .mips
            .first()
            .map(|m| [m.width, m.height])
            .unwrap_or([0, 0]),
        Some(GpuTexture::Rgba(a)) => a
            .mips
            .first()
            .map(|m| [m.width, m.height])
            .unwrap_or([0, 0]),
        _ => [0, 0],
    }
}

/// Decodes a `Texture2D` into native GPU-ready [`GpuTexture`] form (raw BC1/BC3 blocks with zero CPU
/// decompression, or RGBA8), preferring `DLC/Mancana` Ultra HD (`Remaster_<wanted_path>`) via `remaster`
/// when installed and falling back cleanly to base cooked `packages` (`GD_Siren_Streaming_SF.upk`,
/// `CD_Siren_Head_Default_SF.upk`, `Startup.upk`, etc.). Returns `(texture, from_remaster)`.
fn decode_gpu_texture_with_remaster(
    remaster: &RemasterTextureIndex,
    packages: &[&Package],
    cooked: &Path,
    wanted_path: &str,
    max_dim: u32,
) -> Option<(GpuTexture, bool)> {
    if let Some((pkg, exp)) = remaster.lookup(wanted_path)
        && let Ok(tex) = read_texture_for_gpu(pkg.as_ref(), exp, 4, &NoArrayTypes, cooked)
    {
        return Some((cap_gpu_texture_mips(tex, max_dim), true));
    }
    for &pkg in packages {
        if let Some(exp) = find_export_by_class_and_path(pkg, "Texture2D", wanted_path)
            && let Ok(tex) = read_texture_for_gpu(pkg, exp, 4, &NoArrayTypes, cooked)
        {
            return Some((cap_gpu_texture_mips(tex, max_dim), false));
        }
    }
    None
}

#[cfg(test)]
fn cap_texture_mips(tex: &mut TextureAsset, max_dim: u32) {
    if max_dim == 0 || tex.mips.len() <= 1 {
        return;
    }
    if let Some(first_fit) = tex
        .mips
        .iter()
        .position(|m| m.width <= max_dim && m.height <= max_dim)
        && first_fit > 0
    {
        tex.mips.drain(..first_fit);
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Master_Player 3-zone default skin baker (reads VectorParameterValues from installed CD_Siren_Skin_Default_SF)
// ---------------------------------------------------------------------------------------------------------------

/// Decoded 3-zone (`A`/`B`/`C`) colour ramp from a `Master_Player` `MaterialInstanceConstant`
/// (`CD_Siren_Skin_Default_SF.upk`; **UNVERIFIED** clean-room host skin approximation).
#[derive(Debug, Clone, Copy)]
struct MasterPlayerZoneColors {
    midtone: [f32; 3],
    hilight: [f32; 3],
    shadow: [f32; 3],
}

#[derive(Debug, Clone, Copy)]
struct MasterPlayerSkinParams {
    zone_a: MasterPlayerZoneColors,
    zone_b: MasterPlayerZoneColors,
    zone_c: MasterPlayerZoneColors,
    shadows_intensity: f32,
    highlights_intensity: f32,
}

struct MicArrayTyper;

impl ArrayTyper for MicArrayTyper {
    fn element(&self, scope: &ArrayScope<'_>, property: &str) -> Option<ElementType> {
        if !scope.path.is_empty() {
            return None;
        }
        match property {
            "VectorParameterValues" => Some(ElementType::Struct("VectorParameterValue".into())),
            "ScalarParameterValues" => Some(ElementType::Struct("ScalarParameterValue".into())),
            _ => None,
        }
    }
}

fn find_struct_field<'a>(fields: &'a [PropEntry], name: &str) -> Option<&'a PropValue> {
    fields
        .iter()
        .find(|e| e.index == 0 && e.name.eq_ignore_ascii_case(name))
        .map(|e| &e.value)
}

fn parse_linear_color(val: &PropValue) -> Option<[f32; 3]> {
    let PropValue::Struct { fields, .. } = val else {
        return None;
    };
    let comp = |k: &str| match find_struct_field(fields, k) {
        Some(PropValue::Float(v)) if v.is_finite() => Some(v.clamp(0.0, 2.0)),
        _ => None,
    };
    Some([comp("R")?, comp("G")?, comp("B")?])
}

fn read_master_player_skin_params(pkg: &Package, mat_path: &str) -> Option<MasterPlayerSkinParams> {
    let exp = find_export_by_class_and_path(pkg, "MaterialInstanceConstant", mat_path)?;
    let walked = props::read_tagged(pkg, exp, 4, &MicArrayTyper).ok()?;

    let mut vectors: Vec<(String, [f32; 3])> = Vec::new();
    let mut scalars: Vec<(String, f32)> = Vec::new();

    for entry in &walked.entries {
        if entry.name.eq_ignore_ascii_case("VectorParameterValues")
            && let PropValue::Array(items) = &entry.value
        {
            for item in items {
                if let PropValue::Struct { fields, .. } = item
                    && let Some(PropValue::Name(param_name)) =
                        find_struct_field(fields, "ParameterName")
                    && let Some(val) = find_struct_field(fields, "ParameterValue")
                    && let Some(rgb) = parse_linear_color(val)
                {
                    vectors.push((param_name.clone(), rgb));
                }
            }
        } else if entry.name.eq_ignore_ascii_case("ScalarParameterValues")
            && let PropValue::Array(items) = &entry.value
        {
            for item in items {
                if let PropValue::Struct { fields, .. } = item
                    && let Some(PropValue::Name(param_name)) =
                        find_struct_field(fields, "ParameterName")
                    && let Some(PropValue::Float(v)) = find_struct_field(fields, "ParameterValue")
                    && v.is_finite()
                {
                    scalars.push((param_name.clone(), *v));
                }
            }
        }
    }

    let vec_param = |name: &str, fb: [f32; 3]| -> [f32; 3] {
        vectors
            .iter()
            .rev()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| *v)
            .unwrap_or(fb)
    };
    let sca_param = |name: &str, fb: f32| -> f32 {
        scalars
            .iter()
            .rev()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| *v)
            .unwrap_or(fb)
    };

    if vectors.is_empty() {
        return None;
    }
    let zone = |prefix: &str| {
        let mid = vec_param(&format!("p_{prefix}ColorMidtone"), [0.5, 0.5, 0.5]);
        let hi = vec_param(&format!("p_{prefix}ColorHilight"), mid);
        let sh = vec_param(&format!("p_{prefix}ColorShadow"), mid);
        MasterPlayerZoneColors {
            midtone: mid,
            hilight: hi,
            shadow: sh,
        }
    };

    Some(MasterPlayerSkinParams {
        zone_a: zone("A"),
        zone_b: zone("B"),
        zone_c: zone("C"),
        shadows_intensity: sca_param("p_ShadowsIntensity", 1.0).clamp(0.0, 2.5),
        highlights_intensity: sca_param("p_HighlightsIntensity", 1.0).clamp(0.0, 2.5),
    })
}

fn srgb_u8_to_linear(v: u8) -> f32 {
    pow_f32(f32::from(v) / 255.0, 2.2)
}

fn linear_to_srgb_u8(v: f32) -> u8 {
    let s = pow_f32(v.clamp(0.0, 1.0), 1.0 / 2.2);
    let q = trunc_i32_f64(f64::from(s) * 255.0 + 0.5);
    q.clamp(0, 255) as u8
}

/// Applies `Master_Player` 3-zone colour customization from `CD_Siren_Skin_Default_SF.upk` onto a
/// decoded diffuse `TextureAsset` using its paired side-by-side two-half `_Msk` texture (left half
/// `u * 0.5`: `R = highlight`, `G = shadow`; right half `u * 0.5 + 0.5`: `R = Zone A`,
/// `G = Zone B`, `B = Zone C`), leaving unmasked skin/tattoo/leather pixels untouched
/// (**UNVERIFIED** clean-room host visual approximation).
fn bake_master_player_skin(
    diffuse: &mut TextureAsset,
    masks: &TextureAsset,
    params: &MasterPlayerSkinParams,
) {
    let srgb_to_linear: [f32; 256] = std::array::from_fn(|i| srgb_u8_to_linear(i as u8));
    const LUT_STEPS: usize = 4096;
    let linear_to_srgb_lut: Vec<u8> = (0..=LUT_STEPS)
        .map(|i| linear_to_srgb_u8(i as f32 / LUT_STEPS as f32))
        .collect();
    let to_srgb = |v: f32| -> u8 {
        if !v.is_finite() {
            return 0;
        }
        let idx = (v.clamp(0.0, 1.0) * LUT_STEPS as f32 + 0.5) as usize;
        linear_to_srgb_lut[idx.min(LUT_STEPS)]
    };
    let lerp3 = |a: [f32; 3], b: [f32; 3], t: f32| -> [f32; 3] {
        let inv = 1.0 - t;
        [a[0] * inv + b[0] * t, a[1] * inv + b[1] * t, a[2] * inv + b[2] * t]
    };
    let eval_zone = |z: &MasterPlayerZoneColors, high: f32, low: f32| -> [f32; 3] {
        let mh = lerp3(z.midtone, z.hilight, high);
        lerp3(mh, z.shadow, low)
    };

    for d_mip in &mut diffuse.mips {
        let Some(m_mip) = masks
            .mips
            .iter()
            .find(|m| m.width == d_mip.width && m.height == d_mip.height)
            .or_else(|| masks.mips.first())
        else {
            continue;
        };
        if d_mip.width == 0 || d_mip.height == 0 || m_mip.width == 0 || m_mip.height == 0 {
            continue;
        }
        let same_dim = m_mip.width == d_mip.width && m_mip.height == d_mip.height;
        let dw = d_mip.width as usize;
        let dh = d_mip.height as usize;
        let mw = m_mip.width as usize;
        let mh = m_mip.height as usize;
        let Some(d_needed) = dw.checked_mul(dh).and_then(|n| n.checked_mul(4)) else {
            continue;
        };
        let Some(m_needed) = mw.checked_mul(mh).and_then(|n| n.checked_mul(4)) else {
            continue;
        };
        if d_mip.rgba.len() < d_needed || m_mip.rgba.len() < m_needed {
            continue;
        }
        let half_mw = (mw / 2).max(1);
        for y in 0..dh {
            let my = if same_dim { y } else { (y * mh) / dh };
            for x in 0..dw {
                let mx = if same_dim { x } else { (x * mw) / dw };
                let mx_light = (mx / 2).min(half_mw - 1);
                let mx_zone = (half_mw + mx / 2).min(mw - 1);
                let zone_off = (my * mw + mx_zone) * 4;
                let za_w = f32::from(m_mip.rgba[zone_off]) / 255.0;
                let zb_w = f32::from(m_mip.rgba[zone_off + 1]) / 255.0;
                let zc_w = f32::from(m_mip.rgba[zone_off + 2]) / 255.0;
                if za_w <= 1e-3 && zb_w <= 1e-3 && zc_w <= 1e-3 {
                    continue;
                }
                let light_off = (my * mw + mx_light) * 4;
                let high = (f32::from(m_mip.rgba[light_off]) / 255.0 * params.highlights_intensity)
                    .clamp(0.0, 1.0);
                let low = (f32::from(m_mip.rgba[light_off + 1]) / 255.0 * params.shadows_intensity)
                    .clamp(0.0, 1.0);

                let mut paint = [1.0f32, 1.0, 1.0];
                paint = lerp3(paint, eval_zone(&params.zone_a, high, low), za_w);
                paint = lerp3(paint, eval_zone(&params.zone_b, high, low), zb_w);
                paint = lerp3(paint, eval_zone(&params.zone_c, high, low), zc_w);

                let d_off = (y * dw + x) * 4;
                let dr = srgb_to_linear[usize::from(d_mip.rgba[d_off])] * paint[0];
                let dg = srgb_to_linear[usize::from(d_mip.rgba[d_off + 1])] * paint[1];
                let db = srgb_to_linear[usize::from(d_mip.rgba[d_off + 2])] * paint[2];
                d_mip.rgba[d_off] = to_srgb(dr);
                d_mip.rgba[d_off + 1] = to_srgb(dg);
                d_mip.rgba[d_off + 2] = to_srgb(db);
            }
        }
    }
}

fn build_maya_material_specs(
    section_count: usize,
    diffuse: Option<GpuTexture>,
    normal: Option<GpuTexture>,
    fallback_color: [f32; 3],
    config: &MayaStageConfig,
) -> Vec<SkinnedMaterialSpec> {
    let count = section_count.max(1);
    let mut specs = Vec::with_capacity(count);
    for _ in 0..count {
        let base = SkinnedMaterialInput {
            diffuse: None,
            normal: None,
            emissive: None,
            diffuse_tint: [1.0, 1.0, 1.0],
            emissive_color: [0.0, 0.0, 0.0],
            color_fallback: fallback_color,
            alpha_clip: None,
        };
        specs.push(
            base.into_spec()
                .with_gpu_diffuse(diffuse.clone())
                .with_gpu_normal(normal.clone())
                .with_ink_strength(config.ink_strength)
                .with_specular_intensity(MAYA_ECHO_SPEC_INTENSITY)
                .with_specular_power(MAYA_ECHO_SPEC_POWER)
                .with_metallic(0.0)
                .with_rim_strength(config.rim_strength),
        );
    }
    specs
}

fn build_echo_material_specs(
    section_count: usize,
    diffuse: Option<GpuTexture>,
    normal: Option<GpuTexture>,
    emissive: Option<GpuTexture>,
    config: &MayaStageConfig,
) -> Vec<SkinnedMaterialSpec> {
    let count = section_count.max(1);
    let emissive_color = if emissive.is_some() {
        ECHO_DEVICE_EMISSIVE_COLOR
    } else {
        ECHO_DEVICE_UNMASKED_EMISSIVE_COLOR
    };
    let mut specs = Vec::with_capacity(count);
    for _ in 0..count {
        let base = SkinnedMaterialInput {
            diffuse: None,
            normal: None,
            emissive: None,
            diffuse_tint: [1.0, 1.0, 1.0],
            emissive_color,
            color_fallback: ECHO_DEVICE_FALLBACK_COLOR,
            alpha_clip: None,
        };
        specs.push(
            base.into_spec()
                .with_gpu_diffuse(diffuse.clone())
                .with_gpu_normal(normal.clone())
                .with_gpu_emissive(emissive.clone())
                .with_ink_strength(config.ink_strength * 0.72)
                .with_specular_intensity(ECHO_DEVICE_SPEC_INTENSITY)
                .with_specular_power(ECHO_DEVICE_SPEC_POWER)
                .with_metallic(ECHO_DEVICE_METALLIC)
                .with_rim_strength(config.rim_strength),
        );
    }
    specs
}

/// Derives a selective holographic screen/keypad emissive mask on CPU from the ECHO communicator's
/// diffuse texture so bright screen/LED/button pixels emit cyan glow while the dark gunmetal casing
/// keeps its crisp shaded silhouette (**UNVERIFIED** clean-room host approximation).
fn derive_echo_emissive_mask(diffuse: &TextureAsset) -> TextureAsset {
    let mut mask = diffuse.clone();
    for mip in &mut mask.mips {
        for px in mip.rgba.chunks_exact_mut(4) {
            let r = f32::from(px[0]) / 255.0;
            let g = f32::from(px[1]) / 255.0;
            let b = f32::from(px[2]) / 255.0;
            let luma = 0.299 * r + 0.587 * g + 0.114 * b;
            // Highlight bright keypad/screen pixels and cool blue/cyan indicator areas; keep dark
            // metallic casing strictly unlit (0.0) so it does not wash out in flat cyan.
            let cool_bias = ((b + g * 0.6) - r * 1.15).clamp(0.0, 1.0);
            let bright_screen = ((luma - 0.52) / 0.35).clamp(0.0, 1.0);
            let glow = (bright_screen * 0.85 + cool_bias * 0.95).clamp(0.0, 1.0);
            let q = trunc_i32_f64(f64::from(glow) * 255.0 + 0.5).clamp(0, 255) as u8;
            px[0] = q;
            px[1] = q;
            px[2] = q;
            px[3] = 255;
        }
    }
    mask
}

/// Converts a decoded static-mesh LOD into a 1-bone [`SkeletalMesh`] (plus per-vertex outward
/// normals) so the held ECHO communicator draws directly through [`SkinnedMesh::draw_into_depth`]
/// sharing Maya's reverse-Z depth buffer and [`SkinnedSharedPipelines`] with zero extra pipelines.
fn static_mesh_lod_to_skeletal_mesh(lod: &MeshLod) -> Result<(SkeletalMesh, Vec<[f32; 3]>), String> {
    if lod.vertices.is_empty() || lod.indices.is_empty() || !lod.indices.len().is_multiple_of(3) {
        return Err("static mesh LOD has no valid triangles".into());
    }
    let vert_count = u32::try_from(lod.vertices.len()).map_err(|_| "static mesh vertex overflow")?;
    if lod.indices.iter().any(|&i| i >= vert_count) {
        return Err("static mesh index out of range".into());
    }

    let bones = vec![Bone::new("EchoRoot", None, BoneTransform::IDENTITY)];
    let mut vertices = Vec::with_capacity(lod.vertices.len());
    let mut normals = Vec::with_capacity(lod.vertices.len());
    for (idx, v) in lod.vertices.iter().enumerate() {
        if !v.position.iter().all(|c| c.is_finite()) {
            return Err("static mesh vertex position is not finite".into());
        }
        let uv0 = v
            .uvs
            .first()
            .copied()
            .filter(|uv| uv[0].is_finite() && uv[1].is_finite())
            .unwrap_or([0.0, 0.0]);
        let uv1 = v
            .uvs
            .get(1)
            .copied()
            .filter(|uv| uv[0].is_finite() && uv[1].is_finite())
            .unwrap_or(uv0);
        vertices.push(
            SkinVertex::new(v.position, uv0, idx, vec![Influence::new(0, 1.0)]).with_uv1(uv1),
        );
        let n = if v.normal.iter().all(|c| c.is_finite()) {
            let len_sq = f64::from(v.normal[0]) * f64::from(v.normal[0])
                + f64::from(v.normal[1]) * f64::from(v.normal[1])
                + f64::from(v.normal[2]) * f64::from(v.normal[2]);
            if len_sq > 1e-8 && len_sq.is_finite() {
                normalize3_f32(v.normal)
            } else {
                [0.0, 0.0, 1.0]
            }
        } else {
            [0.0, 0.0, 1.0]
        };
        normals.push(n);
    }

    let mut sections = Vec::new();
    let mut materials = Vec::new();
    for sec in &lod.sections {
        let first = sec.first_index as usize;
        let tris = sec.face_count as usize;
        let Some(end) = tris.checked_mul(3).and_then(|n| first.checked_add(n)) else {
            continue;
        };
        if tris > 0 && end <= lod.indices.len() {
            sections.push(SkinSection::new(materials.len(), first, tris));
            materials.push(sec.material_path.clone());
        }
    }
    if sections.is_empty() {
        sections.push(SkinSection::new(0, 0, lod.indices.len() / 3));
        materials.push("EchoMaterial".to_string());
    }

    let mesh = SkeletalMesh::new(bones, vertices, lod.indices.clone(), sections, materials);
    Ok((mesh, normals))
}

/// Selects the best posed hand/weapon grip bone on Maya's body skeleton for holding the 3D ECHO
/// communicator (**UNVERIFIED** host bone selection: prefers `R_Weapon_Bone` / `R_Hand` because in
/// `Anim_Siren.Base_Siren:Idle_Inventory` Maya rests her left hand on her hip while her gloved right
/// hand hangs free facing the ECHO panel).
fn select_echo_hand_bone(skeleton: &Skeleton) -> Option<String> {
    for &cand in &ECHO_HAND_BONE_CANDIDATES {
        if let Some(idx) = skeleton
            .names
            .iter()
            .position(|n| n.eq_ignore_ascii_case(cand))
        {
            return Some(skeleton.names[idx].clone());
        }
    }
    None
}

/// Local palm offset, orientation, and handheld scale for the 3D ECHO communicator relative to
/// Maya's hand/weapon grip bone (**UNVERIFIED** host attachment fit calibrated visually against
/// `Anim_Siren.Base_Siren:Idle_Inventory`).
fn default_echo_hand_offset(attach_bone: &str) -> Placement {
    let s = ECHO_DEVICE_HANDHELD_SCALE;
    if attach_bone.eq_ignore_ascii_case("R_Weapon_Bone") {
        // R_Weapon_Bone sits at the center of Maya's gloved right palm (+X down fingers, +Y forward-out
        // toward camera, +Z across palm toward torso). This placement rests the ECHO cleanly in her
        // curled right fingers with its front keypad/screen (+Y) tilted forward-up toward the camera.
        Placement::new(
            [3.5, 2.8, 2.8],
            Rotator::new(deg_to_ru(-45.0), deg_to_ru(117.0), deg_to_ru(-52.0)),
            s,
            [1.0, 1.0, 1.0],
        )
    } else if attach_bone.eq_ignore_ascii_case("R_Hand")
        || attach_bone.eq_ignore_ascii_case("RightHand")
    {
        Placement::new(
            [9.0, 2.5, 2.8],
            Rotator::new(deg_to_ru(-45.0), deg_to_ru(117.0), deg_to_ru(-52.0)),
            s,
            [1.0, 1.0, 1.0],
        )
    } else {
        Placement::new(
            [6.5, -1.5, -1.0],
            Rotator::new(deg_to_ru(0.0), deg_to_ru(-90.0), deg_to_ru(0.0)),
            s,
            [1.0, 1.0, 1.0],
        )
    }
}

/// Decodes the held 3D ECHO communicator static mesh on CPU (`Sanctuary_Dynamic.upk` primary ->
/// `Startup.upk` universal fallback) and converts it into a 1-bone [`PreparedEchoDevice`]. Returns
/// `None` cleanly if neither package/mesh is present (e.g. synthetic test directories).
fn load_echo_communicator_cpu(
    cooked: &Path,
    remaster: &RemasterTextureIndex,
    body_skeleton: &Skeleton,
) -> Option<PreparedEchoDevice> {
    let attach_bone = select_echo_hand_bone(body_skeleton)?;
    let local_offset = default_echo_hand_offset(&attach_bone);

    let candidates = [
        (
            ECHO_PRIMARY_PACKAGE,
            ECHO_PRIMARY_MESH_PATH,
            ECHO_PRIMARY_DIFFUSE_PATH,
            ECHO_PRIMARY_NORMAL_PATH,
        ),
        (
            ECHO_FALLBACK_PACKAGE,
            ECHO_FALLBACK_MESH_PATH,
            ECHO_FALLBACK_DIFFUSE_PATH,
            ECHO_FALLBACK_NORMAL_PATH,
        ),
    ];

    for (pkg_name, mesh_path, dif_path, nrm_path) in candidates {
        let Ok(pkg) = load_package_if_present(cooked, pkg_name) else {
            continue;
        };
        let Some(exp) = find_export_by_class_and_path(&pkg, "StaticMesh", mesh_path) else {
            continue;
        };
        let Ok(asset) = read_mesh(&pkg, exp, 4, &NoArrayTypes) else {
            continue;
        };
        let Some(lod0) = asset.lods.first() else {
            continue;
        };
        let Ok((mesh, normals)) = static_mesh_lod_to_skeletal_mesh(lod0) else {
            continue;
        };
        let pkgs = [pkg.as_ref()];
        let diffuse = decode_gpu_texture_with_remaster(
            remaster,
            &pkgs,
            cooked,
            dif_path,
            ECHO_DEVICE_MAX_MIP_DIM,
        )
        .map(|(t, _)| t);
        let normal = decode_gpu_texture_with_remaster(
            remaster,
            &pkgs,
            cooked,
            nrm_path,
            ECHO_DEVICE_MAX_MIP_DIM,
        )
        .map(|(t, _)| t);
        let emissive = decode_gpu_texture_with_remaster(
            remaster,
            &pkgs,
            cooked,
            "Echo_Communicator_EMS",
            ECHO_DEVICE_MAX_MIP_DIM,
        )
        .map(|(t, _)| t)
        .or_else(|| {
            decode_gpu_texture_with_remaster(
                remaster,
                &pkgs,
                cooked,
                "Echo_Communicator_Emis",
                ECHO_DEVICE_MAX_MIP_DIM,
            )
            .map(|(t, _)| t)
        })
        .or_else(|| {
            diffuse.as_ref().and_then(|d| {
                cap_gpu_texture_mips(d.clone(), ECHO_EMISSIVE_DERIVE_MAX_DIM)
                    .to_rgba()
                    .ok()
                    .map(|rgba| GpuTexture::Rgba(derive_echo_emissive_mask(&rgba)))
            })
        });
        let material_count = mesh.materials.len().max(1);
        return Some(PreparedEchoDevice {
            source: format!("{pkg_name}:{mesh_path}"),
            mesh,
            normals,
            diffuse,
            normal,
            emissive,
            material_count,
            attach_bone,
            local_offset,
        });
    }
    None
}

fn load_best_inventory_clip(
    siren_pkg: &Package,
    body_mesh: &SkeletalMesh,
) -> (Option<BoundClip>, String, usize) {
    for &(set_path, seq_name) in &MAYA_INVENTORY_POSE_CANDIDATES {
        let Ok(anim_set) = load_anim_set(siren_pkg, set_path) else {
            continue;
        };
        if let Some(seq_idx) = anim_set
            .sequences
            .iter()
            .position(|s| s.name.eq_ignore_ascii_case(seq_name))
            && let Ok(bound) = anim_set.bind(seq_idx, body_mesh)
        {
            let frames = bound.frame_count;
            return (Some(bound), format!("{set_path}:{seq_name}"), frames);
        }
    }
    (None, "bind_pose".to_string(), 0)
}

// ---------------------------------------------------------------------------------------------------------------
// Async CPU Pre-Warm Asset Bundle (`PreparedMayaAssets: Send`) + Shared-Pipeline GPU Stage
// ---------------------------------------------------------------------------------------------------------------

struct PreparedHead {
    mesh: SkeletalMesh,
    normals: Vec<[f32; 3]>,
    skeleton: Skeleton,
    bone_map: Vec<Option<usize>>,
    diffuse: Option<GpuTexture>,
    normal: Option<GpuTexture>,
    material_count: usize,
}

struct PreparedEchoDevice {
    source: String,
    mesh: SkeletalMesh,
    normals: Vec<[f32; 3]>,
    diffuse: Option<GpuTexture>,
    normal: Option<GpuTexture>,
    emissive: Option<GpuTexture>,
    material_count: usize,
    attach_bone: String,
    local_offset: Placement,
}

/// Pure CPU-decoded Maya body, head, held ECHO communicator, idle animation clip, and skin-baked
/// diffuse / native GPU `BC1/BC3` normal & ECHO textures (supporting `DLC/Mancana` Ultra HD remasters).
///
/// Strictly `Send` (contains zero `wgpu` handles) so [`PreparedMayaAssets::load_cpu`] can run on a
/// background thread during Sanctuary startup and hand off to
/// [`InventoryMayaStage::install_prepared`] for a ~3–5 ms GPU upload using shared
/// [`SkinnedSharedPipelines`].
pub struct PreparedMayaAssets {
    body_mesh: SkeletalMesh,
    body_normals: Vec<[f32; 3]>,
    body_skeleton: Skeleton,
    body_diffuse: Option<GpuTexture>,
    body_normal: Option<GpuTexture>,
    body_material_count: usize,
    head: Option<PreparedHead>,
    echo_device: Option<PreparedEchoDevice>,
    idle_clip: Option<BoundClip>,
    head_top_model_z: f32,
    anchor_model_xy: [f32; 2],
    report: MayaStageReport,
}

impl PreparedMayaAssets {
    /// Decodes Maya's 3rd-person body, default head, `Master_Player` 3-zone default skin textures
    /// (upgrading automatically to `DLC/Mancana` Ultra HD `Remaster_*` textures when installed, with
    /// native GPU `BC1/BC3` normals and ECHO maps), `Idle_Inventory` clip, and optional held 3D ECHO
    /// communicator strictly on CPU (`Send`).
    pub fn load_cpu(cooked: &Path, config: &MayaStageConfig) -> Result<Self, String> {
        let _sanitized = config.sanitized();
        let remaster = RemasterTextureIndex::load_for_cooked(cooked);
        let siren_pkg = load_package_if_present(cooked, SIREN_STREAMING_PACKAGE)?;
        let body_exp = find_export_by_class_and_path(&siren_pkg, "SkeletalMesh", MAYA_BODY_MESH_PATH)
            .ok_or_else(|| {
                format!("{MAYA_BODY_MESH_PATH} SkeletalMesh export not found in {SIREN_STREAMING_PACKAGE}")
            })?;
        let body_native = lod0_to_skeletal_mesh(&siren_pkg, body_exp)
            .map_err(|e| format!("decoding {MAYA_BODY_MESH_PATH}: {e}"))?;
        let body_skeleton = Skeleton::new(&body_native.mesh)
            .map_err(|e| format!("building {MAYA_BODY_MESH_PATH} skeleton: {e}"))?;

        let head_pkg = load_package_if_present(cooked, SIREN_HEAD_DEFAULT_PACKAGE).ok();
        let skin_pkg = load_package_if_present(cooked, SIREN_SKIN_DEFAULT_PACKAGE).ok();

        let mut body_tex_pkgs: Vec<&Package> = vec![siren_pkg.as_ref()];
        if let Some(sp) = skin_pkg.as_deref() {
            body_tex_pkgs.push(sp);
        }
        let body_diffuse_res = decode_gpu_texture_with_remaster(
            &remaster,
            &body_tex_pkgs,
            cooked,
            "Char_Siren.Texture.SirenBody_Dif",
            MAYA_BODY_MAX_MIP_DIM,
        );
        let mut body_uhd_remaster = body_diffuse_res.as_ref().is_some_and(|(_, rem)| *rem);
        let mut body_diffuse = body_diffuse_res.map(|(t, _)| t);
        let mut body_skin_baked = false;
        if let Some(sp) = skin_pkg.as_deref()
            && let Some(skin_params) = read_master_player_skin_params(sp, MAYA_DEFAULT_BODY_SKIN_PATH)
            && let Some((body_masks_gpu, _)) = decode_gpu_texture_with_remaster(
                &remaster,
                &body_tex_pkgs,
                cooked,
                "Char_Siren.Texture.SirenBody_Msk",
                MAYA_BODY_MAX_MIP_DIM,
            )
            && let Ok(body_masks) = body_masks_gpu.to_rgba()
            && let Some(mut diff_rgba) = take_or_decode_rgba_for_bake(&mut body_diffuse)
        {
            bake_master_player_skin(&mut diff_rgba, &body_masks, &skin_params);
            body_diffuse = Some(GpuTexture::Rgba(diff_rgba));
            body_skin_baked = true;
        }
        let body_normal_res = decode_gpu_texture_with_remaster(
            &remaster,
            &body_tex_pkgs,
            cooked,
            "Char_Siren.Texture.SirenBody_Nrm",
            MAYA_BODY_MAX_MIP_DIM,
        );
        body_uhd_remaster |= body_normal_res.as_ref().is_some_and(|(_, rem)| *rem);
        let body_normal = body_normal_res.map(|(t, _)| t);
        let body_has_diffuse = body_diffuse.is_some();
        let body_has_normal = body_normal.is_some();
        let body_diffuse_dims = gpu_texture_top_dims(body_diffuse.as_ref());
        let body_normal_dims = gpu_texture_top_dims(body_normal.as_ref());
        let body_material_count = body_native.material_paths.len().max(1);

        let (idle_clip, pose_source, pose_frames) =
            load_best_inventory_clip(&siren_pkg, &body_native.mesh);

        // Evaluate frame 0 pose once to compute exact crown height, horizontal anchor, and raised hand.
        let initial_body_pose = idle_clip
            .as_ref()
            .and_then(|c| body_skeleton.sample(c, 0.0, Wrap::Loop).ok())
            .unwrap_or_else(|| body_skeleton.bind_pose());
        let initial_body_palette: Vec<Mat4> = skin_matrices(&body_skeleton, &initial_body_pose)
            .iter()
            .map(Affine::to_engine)
            .collect();

        // Load Maya's default 3rd-person head (`Skel_Siren000`) if present.
        let mut head_loaded = false;
        let mut head_bones = 0usize;
        let mut head_vertices = 0usize;
        let mut head_has_diffuse = false;
        let mut head_has_normal = false;
        let mut head_skin_baked = false;
        let mut head_uhd_remaster = false;
        let mut head_diffuse_dims = [0u32; 2];
        let mut head_normal_dims = [0u32; 2];
        let mut head_mapped_bones = 0usize;
        let mut initial_head_palette: Vec<Mat4> = Vec::new();
        let mut head_out: Option<PreparedHead> = None;

        if let Some(hp) = head_pkg.as_deref()
            && let Some(head_exp) =
                find_export_by_class_and_path(hp, "SkeletalMesh", MAYA_HEAD_MESH_PATH)
            && let Ok(head_native) = lod0_to_skeletal_mesh(hp, head_exp)
            && let Ok(head_skeleton) = Skeleton::new(&head_native.mesh)
        {
            let mut head_tex_pkgs: Vec<&Package> = vec![hp];
            if let Some(sp) = skin_pkg.as_deref() {
                head_tex_pkgs.push(sp);
            }
            let head_diffuse_res = decode_gpu_texture_with_remaster(
                &remaster,
                &head_tex_pkgs,
                cooked,
                "Char_Siren.Texture.SirenHead_Dif",
                MAYA_HEAD_MAX_MIP_DIM,
            );
            head_uhd_remaster |= head_diffuse_res.as_ref().is_some_and(|(_, rem)| *rem);
            let mut head_diffuse = head_diffuse_res.map(|(t, _)| t);
            if let Some(sp) = skin_pkg.as_deref()
                && let Some(skin_params) =
                    read_master_player_skin_params(sp, MAYA_DEFAULT_HEAD_SKIN_PATH)
                && let Some((head_masks_gpu, _)) = decode_gpu_texture_with_remaster(
                    &remaster,
                    &head_tex_pkgs,
                    cooked,
                    "Char_Siren.Texture.SirenHead_Msk",
                    MAYA_HEAD_MAX_MIP_DIM,
                )
                && let Ok(head_masks) = head_masks_gpu.to_rgba()
                && let Some(mut diff_rgba) = take_or_decode_rgba_for_bake(&mut head_diffuse)
            {
                bake_master_player_skin(&mut diff_rgba, &head_masks, &skin_params);
                head_diffuse = Some(GpuTexture::Rgba(diff_rgba));
                head_skin_baked = true;
            }
            let head_normal_res = decode_gpu_texture_with_remaster(
                &remaster,
                &head_tex_pkgs,
                cooked,
                "Char_Siren.Texture.SirenHead_Nrm",
                MAYA_HEAD_MAX_MIP_DIM,
            );
            head_uhd_remaster |= head_normal_res.as_ref().is_some_and(|(_, rem)| *rem);
            let head_normal = head_normal_res.map(|(t, _)| t);
            head_has_diffuse = head_diffuse.is_some();
            head_has_normal = head_normal.is_some();
            head_diffuse_dims = gpu_texture_top_dims(head_diffuse.as_ref());
            head_normal_dims = gpu_texture_top_dims(head_normal.as_ref());
            let bone_map = build_master_pose_map(&body_skeleton, &head_skeleton);
            head_mapped_bones = bone_map.iter().filter(|m| m.is_some()).count();
            let initial_head_pose =
                evaluate_master_pose(&head_skeleton, &bone_map, &initial_body_pose);
            initial_head_palette = skin_matrices(&head_skeleton, &initial_head_pose)
                .iter()
                .map(Affine::to_engine)
                .collect();
            head_loaded = true;
            head_bones = head_skeleton.bone_count();
            head_vertices = head_native.mesh.vertices.len();
            let head_material_count = head_native.material_paths.len().max(1);
            head_out = Some(PreparedHead {
                mesh: head_native.mesh,
                normals: head_native.normals,
                skeleton: head_skeleton,
                bone_map,
                diffuse: head_diffuse,
                normal: head_normal,
                material_count: head_material_count,
            });
        }

        // Load held 3D ECHO communicator (gracefully None if packages/mesh are absent).
        let echo_device = load_echo_communicator_cpu(cooked, &remaster, &body_skeleton);
        let echo_device_loaded = echo_device.is_some();
        let echo_device_source = echo_device
            .as_ref()
            .map(|e| e.source.clone())
            .unwrap_or_default();
        let echo_device_vertices = echo_device
            .as_ref()
            .map(|e| e.mesh.vertices.len())
            .unwrap_or(0);
        let echo_device_has_diffuse = echo_device
            .as_ref()
            .is_some_and(|e| e.diffuse.is_some());
        let echo_device_has_normal = echo_device
            .as_ref()
            .is_some_and(|e| e.normal.is_some());
        let echo_attach_bone = echo_device
            .as_ref()
            .map(|e| e.attach_bone.clone())
            .unwrap_or_default();

        let (head_top_model_z, anchor_model_xy) = measure_posed_bounds(
            &body_native.mesh,
            &initial_body_palette,
            head_out.as_ref().map(|h| &h.mesh),
            &initial_head_palette,
        );

        let report = MayaStageReport {
            body_mesh_path: MAYA_BODY_MESH_PATH.to_string(),
            body_bones: body_skeleton.bone_count(),
            body_vertices: body_native.mesh.vertices.len(),
            body_triangles: body_native.mesh.triangle_count(),
            body_has_diffuse,
            body_has_normal,
            body_skin_baked,
            body_uhd_remaster,
            body_diffuse_dims,
            body_normal_dims,
            head_loaded,
            head_bones,
            head_vertices,
            head_has_diffuse,
            head_has_normal,
            head_skin_baked,
            head_uhd_remaster,
            head_diffuse_dims,
            head_normal_dims,
            head_mapped_bones,
            echo_device_loaded,
            echo_device_source,
            echo_device_vertices,
            echo_device_has_diffuse,
            echo_device_has_normal,
            echo_attach_bone,
            pose_source,
            pose_frames,
        };

        Ok(Self {
            body_mesh: body_native.mesh,
            body_normals: body_native.normals,
            body_skeleton,
            body_diffuse,
            body_normal,
            body_material_count,
            head: head_out,
            echo_device,
            idle_clip,
            head_top_model_z,
            anchor_model_xy,
            report,
        })
    }

    /// Diagnostic summary of the CPU-decoded Maya + ECHO assets.
    pub fn report(&self) -> &MayaStageReport {
        &self.report
    }
}

struct LoadedHead {
    skeleton: Skeleton,
    bone_map: Vec<Option<usize>>,
    gpu: SkinnedMesh,
    palette: Vec<Mat4>,
}

struct LoadedEchoDevice {
    gpu: SkinnedMesh,
    attach_bone: String,
    local_offset: Placement,
}

struct LoadedMayaStage {
    body_skeleton: Skeleton,
    body_gpu: SkinnedMesh,
    body_palette: Vec<Mat4>,
    head: Option<LoadedHead>,
    echo_device: Option<LoadedEchoDevice>,
    idle_clip: Option<BoundClip>,
    head_top_model_z: f32,
    anchor_model_xy: [f32; 2],
    report: MayaStageReport,
}

impl LoadedMayaStage {
    fn upload_prepared(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        target_format: wgpu::TextureFormat,
        shared_pipelines: Option<Arc<SkinnedSharedPipelines>>,
        prepared: PreparedMayaAssets,
        config: &MayaStageConfig,
    ) -> Result<Self, String> {
        let shared = match shared_pipelines {
            Some(sp) if sp.target_format() == target_format => sp,
            _ => Arc::new(SkinnedSharedPipelines::new(device, target_format)),
        };

        let body_specs = build_maya_material_specs(
            prepared.body_material_count,
            prepared.body_diffuse,
            prepared.body_normal,
            SKIN_COLOR,
            config,
        );
        let body_gpu = SkinnedMesh::new_with_shared_pipelines_and_mip_cap(
            device,
            queue,
            Arc::clone(&shared),
            &prepared.body_mesh,
            Some(&prepared.body_normals),
            &body_specs,
            Some(MAYA_BODY_MAX_MIP_DIM),
        )
        .map_err(|e| format!("uploading Maya body mesh: {e}"))?;

        let mut report = prepared.report;
        let head = if let Some(ph) = prepared.head {
            let head_specs = build_maya_material_specs(
                ph.material_count,
                ph.diffuse,
                ph.normal,
                SKIN_COLOR,
                config,
            );
            match SkinnedMesh::new_with_shared_pipelines_and_mip_cap(
                device,
                queue,
                Arc::clone(&shared),
                &ph.mesh,
                Some(&ph.normals),
                &head_specs,
                Some(MAYA_HEAD_MAX_MIP_DIM),
            ) {
                Ok(gpu) => {
                    let head_bones = ph.skeleton.bone_count();
                    Some(LoadedHead {
                        skeleton: ph.skeleton,
                        bone_map: ph.bone_map,
                        gpu,
                        palette: Vec::with_capacity(head_bones),
                    })
                }
                Err(_) => {
                    report.head_loaded = false;
                    None
                }
            }
        } else {
            None
        };

        let echo_device = if let Some(pe) = prepared.echo_device {
            let echo_specs = build_echo_material_specs(
                pe.material_count,
                pe.diffuse,
                pe.normal,
                pe.emissive,
                config,
            );
            match SkinnedMesh::new_with_shared_pipelines_and_mip_cap(
                device,
                queue,
                shared,
                &pe.mesh,
                Some(&pe.normals),
                &echo_specs,
                Some(ECHO_DEVICE_MAX_MIP_DIM),
            ) {
                Ok(gpu) => Some(LoadedEchoDevice {
                    gpu,
                    attach_bone: pe.attach_bone,
                    local_offset: pe.local_offset,
                }),
                Err(_) => {
                    report.echo_device_loaded = false;
                    None
                }
            }
        } else {
            None
        };

        Ok(Self {
            body_palette: Vec::with_capacity(prepared.body_skeleton.bone_count()),
            body_skeleton: prepared.body_skeleton,
            body_gpu,
            head,
            echo_device,
            idle_clip: prepared.idle_clip,
            head_top_model_z: prepared.head_top_model_z,
            anchor_model_xy: prepared.anchor_model_xy,
            report,
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn encode_into(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target_view: &wgpu::TextureView,
        width: u32,
        height: u32,
        elapsed_secs: f32,
        config: &MayaStageConfig,
        world_lighting: Option<&Lighting>,
    ) {
        let Ok(framing) = compute_maya_framing(
            config,
            width,
            height,
            self.head_top_model_z,
            self.anchor_model_xy,
        ) else {
            return;
        };

        let t = if elapsed_secs.is_finite() && elapsed_secs >= 0.0 {
            f64::from(elapsed_secs)
        } else {
            0.0
        };
        let body_pose = self
            .idle_clip
            .as_ref()
            .and_then(|clip| self.body_skeleton.sample(clip, t, Wrap::Loop).ok())
            .unwrap_or_else(|| self.body_skeleton.bind_pose());

        self.body_palette.clear();
        self.body_palette.extend(
            skin_matrices(&self.body_skeleton, &body_pose)
                .iter()
                .map(Affine::to_engine),
        );

        let place_mat = framing.placement.to_engine();
        if self
            .body_gpu
            .skin(queue, encoder, &self.body_palette, &place_mat)
            .is_err()
        {
            return;
        }

        let head_skinned_ok = if let Some(head) = self.head.as_mut() {
            let head_pose = evaluate_master_pose(&head.skeleton, &head.bone_map, &body_pose);
            head.palette.clear();
            head.palette.extend(
                skin_matrices(&head.skeleton, &head_pose)
                    .iter()
                    .map(Affine::to_engine),
            );
            head.gpu.skin(queue, encoder, &head.palette, &place_mat).is_ok()
        } else {
            false
        };

        let echo_skinned_ok = if let Some(echo) = self.echo_device.as_ref()
            && let Some(echo_world) = socket_world_affine(
                &self.body_skeleton,
                &body_pose,
                &framing.placement,
                &echo.attach_bone,
                &echo.local_offset,
            )
        {
            let echo_place = echo_world.to_engine();
            echo.gpu
                .skin(queue, encoder, &[Mat4::IDENTITY], &echo_place)
                .is_ok()
        } else {
            false
        };

        let lighting = echo_maya_lighting_with_world(world_lighting);
        // Dedicated cleared reverse-Z depth buffer (`SkinnedMesh::draw`) keeps target color via
        // `LoadOp::Load` so Maya renders crisp and un-dimmed over the post-processed world + glass
        // sheet, and world geometry never clips her.
        self.body_gpu.draw(
            device,
            queue,
            encoder,
            target_view,
            (width, height),
            &framing.view_proj,
            &lighting,
        );
        if let Some(depth_view) = self.body_gpu.depth_texture_view() {
            if head_skinned_ok && let Some(head) = self.head.as_ref() {
                head.gpu.draw_into_depth(
                    queue,
                    encoder,
                    target_view,
                    depth_view,
                    &framing.view_proj,
                    &lighting,
                );
            }
            if echo_skinned_ok && let Some(echo) = self.echo_device.as_ref() {
                echo.gpu.draw_into_depth(
                    queue,
                    encoder,
                    target_view,
                    depth_view,
                    &framing.view_proj,
                    &lighting,
                );
            }
        }
    }
}

enum LazyStageState {
    Uninitialized,
    Ready(Box<LoadedMayaStage>),
    Unavailable(String),
}

/// Strictly lazy / async-prewarmable 3rd-person Maya ECHO display actor stage for the Borderlands 2
/// Inventory screen.
///
/// Consumes 0 ms and 0 VRAM until [`Self::install_prepared`] is called with background-decoded
/// [`PreparedMayaAssets`] or until [`Self::encode`] / [`Self::encode_into`] /
/// [`Self::encode_into_with_lighting`] is first called with `visible == true`. When
/// `visible == false` (closed inventory, Compare mode, or Inspect mode), encoding is an immediate
/// O(1) no-op. If the installed BL2 game packages are unavailable (such as in synthetic tests), it
/// logs one diagnostic and degrades cleanly to a no-op.
pub struct InventoryMayaStage {
    cooked: Option<PathBuf>,
    target_format: wgpu::TextureFormat,
    config: MayaStageConfig,
    state: LazyStageState,
}

impl InventoryMayaStage {
    /// Creates a strictly uninitialized Maya stage targeting `target_format` and reading from
    /// `cooked` (`WillowGame/CookedPCConsole`) on first visible draw (or via [`Self::install_prepared`]).
    pub fn new(cooked: Option<PathBuf>, target_format: wgpu::TextureFormat) -> Self {
        Self {
            cooked,
            target_format,
            config: MayaStageConfig::default(),
            state: LazyStageState::Uninitialized,
        }
    }

    /// Overrides the default framing/shading configuration before first draw.
    pub fn with_config(mut self, config: MayaStageConfig) -> Self {
        self.config = config.sanitized();
        self
    }

    /// Current framing/shading configuration.
    pub fn config(&self) -> &MayaStageConfig {
        &self.config
    }

    /// Mutable access to the framing/shading configuration.
    pub fn config_mut(&mut self) -> &mut MayaStageConfig {
        &mut self.config
    }

    /// Returns `true` once lazy initialization or [`Self::install_prepared`] has been attempted
    /// (always `false` until pre-warm install or the first `visible == true` draw).
    pub fn is_initialized(&self) -> bool {
        !matches!(self.state, LazyStageState::Uninitialized)
    }

    /// Returns `true` if Maya's 3rd-person GPU meshes are loaded and ready to render (O(1) check).
    pub fn is_loaded(&self) -> bool {
        matches!(self.state, LazyStageState::Ready(_))
    }

    /// Returns `true` if Maya's 3rd-person GPU meshes are loaded and ready to render.
    pub fn is_ready(&self) -> bool {
        self.is_loaded()
    }

    /// Diagnostic load summary once initialized and ready.
    pub fn report(&self) -> Option<&MayaStageReport> {
        match &self.state {
            LazyStageState::Ready(loaded) => Some(&loaded.report),
            _ => None,
        }
    }

    /// Diagnostic reason if lazy loading or GPU upload degraded to a no-op.
    pub fn unavailable_reason(&self) -> Option<&str> {
        match &self.state {
            LazyStageState::Unavailable(reason) => Some(reason.as_str()),
            _ => None,
        }
    }

    /// Uploads CPU-prepared [`PreparedMayaAssets`] onto the GPU using optional precompiled
    /// [`SkinnedSharedPipelines`] (eliminating redundant WGSL shader/PSO compilation).
    pub fn install_prepared(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        shared_pipelines: Option<Arc<SkinnedSharedPipelines>>,
        prepared: PreparedMayaAssets,
    ) {
        match LoadedMayaStage::upload_prepared(
            device,
            queue,
            self.target_format,
            shared_pipelines,
            prepared,
            &self.config,
        ) {
            Ok(loaded) => {
                self.state = LazyStageState::Ready(Box::new(loaded));
            }
            Err(err) => {
                eprintln!("inventory_scene: GPU upload unavailable ({err}); degrading cleanly to no-op");
                self.state = LazyStageState::Unavailable(err);
            }
        }
    }

    /// Lazily loads and uploads Maya on demand using optional precompiled [`SkinnedSharedPipelines`]
    /// so cold-open rendering never compiles a duplicate skinned WGSL PSO. No-op once initialized.
    pub fn ensure_loaded_with_pipelines(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        shared_pipelines: Option<Arc<SkinnedSharedPipelines>>,
    ) {
        if !matches!(self.state, LazyStageState::Uninitialized) {
            return;
        }
        let Some(cooked) = self.cooked.as_deref() else {
            let reason = "installed BL2 cooked directory not provided; Maya inventory backdrop disabled".to_string();
            eprintln!("inventory_scene: {reason}");
            self.state = LazyStageState::Unavailable(reason);
            return;
        };
        match PreparedMayaAssets::load_cpu(cooked, &self.config) {
            Ok(prepared) => {
                self.install_prepared(device, queue, shared_pipelines, prepared);
            }
            Err(err) => {
                eprintln!("inventory_scene: unavailable ({err}); degrading cleanly to no-op");
                self.state = LazyStageState::Unavailable(err);
            }
        }
    }

    fn ensure_loaded(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) {
        self.ensure_loaded_with_pipelines(device, queue, None);
    }

    /// Records Maya's 3rd-person ECHO backdrop render pass into an existing `encoder` using live
    /// world [`Lighting`] blended with the cyan ECHO display glow via
    /// [`echo_maya_lighting_with_world`]. Pure O(1) no-op when `visible == false`.
    #[allow(clippy::too_many_arguments)]
    pub fn encode_into_with_lighting(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target_view: &wgpu::TextureView,
        width: u32,
        height: u32,
        elapsed_secs: f32,
        visible: bool,
        world_lighting: Option<&Lighting>,
    ) {
        if !visible || width == 0 || height == 0 {
            return;
        }
        self.ensure_loaded(device, queue);
        if let LazyStageState::Ready(loaded) = &mut self.state {
            loaded.encode_into(
                device,
                queue,
                encoder,
                target_view,
                width,
                height,
                elapsed_secs,
                &self.config,
                world_lighting,
            );
        }
    }

    /// Records Maya's 3rd-person ECHO backdrop render pass into an existing `encoder` (for
    /// single-submission frame composition between `PostProcessPass::encode_resolve` and the
    /// `StatusMenu` SWF overlay). Pure O(1) no-op when `visible == false`.
    #[allow(clippy::too_many_arguments)]
    pub fn encode_into(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target_view: &wgpu::TextureView,
        width: u32,
        height: u32,
        elapsed_secs: f32,
        visible: bool,
    ) {
        self.encode_into_with_lighting(
            device,
            queue,
            encoder,
            target_view,
            width,
            height,
            elapsed_secs,
            visible,
            None,
        );
    }

    /// Renders Maya's 3rd-person ECHO backdrop actor directly onto `target_view` (creating and
    /// submitting a dedicated command encoder). Pure O(1) no-op when `visible == false`.
    #[allow(clippy::too_many_arguments)]
    pub fn encode(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        target_view: &wgpu::TextureView,
        width: u32,
        height: u32,
        elapsed_secs: f32,
        visible: bool,
    ) {
        if !visible || width == 0 || height == 0 {
            return;
        }
        self.ensure_loaded(device, queue);
        let LazyStageState::Ready(loaded) = &mut self.state else {
            return;
        };
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("inventory maya stage"),
        });
        loaded.encode_into(
            device,
            queue,
            &mut encoder,
            target_view,
            width,
            height,
            elapsed_secs,
            &self.config,
            None,
        );
        queue.submit([encoder.finish()]);
    }
}

// ---------------------------------------------------------------------------------------------------------------
// 3D Inventory & Vendor Inspect Stage Polish: Smooth Orbit Inertia & Rarity-Tuned 3-Point Studio Lighting
// (Lane WC-2, UNVERIFIED clean-room host approximations)
// ---------------------------------------------------------------------------------------------------------------

/// Minimum vertical pitch angle (degrees) for [`InspectOrbitController`] (`UNVERIFIED` host clamp).
pub const INSPECT_ORBIT_PITCH_MIN_DEG: f32 = -70.0;
/// Maximum vertical pitch angle (degrees) for [`InspectOrbitController`] (`UNVERIFIED` host clamp).
pub const INSPECT_ORBIT_PITCH_MAX_DEG: f32 = 70.0;
/// Minimum zoom multiplier for [`InspectOrbitController`] (`UNVERIFIED` host clamp).
pub const INSPECT_ORBIT_ZOOM_MIN: f32 = 0.55;
/// Maximum zoom multiplier for [`InspectOrbitController`] (`UNVERIFIED` host clamp).
pub const INSPECT_ORBIT_ZOOM_MAX: f32 = 2.2;
/// Default resting zoom multiplier for [`InspectOrbitController`] (`UNVERIFIED` host tuning).
pub const INSPECT_ORBIT_ZOOM_DEFAULT: f32 = 1.0;
/// Default gentle idle auto-turntable yaw rate in degrees per second (`UNVERIFIED` host tuning).
pub const INSPECT_ORBIT_DEFAULT_AUTO_TURNTABLE_DEG_PER_SEC: f32 = 16.0;
/// Default idle delay (seconds) after manual input before auto-turntable resumes (`UNVERIFIED`).
pub const INSPECT_ORBIT_DEFAULT_IDLE_RESUME_SEC: f32 = 2.5;
/// Default exponential inertia damping rate (`1/s`; `UNVERIFIED` host tuning).
pub const INSPECT_ORBIT_DEFAULT_DAMPING_RATE: f32 = 8.5;
/// Default exponential zoom smoothing rate (`1/s`; `UNVERIFIED` host tuning).
pub const INSPECT_ORBIT_DEFAULT_ZOOM_SMOOTH_RATE: f32 = 12.0;
/// Maximum per-step delta time (seconds) accepted by [`InspectOrbitController::step`] (`UNVERIFIED`).
pub const INSPECT_ORBIT_MAX_DT_SEC: f32 = 0.25;
/// Maximum angular velocity magnitude (deg/s) stored by [`InspectOrbitController`] (`UNVERIFIED`).
pub const INSPECT_ORBIT_MAX_ANGULAR_VEL_DEG_PER_SEC: f32 = 720.0;
/// Smooth ramp-in duration (seconds) once auto-turntable resumes after idle (`UNVERIFIED`).
const INSPECT_ORBIT_AUTO_RAMP_SEC: f32 = 0.75;
/// Residual angular velocity threshold (deg/s) below which inertia settles cleanly to zero (`UNVERIFIED`).
const INSPECT_ORBIT_VEL_SETTLE_EPS: f32 = 0.05;

fn wrap_orbit_yaw_deg(deg: f32) -> f32 {
    if !deg.is_finite() {
        return 0.0;
    }
    let wrapped = deg.rem_euclid(360.0);
    if wrapped >= 360.0 || wrapped == 0.0 {
        0.0
    } else {
        wrapped
    }
}

fn clamp_orbit_pitch_deg(deg: f32) -> f32 {
    if !deg.is_finite() {
        return 0.0;
    }
    deg.clamp(INSPECT_ORBIT_PITCH_MIN_DEG, INSPECT_ORBIT_PITCH_MAX_DEG)
}

fn clamp_orbit_zoom(zoom: f32) -> f32 {
    if !zoom.is_finite() {
        return INSPECT_ORBIT_ZOOM_DEFAULT;
    }
    zoom.clamp(INSPECT_ORBIT_ZOOM_MIN, INSPECT_ORBIT_ZOOM_MAX)
}

/// Smooth damped turntable orbit & zoom controller for the 3D Inventory and Vendor `[F]` Inspect
/// stage (**UNVERIFIED** clean-room host UX tuning).
///
/// Guarantees:
/// - `yaw_deg` always stays wrapped inside `[0.0, 360.0)`.
/// - `pitch_deg` always stays clamped inside `[-70.0, 70.0]`.
/// - `zoom` and `target_zoom` always stay clamped inside `[0.55, 2.2]`.
/// - Angular drag/impulse velocity decays analytically via `ow_core::num::exp_f64` (framerate-independent).
/// - Gently resumes slow showcase auto-turntable rotation after `idle_resume_sec` of inactivity.
/// - Strictly NaN / +/-Infinity safe: every non-finite input is rejected without mutating state.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct InspectOrbitController {
    yaw_deg: f32,
    pitch_deg: f32,
    zoom: f32,
    target_zoom: f32,
    yaw_vel_deg_per_sec: f32,
    pitch_vel_deg_per_sec: f32,
    idle_elapsed_sec: f32,
    idle_resume_sec: f32,
    auto_turntable_deg_per_sec: f32,
    auto_turntable_enabled: bool,
    damping_rate: f32,
    zoom_smooth_rate: f32,
}

impl Default for InspectOrbitController {
    fn default() -> Self {
        Self::new()
    }
}

impl InspectOrbitController {
    /// Creates a new resting [`InspectOrbitController`] centered at `(yaw=0, pitch=0, zoom=1.0)`.
    pub fn new() -> Self {
        Self {
            yaw_deg: 0.0,
            pitch_deg: 0.0,
            zoom: INSPECT_ORBIT_ZOOM_DEFAULT,
            target_zoom: INSPECT_ORBIT_ZOOM_DEFAULT,
            yaw_vel_deg_per_sec: 0.0,
            pitch_vel_deg_per_sec: 0.0,
            idle_elapsed_sec: 0.0,
            idle_resume_sec: INSPECT_ORBIT_DEFAULT_IDLE_RESUME_SEC,
            auto_turntable_deg_per_sec: INSPECT_ORBIT_DEFAULT_AUTO_TURNTABLE_DEG_PER_SEC,
            auto_turntable_enabled: true,
            damping_rate: INSPECT_ORBIT_DEFAULT_DAMPING_RATE,
            zoom_smooth_rate: INSPECT_ORBIT_DEFAULT_ZOOM_SMOOTH_RATE,
        }
    }

    /// Configures idle auto-turntable behaviour (non-finite speed or delay retains previous safe values).
    pub fn with_auto_turntable(
        mut self,
        enabled: bool,
        deg_per_sec: f32,
        idle_resume_sec: f32,
    ) -> Self {
        self.auto_turntable_enabled = enabled;
        if deg_per_sec.is_finite() {
            self.auto_turntable_deg_per_sec = deg_per_sec.clamp(-180.0, 180.0);
        }
        if idle_resume_sec.is_finite() {
            self.idle_resume_sec = idle_resume_sec.clamp(0.0, 60.0);
        }
        self
    }

    /// Configures exponential inertia damping and zoom smoothing rates (non-finite values ignored).
    pub fn with_damping(mut self, damping_rate: f32, zoom_smooth_rate: f32) -> Self {
        if damping_rate.is_finite() {
            self.damping_rate = damping_rate.clamp(0.5, 60.0);
        }
        if zoom_smooth_rate.is_finite() {
            self.zoom_smooth_rate = zoom_smooth_rate.clamp(0.5, 60.0);
        }
        self
    }

    /// Resets view angles, zoom, inertia velocities, and idle timer to resting inspect defaults.
    pub fn reset(&mut self) {
        self.yaw_deg = 0.0;
        self.pitch_deg = 0.0;
        self.zoom = INSPECT_ORBIT_ZOOM_DEFAULT;
        self.target_zoom = INSPECT_ORBIT_ZOOM_DEFAULT;
        self.yaw_vel_deg_per_sec = 0.0;
        self.pitch_vel_deg_per_sec = 0.0;
        self.idle_elapsed_sec = 0.0;
    }

    /// Applies an interactive pointer/key orbit delta `(delta_yaw_deg, delta_pitch_deg)` over frame
    /// duration `dt_sec`, seeding smooth release inertia and resetting the idle timer.
    ///
    /// Returns `false` without mutating state if any argument is non-finite or if `dt_sec < 0.0`.
    pub fn apply_drag_delta(
        &mut self,
        delta_yaw_deg: f32,
        delta_pitch_deg: f32,
        dt_sec: f32,
    ) -> bool {
        if !delta_yaw_deg.is_finite()
            || !delta_pitch_deg.is_finite()
            || !dt_sec.is_finite()
            || dt_sec < 0.0
        {
            return false;
        }
        self.yaw_deg = wrap_orbit_yaw_deg(self.yaw_deg + delta_yaw_deg);
        let unclamped_pitch = self.pitch_deg + delta_pitch_deg;
        self.pitch_deg = clamp_orbit_pitch_deg(unclamped_pitch);
        self.idle_elapsed_sec = 0.0;

        if dt_sec > 1e-4 {
            let eff_dt = dt_sec.min(INSPECT_ORBIT_MAX_DT_SEC);
            let max_v = INSPECT_ORBIT_MAX_ANGULAR_VEL_DEG_PER_SEC;
            let inst_yaw_v = (delta_yaw_deg / eff_dt).clamp(-max_v, max_v);
            let inst_pitch_v = if (unclamped_pitch - self.pitch_deg).abs() > 1e-5 {
                0.0
            } else {
                (delta_pitch_deg / eff_dt).clamp(-max_v, max_v)
            };
            self.yaw_vel_deg_per_sec =
                (self.yaw_vel_deg_per_sec * 0.35 + inst_yaw_v * 0.65).clamp(-max_v, max_v);
            self.pitch_vel_deg_per_sec =
                (self.pitch_vel_deg_per_sec * 0.35 + inst_pitch_v * 0.65).clamp(-max_v, max_v);
        }
        true
    }

    /// Injects an angular velocity impulse (deg/s) directly into the damped turntable and resets the
    /// idle timer. Returns `false` without mutating state on non-finite inputs.
    pub fn apply_impulse(&mut self, yaw_vel_delta_deg_s: f32, pitch_vel_delta_deg_s: f32) -> bool {
        if !yaw_vel_delta_deg_s.is_finite() || !pitch_vel_delta_deg_s.is_finite() {
            return false;
        }
        let max_v = INSPECT_ORBIT_MAX_ANGULAR_VEL_DEG_PER_SEC;
        self.yaw_vel_deg_per_sec =
            (self.yaw_vel_deg_per_sec + yaw_vel_delta_deg_s).clamp(-max_v, max_v);
        self.pitch_vel_deg_per_sec =
            (self.pitch_vel_deg_per_sec + pitch_vel_delta_deg_s).clamp(-max_v, max_v);
        self.idle_elapsed_sec = 0.0;
        true
    }

    /// Adjusts smooth target zoom by `delta_zoom`, clamping strictly into `[0.55, 2.2]` and
    /// resetting the idle timer. Returns `false` without mutating state on non-finite inputs.
    pub fn apply_zoom_delta(&mut self, delta_zoom: f32) -> bool {
        if !delta_zoom.is_finite() {
            return false;
        }
        self.target_zoom = clamp_orbit_zoom(self.target_zoom + delta_zoom);
        self.idle_elapsed_sec = 0.0;
        true
    }

    /// Immediately sets `(yaw_deg, pitch_deg)` (wrapping yaw into `[0, 360)` and clamping pitch into
    /// `[-70, 70]`), zeroes angular velocities, and resets the idle timer. Rejects non-finite inputs.
    pub fn set_angles_immediate(&mut self, yaw_deg: f32, pitch_deg: f32) -> bool {
        if !yaw_deg.is_finite() || !pitch_deg.is_finite() {
            return false;
        }
        self.yaw_deg = wrap_orbit_yaw_deg(yaw_deg);
        self.pitch_deg = clamp_orbit_pitch_deg(pitch_deg);
        self.yaw_vel_deg_per_sec = 0.0;
        self.pitch_vel_deg_per_sec = 0.0;
        self.idle_elapsed_sec = 0.0;
        true
    }

    /// Immediately sets both current and target zoom clamped into `[0.55, 2.2]`. Rejects non-finite inputs.
    pub fn set_zoom_immediate(&mut self, zoom: f32) -> bool {
        if !zoom.is_finite() {
            return false;
        }
        let clamped = clamp_orbit_zoom(zoom);
        self.zoom = clamped;
        self.target_zoom = clamped;
        self.idle_elapsed_sec = 0.0;
        true
    }

    /// Advances angular inertia damping, smooth zoom convergence, and idle auto-turntable resume
    /// over `dt_sec` seconds. Returns `false` without mutating state if `dt_sec` is non-finite or `<= 0.0`.
    pub fn step(&mut self, dt_sec: f32) -> bool {
        if !dt_sec.is_finite() || dt_sec <= 0.0 {
            return false;
        }
        let dt = f64::from(dt_sec.min(INSPECT_ORBIT_MAX_DT_SEC));
        self.idle_elapsed_sec = (self.idle_elapsed_sec + dt as f32).min(1_000_000.0);

        // 1. Framerate-independent analytic exponential inertia integration.
        let k = f64::from(self.damping_rate).max(0.5);
        let decay = exp_f64(-k * dt);
        let integral_scale = (1.0 - decay) / k;

        let dyaw = f64::from(self.yaw_vel_deg_per_sec) * integral_scale;
        let dpitch = f64::from(self.pitch_vel_deg_per_sec) * integral_scale;

        self.yaw_deg = wrap_orbit_yaw_deg((f64::from(self.yaw_deg) + dyaw) as f32);
        let raw_pitch = (f64::from(self.pitch_deg) + dpitch) as f32;
        let clamped_pitch = clamp_orbit_pitch_deg(raw_pitch);
        let hit_pitch_bound = (raw_pitch - clamped_pitch).abs() > 1e-5;
        self.pitch_deg = clamped_pitch;

        let next_yaw_v = (f64::from(self.yaw_vel_deg_per_sec) * decay) as f32;
        let next_pitch_v = if hit_pitch_bound {
            0.0
        } else {
            (f64::from(self.pitch_vel_deg_per_sec) * decay) as f32
        };
        self.yaw_vel_deg_per_sec = if next_yaw_v.abs() < INSPECT_ORBIT_VEL_SETTLE_EPS {
            0.0
        } else {
            next_yaw_v
        };
        self.pitch_vel_deg_per_sec = if next_pitch_v.abs() < INSPECT_ORBIT_VEL_SETTLE_EPS {
            0.0
        } else {
            next_pitch_v
        };

        // 2. Smooth exponential zoom convergence toward target_zoom.
        let z_alpha = 1.0 - exp_f64(-f64::from(self.zoom_smooth_rate).max(0.5) * dt);
        let z_next = f64::from(self.zoom)
            + (f64::from(self.target_zoom) - f64::from(self.zoom)) * z_alpha;
        let z_clamped = clamp_orbit_zoom(z_next as f32);
        self.zoom = if (self.target_zoom - z_clamped).abs() < 1e-4 {
            self.target_zoom
        } else {
            z_clamped
        };

        // 3. Gentle auto-turntable resume after idle_resume_sec of inactivity.
        if self.auto_turntable_enabled && self.idle_elapsed_sec >= self.idle_resume_sec {
            let since_resume = (self.idle_elapsed_sec - self.idle_resume_sec).max(0.0);
            let t = (since_resume / INSPECT_ORBIT_AUTO_RAMP_SEC).clamp(0.0, 1.0);
            let smooth_ramp = t * t * (3.0 - 2.0 * t);
            let manual_yield = 1.0 - (self.yaw_vel_deg_per_sec.abs() / 60.0).clamp(0.0, 1.0);
            let auto_delta =
                f64::from(self.auto_turntable_deg_per_sec) * f64::from(smooth_ramp * manual_yield) * dt;
            self.yaw_deg = wrap_orbit_yaw_deg((f64::from(self.yaw_deg) + auto_delta) as f32);
        }

        true
    }

    pub fn yaw_deg(&self) -> f32 {
        self.yaw_deg
    }

    pub fn pitch_deg(&self) -> f32 {
        self.pitch_deg
    }

    pub fn zoom(&self) -> f32 {
        self.zoom
    }

    pub fn target_zoom(&self) -> f32 {
        self.target_zoom
    }

    pub fn yaw_velocity_deg_per_sec(&self) -> f32 {
        self.yaw_vel_deg_per_sec
    }

    pub fn pitch_velocity_deg_per_sec(&self) -> f32 {
        self.pitch_vel_deg_per_sec
    }

    pub fn idle_elapsed_sec(&self) -> f32 {
        self.idle_elapsed_sec
    }

    pub fn is_auto_turntable_active(&self) -> bool {
        self.auto_turntable_enabled && self.idle_elapsed_sec >= self.idle_resume_sec
    }

    /// True when every internal angle, zoom, velocity, and timer is finite and within bounds.
    pub fn is_finite(&self) -> bool {
        self.yaw_deg.is_finite()
            && (0.0..360.0).contains(&self.yaw_deg)
            && self.pitch_deg.is_finite()
            && (INSPECT_ORBIT_PITCH_MIN_DEG..=INSPECT_ORBIT_PITCH_MAX_DEG).contains(&self.pitch_deg)
            && self.zoom.is_finite()
            && (INSPECT_ORBIT_ZOOM_MIN..=INSPECT_ORBIT_ZOOM_MAX).contains(&self.zoom)
            && self.target_zoom.is_finite()
            && (INSPECT_ORBIT_ZOOM_MIN..=INSPECT_ORBIT_ZOOM_MAX).contains(&self.target_zoom)
            && self.yaw_vel_deg_per_sec.is_finite()
            && self.pitch_vel_deg_per_sec.is_finite()
            && self.idle_elapsed_sec.is_finite()
    }

    /// Converts the controller's smoothed turntable pose directly into [`InspectViewParams`] for
    /// `InspectWeaponPass::encode_into_target` / `play/drawer.rs`.
    pub fn view_params(&self, center_offset_ndc: [f32; 2]) -> InspectViewParams {
        let cx = if center_offset_ndc[0].is_finite() {
            center_offset_ndc[0].clamp(-0.9, 0.9)
        } else {
            0.0
        };
        let cy = if center_offset_ndc[1].is_finite() {
            center_offset_ndc[1].clamp(-0.9, 0.9)
        } else {
            0.0
        };
        InspectViewParams::new(self.yaw_deg, self.pitch_deg, self.zoom)
            .with_center_offset_ndc([cx, cy])
    }
}

/// Canonical 7 Borderlands 2 loot rarity tiers used to tune 3-point studio rim-lighting presets on
/// the 3D Inventory & Vendor Inspect stage (**UNVERIFIED** host studio palette).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum InspectRarityTier {
    Common,
    Uncommon,
    Rare,
    Epic,
    ETech,
    Legendary,
    Pearlescent,
}

impl InspectRarityTier {
    /// All 7 canonical Borderlands 2 rarity tiers in ascending showcase order.
    pub const ALL: [Self; 7] = [
        Self::Common,
        Self::Uncommon,
        Self::Rare,
        Self::Epic,
        Self::ETech,
        Self::Legendary,
        Self::Pearlescent,
    ];

    /// Parses a Borderlands 2 rarity label (`"Common"`, `"Uncommon"`, `"Rare"`, `"Epic"`, `"VeryRare"`,
    /// `"E-Tech"`, `"Legendary"`, `"Pearlescent"`, `"RARITY_*"`, or colour aliases) into its
    /// [`InspectRarityTier`], falling back to [`Self::Common`].
    pub fn from_rarity_name(rarity_name: &str) -> Self {
        let trimmed = rarity_name.trim();
        let stripped = trimmed.strip_prefix("RARITY_").unwrap_or(trimmed);
        match stripped.to_ascii_lowercase().as_str() {
            "uncommon" | "green" => Self::Uncommon,
            "rare" | "blue" => Self::Rare,
            "epic" | "veryrare" | "very_rare" | "purple" => Self::Epic,
            "e-tech" | "etech" | "e_tech" | "magenta" | "seraph" | "pink" => Self::ETech,
            "legendary" | "orange" | "legendaryplus" => Self::Legendary,
            "pearlescent" | "pearl" | "cyan" | "rainbow" | "effervescent" => Self::Pearlescent,
            _ => Self::Common,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Common => "Common",
            Self::Uncommon => "Uncommon",
            Self::Rare => "Rare",
            Self::Epic => "Epic",
            Self::ETech => "E-Tech",
            Self::Legendary => "Legendary",
            Self::Pearlescent => "Pearlescent",
        }
    }

    /// True for signature high-tier loot (`E-Tech`, `Legendary`, `Pearlescent`) that receives a
    /// stronger hero rarity-coloured studio rim highlight (`UNVERIFIED`).
    pub const fn is_hero_rarity(self) -> bool {
        matches!(self, Self::ETech | Self::Legendary | Self::Pearlescent)
    }
}

/// Explicit 3-point studio lighting rig (Key + Fill/Bounce + Rarity Rim Backlight) for the 3D
/// Inventory and Vendor Inspect stage (**UNVERIFIED** clean-room host lighting tuning).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct InspectStudioLightingPreset {
    pub rarity: InspectRarityTier,
    /// Unit world direction toward the warm hero Key light (upper-front-left relative to camera).
    pub key_direction: [f32; 3],
    /// Linear RGB * brightness for the warm hero Key light.
    pub key_color: [f32; 3],
    /// Unit world direction toward the cool softbox Fill light (lower-front-right relative to camera).
    pub fill_direction: [f32; 3],
    /// Linear RGB * brightness for upper hemisphere / softbox Fill (subtly tinted by rarity rim).
    pub fill_color: [f32; 3],
    /// Linear RGB * brightness for lower underside bounce keeping dark metal legible.
    pub bounce_color: [f32; 3],
    /// Unit world direction toward the rear-upper-right silhouette Rim backlight.
    pub rim_direction: [f32; 3],
    /// Linear RGB colour of the rarity-tuned silhouette Rim light.
    pub rim_color: [f32; 3],
    /// Rim highlight blend strength in `0.0..=1.0` (strongest on E-Tech / Legendary / Pearlescent).
    pub rim_strength: f32,
    /// Studio stage exposure multiplier.
    pub exposure: f32,
}

impl InspectStudioLightingPreset {
    /// True when every direction vector is unit-length & finite and all colour/scalar values are finite.
    pub fn is_finite(&self) -> bool {
        let is_unit = |v: [f32; 3]| {
            if !v.iter().all(|c| c.is_finite()) {
                return false;
            }
            let len = sqrt_f64(
                f64::from(v[0]) * f64::from(v[0])
                    + f64::from(v[1]) * f64::from(v[1])
                    + f64::from(v[2]) * f64::from(v[2]),
            );
            len.is_finite() && (len - 1.0).abs() < 1e-4
        };
        let valid_rgb = |c: [f32; 3]| c.iter().all(|v| v.is_finite() && *v >= 0.0);
        is_unit(self.key_direction)
            && is_unit(self.fill_direction)
            && is_unit(self.rim_direction)
            && valid_rgb(self.key_color)
            && valid_rgb(self.fill_color)
            && valid_rgb(self.bounce_color)
            && valid_rgb(self.rim_color)
            && self.rim_strength.is_finite()
            && (0.0..=1.0).contains(&self.rim_strength)
            && self.exposure.is_finite()
            && self.exposure > 0.0
    }

    /// Packed `[r, g, b, rim_strength]` ready for [`SkinnedMesh::set_rim_color`].
    pub fn rim_rgba(&self) -> [f32; 4] {
        [
            self.rim_color[0],
            self.rim_color[1],
            self.rim_color[2],
            self.rim_strength,
        ]
    }

    /// Converts this 3-point studio preset into a host [`Lighting`] ready for `SkinnedMesh::set_view`
    /// and `InspectWeaponPass`, carrying the rarity rim colour in `lighting.rim_color()` with fog off.
    pub fn to_lighting(&self) -> Lighting {
        Lighting {
            sun_direction: self.key_direction,
            sun: self.key_color,
            sky_upper: self.fill_color,
            sky_lower: self.bounce_color,
            exposure: self.exposure,
            fog: FogParams::disabled(),
        }
        .with_rim_color(Some(self.rim_color))
    }
}

fn sanitize_basis_vec(v: [f64; 3], fallback: [f64; 3]) -> [f64; 3] {
    if !v.iter().all(|c| c.is_finite()) {
        return fallback;
    }
    let len = sqrt_f64(v[0] * v[0] + v[1] * v[1] + v[2] * v[2]);
    if len.is_finite() && len > 1e-6 {
        [v[0] / len, v[1] / len, v[2] / len]
    } else {
        fallback
    }
}

/// Builds a crisp 3-point studio rim-lighting preset for `rarity` aligned to the camera's world
/// basis `(cam_fwd, cam_right, cam_up)` (**UNVERIFIED** clean-room studio approximation).
///
/// Non-finite or degenerate camera basis vectors fall back cleanly to the canonical stage camera
/// basis (`+X` forward, `+Y` right, `+Z` up).
pub fn inspect_studio_lighting_preset_for_basis(
    cam_fwd: [f64; 3],
    cam_right: [f64; 3],
    cam_up: [f64; 3],
    rarity: InspectRarityTier,
) -> InspectStudioLightingPreset {
    let fwd = sanitize_basis_vec(cam_fwd, [1.0, 0.0, 0.0]);
    let right = sanitize_basis_vec(cam_right, [0.0, 1.0, 0.0]);
    let up = sanitize_basis_vec(cam_up, [0.0, 0.0, 1.0]);
    let eye_dir = [-fwd[0], -fwd[1], -fwd[2]];

    let combine = |w_r: f64, w_u: f64, w_e: f64| -> [f32; 3] {
        normalize3_f32([
            (w_r * right[0] + w_u * up[0] + w_e * eye_dir[0]) as f32,
            (w_r * right[1] + w_u * up[1] + w_e * eye_dir[1]) as f32,
            (w_r * right[2] + w_u * up[2] + w_e * eye_dir[2]) as f32,
        ])
    };

    // 3-point studio directions relative to the inspecting camera:
    // - Key: warm hero light upper-front-left
    // - Fill: cool softbox lower-front-right
    // - Rim: silhouette edge backlight upper-rear-right
    let key_direction = combine(-0.46, 0.64, 0.62);
    let fill_direction = combine(0.72, 0.24, 0.65);
    let rim_direction = combine(0.55, 0.60, -0.58);

    // Per-rarity rim RGB, rim strength, and subtle studio overhead fill tint weight (UNVERIFIED).
    let (rim_color, rim_strength, fill_tint_weight) = match rarity {
        InspectRarityTier::Common => ([0.76, 0.80, 0.86], 0.32, 0.08f32),
        InspectRarityTier::Uncommon => ([0.34, 0.84, 0.42], 0.38, 0.14),
        InspectRarityTier::Rare => ([0.26, 0.58, 0.96], 0.44, 0.18),
        InspectRarityTier::Epic => ([0.68, 0.34, 0.96], 0.50, 0.22),
        InspectRarityTier::ETech => ([0.96, 0.26, 0.74], 0.62, 0.28),
        InspectRarityTier::Legendary => ([1.00, 0.56, 0.14], 0.66, 0.30),
        InspectRarityTier::Pearlescent => ([0.22, 0.92, 0.98], 0.68, 0.32),
    };

    let base_fill = [0.38f32, 0.48, 0.62];
    let inv_w = 1.0 - fill_tint_weight;
    let fill_color = [
        base_fill[0] * inv_w + rim_color[0] * fill_tint_weight,
        base_fill[1] * inv_w + rim_color[1] * fill_tint_weight,
        base_fill[2] * inv_w + rim_color[2] * fill_tint_weight,
    ];

    InspectStudioLightingPreset {
        rarity,
        key_direction,
        key_color: [1.08, 1.03, 0.96],
        fill_direction,
        fill_color,
        bounce_color: [0.16, 0.19, 0.24],
        rim_direction,
        rim_color,
        rim_strength,
        exposure: 1.0,
    }
}

/// Builds a 3-point studio rim-lighting preset for `rarity` using the canonical stage camera basis
/// (`+X` forward, `+Y` right, `+Z` up; **UNVERIFIED**).
pub fn inspect_studio_lighting_preset(rarity: InspectRarityTier) -> InspectStudioLightingPreset {
    inspect_studio_lighting_preset_for_basis(
        [1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        [0.0, 0.0, 1.0],
        rarity,
    )
}

/// Convenience helper returning a ready-to-bind [`Lighting`] tuned for `rarity_name` on the canonical
/// 3D Inspect stage camera basis (**UNVERIFIED**).
pub fn inspect_studio_lighting_for_rarity(rarity_name: &str) -> Lighting {
    inspect_studio_lighting_preset(InspectRarityTier::from_rarity_name(rarity_name)).to_lighting()
}

/// Convenience helper returning a camera-basis-aligned [`Lighting`] tuned for `rarity_name` for
/// direct use in `InspectWeaponPass` / `play/drawer.rs` (**UNVERIFIED**).
pub fn inspect_studio_lighting_for_basis_and_rarity(
    cam_fwd: [f64; 3],
    cam_right: [f64; 3],
    cam_up: [f64; 3],
    rarity_name: &str,
) -> Lighting {
    inspect_studio_lighting_preset_for_basis(
        cam_fwd,
        cam_right,
        cam_up,
        InspectRarityTier::from_rarity_name(rarity_name),
    )
    .to_lighting()
}

// ---------------------------------------------------------------------------------------------------------------
// Wave 19B: 3D Weapon Inspect Focus Presets & 8-Tier Rarity Rim-Light Studio Backdrop (UNVERIFIED)
// ---------------------------------------------------------------------------------------------------------------

/// Default exponential lerp rate (`1/s`) for [`InspectPresetRig`] smooth camera transitions (`UNVERIFIED`).
pub const INSPECT_PRESET_DEFAULT_LERP_RATE: f32 = 10.0;
/// Maximum elapsed window (seconds) between two clicks to trigger a double-click reset (`UNVERIFIED`).
pub const INSPECT_DOUBLE_CLICK_RESET_WINDOW_SEC: f32 = 0.35;
/// Convergence threshold (degrees / zoom / NDC units) below which [`InspectPresetRig`] snaps to target (`UNVERIFIED`).
pub const INSPECT_PRESET_SETTLE_EPS: f32 = 0.01;

/// Camera framing pose targeted by an [`InspectFocusPreset`] (**UNVERIFIED** clean-room host tuning).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct InspectPresetPose {
    /// Target yaw offset in degrees, wrapped into `[0.0, 360.0)`.
    pub yaw_deg: f32,
    /// Target pitch offset in degrees, clamped into `[-70.0, 70.0]`.
    pub pitch_deg: f32,
    /// Target zoom multiplier, clamped into `[0.55, 2.2]`.
    pub zoom: f32,
    /// Target screen-space NDC center offset, clamped into `[-0.9, 0.9]`.
    pub center_offset_ndc: [f32; 2],
}

impl InspectPresetPose {
    /// True when every component is finite and within valid inspect turntable bounds.
    pub fn is_finite(&self) -> bool {
        self.yaw_deg.is_finite()
            && (0.0..360.0).contains(&self.yaw_deg)
            && self.pitch_deg.is_finite()
            && (INSPECT_ORBIT_PITCH_MIN_DEG..=INSPECT_ORBIT_PITCH_MAX_DEG).contains(&self.pitch_deg)
            && self.zoom.is_finite()
            && (INSPECT_ORBIT_ZOOM_MIN..=INSPECT_ORBIT_ZOOM_MAX).contains(&self.zoom)
            && self.center_offset_ndc[0].is_finite()
            && (-0.9..=0.9).contains(&self.center_offset_ndc[0])
            && self.center_offset_ndc[1].is_finite()
            && (-0.9..=0.9).contains(&self.center_offset_ndc[1])
    }

    /// Converts this pose directly into [`InspectViewParams`].
    pub fn to_view_params(&self) -> InspectViewParams {
        InspectViewParams::new(self.yaw_deg, self.pitch_deg, self.zoom)
            .with_center_offset_ndc(self.center_offset_ndc)
    }
}

/// Focus camera presets for the 3D `[F]` Weapon Inspect turntable (**UNVERIFIED** host UX tuning).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum InspectFocusPreset {
    #[default]
    FullWeapon,
    BarrelAndMuzzle,
    ScopeAndReceiver,
    GripAndStock,
}

impl InspectFocusPreset {
    /// All four inspect focus presets in hotkey cycle order.
    pub const ALL: [Self; 4] = [
        Self::FullWeapon,
        Self::BarrelAndMuzzle,
        Self::ScopeAndReceiver,
        Self::GripAndStock,
    ];

    /// Short human-readable label for overlay hints (`UNVERIFIED`).
    pub const fn label(self) -> &'static str {
        match self {
            Self::FullWeapon => "Full Weapon",
            Self::BarrelAndMuzzle => "Barrel & Muzzle",
            Self::ScopeAndReceiver => "Scope & Receiver",
            Self::GripAndStock => "Grip & Stock",
        }
    }

    /// Target turntable framing pose for this preset (`UNVERIFIED` clean-room host tuning).
    pub const fn target_pose(self) -> InspectPresetPose {
        match self {
            Self::FullWeapon => InspectPresetPose {
                yaw_deg: 0.0,
                pitch_deg: 0.0,
                zoom: INSPECT_ORBIT_ZOOM_DEFAULT,
                center_offset_ndc: [0.0, 0.0],
            },
            Self::BarrelAndMuzzle => InspectPresetPose {
                yaw_deg: 28.0,
                pitch_deg: -4.0,
                zoom: 1.75,
                center_offset_ndc: [-0.22, 0.02],
            },
            Self::ScopeAndReceiver => InspectPresetPose {
                yaw_deg: 348.0,
                pitch_deg: -16.0,
                zoom: 1.85,
                center_offset_ndc: [0.0, -0.06],
            },
            Self::GripAndStock => InspectPresetPose {
                yaw_deg: 156.0,
                pitch_deg: 6.0,
                zoom: 1.65,
                center_offset_ndc: [0.22, 0.05],
            },
        }
    }

    /// Advances to the next focus preset in cycle order.
    pub const fn next(self) -> Self {
        match self {
            Self::FullWeapon => Self::BarrelAndMuzzle,
            Self::BarrelAndMuzzle => Self::ScopeAndReceiver,
            Self::ScopeAndReceiver => Self::GripAndStock,
            Self::GripAndStock => Self::FullWeapon,
        }
    }

    /// Steps backward to the previous focus preset in cycle order.
    pub const fn prev(self) -> Self {
        match self {
            Self::FullWeapon => Self::GripAndStock,
            Self::BarrelAndMuzzle => Self::FullWeapon,
            Self::ScopeAndReceiver => Self::BarrelAndMuzzle,
            Self::GripAndStock => Self::ScopeAndReceiver,
        }
    }
}

fn shortest_yaw_delta_deg(from_deg: f32, to_deg: f32) -> f32 {
    if !from_deg.is_finite() || !to_deg.is_finite() {
        return 0.0;
    }
    let diff = (to_deg - from_deg).rem_euclid(360.0);
    if diff > 180.0 {
        diff - 360.0
    } else {
        diff
    }
}

/// Smooth frame-rate-independent focus-preset interpolator with double-click and key reset support
/// for the 3D `[F]` Weapon Inspect turntable (**UNVERIFIED** host UX tuning).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct InspectPresetRig {
    active_preset: InspectFocusPreset,
    current_pose: InspectPresetPose,
    lerp_rate: f32,
    transitioning: bool,
    last_click_time_sec: Option<f64>,
}

impl Default for InspectPresetRig {
    fn default() -> Self {
        Self::new()
    }
}

impl InspectPresetRig {
    /// Creates a resting rig settled at [`InspectFocusPreset::FullWeapon`].
    pub fn new() -> Self {
        let preset = InspectFocusPreset::FullWeapon;
        Self {
            active_preset: preset,
            current_pose: preset.target_pose(),
            lerp_rate: INSPECT_PRESET_DEFAULT_LERP_RATE,
            transitioning: false,
            last_click_time_sec: None,
        }
    }

    /// Overrides the exponential lerp rate (`1/s`, clamped to `[0.5, 60.0]`; non-finite ignored).
    pub fn with_lerp_rate(mut self, rate: f32) -> Self {
        if rate.is_finite() {
            self.lerp_rate = rate.clamp(0.5, 60.0);
        }
        self
    }

    /// Smoothly transitions toward `preset`.
    pub fn select_preset(&mut self, preset: InspectFocusPreset) {
        self.active_preset = preset;
        self.transitioning = true;
    }

    /// Immediately snaps to `preset` with no interpolation delay.
    pub fn select_preset_immediate(&mut self, preset: InspectFocusPreset) {
        self.active_preset = preset;
        self.current_pose = preset.target_pose();
        self.transitioning = false;
    }

    /// Smoothly resets back to [`InspectFocusPreset::FullWeapon`].
    pub fn reset(&mut self) {
        self.select_preset(InspectFocusPreset::FullWeapon);
    }

    /// Immediately snaps back to [`InspectFocusPreset::FullWeapon`].
    pub fn reset_immediate(&mut self) {
        self.select_preset_immediate(InspectFocusPreset::FullWeapon);
    }

    /// Key-triggered reset handler (`R` / `Home` / `Backspace`): smoothly returns to `FullWeapon`.
    pub fn on_reset_key(&mut self) -> bool {
        self.reset();
        true
    }

    /// Records a pointer click timestamp (seconds). Returns `true` and triggers smooth reset to
    /// [`InspectFocusPreset::FullWeapon`] when two valid clicks arrive within
    /// [`INSPECT_DOUBLE_CLICK_RESET_WINDOW_SEC`]. Rejects non-finite or negative timestamps.
    pub fn register_click(&mut self, now_sec: f64) -> bool {
        if !now_sec.is_finite() || now_sec < 0.0 {
            return false;
        }
        if let Some(prev) = self.last_click_time_sec {
            let dt = now_sec - prev;
            if dt >= 0.0 && dt <= f64::from(INSPECT_DOUBLE_CLICK_RESET_WINDOW_SEC) {
                self.last_click_time_sec = None;
                self.reset();
                return true;
            }
        }
        self.last_click_time_sec = Some(now_sec);
        false
    }

    /// Advances smooth frame-rate-independent exponential interpolation over `dt_sec`.
    /// Returns `false` without mutating state when `dt_sec` is non-finite or `<= 0.0`.
    pub fn step(&mut self, dt_sec: f32) -> bool {
        if !dt_sec.is_finite() || dt_sec <= 0.0 {
            return false;
        }
        if !self.transitioning {
            return true;
        }
        let dt = f64::from(dt_sec.min(INSPECT_ORBIT_MAX_DT_SEC));
        let alpha = (1.0 - exp_f64(-f64::from(self.lerp_rate).max(0.5) * dt)) as f32;
        let target = self.active_preset.target_pose();

        let dyaw = shortest_yaw_delta_deg(self.current_pose.yaw_deg, target.yaw_deg);
        let dpitch = target.pitch_deg - self.current_pose.pitch_deg;
        let dzoom = target.zoom - self.current_pose.zoom;
        let dcx = target.center_offset_ndc[0] - self.current_pose.center_offset_ndc[0];
        let dcy = target.center_offset_ndc[1] - self.current_pose.center_offset_ndc[1];

        let max_err = dyaw
            .abs()
            .max(dpitch.abs())
            .max(dzoom.abs() * 10.0)
            .max(dcx.abs() * 10.0)
            .max(dcy.abs() * 10.0);

        if max_err <= INSPECT_PRESET_SETTLE_EPS {
            self.current_pose = target;
            self.transitioning = false;
            return true;
        }

        let next_yaw = wrap_orbit_yaw_deg(self.current_pose.yaw_deg + dyaw * alpha);
        let next_pitch = clamp_orbit_pitch_deg(self.current_pose.pitch_deg + dpitch * alpha);
        let next_zoom = clamp_orbit_zoom(self.current_pose.zoom + dzoom * alpha);
        let next_cx = (self.current_pose.center_offset_ndc[0] + dcx * alpha).clamp(-0.9, 0.9);
        let next_cy = (self.current_pose.center_offset_ndc[1] + dcy * alpha).clamp(-0.9, 0.9);

        self.current_pose = InspectPresetPose {
            yaw_deg: next_yaw,
            pitch_deg: next_pitch,
            zoom: next_zoom,
            center_offset_ndc: [next_cx, next_cy],
        };
        true
    }

    /// Applies the current interpolated preset pose directly to an [`InspectOrbitController`].
    pub fn apply_to_orbit(&self, orbit: &mut InspectOrbitController) {
        orbit.set_angles_immediate(self.current_pose.yaw_deg, self.current_pose.pitch_deg);
        orbit.set_zoom_immediate(self.current_pose.zoom);
    }

    pub fn active_preset(&self) -> InspectFocusPreset {
        self.active_preset
    }

    pub fn current_pose(&self) -> InspectPresetPose {
        self.current_pose
    }

    pub fn is_transitioning(&self) -> bool {
        self.transitioning
    }

    pub fn is_finite(&self) -> bool {
        self.current_pose.is_finite() && self.lerp_rate.is_finite() && self.lerp_rate > 0.0
    }

    pub fn view_params(&self) -> InspectViewParams {
        self.current_pose.to_view_params()
    }
}

/// Rarity-tinted studio rim light colour, intensity, and subtle backdrop vignette tint for the
/// 3D `[F]` Weapon Inspect screen across all 8 Borderlands 2 rarity tiers (**UNVERIFIED** host palette).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct InspectRimLight {
    pub rarity_label: &'static str,
    /// Linear RGB rim colour in `0.0..=1.0`.
    pub color: [f32; 3],
    /// Rim highlight intensity in `0.0..=1.0`.
    pub intensity: f32,
    /// Subtle dark studio backdrop tint matching the rarity rim in `0.0..=1.0`.
    pub backdrop_tint: [f32; 3],
}

impl InspectRimLight {
    /// Packed `[r, g, b, intensity]` ready for shader uniform upload.
    pub const fn rim_rgba(&self) -> [f32; 4] {
        [self.color[0], self.color[1], self.color[2], self.intensity]
    }

    /// True when every channel and scalar is finite and within valid studio bounds.
    pub fn is_finite(&self) -> bool {
        let valid_rgb = |c: [f32; 3]| c.iter().all(|v| v.is_finite() && (0.0..=1.0).contains(v));
        valid_rgb(self.color)
            && valid_rgb(self.backdrop_tint)
            && self.intensity.is_finite()
            && (0.0..=1.0).contains(&self.intensity)
    }
}

/// Looks up a dramatic rarity-tinted studio rim light and backdrop tint for all 8 Borderlands 2
/// loot rarities (White Common, Green Uncommon, Blue Rare, Purple Epic, Magenta E-Tech, Pink Seraph,
/// Orange Legendary, Cyan Pearlescent; **UNVERIFIED** clean-room host visual palette).
///
/// Accepts case-insensitive labels, colour aliases, and optional `"RARITY_"` prefixes; unknown
/// strings fall back cleanly to `"Common"`.
pub fn inspect_rarity_rim_light(rarity_name: &str) -> InspectRimLight {
    let trimmed = rarity_name.trim();
    let stripped = trimmed.strip_prefix("RARITY_").unwrap_or(trimmed);
    match stripped.to_ascii_lowercase().as_str() {
        "uncommon" | "green" => InspectRimLight {
            rarity_label: "Uncommon",
            color: [0.22, 0.88, 0.36],
            intensity: 0.40,
            backdrop_tint: [0.06, 0.13, 0.08],
        },
        "rare" | "blue" => InspectRimLight {
            rarity_label: "Rare",
            color: [0.20, 0.56, 0.98],
            intensity: 0.48,
            backdrop_tint: [0.06, 0.10, 0.18],
        },
        "epic" | "veryrare" | "very_rare" | "purple" => InspectRimLight {
            rarity_label: "Epic",
            color: [0.66, 0.28, 0.96],
            intensity: 0.56,
            backdrop_tint: [0.12, 0.06, 0.18],
        },
        "e-tech" | "etech" | "e_tech" | "magenta" => InspectRimLight {
            rarity_label: "E-Tech",
            color: [0.96, 0.18, 0.78],
            intensity: 0.66,
            backdrop_tint: [0.17, 0.05, 0.14],
        },
        "seraph" | "pink" => InspectRimLight {
            rarity_label: "Seraph",
            color: [1.00, 0.48, 0.72],
            intensity: 0.70,
            backdrop_tint: [0.18, 0.08, 0.13],
        },
        "legendary" | "orange" | "legendaryplus" => InspectRimLight {
            rarity_label: "Legendary",
            color: [1.00, 0.52, 0.08],
            intensity: 0.76,
            backdrop_tint: [0.19, 0.10, 0.04],
        },
        "pearlescent" | "pearl" | "cyan" | "rainbow" | "effervescent" => InspectRimLight {
            rarity_label: "Pearlescent",
            color: [0.14, 0.94, 0.98],
            intensity: 0.78,
            backdrop_tint: [0.04, 0.15, 0.18],
        },
        _ => InspectRimLight {
            rarity_label: "Common",
            color: [0.86, 0.88, 0.92],
            intensity: 0.30,
            backdrop_tint: [0.09, 0.10, 0.12],
        },
    }
}

/// Returns all 8 distinct rarity-tinted studio rim lights in ascending tier order (`UNVERIFIED`).
pub fn inspect_rarity_rim_lights_all() -> [InspectRimLight; 8] {
    [
        inspect_rarity_rim_light("Common"),
        inspect_rarity_rim_light("Uncommon"),
        inspect_rarity_rim_light("Rare"),
        inspect_rarity_rim_light("Epic"),
        inspect_rarity_rim_light("E-Tech"),
        inspect_rarity_rim_light("Seraph"),
        inspect_rarity_rim_light("Legendary"),
        inspect_rarity_rim_light("Pearlescent"),
    ]
}

// ---------------------------------------------------------------------------------------------------------------
// Wave 25 #3: 3D Inventory Backdrop Slot-Focus Presets, Rarity Fill Interpolation & Orbit/Zoom Rig (UNVERIFIED)
// ---------------------------------------------------------------------------------------------------------------

/// Default exponential lerp rate (`1/s`) for rarity-tinted studio fill light interpolation (`UNVERIFIED`).
pub const INVENTORY_BACKDROP_LIGHT_LERP_RATE: f32 = 8.0;
/// Default exponential lerp rate (`1/s`) for [`InventoryBackdropRig`] slot-focus camera framing (`UNVERIFIED`).
pub const INVENTORY_BACKDROP_FOCUS_LERP_RATE: f32 = 9.5;
/// Convergence threshold for [`InventoryBackdropLightRig`] channel deltas (`UNVERIFIED`).
pub const INVENTORY_BACKDROP_LIGHT_SETTLE_EPS: f32 = 0.001;

/// Camera-framing presets for Borderlands 2's 3D Inventory backdrop by equipment slot
/// (**UNVERIFIED** clean-room host UX tuning).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum EquipSlotFocus {
    Weapon,
    Shield,
    ClassMod,
    Grenade,
    Relic,
    #[default]
    BackpackOverview,
}

impl EquipSlotFocus {
    /// All six 3D Inventory backdrop camera-framing presets in UI cycle order.
    pub const ALL: [Self; 6] = [
        Self::Weapon,
        Self::Shield,
        Self::ClassMod,
        Self::Grenade,
        Self::Relic,
        Self::BackpackOverview,
    ];

    /// Short human-readable label for UI hints (`UNVERIFIED`).
    pub const fn label(self) -> &'static str {
        match self {
            Self::Weapon => "Weapon",
            Self::Shield => "Shield",
            Self::ClassMod => "Class Mod",
            Self::Grenade => "Grenade",
            Self::Relic => "Relic",
            Self::BackpackOverview => "Backpack Overview",
        }
    }

    /// Parses a slot identifier case-insensitively, defaulting to [`Self::BackpackOverview`].
    pub fn from_slot_name(name: &str) -> Self {
        match name.trim().to_ascii_lowercase().replace([' ', '-', '_'], "").as_str() {
            "weapon" | "weapons" | "gun" | "guns" | "equippedweapon" => Self::Weapon,
            "shield" | "shields" => Self::Shield,
            "classmod" | "com" | "class" => Self::ClassMod,
            "grenade" | "grenades" | "grenademod" => Self::Grenade,
            "relic" | "relics" | "artifact" => Self::Relic,
            _ => Self::BackpackOverview,
        }
    }

    /// Smooth target framing pose for this equipment slot (`UNVERIFIED` clean-room host tuning).
    /// Every angle, zoom, and NDC center offset lies strictly inside [`InspectOrbitController`]
    /// bounds (`yaw` in `[0, 360)`, `pitch` in `[-70, 70]`, `zoom` in `[0.55, 2.2]`, `ndc` in `[-0.9, 0.9]`).
    pub const fn target_pose(self) -> InspectPresetPose {
        match self {
            Self::Weapon => InspectPresetPose {
                yaw_deg: 24.0,
                pitch_deg: -6.0,
                zoom: 1.38,
                center_offset_ndc: [0.18, -0.02],
            },
            Self::Shield => InspectPresetPose {
                yaw_deg: 342.0,
                pitch_deg: 4.0,
                zoom: 1.32,
                center_offset_ndc: [0.24, 0.08],
            },
            Self::ClassMod => InspectPresetPose {
                yaw_deg: 12.0,
                pitch_deg: -2.0,
                zoom: 1.46,
                center_offset_ndc: [0.20, 0.06],
            },
            Self::Grenade => InspectPresetPose {
                yaw_deg: 326.0,
                pitch_deg: 10.0,
                zoom: 1.54,
                center_offset_ndc: [0.22, -0.06],
            },
            Self::Relic => InspectPresetPose {
                yaw_deg: 38.0,
                pitch_deg: -10.0,
                zoom: 1.62,
                center_offset_ndc: [0.16, 0.10],
            },
            Self::BackpackOverview => InspectPresetPose {
                yaw_deg: 0.0,
                pitch_deg: 0.0,
                zoom: INSPECT_ORBIT_ZOOM_DEFAULT,
                center_offset_ndc: [0.0, 0.0],
            },
        }
    }

    /// Advances to the next equipment-slot framing preset in cycle order.
    pub const fn next(self) -> Self {
        match self {
            Self::Weapon => Self::Shield,
            Self::Shield => Self::ClassMod,
            Self::ClassMod => Self::Grenade,
            Self::Grenade => Self::Relic,
            Self::Relic => Self::BackpackOverview,
            Self::BackpackOverview => Self::Weapon,
        }
    }

    /// Steps backward to the previous equipment-slot framing preset in cycle order.
    pub const fn prev(self) -> Self {
        match self {
            Self::Weapon => Self::BackpackOverview,
            Self::Shield => Self::Weapon,
            Self::ClassMod => Self::Shield,
            Self::Grenade => Self::ClassMod,
            Self::Relic => Self::Grenade,
            Self::BackpackOverview => Self::Relic,
        }
    }
}

fn lerp_f32_finite(a: f32, b: f32, t: f32, fallback: f32) -> f32 {
    if !t.is_finite() {
        return if a.is_finite() { a } else { fallback };
    }
    let tc = t.clamp(0.0, 1.0);
    let safe_a = if a.is_finite() { a } else { fallback };
    let safe_b = if b.is_finite() { b } else { fallback };
    let out = safe_a + (safe_b - safe_a) * tc;
    if out.is_finite() { out } else { fallback }
}

fn lerp_rgb_finite(a: [f32; 3], b: [f32; 3], t: f32, fallback: [f32; 3]) -> [f32; 3] {
    [
        lerp_f32_finite(a[0], b[0], t, fallback[0]).max(0.0),
        lerp_f32_finite(a[1], b[1], t, fallback[1]).max(0.0),
        lerp_f32_finite(a[2], b[2], t, fallback[2]).max(0.0),
    ]
}

/// Interpolable rarity-tinted studio fill, bounce, rim, and backdrop light snapshot for the 3D
/// Inventory backdrop (**UNVERIFIED** clean-room host palette).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct InventoryBackdropLightState {
    /// Linear RGB * brightness for upper/softbox studio fill light (rarity-tinted).
    pub fill_color: [f32; 3],
    /// Linear RGB * brightness for lower studio bounce light.
    pub bounce_color: [f32; 3],
    /// Linear RGB rarity silhouette rim highlight colour.
    pub rim_color: [f32; 3],
    /// Rim highlight blend strength in `0.0..=1.0`.
    pub rim_strength: f32,
    /// Subtle dark studio backdrop vignette tint in `0.0..=1.0`.
    pub backdrop_tint: [f32; 3],
    /// Studio exposure multiplier (`> 0.0`).
    pub exposure: f32,
}

impl Default for InventoryBackdropLightState {
    fn default() -> Self {
        Self::from_rarity_tier(InspectRarityTier::Common)
    }
}

impl InventoryBackdropLightState {
    /// Builds a studio backdrop lighting snapshot for one of the 7 canonical [`InspectRarityTier`]s.
    pub fn from_rarity_tier(tier: InspectRarityTier) -> Self {
        let preset = inspect_studio_lighting_preset(tier);
        let rim = inspect_rarity_rim_light(tier.label());
        Self {
            fill_color: preset.fill_color,
            bounce_color: preset.bounce_color,
            rim_color: rim.color,
            rim_strength: rim.intensity,
            backdrop_tint: rim.backdrop_tint,
            exposure: preset.exposure,
        }
    }

    /// Builds a studio backdrop lighting snapshot for any of the 8 BL2 rarity names (including
    /// `"Seraph"` / `"Pink"`), falling back cleanly to `"Common"` (`UNVERIFIED`).
    pub fn from_rarity_name(rarity_name: &str) -> Self {
        let tier = InspectRarityTier::from_rarity_name(rarity_name);
        let rim = inspect_rarity_rim_light(rarity_name);
        let preset = inspect_studio_lighting_preset(tier);
        // Subtle rarity-tinted studio fill blending the base cool softbox toward the exact 8-tier rim
        // colour so Seraph / Pink distinguishes smoothly from E-Tech / Magenta as well.
        let base_fill = [0.38_f32, 0.48, 0.62];
        let tint_weight = if rim.rarity_label == "Seraph" {
            0.29_f32
        } else {
            // Recompute canonical fill_color weight from preset directly to stay exact for the 7 tiers.
            return Self {
                fill_color: preset.fill_color,
                bounce_color: preset.bounce_color,
                rim_color: rim.color,
                rim_strength: rim.intensity,
                backdrop_tint: rim.backdrop_tint,
                exposure: preset.exposure,
            };
        };
        let inv = 1.0 - tint_weight;
        Self {
            fill_color: [
                base_fill[0] * inv + rim.color[0] * tint_weight,
                base_fill[1] * inv + rim.color[1] * tint_weight,
                base_fill[2] * inv + rim.color[2] * tint_weight,
            ],
            bounce_color: preset.bounce_color,
            rim_color: rim.color,
            rim_strength: rim.intensity,
            backdrop_tint: rim.backdrop_tint,
            exposure: preset.exposure,
        }
    }

    /// Finite-guarded linear interpolation from `self` toward `target` by `t` (clamped to `[0.0, 1.0]`).
    pub fn lerp(&self, target: &Self, t: f32) -> Self {
        let def = Self::default();
        Self {
            fill_color: lerp_rgb_finite(self.fill_color, target.fill_color, t, def.fill_color),
            bounce_color: lerp_rgb_finite(
                self.bounce_color,
                target.bounce_color,
                t,
                def.bounce_color,
            ),
            rim_color: lerp_rgb_finite(self.rim_color, target.rim_color, t, def.rim_color),
            rim_strength: lerp_f32_finite(
                self.rim_strength,
                target.rim_strength,
                t,
                def.rim_strength,
            )
            .clamp(0.0, 1.0),
            backdrop_tint: lerp_rgb_finite(
                self.backdrop_tint,
                target.backdrop_tint,
                t,
                def.backdrop_tint,
            ),
            exposure: lerp_f32_finite(self.exposure, target.exposure, t, def.exposure).max(0.01),
        }
    }

    /// Maximum per-channel absolute difference against `other`, or `f32::INFINITY` if non-finite.
    pub fn max_delta(&self, other: &Self) -> f32 {
        if !self.is_finite() || !other.is_finite() {
            return f32::INFINITY;
        }
        let mut m = (self.rim_strength - other.rim_strength)
            .abs()
            .max((self.exposure - other.exposure).abs());
        for k in 0..3 {
            m = m
                .max((self.fill_color[k] - other.fill_color[k]).abs())
                .max((self.bounce_color[k] - other.bounce_color[k]).abs())
                .max((self.rim_color[k] - other.rim_color[k]).abs())
                .max((self.backdrop_tint[k] - other.backdrop_tint[k]).abs());
        }
        m
    }

    /// True when every channel is finite and within valid studio lighting bounds.
    pub fn is_finite(&self) -> bool {
        let valid_rgb = |c: [f32; 3]| c.iter().all(|v| v.is_finite() && *v >= 0.0);
        let valid_tint = |c: [f32; 3]| c.iter().all(|v| v.is_finite() && (0.0..=1.0).contains(v));
        valid_rgb(self.fill_color)
            && valid_rgb(self.bounce_color)
            && valid_tint(self.rim_color)
            && valid_tint(self.backdrop_tint)
            && self.rim_strength.is_finite()
            && (0.0..=1.0).contains(&self.rim_strength)
            && self.exposure.is_finite()
            && self.exposure > 0.0
    }

    /// Converts this interpolated studio state into a host [`Lighting`] aligned to the camera basis
    /// `(cam_fwd, cam_right, cam_up)`, falling back cleanly on degenerate/non-finite basis vectors.
    pub fn to_lighting(&self, cam_fwd: [f64; 3], cam_right: [f64; 3], cam_up: [f64; 3]) -> Lighting {
        let preset = inspect_studio_lighting_preset_for_basis(
            cam_fwd,
            cam_right,
            cam_up,
            InspectRarityTier::Common,
        );
        let safe = if self.is_finite() { *self } else { Self::default() };
        Lighting {
            sun_direction: preset.key_direction,
            sun: preset.key_color,
            sky_upper: safe.fill_color,
            sky_lower: safe.bounce_color,
            exposure: safe.exposure,
            fog: FogParams::disabled(),
        }
        .with_rim_color(Some(safe.rim_color))
    }
}

/// Smooth frame-rate-independent rarity-tinted studio fill/rim/backdrop light interpolator for the
/// 3D Inventory backdrop (**UNVERIFIED** clean-room host UX tuning).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct InventoryBackdropLightRig {
    current: InventoryBackdropLightState,
    target: InventoryBackdropLightState,
    lerp_rate: f32,
    transitioning: bool,
}

impl Default for InventoryBackdropLightRig {
    fn default() -> Self {
        Self::new()
    }
}

impl InventoryBackdropLightRig {
    /// Creates a resting studio light rig initialized to `"Common"`.
    pub fn new() -> Self {
        let state = InventoryBackdropLightState::default();
        Self {
            current: state,
            target: state,
            lerp_rate: INVENTORY_BACKDROP_LIGHT_LERP_RATE,
            transitioning: false,
        }
    }

    /// Overrides the exponential lerp rate (`1/s`, clamped to `[0.5, 60.0]`; non-finite ignored).
    pub fn with_lerp_rate(mut self, rate: f32) -> Self {
        if rate.is_finite() {
            self.lerp_rate = rate.clamp(0.5, 60.0);
        }
        self
    }

    /// Smoothly transitions studio fill/rim/backdrop tint toward `rarity_name`.
    pub fn set_target_rarity(&mut self, rarity_name: &str) {
        self.target = InventoryBackdropLightState::from_rarity_name(rarity_name);
        self.transitioning = self.current.max_delta(&self.target) > INVENTORY_BACKDROP_LIGHT_SETTLE_EPS;
    }

    /// Smoothly transitions studio fill/rim/backdrop tint toward `tier`.
    pub fn set_target_tier(&mut self, tier: InspectRarityTier) {
        self.target = InventoryBackdropLightState::from_rarity_tier(tier);
        self.transitioning = self.current.max_delta(&self.target) > INVENTORY_BACKDROP_LIGHT_SETTLE_EPS;
    }

    /// Immediately snaps studio fill/rim/backdrop tint to `rarity_name` with no delay.
    pub fn set_target_immediate(&mut self, rarity_name: &str) {
        let state = InventoryBackdropLightState::from_rarity_name(rarity_name);
        self.current = state;
        self.target = state;
        self.transitioning = false;
    }

    /// Advances smooth exponential interpolation by `dt_sec` seconds. Returns `false` without
    /// mutating state if `dt_sec` is non-finite or `<= 0.0`.
    pub fn step(&mut self, dt_sec: f32) -> bool {
        if !dt_sec.is_finite() || dt_sec <= 0.0 {
            return false;
        }
        if !self.transitioning {
            return true;
        }
        let dt = f64::from(dt_sec.min(INSPECT_ORBIT_MAX_DT_SEC));
        let alpha = (1.0 - exp_f64(-f64::from(self.lerp_rate).max(0.5) * dt)) as f32;
        if self.current.max_delta(&self.target) <= INVENTORY_BACKDROP_LIGHT_SETTLE_EPS {
            self.current = self.target;
            self.transitioning = false;
            return true;
        }
        let next = self.current.lerp(&self.target, alpha);
        if next.max_delta(&self.target) <= INVENTORY_BACKDROP_LIGHT_SETTLE_EPS {
            self.current = self.target;
            self.transitioning = false;
        } else {
            self.current = next;
        }
        true
    }

    pub fn current(&self) -> InventoryBackdropLightState {
        self.current
    }

    pub fn target(&self) -> InventoryBackdropLightState {
        self.target
    }

    pub fn is_transitioning(&self) -> bool {
        self.transitioning
    }

    pub fn is_finite(&self) -> bool {
        self.current.is_finite()
            && self.target.is_finite()
            && self.lerp_rate.is_finite()
            && self.lerp_rate > 0.0
    }
}

/// Unified 3D Inventory backdrop rig combining [`EquipSlotFocus`] camera-framing presets, smooth
/// finite-guarded orbit/zoom inertia ([`InspectOrbitController`]), and rarity-tinted studio fill
/// light interpolation ([`InventoryBackdropLightRig`]; **UNVERIFIED** clean-room host UX tuning).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct InventoryBackdropRig {
    focus: EquipSlotFocus,
    current_pose: InspectPresetPose,
    orbit: InspectOrbitController,
    lights: InventoryBackdropLightRig,
    lerp_rate: f32,
    transitioning: bool,
}

impl Default for InventoryBackdropRig {
    fn default() -> Self {
        Self::new()
    }
}

impl InventoryBackdropRig {
    /// Creates a resting rig settled at [`EquipSlotFocus::BackpackOverview`] with `"Common"` studio light.
    pub fn new() -> Self {
        let focus = EquipSlotFocus::BackpackOverview;
        Self {
            focus,
            current_pose: focus.target_pose(),
            orbit: InspectOrbitController::new().with_auto_turntable(false, 0.0, 4.0),
            lights: InventoryBackdropLightRig::new(),
            lerp_rate: INVENTORY_BACKDROP_FOCUS_LERP_RATE,
            transitioning: false,
        }
    }

    /// Overrides the exponential camera-focus transition rate (`1/s`, clamped to `[0.5, 60.0]`).
    pub fn with_focus_lerp_rate(mut self, rate: f32) -> Self {
        if rate.is_finite() {
            self.lerp_rate = rate.clamp(0.5, 60.0);
        }
        self
    }

    /// Overrides the studio fill-light interpolation rate (`1/s`, clamped to `[0.5, 60.0]`).
    pub fn with_light_lerp_rate(mut self, rate: f32) -> Self {
        self.lights = self.lights.with_lerp_rate(rate);
        self
    }

    /// Smoothly frames `slot` and resets manual orbit offset back toward zero inertia.
    pub fn select_slot(&mut self, slot: EquipSlotFocus) {
        self.focus = slot;
        self.transitioning = true;
        self.orbit.reset();
    }

    /// Immediately snaps framing to `slot` with zero manual orbit offset.
    pub fn select_slot_immediate(&mut self, slot: EquipSlotFocus) {
        self.focus = slot;
        self.current_pose = slot.target_pose();
        self.transitioning = false;
        self.orbit.reset();
    }

    /// Applies finite-guarded interactive orbit drag over `dt_sec`. Rejects non-finite inputs or
    /// negative `dt_sec` without mutating state.
    pub fn apply_orbit_drag(
        &mut self,
        delta_yaw_deg: f32,
        delta_pitch_deg: f32,
        dt_sec: f32,
    ) -> bool {
        self.orbit.apply_drag_delta(delta_yaw_deg, delta_pitch_deg, dt_sec)
    }

    /// Applies a finite-guarded smooth zoom delta clamped strictly into `[0.55, 2.2]`.
    pub fn apply_zoom_delta(&mut self, delta_zoom: f32) -> bool {
        self.orbit.apply_zoom_delta(delta_zoom)
    }

    /// Smoothly interpolates rarity-tinted studio fill/rim/backdrop lighting toward `rarity_name`.
    pub fn set_rarity(&mut self, rarity_name: &str) {
        self.lights.set_target_rarity(rarity_name);
    }

    /// Immediately snaps rarity-tinted studio fill/rim/backdrop lighting to `rarity_name`.
    pub fn set_rarity_immediate(&mut self, rarity_name: &str) {
        self.lights.set_target_immediate(rarity_name);
    }

    /// Advances slot-focus camera framing, damped orbit/zoom smoothing, and rarity fill-light
    /// interpolation by `dt_sec`. Returns `false` without mutating state when `dt_sec` is
    /// non-finite or `<= 0.0`.
    pub fn step(&mut self, dt_sec: f32) -> bool {
        if !dt_sec.is_finite() || dt_sec <= 0.0 {
            return false;
        }
        let dt = f64::from(dt_sec.min(INSPECT_ORBIT_MAX_DT_SEC));
        if self.transitioning {
            let alpha = (1.0 - exp_f64(-f64::from(self.lerp_rate).max(0.5) * dt)) as f32;
            let target = self.focus.target_pose();
            let dyaw = shortest_yaw_delta_deg(self.current_pose.yaw_deg, target.yaw_deg);
            let dpitch = target.pitch_deg - self.current_pose.pitch_deg;
            let dzoom = target.zoom - self.current_pose.zoom;
            let dcx = target.center_offset_ndc[0] - self.current_pose.center_offset_ndc[0];
            let dcy = target.center_offset_ndc[1] - self.current_pose.center_offset_ndc[1];

            let max_err = dyaw
                .abs()
                .max(dpitch.abs())
                .max(dzoom.abs() * 10.0)
                .max(dcx.abs() * 10.0)
                .max(dcy.abs() * 10.0);

            if !max_err.is_finite() || max_err <= INSPECT_PRESET_SETTLE_EPS {
                self.current_pose = target;
                self.transitioning = false;
            } else {
                self.current_pose = InspectPresetPose {
                    yaw_deg: wrap_orbit_yaw_deg(self.current_pose.yaw_deg + dyaw * alpha),
                    pitch_deg: clamp_orbit_pitch_deg(self.current_pose.pitch_deg + dpitch * alpha),
                    zoom: clamp_orbit_zoom(self.current_pose.zoom + dzoom * alpha),
                    center_offset_ndc: [
                        (self.current_pose.center_offset_ndc[0] + dcx * alpha).clamp(-0.9, 0.9),
                        (self.current_pose.center_offset_ndc[1] + dcy * alpha).clamp(-0.9, 0.9),
                    ],
                };
            }
        }
        self.orbit.step(dt_sec);
        self.lights.step(dt_sec);
        true
    }

    /// Returns finite-guarded combined [`InspectViewParams`] merging the active slot-focus framing
    /// pose with smooth manual orbit yaw/pitch and zoom offsets.
    pub fn effective_view_params(&self) -> InspectViewParams {
        let yaw = wrap_orbit_yaw_deg(self.current_pose.yaw_deg + self.orbit.yaw_deg());
        let pitch = clamp_orbit_pitch_deg(self.current_pose.pitch_deg + self.orbit.pitch_deg());
        let zoom = clamp_orbit_zoom(self.current_pose.zoom * self.orbit.zoom());
        let cx = if self.current_pose.center_offset_ndc[0].is_finite() {
            self.current_pose.center_offset_ndc[0].clamp(-0.9, 0.9)
        } else {
            0.0
        };
        let cy = if self.current_pose.center_offset_ndc[1].is_finite() {
            self.current_pose.center_offset_ndc[1].clamp(-0.9, 0.9)
        } else {
            0.0
        };
        InspectViewParams::new(yaw, pitch, zoom).with_center_offset_ndc([cx, cy])
    }

    pub fn active_focus(&self) -> EquipSlotFocus {
        self.focus
    }

    pub fn current_pose(&self) -> InspectPresetPose {
        self.current_pose
    }

    pub fn orbit(&self) -> &InspectOrbitController {
        &self.orbit
    }

    pub fn lights(&self) -> &InventoryBackdropLightRig {
        &self.lights
    }

    pub fn is_transitioning(&self) -> bool {
        self.transitioning || self.lights.is_transitioning()
    }

    pub fn is_finite(&self) -> bool {
        self.current_pose.is_finite()
            && self.orbit.is_finite()
            && self.lights.is_finite()
            && self.lerp_rate.is_finite()
            && self.lerp_rate > 0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ow_assets::skeletal::{Bone, BoneTransform, Influence, SkinSection, SkinVertex};

    fn synthetic_skeleton(names: &[&str]) -> Skeleton {
        let bones: Vec<Bone> = names
            .iter()
            .enumerate()
            .map(|(i, &n)| {
                let parent = if i == 0 { None } else { Some(i - 1) };
                Bone::new(
                    n,
                    parent,
                    BoneTransform::new([0.0, 0.0, 0.0, 1.0], [0.0, 0.0, if i == 0 { 0.0 } else { 20.0 }]),
                )
            })
            .collect();
        let verts = vec![
            SkinVertex::new([0.0, 0.0, 0.0], [0.0, 0.0], 0, vec![Influence::new(0, 1.0)]),
            SkinVertex::new([1.0, 0.0, 0.0], [1.0, 0.0], 1, vec![Influence::new(0, 1.0)]),
            SkinVertex::new([0.0, 1.0, 0.0], [0.0, 1.0], 2, vec![Influence::new(0, 1.0)]),
        ];
        let mesh = SkeletalMesh::new(
            bones,
            verts,
            vec![0, 1, 2],
            vec![SkinSection::new(0, 0, 1)],
            vec!["Mat".into()],
        );
        Skeleton::new(&mesh).unwrap()
    }

    #[test]
    fn maya_stage_is_strictly_lazy_until_first_visible_draw() {
        let stage = InventoryMayaStage::new(None, wgpu::TextureFormat::Rgba8UnormSrgb);
        assert!(!stage.is_initialized());
        assert!(!stage.is_ready());
        assert!(stage.report().is_none());
        assert!(stage.unavailable_reason().is_none());
        assert!((stage.config().screen_x - DEFAULT_MAYA_SCREEN_X).abs() < 1e-6);
        assert!((stage.config().head_top_screen_y - DEFAULT_MAYA_HEAD_TOP_SCREEN_Y).abs() < 1e-6);
        assert!((stage.config().distance_cm - DEFAULT_MAYA_DISTANCE_CM).abs() < 1e-6);
    }

    #[test]
    fn compute_maya_framing_places_crown_at_verified_screen_coordinates() {
        let cfg = MayaStageConfig::default();
        for (w, h) in [(1280u32, 720u32), (1920, 1080), (2560, 1080), (1024, 768)] {
            let framing = compute_maya_framing(&cfg, w, h, 172.4, [3.0, -4.0]).unwrap();
            assert!(
                (framing.projected_head_top_screen[0] - DEFAULT_MAYA_SCREEN_X).abs() < 1e-4,
                "{w}x{h} screen_x mismatch: {:?}",
                framing.projected_head_top_screen
            );
            assert!(
                (framing.projected_head_top_screen[1] - DEFAULT_MAYA_HEAD_TOP_SCREEN_Y).abs() < 1e-4,
                "{w}x{h} head_top_screen_y mismatch: {:?}",
                framing.projected_head_top_screen
            );
            assert!((framing.world_origin[0] - DEFAULT_MAYA_DISTANCE_CM).abs() < 1e-3);
        }
        assert!(compute_maya_framing(&cfg, 0, 720, 172.4, [0.0, 0.0]).is_err());
        assert!(compute_maya_framing(&cfg, 1280, 0, 172.4, [0.0, 0.0]).is_err());
    }

    #[test]
    fn master_pose_map_transfers_shared_bones_and_preserves_child_only_bones() {
        let body = synthetic_skeleton(&["Root", "Spine", "Neck", "Head"]);
        let head = synthetic_skeleton(&["root", "Neck", "Head", "Hair_Back"]);
        let map = build_master_pose_map(&body, &head);
        assert_eq!(map, vec![Some(0), Some(2), Some(3), None]);

        let mut body_locals = body.bind.clone();
        body_locals[3].translation = [5.0, -3.0, 25.0];
        let body_pose = body.pose_from_locals(body_locals).unwrap();
        let head_pose = evaluate_master_pose(&head, &map, &body_pose);

        assert_eq!(head_pose.model[2].translation, body_pose.model[3].translation);
        // Child-only Hair_Back inherits Head's moved position plus its bind +20 Z offset.
        let expected_hair = [
            body_pose.model[3].translation[0],
            body_pose.model[3].translation[1],
            body_pose.model[3].translation[2] + 20.0,
        ];
        for axis in 0..3 {
            assert!(
                (head_pose.model[3].translation[axis] - expected_hair[axis]).abs() < 1e-6,
                "hair bone axis {axis}"
            );
        }
    }

    #[test]
    fn echo_maya_lighting_has_unit_key_and_cyan_echo_rim() {
        let l = echo_maya_lighting();
        let d = l.sun_direction;
        let len = sqrt_f64(
            f64::from(d[0]) * f64::from(d[0])
                + f64::from(d[1]) * f64::from(d[1])
                + f64::from(d[2]) * f64::from(d[2]),
        );
        assert!((len - 1.0).abs() < 1e-5);
        assert!(l.sun[0] > l.sun[2], "warm key light should have R > B");
        assert!(l.sky_upper[2] > l.sky_upper[0], "cyan ECHO rim should have B > R");
        assert!((l.exposure - 1.10).abs() < 1e-6);
        assert!((WORLD_LIGHT_BLEND - 0.55).abs() < 1e-6);

        // Handheld ECHO communicator screen emits a bright holographic cyan glow (B > G > R).
        assert!(ECHO_DEVICE_EMISSIVE_COLOR.iter().all(|v| v.is_finite() && *v > 0.0));
        assert!(
            ECHO_DEVICE_EMISSIVE_COLOR[2] > ECHO_DEVICE_EMISSIVE_COLOR[1]
                && ECHO_DEVICE_EMISSIVE_COLOR[1] > ECHO_DEVICE_EMISSIVE_COLOR[0],
            "ECHO screen emissive must be bright cyan (B > G > R): {:?}",
            ECHO_DEVICE_EMISSIVE_COLOR
        );
        assert!(
            ECHO_DEVICE_EMISSIVE_COLOR[2] >= 1.2,
            "ECHO screen emissive blue channel should glow visibly in Maya's hand"
        );
        assert!(
            ECHO_DEVICE_UNMASKED_EMISSIVE_COLOR[2] > ECHO_DEVICE_UNMASKED_EMISSIVE_COLOR[0]
                && ECHO_DEVICE_UNMASKED_EMISSIVE_COLOR[2] < ECHO_DEVICE_EMISSIVE_COLOR[2],
            "unmasked fallback emissive must stay subtle cyan relative to masked screen glow"
        );
    }

    #[test]
    fn prepared_maya_assets_is_send() {
        fn assert_send<T: Send>() {}
        assert_send::<PreparedMayaAssets>();
    }

    #[test]
    fn echo_maya_lighting_with_world_blends_world_and_echo_glow() {
        // None returns exact echo_maya_lighting().
        assert_eq!(echo_maya_lighting_with_world(None), echo_maya_lighting());

        // Exposure-normalized Sanctuary-like lighting (sun brightness 7.0, exposure ~0.14).
        let sanctuary = Lighting {
            sun_direction: [-0.30, 0.55, 0.78],
            sun: [7.0, 6.2, 4.9],
            sky_upper: [2.8, 3.6, 4.5],
            sky_lower: [2.2, 1.8, 1.4],
            exposure: 0.14,
            fog: FogParams::linear([0.4, 0.5, 0.6], 1000.0, 5000.0, 0.5),
        };
        let blended = echo_maya_lighting_with_world(Some(&sanctuary));
        let d = blended.sun_direction;
        let d_len = sqrt_f64(
            f64::from(d[0]) * f64::from(d[0])
                + f64::from(d[1]) * f64::from(d[1])
                + f64::from(d[2]) * f64::from(d[2]),
        );
        assert!((d_len - 1.0).abs() < 1e-5, "blended sun_direction must be unit length");
        assert!((blended.exposure - 1.0).abs() < 1e-6);
        assert_eq!(blended.fog.max_opacity, 0.0, "Maya inventory stage must never apply world fog");

        // Effective Sanctuary red sun = 7.0 * 0.14 = 0.98; echo red sun = 1.18 * 1.10 = 1.298.
        let echo = echo_maya_lighting();
        let expected_sun_r =
            (echo.sun[0] * echo.exposure) * (1.0 - WORLD_LIGHT_BLEND) + (7.0 * 0.14) * WORLD_LIGHT_BLEND;
        assert!(
            (blended.sun[0] - expected_sun_r).abs() < 1e-4,
            "sun.r mismatch: got {}, expected {expected_sun_r}",
            blended.sun[0]
        );
        // Cyan ECHO upper hemisphere contribution keeps blue > red even with neutral world sky.
        assert!(blended.sky_upper[2] > blended.sky_upper[0]);

        // Non-finite / zero-direction world lighting degrades cleanly to finite values.
        let bad_world = Lighting {
            sun_direction: [f32::NAN, 0.0, 0.0],
            sun: [f32::INFINITY, -1.0, 0.5],
            sky_upper: [0.0; 3],
            sky_lower: [f32::NAN; 3],
            exposure: -2.0,
            fog: FogParams::disabled(),
        };
        let safe = echo_maya_lighting_with_world(Some(&bad_world));
        assert!(safe.sun_direction.iter().all(|v| v.is_finite()));
        assert!(safe.sun.iter().all(|v| v.is_finite() && *v >= 0.0));
        assert!(safe.sky_upper.iter().all(|v| v.is_finite() && *v >= 0.0));
        assert!(safe.sky_lower.iter().all(|v| v.is_finite() && *v >= 0.0));
    }

    fn build_synthetic_rgba_tex(w: u32, h: u32, rgba: &[u8]) -> TextureAsset {
        use ow_package::testkit::{PackageBuilder, words};
        let mut b = PackageBuilder::new_empty();
        b.names(["None"]);
        let class = b.add_import("Core", "Class", 0, "Texture2D");
        let mut payload = words(&[0]);
        let detail = b.fname("EPixelFormat", 0);
        let value = b.fname("PF_A8R8G8B8", 0);
        payload.extend(b.tag_detail("Format", "ByteProperty", &detail, &value));
        payload.extend(b.none());
        payload.extend(vec![0u8; 16]);
        let byte_len = w * h * 4;
        payload.extend(words(&[1, 0, byte_len, byte_len, 0]));
        for px in rgba.chunks_exact(4) {
            payload.extend_from_slice(&[px[2], px[1], px[0], px[3]]);
        }
        payload.extend(words(&[w, h]));
        b.add_export(class, "SyntheticTex", payload);
        let pkg = Package::from_decoded(Default::default(), "synthetic".into(), b.build()).unwrap();
        read_texture(&pkg, 1, 4, &NoArrayTypes, Path::new(".")).unwrap()
    }

    #[test]
    fn bake_master_player_skin_skips_malformed_mip_buffers_without_panicking() {
        let params = MasterPlayerSkinParams {
            zone_a: MasterPlayerZoneColors {
                midtone: [0.2, 0.5, 0.9],
                hilight: [0.4, 0.7, 1.0],
                shadow: [0.1, 0.2, 0.4],
            },
            zone_b: MasterPlayerZoneColors {
                midtone: [0.8, 0.6, 0.2],
                hilight: [0.9, 0.8, 0.4],
                shadow: [0.4, 0.3, 0.1],
            },
            zone_c: MasterPlayerZoneColors {
                midtone: [0.3, 0.3, 0.3],
                hilight: [0.5, 0.5, 0.5],
                shadow: [0.1, 0.1, 0.1],
            },
            shadows_intensity: 1.0,
            highlights_intensity: 1.0,
        };

        // Case 1: Truncated diffuse mip (claims 4x4 = 64 bytes, only 12 bytes present) + valid mask.
        let mut diffuse = build_synthetic_rgba_tex(4, 4, &vec![200u8; 64]);
        diffuse.mips[0].rgba.truncate(12);
        let valid_masks = build_synthetic_rgba_tex(4, 4, &vec![255u8; 64]);
        bake_master_player_skin(&mut diffuse, &valid_masks, &params);
        assert_eq!(diffuse.mips[0].rgba, vec![200u8; 12]);

        // Case 2: Zero-width diffuse mip.
        let mut zero_diffuse = build_synthetic_rgba_tex(2, 2, &vec![180u8; 16]);
        zero_diffuse.mips[0].width = 0;
        bake_master_player_skin(&mut zero_diffuse, &valid_masks, &params);
        assert_eq!(zero_diffuse.mips[0].rgba, vec![180u8; 16]);

        // Case 3: Valid diffuse mip + truncated mask mip (claims 2x2 = 16 bytes, only 4 present).
        let mut diffuse2 = build_synthetic_rgba_tex(2, 2, &vec![255u8; 16]);
        let mut truncated_masks = build_synthetic_rgba_tex(2, 2, &vec![255u8; 16]);
        truncated_masks.mips[0].rgba.truncate(4);
        bake_master_player_skin(&mut diffuse2, &truncated_masks, &params);
        assert_eq!(diffuse2.mips[0].rgba, vec![255u8; 16]);
    }

    #[test]
    fn static_mesh_lod_to_skeletal_mesh_builds_single_bone_mesh() {
        use ow_assets::mesh::{MeshSection, MeshVertex};

        let make_vert = |pos: [f32; 3], uv: [f32; 2]| {
            let mut v = MeshVertex::default();
            v.position = pos;
            v.normal = [0.0, 0.0, 1.0];
            v.uvs = vec![uv];
            v
        };
        let mut sec = MeshSection::default();
        sec.material = 1;
        sec.material_path = "prop_interactive.Materials.Echo_Communicator".into();
        sec.first_index = 0;
        sec.face_count = 1;
        sec.min_vertex = 0;
        sec.max_vertex = 2;

        let mut lod = MeshLod::default();
        lod.vertices = vec![
            make_vert([0.0, 0.0, 0.0], [0.0, 0.0]),
            make_vert([10.0, 0.0, 0.0], [1.0, 0.0]),
            make_vert([0.0, 10.0, 0.0], [0.0, 1.0]),
        ];
        lod.indices = vec![0, 1, 2];
        let mut empty_sec = MeshSection::default();
        empty_sec.material = 0;
        empty_sec.material_path = "prop_interactive.Materials.UnusedEmpty".into();
        empty_sec.first_index = 0;
        empty_sec.face_count = 0;
        lod.sections = vec![empty_sec, sec];
        lod.index_width = 2;
        lod.uv_set_count = 1;

        let (skel_mesh, normals) = static_mesh_lod_to_skeletal_mesh(&lod).unwrap();
        assert_eq!(skel_mesh.bones.len(), 1);
        assert_eq!(skel_mesh.vertices.len(), 3);
        assert_eq!(normals.len(), 3);
        assert_eq!(skel_mesh.sections.len(), 1);
        assert_eq!(
            skel_mesh.sections[0].material, 0,
            "skipped empty section must not shift material index out of bounds"
        );
        assert_eq!(skel_mesh.materials.len(), 1);
        assert_eq!(skel_mesh.vertices[0].influences, vec![Influence::new(0, 1.0)]);
    }

    #[test]
    #[ignore = "requires installed BL2 game and GPU adapter; run under tools/ue_lock.ps1"]
    fn real_install_maya_backdrop_and_glass_visual_proof() {
        use crate::draw::{
            Batch, BatchKey, DiffuseCandidate, DrawPlan, Instance, MaterialSlot, MeshData,
            SectionRange, Vertex, instances_world_bounds,
        };
        use crate::executor::block_on;
        use crate::lighting::PostProcessSettings;
        use crate::material::Blend;
        use crate::postprocess::{InventoryBackdropParams, PostProcessConfig, PostProcessPass};
        use crate::render::{FogParams, SceneRenderer};
        use ow_core::DetMap;

        let game_root = std::env::var_os("OPENWILLOW_BL2")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2")
            });
        let installed = crate::find_install(&game_root)
            .unwrap_or_else(|e| panic!("BL2 install not found at {}: {e}", game_root.display()));

        let instance =
            wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
        let adapter = block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            ..Default::default()
        }))
        .ok()
        .or_else(|| {
            block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
                force_fallback_adapter: true,
                ..Default::default()
            }))
            .ok()
        })
        .expect("no GPU adapter available");
        let required_features = adapter.features() & wgpu::Features::TEXTURE_COMPRESSION_BC;
        let (device, queue) = block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            required_features,
            required_limits: wgpu::Limits::default().using_resolution(adapter.limits()),
            ..Default::default()
        }))
        .expect("device creation failed");
        let errors = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let sink = std::sync::Arc::clone(&errors);
        device.on_uncaptured_error(std::sync::Arc::new(move |e: wgpu::Error| {
            if let Ok(mut list) = sink.lock() {
                list.push(e.to_string());
            }
        }));

        let (width, height) = (1280u32, 720u32);
        let format = wgpu::TextureFormat::Rgba8UnormSrgb;

        // Build a synthetic sunlit sandstone courtyard backdrop so dimming, desaturation, vignette,
        // curved cyan glass sheet, 6 px scanlines, and glowing cyan bezels are unmistakably visible.
        let synthetic_rgba_tex = |w: u32, h: u32, rgba: &[u8]| -> TextureAsset {
            use ow_package::testkit::{PackageBuilder, words};
            let mut b = PackageBuilder::new_empty();
            b.names(["None"]);
            let class = b.add_import("Core", "Class", 0, "Texture2D");
            let mut payload = words(&[0]);
            let detail = b.fname("EPixelFormat", 0);
            let value = b.fname("PF_A8R8G8B8", 0);
            payload.extend(b.tag_detail("Format", "ByteProperty", &detail, &value));
            payload.extend(b.none());
            payload.extend(vec![0u8; 16]);
            let byte_len = w * h * 4;
            payload.extend(words(&[1, 0, byte_len, byte_len, 0]));
            for px in rgba.chunks_exact(4) {
                payload.extend_from_slice(&[px[2], px[1], px[0], px[3]]);
            }
            payload.extend(words(&[w, h]));
            b.add_export(class, "Backdrop", payload);
            let pkg = Package::from_decoded(Default::default(), "backdrop".into(), b.build()).unwrap();
            read_texture(&pkg, 1, 4, &NoArrayTypes, Path::new(".")).unwrap()
        };

        let mut wall_rgba = Vec::with_capacity((64 * 64 * 4) as usize);
        for y in 0..64u32 {
            let fy = y as f32 / 63.0;
            for x in 0..64u32 {
                let fx = x as f32 / 63.0;
                // Warm Sanctuary sunlit sky-to-plaza gradient with architectural band variation.
                let band = if y < 28 {
                    let t = fy / 0.44;
                    [
                        (70.0 + 135.0 * t) as u8,
                        (125.0 + 95.0 * t) as u8,
                        (195.0 + 40.0 * t) as u8,
                    ]
                } else {
                    let stripe = if ((x / 8) + (y / 8)) % 2 == 0 { 16 } else { 0 };
                    [
                        (170u32 + stripe).min(255) as u8,
                        (130u32 + stripe).min(255) as u8,
                        (96u32 + stripe / 2).min(255) as u8,
                    ]
                };
                let _ = fx;
                wall_rgba.extend_from_slice(&[band[0], band[1], band[2], 255]);
            }
        }
        let backdrop_tex = synthetic_rgba_tex(64, 64, &wall_rgba);

        let quad = MeshData {
            path: "Synthetic.Courtyard".into(),
            vertices: vec![
                Vertex { position: [500.0, -700.0, -450.0], normal: [-1.0, 0.0, 0.0], uv: [0.0, 1.0], lightmap_uv: [0.0, 1.0] },
                Vertex { position: [500.0,  700.0, -450.0], normal: [-1.0, 0.0, 0.0], uv: [1.0, 1.0], lightmap_uv: [1.0, 1.0] },
                Vertex { position: [500.0,  700.0,  450.0], normal: [-1.0, 0.0, 0.0], uv: [1.0, 0.0], lightmap_uv: [1.0, 0.0] },
                Vertex { position: [500.0, -700.0,  450.0], normal: [-1.0, 0.0, 0.0], uv: [0.0, 0.0], lightmap_uv: [0.0, 0.0] },
            ],
            indices: vec![0, 1, 2, 0, 2, 3],
            sections: vec![SectionRange { first_index: 0, index_count: 6 }],
            lightmap_uvs: true,
        };
        let slot = MaterialSlot {
            path: "Synthetic.CourtyardMat".into(),
            diffuse: vec![DiffuseCandidate {
                path: "Tex.Courtyard".into(),
                priority: 100,
                stub: false,
            }],
            constant: None,
            blend: Blend::Opaque,
            unlit: true,
            clip: crate::material::DEFAULT_CLIP,
            sky: None,
            normal_candidates: Vec::new(),
            emissive_candidates: Vec::new(),
            specular_candidates: Vec::new(),
            diffuse_tint: [1.0, 1.0, 1.0],
            emissive_color: [0.0; 3],
            specular_color: crate::material::DEFAULT_DIELECTRIC_SPECULAR_COLOR,
            specular_power: crate::material::DEFAULT_SPECULAR_POWER,
            snow_overlay: [0.0; 4],
            extra: None,
        };
        let identity = Placement::new([0.0; 3], Rotator::default(), 1.0, [1.0; 3])
            .affine()
            .unwrap();
        let instances = vec![Instance::new(&identity)];
        let bounds = instances_world_bounds(quad.local_bounds(), &instances);
        let plan = DrawPlan {
            meshes: vec![quad],
            slots: vec![slot],
            lightings: Vec::new(),
            batches: vec![Batch {
                key: BatchKey {
                    mesh: 0,
                    section: 0,
                    material: Some(0),
                    lighting: None,
                    two_sided: true,
                    mirrored: false,
                },
                instances,
                bounds,
            }],
            dynamic_placements: DetMap::new(),
            stats: Default::default(),
        };

        let mut src = |_: &str| Ok(backdrop_tex.clone());
        let world_lighting = Lighting {
            sun_direction: [-1.0, 0.0, 0.0],
            sun: [1.0, 0.96, 0.90],
            sky_upper: [0.45, 0.55, 0.70],
            sky_lower: [0.35, 0.30, 0.25],
            exposure: 1.0,
            fog: FogParams::disabled(),
        };
        let mut scene_renderer =
            SceneRenderer::new(&device, &queue, format, &plan, world_lighting, &mut src).unwrap();
        scene_renderer.set_ink_outlines(false);
        let mut pp_settings = PostProcessSettings::default();
        pp_settings.enable_bloom = false;
        scene_renderer.set_post_process(&device, &queue, pp_settings.clone(), None);
        scene_renderer
            .post_process_mut()
            .set_inventory_backdrop(InventoryBackdropParams::inventory());

        let target_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("maya glass visual proof target"),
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
        let target_view = target_tex.create_view(&Default::default());

        let proj =
            perspective_reverse_z_infinite(43.0, width as f32 / height as f32, 10.0).unwrap();
        let view = view_matrix([0.0; 3], Rotator::default()).unwrap();
        let vp = proj.mul(&view);

        // 1. Render dimmed sunlit world + curved cyan ECHO glass sheet + scanlines + glowing bezels.
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("visual proof scene + glass"),
        });
        scene_renderer.encode(
            &device,
            &queue,
            &mut encoder,
            &target_view,
            (width, height),
            &vp,
            [0.0; 3],
        );
        queue.submit([encoder.finish()]);

        // 2. Verify strictly lazy Maya stage stays uninitialized when visible == false.
        let mut stage = InventoryMayaStage::new(Some(installed.cooked.clone()), format);
        stage.encode(&device, &queue, &target_view, width, height, 0.0, false);
        assert!(
            !stage.is_initialized(),
            "visible == false must never initialize Maya stage"
        );
        assert!(!stage.is_loaded());

        // 3. Measure async CPU decode (`PreparedMayaAssets::load_cpu`) vs shared-pipeline GPU upload
        //    (`install_prepared`), and inspect posed hand bones + ECHO device bounds.
        let t_cpu = std::time::Instant::now();
        let prepared = PreparedMayaAssets::load_cpu(&installed.cooked, stage.config())
            .expect("PreparedMayaAssets::load_cpu failed");
        let load_cpu_ms = t_cpu.elapsed().as_secs_f64() * 1000.0;

        // Print diagnostic posed bone positions and ECHO mesh AABB for visual alignment verification.
        if let Some(clip) = prepared.idle_clip.as_ref()
            && let Ok(pose) = prepared.body_skeleton.sample(clip, 1.5, Wrap::Loop)
        {
            use ow_core::fmt::fmt_f;
            for (i, name) in prepared.body_skeleton.names.iter().enumerate() {
                if name.contains("Hand")
                    || name.contains("Weapon")
                    || name.contains("Forearm")
                    || name.contains("Knee")
                    || name.contains("Pelvis")
                    || name.contains("Head")
                {
                    let m = &pose.model[i];
                    println!(
                        "  bone[{i:2}] {name:<18} pos=[{}, {}, {}] x=[{},{},{}] y=[{},{},{}] z=[{},{},{}]",
                        fmt_f(m.translation[0], 2), fmt_f(m.translation[1], 2), fmt_f(m.translation[2], 2),
                        fmt_f(m.rows[0][0], 2), fmt_f(m.rows[0][1], 2), fmt_f(m.rows[0][2], 2),
                        fmt_f(m.rows[1][0], 2), fmt_f(m.rows[1][1], 2), fmt_f(m.rows[1][2], 2),
                        fmt_f(m.rows[2][0], 2), fmt_f(m.rows[2][1], 2), fmt_f(m.rows[2][2], 2),
                    );
                }
            }
        }
        if let Some(echo) = prepared.echo_device.as_ref() {
            let mut min = [f32::INFINITY; 3];
            let mut max = [f32::NEG_INFINITY; 3];
            for v in &echo.mesh.vertices {
                for a in 0..3 {
                    min[a] = min[a].min(v.position[a]);
                    max[a] = max[a].max(v.position[a]);
                }
            }
            println!(
                "  ECHO mesh: {} verts={} tris={} mats={:?} aabb_min={:?} aabb_max={:?} attach={}",
                echo.source,
                echo.mesh.vertices.len(),
                echo.mesh.triangle_count(),
                echo.mesh.materials,
                min,
                max,
                echo.attach_bone
            );
        }

        // Pre-compile shared SkinnedSharedPipelines once (mirroring host startup / WeaponThumbRenderer).
        let shared_pipelines = Arc::new(SkinnedSharedPipelines::new(&device, format));
        let t_gpu = std::time::Instant::now();
        stage.install_prepared(&device, &queue, Some(shared_pipelines), prepared);
        let install_prepared_ms = t_gpu.elapsed().as_secs_f64() * 1000.0;
        println!(
            "TIMING: load_cpu={} ms | install_prepared(shared_pipelines)={} ms",
            ow_core::fmt::fmt_f(load_cpu_ms, 2),
            ow_core::fmt::fmt_f(install_prepared_ms, 2),
        );
        assert!(
            stage.is_loaded(),
            "Maya stage failed to install prepared assets: {:?}",
            stage.unavailable_reason()
        );
        let report = stage.report().unwrap().clone();
        println!("Maya stage report: {report:?}");
        assert!(report.body_vertices > 1000);
        assert!(report.body_has_diffuse, "Maya body diffuse texture missing");
        assert!(report.head_loaded, "Maya default head mesh did not load");
        assert!(report.head_has_diffuse, "Maya head diffuse texture missing");
        assert!(report.echo_device_loaded, "3D ECHO communicator mesh did not load");

        // 4. Render 3rd-person Maya + held 3D ECHO device with Sanctuary-matched warm world lighting.
        let sanctuary_lighting = Lighting {
            sun_direction: [-0.42, -0.58, 0.70],
            sun: [7.0, 6.3, 5.1],
            sky_upper: [2.7, 3.6, 4.7],
            sky_lower: [2.4, 2.0, 1.5],
            exposure: 0.145,
            fog: FogParams::disabled(),
        };
        let mut maya_enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("t1 maya echo world lighting"),
        });
        stage.encode_into_with_lighting(
            &device,
            &queue,
            &mut maya_enc,
            &target_view,
            width,
            height,
            1.5,
            true,
            Some(&sanctuary_lighting),
        );
        queue.submit([maya_enc.finish()]);

        // 4. Read back 1280x720 RGBA and save under ignored local/inventory/.
        let row_bytes = width * 4;
        let padded_row = row_bytes.div_ceil(256) * 256;
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("visual proof readback"),
            size: u64::from(padded_row) * u64::from(height),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut copy_enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("visual proof copy"),
        });
        copy_enc.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &target_tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded_row),
                    rows_per_image: Some(height),
                },
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        queue.submit([copy_enc.finish()]);

        let slice = readback.slice(..);
        let mapped = std::sync::Arc::new(std::sync::Mutex::new(None));
        let done = std::sync::Arc::clone(&mapped);
        slice.map_async(wgpu::MapMode::Read, move |r| {
            if let Ok(mut slot) = done.lock() {
                *slot = Some(r);
            }
        });
        device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        mapped.lock().unwrap().take().unwrap().unwrap();

        let data = slice.get_mapped_range().unwrap();
        let mut rgba = Vec::with_capacity((width * height * 4) as usize);
        for y in 0..height as usize {
            let start = y * padded_row as usize;
            rgba.extend_from_slice(&data[start..start + row_bytes as usize]);
        }
        drop(data);
        readback.unmap();

        // Also smoke-test PostProcessPass directly with Inspect mode to ensure zero wgpu errors.
        let mut pp = PostProcessPass::new(&device, &queue, format).unwrap();
        *pp.config_mut() = PostProcessConfig::hdr(pp_settings);
        let (hc, hd) = pp.begin_scene(&device, 128, 72);
        let mut insp_enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("inspect smoke"),
        });
        {
            let _ = insp_enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("inspect clear"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &hc,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color { r: 0.4, g: 0.4, b: 0.4, a: 1.0 }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &hd,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(0.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
        }
        let insp_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("inspect out"),
            size: wgpu::Extent3d { width: 128, height: 72, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let insp_view = insp_tex.create_view(&Default::default());
        pp.encode_resolve_with_backdrop(
            &device,
            &queue,
            &mut insp_enc,
            &insp_view,
            (128, 72),
            &vp,
            10.0,
            InventoryBackdropParams::inspect(),
        );
        queue.submit([insp_enc.finish()]);
        device.poll(wgpu::PollType::wait_indefinitely()).unwrap();

        let errs = errors.lock().unwrap();
        assert!(errs.is_empty(), "wgpu errors during visual proof: {errs:?}");

        let repo_root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(Path::parent)
            .unwrap();
        let out_dir = repo_root.join("local").join("inventory");
        std::fs::create_dir_all(&out_dir).unwrap();
        let out_path = out_dir.join("t1_maya_echo_proof_1280x720.png");
        let png_bytes = ow_assets::png::encode(width, height, &rgba).unwrap();
        std::fs::write(&out_path, png_bytes).unwrap();
        println!("Visual proof written to {}", out_path.display());
    }

    #[test]
    fn maya_uhd_remaster_and_tfc_fallback_when_mancana_absent() {
        use ow_package::testkit::{PackageBuilder, words};

        let dir = std::env::temp_dir().join(format!(
            "ow-host-maya-uhd-fallback-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let cooked = dir.join("WillowGame").join("CookedPCConsole");
        std::fs::create_dir_all(&cooked).expect("create synthetic cooked dir");

        // No DLC/Mancana present -> empty remaster index and empty extra TFC roots, zero panic.
        let remaster = RemasterTextureIndex::load_for_cooked(&cooked);
        assert!(remaster.is_empty());
        let tfc = build_maya_tfc_store(&cooked);
        assert!(tfc.extra_roots().is_empty());

        // Synthetic base Texture2D still decodes cleanly through `decode_gpu_texture_with_remaster`.
        let mut b = PackageBuilder::new_empty();
        b.names(["None"]);
        let class = b.add_import("Core", "Class", 0, "Texture2D");
        let mut payload = words(&[0]);
        let detail = b.fname("EPixelFormat", 0);
        let value = b.fname("PF_A8R8G8B8", 0);
        payload.extend(b.tag_detail("Format", "ByteProperty", &detail, &value));
        payload.extend(b.none());
        payload.extend(vec![0u8; 16]);
        payload.extend(words(&[1, 0, 16, 16, 0]));
        payload.extend_from_slice(&[128u8; 16]);
        payload.extend(words(&[2, 2]));
        b.add_export(class, "SirenBody_Nrm", payload);
        let pkg = Package::from_decoded(Default::default(), "base".into(), b.build()).unwrap();

        let (gpu_tex, from_remaster) = decode_gpu_texture_with_remaster(
            &remaster,
            &[&pkg],
            &cooked,
            "Char_Siren.Texture.SirenBody_Nrm",
            MAYA_BODY_MAX_MIP_DIM,
        )
        .expect("fallback to base package must succeed");
        assert!(!from_remaster);
        assert_eq!(gpu_texture_top_dims(Some(&gpu_tex)), [2, 2]);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn maya_and_echo_mip_caps_preserve_full_native_resolution() {
        assert!(
            MAYA_BODY_MAX_MIP_DIM >= 4096,
            "Maya body mip cap ({MAYA_BODY_MAX_MIP_DIM}) must be >= 4096 for UHD SirenBody"
        );
        assert!(
            MAYA_HEAD_MAX_MIP_DIM >= 2048,
            "Maya head mip cap ({MAYA_HEAD_MAX_MIP_DIM}) must be >= 2048 for UHD SirenHead"
        );
        assert!(
            ECHO_DEVICE_MAX_MIP_DIM >= 1024,
            "ECHO device mip cap ({ECHO_DEVICE_MAX_MIP_DIM}) must be >= 1024 for native Echo_Communicator_DIF"
        );

        let base_mip = build_synthetic_rgba_tex(1, 1, &[255, 255, 255, 255]).mips.remove(0);
        let make_mip = |w: u32, h: u32| {
            let mut m = base_mip.clone();
            m.width = w;
            m.height = h;
            m
        };

        let mut body_chain = build_synthetic_rgba_tex(1, 1, &[255, 255, 255, 255]);
        body_chain.mips = vec![make_mip(2048, 2048), make_mip(1024, 1024), make_mip(512, 512)];
        cap_texture_mips(&mut body_chain, MAYA_BODY_MAX_MIP_DIM);
        assert_eq!(body_chain.mips.len(), 3);
        assert_eq!((body_chain.mips[0].width, body_chain.mips[0].height), (2048, 2048));

        let mut head_chain = build_synthetic_rgba_tex(1, 1, &[255, 255, 255, 255]);
        head_chain.mips = vec![make_mip(1024, 1024), make_mip(512, 512)];
        cap_texture_mips(&mut head_chain, MAYA_HEAD_MAX_MIP_DIM);
        assert_eq!(head_chain.mips.len(), 2);
        assert_eq!((head_chain.mips[0].width, head_chain.mips[0].height), (1024, 1024));

        let mut echo_chain = build_synthetic_rgba_tex(1, 1, &[255, 255, 255, 255]);
        echo_chain.mips = vec![make_mip(1024, 1024), make_mip(512, 512), make_mip(256, 256)];
        cap_texture_mips(&mut echo_chain, ECHO_DEVICE_MAX_MIP_DIM);
        assert_eq!(echo_chain.mips.len(), 3);
        assert_eq!((echo_chain.mips[0].width, echo_chain.mips[0].height), (1024, 1024));
    }

    #[test]
    fn inspect_orbit_controller_smooth_inertia_wrapping_and_auto_turntable() {
        let mut ctrl = InspectOrbitController::new().with_auto_turntable(true, 20.0, 2.0);
        assert!(ctrl.is_finite());
        assert_eq!(ctrl.yaw_deg(), 0.0);
        assert_eq!(ctrl.pitch_deg(), 0.0);
        assert_eq!(ctrl.zoom(), INSPECT_ORBIT_ZOOM_DEFAULT);
        assert!(!ctrl.is_auto_turntable_active());

        // Negative drag wraps yaw smoothly into [0, 360) and seeds coasting inertia.
        assert!(ctrl.apply_drag_delta(-10.0, 4.0, 0.05));
        assert!((ctrl.yaw_deg() - 350.0).abs() < 1e-4, "yaw={:?}", ctrl.yaw_deg());
        assert!((ctrl.pitch_deg() - 4.0).abs() < 1e-4, "pitch={:?}", ctrl.pitch_deg());
        assert!(ctrl.yaw_velocity_deg_per_sec() < -10.0);
        assert!(ctrl.pitch_velocity_deg_per_sec() > 10.0);

        // Analytic damping must be framerate-independent: 1 step of 0.1s == 10 steps of 0.01s.
        let mut single = InspectOrbitController::new().with_auto_turntable(false, 0.0, 5.0);
        let mut fine = single;
        assert!(single.apply_impulse(180.0, 45.0));
        assert!(fine.apply_impulse(180.0, 45.0));
        assert!(single.step(0.1));
        for _ in 0..10 {
            assert!(fine.step(0.01));
        }
        assert!(
            (single.yaw_deg() - fine.yaw_deg()).abs() < 1e-3,
            "yaw inertia framerate drift: single={:?} fine={:?}",
            single.yaw_deg(),
            fine.yaw_deg()
        );
        assert!(
            (single.pitch_deg() - fine.pitch_deg()).abs() < 1e-3,
            "pitch inertia framerate drift: single={:?} fine={:?}",
            single.pitch_deg(),
            fine.pitch_deg()
        );
        assert!(
            (single.yaw_velocity_deg_per_sec() - fine.yaw_velocity_deg_per_sec()).abs() < 1e-2,
            "vel drift: single={:?} fine={:?}",
            single.yaw_velocity_deg_per_sec(),
            fine.yaw_velocity_deg_per_sec()
        );

        // After inertia settles but before idle_resume_sec, yaw stays stationary; after idle_resume_sec, auto-turntable resumes.
        let mut auto = InspectOrbitController::new().with_auto_turntable(true, 24.0, 1.5);
        for _ in 0..6 {
            assert!(auto.step(0.2));
        }
        assert!(!auto.is_auto_turntable_active());
        assert_eq!(auto.yaw_deg(), 0.0);

        for _ in 0..12 {
            assert!(auto.step(0.2));
        }
        assert!(auto.is_auto_turntable_active());
        assert!(
            auto.yaw_deg() > 5.0 && auto.yaw_deg() < 360.0,
            "auto-turntable must gently advance yaw after idle: {:?}",
            auto.yaw_deg()
        );

        // Manual input resets idle timer and pauses auto-turntable again.
        assert!(auto.apply_zoom_delta(0.2));
        assert!(!auto.is_auto_turntable_active());
        assert_eq!(auto.idle_elapsed_sec(), 0.0);

        auto.reset();
        assert_eq!(auto.yaw_deg(), 0.0);
        assert_eq!(auto.pitch_deg(), 0.0);
        assert_eq!(auto.zoom(), INSPECT_ORBIT_ZOOM_DEFAULT);
    }

    #[test]
    fn inspect_orbit_controller_clamps_pitch_and_zoom_strictly() {
        let mut ctrl = InspectOrbitController::new().with_auto_turntable(false, 0.0, 2.0);

        // Pitch clamps strictly to [-70, 70] deg and zeroes velocity on boundary impact.
        assert!(ctrl.apply_drag_delta(15.0, 200.0, 0.05));
        assert_eq!(ctrl.pitch_deg(), INSPECT_ORBIT_PITCH_MAX_DEG);
        assert_eq!(ctrl.pitch_velocity_deg_per_sec(), 0.0);

        assert!(ctrl.apply_impulse(0.0, -700.0));
        for _ in 0..20 {
            assert!(ctrl.step(0.05));
            assert!(
                ctrl.pitch_deg() >= INSPECT_ORBIT_PITCH_MIN_DEG
                    && ctrl.pitch_deg() <= INSPECT_ORBIT_PITCH_MAX_DEG
            );
        }
        assert!(ctrl.set_angles_immediate(-30.0, -150.0));
        assert!((ctrl.yaw_deg() - 330.0).abs() < 1e-4);
        assert_eq!(ctrl.pitch_deg(), INSPECT_ORBIT_PITCH_MIN_DEG);

        // Zoom clamps strictly to [0.55, 2.2] and converges smoothly during step().
        assert!(ctrl.apply_zoom_delta(5.0));
        assert_eq!(ctrl.target_zoom(), INSPECT_ORBIT_ZOOM_MAX);
        assert!(ctrl.zoom() < INSPECT_ORBIT_ZOOM_MAX);
        for _ in 0..30 {
            assert!(ctrl.step(0.05));
            assert!(ctrl.zoom() >= INSPECT_ORBIT_ZOOM_MIN && ctrl.zoom() <= INSPECT_ORBIT_ZOOM_MAX);
        }
        assert!(
            (ctrl.zoom() - INSPECT_ORBIT_ZOOM_MAX).abs() < 1e-3,
            "zoom must smoothly converge to max: {:?}",
            ctrl.zoom()
        );

        assert!(ctrl.apply_zoom_delta(-10.0));
        assert_eq!(ctrl.target_zoom(), INSPECT_ORBIT_ZOOM_MIN);
        assert!(ctrl.set_zoom_immediate(0.1));
        assert_eq!(ctrl.zoom(), INSPECT_ORBIT_ZOOM_MIN);
        assert_eq!(ctrl.target_zoom(), INSPECT_ORBIT_ZOOM_MIN);

        let params = ctrl.view_params([0.14, -0.02]);
        assert_eq!(params.yaw_deg, ctrl.yaw_deg());
        assert_eq!(params.pitch_deg, ctrl.pitch_deg());
        assert_eq!(params.zoom, ctrl.zoom());
        assert_eq!(params.center_offset_ndc, [0.14, -0.02]);
    }

    #[test]
    fn inspect_orbit_controller_rejects_nan_and_non_finite_inputs() {
        let mut ctrl = InspectOrbitController::new()
            .with_auto_turntable(true, f32::NAN, f32::INFINITY)
            .with_damping(f32::NEG_INFINITY, f32::NAN);
        assert!(ctrl.set_angles_immediate(42.0, -15.0));
        assert!(ctrl.set_zoom_immediate(1.35));
        let snapshot = ctrl;

        assert!(!ctrl.apply_drag_delta(f32::NAN, 1.0, 0.016));
        assert!(!ctrl.apply_drag_delta(1.0, f32::INFINITY, 0.016));
        assert!(!ctrl.apply_drag_delta(1.0, 1.0, f32::NAN));
        assert!(!ctrl.apply_drag_delta(1.0, 1.0, -0.05));
        assert!(!ctrl.apply_impulse(f32::NAN, 10.0));
        assert!(!ctrl.apply_impulse(10.0, f32::NEG_INFINITY));
        assert!(!ctrl.apply_zoom_delta(f32::NAN));
        assert!(!ctrl.apply_zoom_delta(f32::INFINITY));
        assert!(!ctrl.set_angles_immediate(f32::NAN, 0.0));
        assert!(!ctrl.set_angles_immediate(0.0, f32::INFINITY));
        assert!(!ctrl.set_zoom_immediate(f32::NAN));
        assert!(!ctrl.step(f32::NAN));
        assert!(!ctrl.step(f32::INFINITY));
        assert!(!ctrl.step(0.0));
        assert!(!ctrl.step(-0.1));

        assert_eq!(ctrl, snapshot, "non-finite inputs must never mutate controller state");
        assert!(ctrl.is_finite());

        let safe_params = ctrl.view_params([f32::NAN, f32::INFINITY]);
        assert_eq!(safe_params.center_offset_ndc, [0.0, 0.0]);
    }

    #[test]
    fn inspect_studio_lighting_presets_cover_all_7_rarity_tiers_with_distinct_rims() {
        use std::collections::BTreeSet;

        assert_eq!(InspectRarityTier::ALL.len(), 7);
        assert_eq!(InspectRarityTier::from_rarity_name("RARITY_Common"), InspectRarityTier::Common);
        assert_eq!(InspectRarityTier::from_rarity_name("green"), InspectRarityTier::Uncommon);
        assert_eq!(InspectRarityTier::from_rarity_name("RARITY_Rare"), InspectRarityTier::Rare);
        assert_eq!(InspectRarityTier::from_rarity_name("VeryRare"), InspectRarityTier::Epic);
        assert_eq!(InspectRarityTier::from_rarity_name("E-Tech"), InspectRarityTier::ETech);
        assert_eq!(InspectRarityTier::from_rarity_name("RARITY_Legendary"), InspectRarityTier::Legendary);
        assert_eq!(InspectRarityTier::from_rarity_name("Pearlescent"), InspectRarityTier::Pearlescent);
        assert_eq!(InspectRarityTier::from_rarity_name("unknown_tier"), InspectRarityTier::Common);

        let mut distinct_rims: BTreeSet<[u32; 3]> = BTreeSet::new();
        for tier in InspectRarityTier::ALL {
            let preset = inspect_studio_lighting_preset(tier);
            assert_eq!(preset.rarity, tier);
            assert!(preset.is_finite(), "{tier:?} studio preset must be finite: {preset:?}");
            assert!(!tier.label().is_empty());

            let key = [
                preset.rim_color[0].to_bits(),
                preset.rim_color[1].to_bits(),
                preset.rim_color[2].to_bits(),
            ];
            distinct_rims.insert(key);

            let rim_rgba = preset.rim_rgba();
            assert_eq!(rim_rgba[3], preset.rim_strength);

            let lighting = preset.to_lighting();
            assert_eq!(lighting.rim_color(), Some(preset.rim_color));
            assert_eq!(lighting.fog.max_opacity, 0.0);
            assert_eq!(lighting.sun_direction, preset.key_direction);
            assert_eq!(lighting.sun, preset.key_color);
            assert_eq!(lighting.sky_upper, preset.fill_color);
            assert_eq!(lighting.sky_lower, preset.bounce_color);
        }
        assert_eq!(
            distinct_rims.len(),
            7,
            "all 7 rarity tiers must map to distinct studio rim colours"
        );

        let common = inspect_studio_lighting_preset(InspectRarityTier::Common);
        let uncommon = inspect_studio_lighting_preset(InspectRarityTier::Uncommon);
        let rare = inspect_studio_lighting_preset(InspectRarityTier::Rare);
        let epic = inspect_studio_lighting_preset(InspectRarityTier::Epic);
        let etech = inspect_studio_lighting_preset(InspectRarityTier::ETech);
        let legendary = inspect_studio_lighting_preset(InspectRarityTier::Legendary);
        let pearl = inspect_studio_lighting_preset(InspectRarityTier::Pearlescent);

        // Signature dominant colour channels per rarity tier.
        assert!(uncommon.rim_color[1] > uncommon.rim_color[0] && uncommon.rim_color[1] > uncommon.rim_color[2]);
        assert!(rare.rim_color[2] > rare.rim_color[1] && rare.rim_color[1] > rare.rim_color[0]);
        assert!(epic.rim_color[2] > epic.rim_color[1] && epic.rim_color[0] > epic.rim_color[1]);
        assert!(etech.rim_color[0] > etech.rim_color[1] && etech.rim_color[2] > etech.rim_color[1]);
        assert!(legendary.rim_color[0] > legendary.rim_color[1] && legendary.rim_color[1] > legendary.rim_color[2]);
        assert!(pearl.rim_color[2] > pearl.rim_color[0] && pearl.rim_color[1] > pearl.rim_color[0]);

        // High-tier hero loot receives stronger rim highlight than lower tiers.
        assert!(!common.rarity.is_hero_rarity() && !epic.rarity.is_hero_rarity());
        assert!(etech.rarity.is_hero_rarity() && legendary.rarity.is_hero_rarity() && pearl.rarity.is_hero_rarity());
        assert!(legendary.rim_strength > epic.rim_strength && etech.rim_strength > epic.rim_strength);
        assert!(pearl.rim_strength > epic.rim_strength && epic.rim_strength > common.rim_strength);

        // String convenience helpers + rotated & degenerate camera basis safety.
        let leg_lit = inspect_studio_lighting_for_rarity("Legendary");
        assert_eq!(leg_lit.rim_color(), Some(legendary.rim_color));

        let rotated = inspect_studio_lighting_for_basis_and_rarity(
            [0.0, 1.0, 0.0],
            [-1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0],
            "Pearlescent",
        );
        assert_eq!(rotated.rim_color(), Some(pearl.rim_color));
        assert_ne!(rotated.sun_direction, leg_lit.sun_direction);

        let degenerate = inspect_studio_lighting_preset_for_basis(
            [f64::NAN, 0.0, 0.0],
            [0.0, 0.0, 0.0],
            [0.0, 0.0, f64::INFINITY],
            InspectRarityTier::ETech,
        );
        assert!(degenerate.is_finite());
        assert_eq!(degenerate.rim_color, etech.rim_color);
    }
}
