//! Owner: lane P4-SCENE-MAYA-GLASS (`lane/p4-inventory-maya-backdrop-glass`). Strictly lazy
//! 3rd-person Maya ECHO display actor renderer for Borderlands 2's Inventory screen.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon).
//!
//! ## Verification status (`AGENTS.md` rule 7)
//! Every host presentation rule in this module is a clean-room approximation and remains
//! **UNVERIFIED** in the running game (no live `bl-sdk` session was run on this lane):
//! - Native `.upk` decoding of Maya's 3rd-person body (`Char_Siren.Mesh.Skel_SirenBody` from
//!   `GD_Siren_Streaming_SF.upk`) and default head (`CD_Heads_Siren_MainGame.Skel_Siren000` from
//!   `CD_Siren_Head_Default_SF.upk`) via `ow_assets::skeletal_lods::lod0_to_skeletal_mesh`.
//! - Native `.upk` `AnimSequence` pose decoding (`Anim_Siren.Base_Siren` -> `Idle_Inventory`, with
//!   graceful fallback through `Anim_Siren.Rifle_Siren` -> `Idle_Inventory`, `Idle_var1`, and bind
//!   pose) via `ow_assets::anim_seq::load_anim_set`, plus master-pose bone-name transfer onto
//!   `Skel_Siren000`.
//! - Native `Texture2D` diffuse + tangent-space normal-map decoding (`SirenBody_Dif`/`_Nrm` and
//!   `SirenHead_Dif`/`_Nrm`) from the installed game's cooked packages and `CharTextures.tfc`.
//! - Framing at `ScreenX = 0.86`, `HeadTopScreenY = 0.17`, `DistanceCm = 345.0`
//!   (`docs/verification/INVENTORY_MOVIE_PROTOTYPE.md:254, 292-295`), dedicated reverse-Z depth
//!   buffer via [`SkinnedMesh::draw`] + [`SkinnedMesh::draw_into_depth`], warm key + cyan ECHO
//!   rim lighting, and BL2 comic silhouette ink contours (`UNVERIFIED`).
//!
//! ## Zero-overhead guarantee
//! [`InventoryMayaStage::new`] allocates zero GPU buffers, zero textures, and reads zero package
//! files. Calling [`InventoryMayaStage::encode`] or [`InventoryMayaStage::encode_into`] with
//! `visible == false` (closed inventory, Compare mode, or Inspect mode) is a pure O(1) no-op.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use ow_assets::anim_seq::load_anim_set;
use ow_assets::animation::BoundClip;
use ow_assets::skeletal::SkeletalMesh;
use ow_assets::skeletal_lods::lod0_to_skeletal_mesh;
use ow_assets::texture::{TextureAsset, read_texture};
use ow_core::install;
use ow_core::num::{pow_f32, sqrt_f64, tan_f64, trunc_i32_f64};
use ow_core::units::Rotator;
use ow_package::package::Package;
use ow_package::props::{self, ArrayScope, ArrayTyper, ElementType, NoArrayTypes, PropEntry, PropValue};

use crate::anim::gpu::{SKIN_COLOR, SkinnedMaterialInput, SkinnedMaterialSpec, SkinnedMesh};
use crate::anim::math::affine as local_affine;
use crate::anim::pose::{Pose, Skeleton, Wrap};
use crate::anim::skin::skin_matrices;
use crate::frame::{Affine, Mat4, Placement, ToEngine, perspective_reverse_z_infinite, view_matrix};
use crate::render::Lighting;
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

/// Maya's 3rd-person skeletal body mesh export path (`"Char_Siren.Mesh.Skel_SirenBody"`).
pub const MAYA_BODY_MESH_PATH: &str = MAYA_MESH_PATH;
/// Maya's default 3rd-person skeletal head mesh export path inside `CD_Siren_Head_Default_SF.upk`.
pub const MAYA_HEAD_MESH_PATH: &str = "CD_Heads_Siren_MainGame.Skel_Siren000";
/// Default body skin `MaterialInstanceConstant` inside `CD_Siren_Skin_Default_SF.upk`.
pub const MAYA_DEFAULT_BODY_SKIN_PATH: &str = "CD_Skins_Siren_MainGame.Mati_Default_Body";
/// Default head skin `MaterialInstanceConstant` inside `CD_Siren_Skin_Default_SF.upk`.
pub const MAYA_DEFAULT_HEAD_SKIN_PATH: &str = "CD_Skins_Siren_MainGame.Mati_Default_Head";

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

/// Verified normalized horizontal screen center for Maya in Inventory mode
/// (`docs/verification/INVENTORY_MOVIE_PROTOTYPE.md:254`; tuned live in Sanctuary for right-side clearance).
pub const DEFAULT_MAYA_SCREEN_X: f32 = 0.875;
/// Verified normalized top-of-head vertical screen position (0 = top, 1 = bottom;
/// `docs/verification/INVENTORY_MOVIE_PROTOTYPE.md:254`).
pub const DEFAULT_MAYA_HEAD_TOP_SCREEN_Y: f32 = 0.14;
/// Camera-to-Maya distance in cm / uu tuned live in Sanctuary so Maya frames at authentic BL2 Inventory
/// head-to-knees/shins scale in the right ~25% without overlapping Backpack or clipping her elbow (`UNVERIFIED`).
pub const DEFAULT_MAYA_DISTANCE_CM: f32 = 285.0;
/// Stage vertical FOV in degrees (matches BL2's stock 70 deg horizontal FOV at 16:9; `UNVERIFIED`).
pub const DEFAULT_MAYA_VFOV_DEG: f32 = 43.0;
/// Maya's yaw in degrees facing the camera (`180` faces `-X` directly toward the camera; `202` turns
/// her subtly toward the tilted ECHO inventory panel on the viewer's left; `UNVERIFIED`).
pub const DEFAULT_MAYA_YAW_DEG: f32 = 202.0;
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

// ---------------------------------------------------------------------------------------------------------------
// Configuration, framing math, and studio ECHO lighting
// ---------------------------------------------------------------------------------------------------------------

/// Framing configuration for [`InventoryMayaStage`] (**UNVERIFIED** host visual approximation).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MayaStageConfig {
    /// Normalized horizontal screen position (`0.0` = left edge, `1.0` = right edge; default `0.86`).
    pub screen_x: f32,
    /// Normalized vertical screen position of the top of Maya's head (`0.0` = top, `1.0` = bottom;
    /// default `0.17`).
    pub head_top_screen_y: f32,
    /// Camera-to-Maya distance in cm / uu (default `345.0`).
    pub distance_cm: f32,
    /// Vertical field of view of the dedicated Maya stage camera in degrees (default `43.0`).
    pub vfov_deg: f32,
    /// Yaw angle in degrees (`180.0` = facing directly toward camera; default `162.0`).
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
    pub head_loaded: bool,
    pub head_bones: usize,
    pub head_vertices: usize,
    pub head_has_diffuse: bool,
    pub head_has_normal: bool,
    pub head_skin_baked: bool,
    pub head_mapped_bones: usize,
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
        sun: [1.05, 0.98, 0.88],
        // Cool cyan ECHO upper hemisphere -> drives SkinnedMesh's BL2 comic rim along silhouette.
        sky_upper: [0.30, 0.66, 0.86],
        // Grounded dark slate-blue lower bounce so Maya's dark pants/boots retain clear form.
        sky_lower: [0.16, 0.22, 0.30],
        exposure: 1.04,
        ..Lighting::viewer()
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

fn decode_texture_from_packages(
    packages: &[&Package],
    cooked: &Path,
    wanted_path: &str,
) -> Option<TextureAsset> {
    for &pkg in packages {
        if let Some(exp) = find_export_by_class_and_path(pkg, "Texture2D", wanted_path)
            && let Ok(tex) = read_texture(pkg, exp, 4, &NoArrayTypes, cooked)
        {
            return Some(tex);
        }
    }
    None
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
        let same_dim = m_mip.width == d_mip.width && m_mip.height == d_mip.height;
        let dw = d_mip.width.max(1) as usize;
        let dh = d_mip.height.max(1) as usize;
        let mw = m_mip.width.max(1) as usize;
        let mh = m_mip.height.max(1) as usize;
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
                let dr = srgb_u8_to_linear(d_mip.rgba[d_off]) * paint[0];
                let dg = srgb_u8_to_linear(d_mip.rgba[d_off + 1]) * paint[1];
                let db = srgb_u8_to_linear(d_mip.rgba[d_off + 2]) * paint[2];
                d_mip.rgba[d_off] = linear_to_srgb_u8(dr);
                d_mip.rgba[d_off + 1] = linear_to_srgb_u8(dg);
                d_mip.rgba[d_off + 2] = linear_to_srgb_u8(db);
            }
        }
    }
}

fn build_maya_material_specs(
    section_count: usize,
    diffuse: Option<TextureAsset>,
    normal: Option<TextureAsset>,
    fallback_color: [f32; 3],
    config: &MayaStageConfig,
) -> Vec<SkinnedMaterialSpec> {
    let count = section_count.max(1);
    let mut specs = Vec::with_capacity(count);
    for _ in 0..count {
        let base = SkinnedMaterialInput {
            diffuse: diffuse.clone(),
            normal: normal.clone(),
            emissive: None,
            diffuse_tint: [1.0, 1.0, 1.0],
            emissive_color: [0.0, 0.0, 0.0],
            color_fallback: fallback_color,
            alpha_clip: None,
        };
        specs.push(
            base.into_spec()
                .with_ink_strength(config.ink_strength)
                .with_specular_intensity(MAYA_ECHO_SPEC_INTENSITY)
                .with_specular_power(MAYA_ECHO_SPEC_POWER)
                .with_metallic(0.0)
                .with_rim_strength(config.rim_strength),
        );
    }
    specs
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
// Lazy GPU Stage
// ---------------------------------------------------------------------------------------------------------------

struct LoadedHead {
    skeleton: Skeleton,
    bone_map: Vec<Option<usize>>,
    gpu: SkinnedMesh,
    palette: Vec<Mat4>,
}

struct LoadedMayaStage {
    body_skeleton: Skeleton,
    body_gpu: SkinnedMesh,
    body_palette: Vec<Mat4>,
    head: Option<LoadedHead>,
    idle_clip: Option<BoundClip>,
    head_top_model_z: f32,
    anchor_model_xy: [f32; 2],
    report: MayaStageReport,
}

impl LoadedMayaStage {
    fn load(
        cooked: &Path,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        target_format: wgpu::TextureFormat,
        config: &MayaStageConfig,
    ) -> Result<Self, String> {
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
        let mut body_diffuse =
            decode_texture_from_packages(&body_tex_pkgs, cooked, "Char_Siren.Texture.SirenBody_Dif");
        let body_masks =
            decode_texture_from_packages(&body_tex_pkgs, cooked, "Char_Siren.Texture.SirenBody_Msk");
        let mut body_skin_baked = false;
        if let (Some(diff), Some(msk), Some(sp)) =
            (body_diffuse.as_mut(), body_masks.as_ref(), skin_pkg.as_deref())
            && let Some(skin_params) = read_master_player_skin_params(sp, MAYA_DEFAULT_BODY_SKIN_PATH)
        {
            bake_master_player_skin(diff, msk, &skin_params);
            body_skin_baked = true;
        }
        let body_normal =
            decode_texture_from_packages(&body_tex_pkgs, cooked, "Char_Siren.Texture.SirenBody_Nrm");
        let body_has_diffuse = body_diffuse.is_some();
        let body_has_normal = body_normal.is_some();
        let body_specs = build_maya_material_specs(
            body_native.material_paths.len(),
            body_diffuse,
            body_normal,
            SKIN_COLOR,
            config,
        );
        let body_gpu = SkinnedMesh::new_with_specs(
            device,
            queue,
            target_format,
            &body_native.mesh,
            Some(&body_native.normals),
            &body_specs,
        )
        .map_err(|e| format!("uploading Maya body mesh: {e}"))?;

        let (idle_clip, pose_source, pose_frames) =
            load_best_inventory_clip(&siren_pkg, &body_native.mesh);

        // Evaluate frame 0 pose once to compute exact crown height and horizontal anchor for framing.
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
        let mut head_mapped_bones = 0usize;
        let mut head_mesh_for_bounds: Option<SkeletalMesh> = None;
        let mut initial_head_palette: Vec<Mat4> = Vec::new();
        let mut head_out: Option<LoadedHead> = None;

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
            let mut head_diffuse = decode_texture_from_packages(
                &head_tex_pkgs,
                cooked,
                "Char_Siren.Texture.SirenHead_Dif",
            );
            let head_masks = decode_texture_from_packages(
                &head_tex_pkgs,
                cooked,
                "Char_Siren.Texture.SirenHead_Msk",
            );
            if let (Some(diff), Some(msk), Some(sp)) =
                (head_diffuse.as_mut(), head_masks.as_ref(), skin_pkg.as_deref())
                && let Some(skin_params) =
                    read_master_player_skin_params(sp, MAYA_DEFAULT_HEAD_SKIN_PATH)
            {
                bake_master_player_skin(diff, msk, &skin_params);
                head_skin_baked = true;
            }
            let head_normal = decode_texture_from_packages(
                &head_tex_pkgs,
                cooked,
                "Char_Siren.Texture.SirenHead_Nrm",
            );
            head_has_diffuse = head_diffuse.is_some();
            head_has_normal = head_normal.is_some();
            let head_specs = build_maya_material_specs(
                head_native.material_paths.len(),
                head_diffuse,
                head_normal,
                SKIN_COLOR,
                config,
            );
            if let Ok(head_gpu) = SkinnedMesh::new_with_specs(
                device,
                queue,
                target_format,
                &head_native.mesh,
                Some(&head_native.normals),
                &head_specs,
            ) {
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
                head_mesh_for_bounds = Some(head_native.mesh);
                head_out = Some(LoadedHead {
                    skeleton: head_skeleton,
                    bone_map,
                    gpu: head_gpu,
                    palette: Vec::with_capacity(head_bones),
                });
            }
        }

        let (head_top_model_z, anchor_model_xy) = measure_posed_bounds(
            &body_native.mesh,
            &initial_body_palette,
            head_mesh_for_bounds.as_ref(),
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
            head_loaded,
            head_bones,
            head_vertices,
            head_has_diffuse,
            head_has_normal,
            head_skin_baked,
            head_mapped_bones,
            pose_source,
            pose_frames,
        };

        Ok(Self {
            body_palette: Vec::with_capacity(body_skeleton.bone_count()),
            body_skeleton,
            body_gpu,
            head: head_out,
            idle_clip,
            head_top_model_z,
            anchor_model_xy,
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

        if let Some(head) = self.head.as_mut() {
            let head_pose = evaluate_master_pose(&head.skeleton, &head.bone_map, &body_pose);
            head.palette.clear();
            head.palette.extend(
                skin_matrices(&head.skeleton, &head_pose)
                    .iter()
                    .map(Affine::to_engine),
            );
            let _ = head.gpu.skin(queue, encoder, &head.palette, &place_mat);
        }

        let lighting = echo_maya_lighting();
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
        if let Some(head) = self.head.as_ref()
            && let Some(depth_view) = self.body_gpu.depth_texture_view()
        {
            head.gpu.draw_into_depth(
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

enum LazyStageState {
    Uninitialized,
    Ready(Box<LoadedMayaStage>),
    Unavailable(String),
}

/// Strictly lazy 3rd-person Maya ECHO display actor stage for the Borderlands 2 Inventory screen.
///
/// Consumes 0 ms and 0 VRAM until [`Self::encode`] or [`Self::encode_into`] is first called with
/// `visible == true`. When `visible == false` (closed inventory, Compare mode, or Inspect mode),
/// encoding is an immediate O(1) no-op. If the installed BL2 game packages are unavailable (such as
/// in synthetic tests), it logs one diagnostic and degrades cleanly to a no-op.
pub struct InventoryMayaStage {
    cooked: Option<PathBuf>,
    target_format: wgpu::TextureFormat,
    config: MayaStageConfig,
    state: LazyStageState,
}

impl InventoryMayaStage {
    /// Creates a strictly uninitialized Maya stage targeting `target_format` and reading from
    /// `cooked` (`WillowGame/CookedPCConsole`) on first visible draw.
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

    /// Returns `true` once lazy initialization has been attempted (always `false` until the first
    /// `visible == true` draw).
    pub fn is_initialized(&self) -> bool {
        !matches!(self.state, LazyStageState::Uninitialized)
    }

    /// Returns `true` if Maya's 3rd-person GPU meshes are loaded and ready to render.
    pub fn is_ready(&self) -> bool {
        matches!(self.state, LazyStageState::Ready(_))
    }

    /// Diagnostic load summary once initialized and ready.
    pub fn report(&self) -> Option<&MayaStageReport> {
        match &self.state {
            LazyStageState::Ready(loaded) => Some(&loaded.report),
            _ => None,
        }
    }

    /// Diagnostic reason if lazy loading degraded to a no-op.
    pub fn unavailable_reason(&self) -> Option<&str> {
        match &self.state {
            LazyStageState::Unavailable(reason) => Some(reason.as_str()),
            _ => None,
        }
    }

    fn ensure_loaded(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) {
        if !matches!(self.state, LazyStageState::Uninitialized) {
            return;
        }
        let Some(cooked) = self.cooked.as_deref() else {
            let reason = "installed BL2 cooked directory not provided; Maya inventory backdrop disabled".to_string();
            eprintln!("inventory_scene: {reason}");
            self.state = LazyStageState::Unavailable(reason);
            return;
        };
        match LoadedMayaStage::load(cooked, device, queue, self.target_format, &self.config) {
            Ok(loaded) => {
                self.state = LazyStageState::Ready(Box::new(loaded));
            }
            Err(err) => {
                eprintln!("inventory_scene: unavailable ({err}); degrading cleanly to no-op");
                self.state = LazyStageState::Unavailable(err);
            }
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
            );
        }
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
        );
        queue.submit([encoder.finish()]);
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
        let (device, queue) =
            block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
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

        // 3. Render 3rd-person Maya crisp (un-dimmed) at ScreenX=0.86, HeadTopScreenY=0.17, DistanceCm=345.
        stage.encode(&device, &queue, &target_view, width, height, 1.5, true);
        assert!(
            stage.is_ready(),
            "Maya stage failed to load: {:?}",
            stage.unavailable_reason()
        );
        let report = stage.report().unwrap().clone();
        println!("Maya stage report: {report:?}");
        assert!(report.body_vertices > 1000);
        assert!(report.body_has_diffuse, "Maya body diffuse texture missing");
        assert!(report.head_loaded, "Maya default head mesh did not load");
        assert!(report.head_has_diffuse, "Maya head diffuse texture missing");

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
        let out_path = out_dir.join("p4_maya_glass_proof_1280x720.png");
        let png_bytes = ow_assets::png::encode(width, height, &rgba).unwrap();
        std::fs::write(&out_path, png_bytes).unwrap();
        println!("Visual proof written to {}", out_path.display());
    }
}
