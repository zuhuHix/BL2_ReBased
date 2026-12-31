//! Owner: lane G4-PLAY-MAYA-GUNS-WIRING / P4-PLAY-POLISH-WIRING. Native first-person Maya arms (`Hands_Siren`
//! and native `.upk` `AnimSequence` clips from `GD_Siren_Streaming_SF.upk`), 4-slot 3D Gestalt weapon assembly
//! (`ow_assets::gestalt_mesh`), live GPU `Master_Gun` multi-region shading + tangent-space normal maps + comic ink
//! contours (`SkinnedMaterialSpec`), rigid bone attachment (`R_Weapon_Bone`), shared reverse-Z depth rendering, and
//! world-space `Muzzle` socket computation for `ow-host --play`.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Decisions:
//! `docs/decisions/2026-12/2026-12-07-20-play-maya-guns-wiring.md`,
//! `docs/decisions/2026-12/2026-12-08-08-play-polish-wiring.md`.
//!
//! **UNVERIFIED status (AGENTS.md rule 7):** Every visual, pose, attachment, and material rule in this module is a
//! clean-room host approximation and remains **UNVERIFIED** in the running game:
//! - Native Maya arms decoding from `GD_Siren_Streaming_SF.upk` (`Char_Siren.Hands_Siren`) via
//!   `ow_assets::skeletal_lods::lod0_to_skeletal_mesh`.
//! - Native `.upk` `AnimSequence` clip playback via `ow_assets::anim_seq::load_siren_hands_anim_sets` (per-weapon
//!   `Idle`, `Draw` equip, `Fire` / additive `ADD_Fire_Recoil`, `Reload_*`, and `Phase_Lock_Lift`),
//!   with procedural 2-bone analytical IK retained only as fallback when no native clips are loaded.
//! - 3D Gestalt weapon assembly via `ow_assets::gestalt_mesh::{assemble_gestalt_weapon, decode_gestalt_def,
//!   filter_gestalt_mesh}` (supporting both same-package and `ExternalSkeletalMesh` cross-package references).
//! - Live GPU `Master_Gun` shading via `SkinnedMaterialSpec` (`p_Masks`, `p_Pattern`, `p_Diffuse` detail channel,
//!   `MasterGunGpuParams`, tangent-space normal maps, and comic ink contours; `UNVERIFIED`).
//! - Weapon bone attachment (`R_Weapon_Bone` / `Weapon` / `R_Hand`) with `+90°` yaw alignment (mapping BL2's `-Y`
//!   barrel axis onto `+X` forward) and `Muzzle` socket world-space lookup via `anim::gpu::socket_world_affine`.

use std::cell::Cell;
use std::path::Path;

use ow_assets::anim_seq::{load_anim_set, load_siren_hands_anim_sets};
use ow_assets::animation::{AnimSet, BoundClip};
use ow_assets::gestalt_mesh::{
    AssembledGestaltMesh, DecodedGestaltDef, GestaltMeshError, GestaltPartInfo,
    GestaltSocketMapping, assemble_gestalt_weapon, decode_gestalt_def, filter_gestalt_mesh,
};
use ow_assets::skeletal::{BoneTransform, SkeletalMesh};
use ow_assets::skeletal_lods::{NativeSkeletalMesh, lod0_to_skeletal_mesh};
use ow_assets::texture::{GpuTexture, TextureAsset, read_texture, read_texture_for_gpu};
use ow_core::num::{acos_f64, atan2_f64, cos_f64, exp_f64, pow_f32, sin_f64, sqrt_f64, trunc_i32_f64};
use ow_core::units::Rotator;
use ow_core::{DetMap, ObjectPath};
use ow_defs::DefStore;
use ow_object::heap::{ObjectSpace, Origin};
use ow_package::package::Package;
use ow_package::props::{self, NoArrayTypes, PropValue};
use ow_package::schema::SchemaTyper;

use crate::anim::arms::{
    Arms, ArmsAction, ArmsLayer, CAMERA_BONE, NativeFireClip, NativeHandsClips,
    NativeHandsExtendedClips, NativeWeaponClips, WeaponSocketTransform,
    canonical_weapon_manufacturer_key, eye_anchored_viewmodel_shadow, foreground_fov_for_stance,
};
pub use crate::anim::arms::{
    FIRST_PERSON_MESH_VFOV_DEG, foreground_viewmodel_vfov_deg,
    foreground_viewmodel_vfov_deg_for_stance, viewmodel_projection_matrix,
};
use crate::anim::gpu::{
    DEFAULT_SKINNED_INK_STRENGTH, DEFAULT_SKINNED_RIM_STRENGTH, DEFAULT_SKINNED_SPECULAR_INTENSITY,
    DEFAULT_SKINNED_SPECULAR_POWER, DEFAULT_WEAPON_INK_STRENGTH, DEFAULT_WEAPON_RIM_STRENGTH,
    DEFAULT_WEAPON_SPECULAR_INTENSITY, MasterGunGpuParams, SKIN_COLOR, SkinnedMaterialInput,
    SkinnedMaterialSpec, SkinnedMesh, socket_world_affine,
};
use crate::anim::math::{
    Quat, conjugate, mul as quat_mul, normalize as quat_norm, rigid_inverse, rotate as quat_rotate,
};
use crate::anim::pose::{Local, Pose, Skeleton, Wrap};
use crate::anim::skin::skin_matrices;
use crate::anim::tree::report::HANDS_TREE;
use crate::anim::tree::{ClipLibrary, TreeDef, load_tree};
use crate::draw::pick_from;
use crate::frame::{Affine, Mat4, Placement, ToEngine, rotator_axes};
use crate::loadout::{LoadoutSlot, PlayLoadout, WeaponFamily};
use crate::material::{
    MaterialLibrary, SkinnedMaterialGpuResolved, SkinnedMaterialResolved, cap_gpu_texture_mips,
    decode_gpu_texture_capped, decode_texture, extract_master_gun_params_with_masks,
};
use crate::render::Lighting;
use crate::scene::Scene;
use crate::sim::ViewPose;
use crate::weapon::{
    ADS_FOV_LERP_PCT, ADS_IN_DURATION_S, AdsState, WeaponManufacturerFeel, WeaponOpticKind,
    infer_weapon_optic_kind, manufacturer_gun_feel_profile, zoom_fov_for_sight_and_manufacturer,
};

/// Package holding Maya's native first-person arms mesh (`Char_Siren.Hands_Siren`) and textures.
pub const SIREN_STREAMING_PACKAGE: &str = "GD_Siren_Streaming_SF.upk";
/// Export path of Maya's first-person arms `SkeletalMesh` inside `GD_Siren_Streaming_SF.upk`.
pub const SIREN_HANDS_PATH: &str = "Char_Siren.Hands_Siren";
/// Sublevel package holding the cooked Glacial opening wake-up unarmed hands clip.
pub const GLACIAL_DYNAMIC_PACKAGE: &str = "Glacial_Dynamic.upk";
/// Cooked `AnimSet` path inside `Glacial_Dynamic.upk` holding the opening unarmed wake-up hand-reach clip.
pub const GLACIAL_UNARMED_HANDS_SET: &str = "Anim_Glacial.Anim_UnarmedHands";
/// Cooked `AnimSequence` name inside [`GLACIAL_UNARMED_HANDS_SET`] (`902` frames @ `30.0` fps = `30.07` s).
pub const GLACIAL_UNARMED_INTRO_CLIP: &str = "ClaptrapIntro";
/// Candidate bone names searched in order on Maya's arms skeleton for weapon attachment (`UNVERIFIED`).
pub const WEAPON_ATTACH_BONES: [&str; 3] = ["R_Weapon_Bone", "Weapon", "R_Hand"];
/// Default steel fallback linear RGB for weapon sections whose material has no decodable diffuse (`UNVERIFIED`).
const WEAPON_FALLBACK_COLOR: [f32; 3] = [0.22, 0.24, 0.27];

/// Maximum frame delta-time step (seconds, `UNVERIFIED` dt-spike clamp) accepted by 240 Hz
/// first-person viewmodel sway and recoil/recovery springs so pause hitches never cause pops.
pub const VIEWMODEL_MAX_DT_S: f64 = 0.1;

/// Cooked class default `WillowWeapon.ViewModelRotationOriginOffset` (`docs/verification/NATIVE_WEAPON_VISUALS.md`
/// section 4: `[150.0, 0.0, 0.0]` uu).
pub const VIEW_MODEL_ROTATION_ORIGIN_OFFSET: [f32; 3] = [150.0, 0.0, 0.0];
/// Cooked class default `WillowWeapon.ViewModelRotationAmt` (`NATIVE_WEAPON_VISUALS.md` section 4).
pub const VIEW_MODEL_ROTATION_AMT: f32 = 3.0;
/// Cooked class default `WillowWeapon.ViewModelTranslationAmt` (`NATIVE_WEAPON_VISUALS.md` section 4).
pub const VIEW_MODEL_TRANSLATION_AMT: f32 = 3.0;
/// Cooked class default `WillowWeapon.LeadingSpeed` (`Startup.upk` / `NATIVE_WEAPON_VISUALS.md` section 4).
pub const VIEW_MODEL_LEADING_SPEED: f32 = 6.0;
/// Cooked `Startup.upk` `WillowWeapon` max yaw/pitch look-lead clamp in UE3 rotator units (`256 ru` = `1.40625°`).
pub const VIEW_MODEL_MAX_LEAD_RU: f32 = 256.0;
/// Cooked `Startup.upk` max viewmodel look-lead angle in radians (`256 * 2*PI / 65536` ≈ `0.02454369 rad`).
pub const VIEW_MODEL_MAX_LEAD_RAD: f32 =
    (VIEW_MODEL_MAX_LEAD_RU as f64 * (std::f64::consts::TAU / 65536.0)) as f32;
/// Cooked `Startup.upk` `WillowWeapon.LeadingZoomedScale` (`0.1` ADS sway damping floor).
pub const VIEW_MODEL_LEADING_ZOOMED_SCALE: f32 = 0.1;

/// Native viewmodel look-lead sway driven by Borderlands 2's cooked `Startup.upk` class defaults
/// (`ViewModelRotationOriginOffset = (150, 0, 0)`, `ViewModelRotationAmt = 3.0`,
/// `ViewModelTranslationAmt = 3.0`, `LeadingSpeed = 6.0`, `LeadingZoomedScale = 0.1`,
/// max lead `256 ru` = `1.40625°`; `docs/verification/NATIVE_WEAPON_VISUALS.md` section 4).
///
/// **Status (`AGENTS.md` rule 7):** The cooked constants are read from `Startup.upk`; the exact combination formula
/// was not read from native code (**UNVERIFIED** host approximation).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ViewModelSway {
    yaw_lead_rad: f64,
    pitch_lead_rad: f64,
    pub rotation_origin_offset: [f32; 3],
    pub rotation_amt: f32,
    pub translation_amt: f32,
    pub leading_speed: f32,
    /// Maximum clamped yaw lead angle in radians (`256 ru` = `1.40625°` ≈ `0.02454 rad` from `Startup.upk`).
    pub max_yaw_lead_rad: f32,
    /// Maximum clamped pitch lead angle in radians (`256 ru` = `1.40625°` ≈ `0.02454 rad` from `Startup.upk`).
    pub max_pitch_lead_rad: f32,
}

impl Default for ViewModelSway {
    fn default() -> Self {
        Self::new()
    }
}

impl ViewModelSway {
    const REST_EPS: f64 = 1e-6;

    pub const fn new() -> Self {
        Self {
            yaw_lead_rad: 0.0,
            pitch_lead_rad: 0.0,
            rotation_origin_offset: VIEW_MODEL_ROTATION_ORIGIN_OFFSET,
            rotation_amt: VIEW_MODEL_ROTATION_AMT,
            translation_amt: VIEW_MODEL_TRANSLATION_AMT,
            leading_speed: VIEW_MODEL_LEADING_SPEED,
            max_yaw_lead_rad: VIEW_MODEL_MAX_LEAD_RAD,
            max_pitch_lead_rad: VIEW_MODEL_MAX_LEAD_RAD,
        }
    }

    pub fn reset(&mut self) {
        self.yaw_lead_rad = 0.0;
        self.pitch_lead_rad = 0.0;
    }

    /// Advances viewmodel lag behind camera look deltas `(look_delta_yaw_rad, look_delta_pitch_rad)` over `dt`
    /// seconds, damped during ADS by `1.0 - 0.9 * ads_blend` (`LeadingZoomedScale = 0.1` floor from `Startup.upk`;
    /// combination formula **UNVERIFIED**). Non-finite inputs are ignored safely.
    pub fn step(
        &mut self,
        dt: f32,
        look_delta_yaw_rad: f32,
        look_delta_pitch_rad: f32,
        ads_blend: f32,
    ) {
        if !self.yaw_lead_rad.is_finite() {
            self.yaw_lead_rad = 0.0;
        }
        if !self.pitch_lead_rad.is_finite() {
            self.pitch_lead_rad = 0.0;
        }
        if !(dt.is_finite() && dt > 0.0) {
            return;
        }
        let dt_f = f64::from(dt).min(VIEWMODEL_MAX_DT_S);
        let speed = if self.leading_speed.is_finite() && self.leading_speed > 0.0 {
            f64::from(self.leading_speed)
        } else {
            f64::from(VIEW_MODEL_LEADING_SPEED)
        };
        let ads = if ads_blend.is_finite() {
            f64::from(ads_blend.clamp(0.0, 1.0))
        } else {
            0.0
        };
        let zoomed_floor = f64::from(VIEW_MODEL_LEADING_ZOOMED_SCALE);
        let ads_scale = (1.0 - (1.0 - zoomed_floor) * ads).clamp(zoomed_floor, 1.0);
        let dyaw = if look_delta_yaw_rad.is_finite() {
            f64::from(look_delta_yaw_rad).clamp(-0.5, 0.5)
        } else {
            0.0
        };
        let dpitch = if look_delta_pitch_rad.is_finite() {
            f64::from(look_delta_pitch_rad).clamp(-0.5, 0.5)
        } else {
            0.0
        };
        let max_yaw = if self.max_yaw_lead_rad.is_finite() && self.max_yaw_lead_rad > 0.0 {
            f64::from(self.max_yaw_lead_rad)
        } else {
            f64::from(VIEW_MODEL_MAX_LEAD_RAD)
        };
        let max_pitch = if self.max_pitch_lead_rad.is_finite() && self.max_pitch_lead_rad > 0.0 {
            f64::from(self.max_pitch_lead_rad)
        } else {
            f64::from(VIEW_MODEL_MAX_LEAD_RAD)
        };

        // Turning right (+yaw) lags the viewmodel slightly behind (-yaw); turning up (+pitch) lags slightly down.
        let inject_gain = 0.28 * ads_scale;
        let next_yaw = (self.yaw_lead_rad - dyaw * inject_gain).clamp(-max_yaw, max_yaw);
        let next_pitch = (self.pitch_lead_rad - dpitch * inject_gain).clamp(-max_pitch, max_pitch);

        let decay = exp_f64(-speed * dt_f);
        self.yaw_lead_rad = if next_yaw.is_finite() && (next_yaw * decay).abs() >= Self::REST_EPS {
            next_yaw * decay
        } else {
            0.0
        };
        self.pitch_lead_rad =
            if next_pitch.is_finite() && (next_pitch * decay).abs() >= Self::REST_EPS {
                next_pitch * decay
            } else {
                0.0
            };
    }

    /// Current camera-space sway `(pos_uu, [pitch, yaw, roll]_rad)` computed from `rotation_origin_offset`,
    /// `rotation_amt`, and `translation_amt` (**UNVERIFIED**).
    pub fn local_offset(&self) -> ([f32; 3], [f32; 3]) {
        if !self.yaw_lead_rad.is_finite() || !self.pitch_lead_rad.is_finite() {
            return ([0.0; 3], [0.0; 3]);
        }
        if self.yaw_lead_rad.abs() < Self::REST_EPS && self.pitch_lead_rad.abs() < Self::REST_EPS {
            return ([0.0; 3], [0.0; 3]);
        }
        let rot_scale = if self.rotation_amt.is_finite() && self.rotation_amt >= 0.0 {
            f64::from(self.rotation_amt) / f64::from(VIEW_MODEL_ROTATION_AMT)
        } else {
            1.0
        };
        let trans_scale = if self.translation_amt.is_finite() && self.translation_amt >= 0.0 {
            f64::from(self.translation_amt)
        } else {
            f64::from(VIEW_MODEL_TRANSLATION_AMT)
        };
        let pivot_x = if self.rotation_origin_offset[0].is_finite() {
            f64::from(self.rotation_origin_offset[0]).clamp(0.0, 300.0)
        } else {
            f64::from(VIEW_MODEL_ROTATION_ORIGIN_OFFSET[0])
        };
        let pivot_factor = (pivot_x / 150.0).clamp(0.0, 2.0);

        let yaw = (self.yaw_lead_rad * rot_scale).clamp(-0.18, 0.18);
        let pitch = (self.pitch_lead_rad * rot_scale).clamp(-0.15, 0.15);
        // Keep horizontal look-sway nearly level during walking/running (max ±0.015 rad ≈ ±0.86°) so turning
        // never introduces a crooked sideways tilt (UNVERIFIED host calibration).
        let roll = (self.yaw_lead_rad * 0.05 * rot_scale).clamp(-0.015, 0.015);

        // Lever-arm translation across right (Y) and up (Z) scaled by `ViewModelTranslationAmt` and pivot offset.
        let dy = (self.yaw_lead_rad * trans_scale * 8.0 * pivot_factor).clamp(-3.5, 3.5);
        let dz = (self.pitch_lead_rad * trans_scale * 6.5 * pivot_factor).clamp(-3.0, 3.0);

        ([0.0, dy as f32, dz as f32], [pitch as f32, yaw as f32, roll as f32])
    }

    pub fn is_at_rest(&self) -> bool {
        self.yaw_lead_rad == 0.0 && self.pitch_lead_rad == 0.0
    }
}

/// Scalar material parameter driven by [`FiringGlowImpulse`] (`docs/verification/NATIVE_WEAPON_VISUALS.md` section 2).
pub const GLOW_SCALE_MATERIAL_PARAM_NAME: &str = "p_EmissiveScale";
/// Default per-shot emissive glow impulse (`WeaponTypeDefinition.FiringGlowImpulse = 0.25`).
pub const FIRING_GLOW_IMPULSE: f32 = 0.25;
/// Default cap on accumulated firing glow impulse (`WeaponTypeDefinition.MaxGlowImpulseScale = 5.0`).
pub const MAX_GLOW_IMPULSE_SCALE: f32 = 5.0;
/// Default hold delay before glow impulse begins decaying, seconds (`WeaponTypeDefinition.GlowImpulseDecayDelay = 0.2`).
pub const GLOW_IMPULSE_DECAY_DELAY_S: f32 = 0.2;
/// Default linear decay rate of glow impulse per second (`WeaponTypeDefinition.GlowImpulseDecayRate = 3.5`).
pub const GLOW_IMPULSE_DECAY_RATE_PER_S: f32 = 3.5;
/// Minimum change in `FinalGlowScale` that writes `p_EmissiveScale` (`NATIVE_WEAPON_VISUALS.md` section 2: `1e-8`).
pub const GLOW_SCALE_UPDATE_EPS: f32 = 1e-8;
/// Safe upper clamp on first-person weapon `SkinnedMesh::set_emissive_scale` (**UNVERIFIED** live).
pub const WEAPON_EMISSIVE_SCALE_MAX: f32 = 16.0;

/// Sanitizes a weapon `p_EmissiveScale` multiplier to a finite value in `[0.0, WEAPON_EMISSIVE_SCALE_MAX]`,
/// falling back to baseline `1.0` for non-finite or negative inputs (**UNVERIFIED** live).
pub fn sanitize_weapon_emissive_scale(scale: f32) -> f32 {
    if scale.is_finite() && scale >= 0.0 {
        scale.clamp(0.0, WEAPON_EMISSIVE_SCALE_MAX)
    } else {
        1.0
    }
}

/// Borderlands 2 per-weapon firing glow impulse (`docs/verification/NATIVE_WEAPON_VISUALS.md` section 2):
/// - Each shot adds `firing_glow_impulse` (`+0.25`), capped at `max_glow_impulse_scale` (`5.0`), and resets the
///   decay hold timer to `decay_delay_s` (`0.2 s`).
/// - Each tick, once the hold delay has elapsed, `glow_impulse_scale` decays linearly by `decay_rate_per_s * dt`
///   (`3.5 / s`, floor `0.0`), and `p_EmissiveScale = base_glow_scale * (1.0 + glow_impulse_scale)`.
///
/// **Status (`AGENTS.md` rule 7):** Read from native `Borderlands2.exe` code (`NATIVE_WEAPON_VISUALS.md` section 2);
/// host application onto skinned weapon materials is **UNVERIFIED** in the running game.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FiringGlowImpulse {
    pub base_glow_scale: f32,
    pub final_glow_scale: f32,
    pub glow_impulse_scale: f32,
    pub decay_delay_remaining_s: f32,
    pub firing_glow_impulse: f32,
    pub max_glow_impulse_scale: f32,
    pub decay_delay_s: f32,
    pub decay_rate_per_s: f32,
}

impl Default for FiringGlowImpulse {
    fn default() -> Self {
        Self::new(1.0)
    }
}

impl FiringGlowImpulse {
    /// Creates a resting [`FiringGlowImpulse`] with `base_glow_scale` and Borderlands 2 class defaults
    /// (`+0.25` per shot, cap `5.0`, `0.2 s` delay, `3.5 / s` decay).
    pub fn new(base_glow_scale: f32) -> Self {
        let base = if base_glow_scale.is_finite() && base_glow_scale >= 0.0 {
            base_glow_scale
        } else {
            1.0
        };
        Self {
            base_glow_scale: base,
            final_glow_scale: base,
            glow_impulse_scale: 0.0,
            decay_delay_remaining_s: 0.0,
            firing_glow_impulse: FIRING_GLOW_IMPULSE,
            max_glow_impulse_scale: MAX_GLOW_IMPULSE_SCALE,
            decay_delay_s: GLOW_IMPULSE_DECAY_DELAY_S,
            decay_rate_per_s: GLOW_IMPULSE_DECAY_RATE_PER_S,
        }
    }

    /// Creates a manufacturer-tuned [`FiringGlowImpulse`] so Maliwan elemental weapons emit a
    /// richer charge/glow ramp (`+0.45` per shot, cap `6.0`, slower glowing decay `2.2 / s`) while
    /// preserving BL2 defaults for other manufacturers (`UNVERIFIED` host presentation tuning).
    pub fn for_manufacturer(manufacturer: Option<&str>, base_glow_scale: f32) -> Self {
        let mut glow = Self::new(base_glow_scale);
        let mfr = WeaponManufacturerFeel::from_name(manufacturer);
        let profile = manufacturer_gun_feel_profile(mfr, WeaponFamily::Pistol);
        glow.firing_glow_impulse = profile.emissive_charge_per_shot;
        glow.max_glow_impulse_scale = profile.max_emissive_charge;
        if mfr == WeaponManufacturerFeel::Maliwan {
            glow.decay_delay_s = 0.28;
            glow.decay_rate_per_s = 2.2;
        }
        glow
    }

    /// Adds one shot's `FiringGlowImpulse` (`+0.25`, capped at `MaxGlowImpulseScale = 5.0`) and resets the hold
    /// timer to `GlowImpulseDecayDelay` (`0.2 s`).
    pub fn on_shot(&mut self) {
        let step = if self.firing_glow_impulse.is_finite() && self.firing_glow_impulse > 0.0 {
            self.firing_glow_impulse
        } else {
            0.0
        };
        let cap = if self.max_glow_impulse_scale.is_finite() && self.max_glow_impulse_scale >= 0.0 {
            self.max_glow_impulse_scale
        } else {
            MAX_GLOW_IMPULSE_SCALE
        };
        let cur = if self.glow_impulse_scale.is_finite() && self.glow_impulse_scale >= 0.0 {
            self.glow_impulse_scale
        } else {
            0.0
        };
        self.glow_impulse_scale = (cur + step).min(cap);
        self.decay_delay_remaining_s = if self.decay_delay_s.is_finite() && self.decay_delay_s >= 0.0
        {
            self.decay_delay_s
        } else {
            0.0
        };
        self.final_glow_scale = self.compute_final_scale();
    }

    /// Advances the decay delay and linear decay over `dt` seconds. Returns `Some(new_p_emissive_scale)` whenever
    /// `final_glow_scale` changed by at least `1e-8`, else `None`.
    pub fn tick(&mut self, dt: f32) -> Option<f32> {
        if !(dt.is_finite() && dt > 0.0) {
            return None;
        }
        if !self.glow_impulse_scale.is_finite() || self.glow_impulse_scale < 0.0 {
            self.glow_impulse_scale = 0.0;
        }
        if !self.decay_delay_remaining_s.is_finite() || self.decay_delay_remaining_s < 0.0 {
            self.decay_delay_remaining_s = 0.0;
        }
        if self.glow_impulse_scale > 0.0 {
            let decay_dt = if self.decay_delay_remaining_s > 0.0 {
                if dt <= self.decay_delay_remaining_s {
                    self.decay_delay_remaining_s -= dt;
                    0.0
                } else {
                    let rem = dt - self.decay_delay_remaining_s;
                    self.decay_delay_remaining_s = 0.0;
                    rem
                }
            } else {
                dt
            };
            if decay_dt > 0.0 {
                let rate = if self.decay_rate_per_s.is_finite() && self.decay_rate_per_s >= 0.0 {
                    self.decay_rate_per_s
                } else {
                    0.0
                };
                self.glow_impulse_scale = (self.glow_impulse_scale - rate * decay_dt).max(0.0);
            }
        } else {
            self.glow_impulse_scale = 0.0;
            self.decay_delay_remaining_s = 0.0;
        }
        let next = self.compute_final_scale();
        if !self.final_glow_scale.is_finite()
            || (next - self.final_glow_scale).abs() >= GLOW_SCALE_UPDATE_EPS
        {
            self.final_glow_scale = next;
            Some(next)
        } else {
            None
        }
    }

    /// Current `p_EmissiveScale = BaseGlowScale * (1.0 + GlowImpulseScale)`.
    pub fn emissive_scale(&self) -> f32 {
        if self.final_glow_scale.is_finite() && self.final_glow_scale >= 0.0 {
            self.final_glow_scale
        } else {
            self.compute_final_scale()
        }
    }

    /// Resets the firing glow impulse back to `base_glow_scale` (e.g. on weapon equip/switch).
    pub fn reset(&mut self) {
        self.glow_impulse_scale = 0.0;
        self.decay_delay_remaining_s = 0.0;
        self.final_glow_scale = self.compute_final_scale();
    }

    fn compute_final_scale(&self) -> f32 {
        let base = if self.base_glow_scale.is_finite() && self.base_glow_scale >= 0.0 {
            self.base_glow_scale
        } else {
            1.0
        };
        let imp = if self.glow_impulse_scale.is_finite() && self.glow_impulse_scale >= 0.0 {
            self.glow_impulse_scale
        } else {
            0.0
        };
        base * (1.0 + imp)
    }
}

/// Summary diagnostics for Maya's natively loaded first-person arms.
#[non_exhaustive]
#[derive(Debug, Clone, Default)]
pub struct NativeArmsReport {
    pub source: String,
    pub bones: usize,
    pub vertices: usize,
    pub triangles: usize,
    pub materials: usize,
    pub diffuse_textures: usize,
    pub normal_textures: usize,
    pub procedural_pose: bool,
    pub native_anim_sets: usize,
    pub native_sequences: usize,
    pub has_phaselock_lift: bool,
    pub has_phaselock_fail: bool,
}

/// Summary diagnostics for one assembled 3D Gestalt weapon slot.
#[non_exhaustive]
#[derive(Debug, Clone, Default)]
pub struct WeaponVisualReport {
    pub slot_index: usize,
    pub title: String,
    pub weapon_type: String,
    pub vertices: usize,
    pub triangles: usize,
    pub sections: usize,
    pub materials: usize,
    pub diffuse_textures: usize,
    pub normal_textures: usize,
    pub master_gun_sections: usize,
    pub masks_textures: usize,
    pub pattern_textures: usize,
    pub has_muzzle_socket: bool,
    pub note: Option<String>,
}

fn is_stub_path(path: &str) -> bool {
    path.to_ascii_lowercase().contains("common_textures.stub.")
}

fn sanitize_rgb(rgb: [f32; 3], fallback: [f32; 3]) -> [f32; 3] {
    if rgb.iter().all(|c| c.is_finite() && *c >= 0.0) {
        [rgb[0].min(4.0), rgb[1].min(4.0), rgb[2].min(4.0)]
    } else {
        fallback
    }
}

/// Decodes a `Texture2D` either through the scene/library `decode_texture` or directly from `fallback_pkg` when
/// the texture lives in a streaming package not mounted by the level (e.g. `GD_Siren_Streaming_SF.upk`).
fn decode_texture_with_pkg_fallback(
    defs: &DefStore,
    scene: &Scene,
    library: &MaterialLibrary,
    path: &str,
    fallback_pkg: Option<&Package>,
) -> Option<TextureAsset> {
    if is_stub_path(path) {
        return None;
    }
    if let Ok(tex) = decode_texture(defs, scene, library, path) {
        return Some(tex);
    }
    let pkg = fallback_pkg?;
    let short = path.rsplit_once(':').map_or(path, |(_, tail)| tail);
    let leaf = short.rsplit('.').next().unwrap_or(short);
    for idx in 1..=pkg.exports.len() {
        let Ok(exp) = i32::try_from(idx) else { break };
        let Ok(obj) = pkg.object(exp) else { continue };
        if obj.class == 0 {
            continue;
        }
        let Ok(cls) = pkg.path_of(obj.class) else { continue };
        if !cls.ends_with("Texture2D") {
            continue;
        }
        let Ok(exp_path) = pkg.path_of(exp) else { continue };
        let exp_leaf = exp_path.rsplit('.').next().unwrap_or(&exp_path);
        if exp_path.eq_ignore_ascii_case(short) || exp_leaf.eq_ignore_ascii_case(leaf) {
            if let Ok(tex) = read_texture(pkg, exp, 4, &NoArrayTypes, &scene.assets.tfc_root) {
                return Some(tex);
            }
        }
    }
    None
}

/// Picks the first decodable non-stub `TextureAsset` from `candidates`.
fn pick_decoded_texture(
    candidates: &[crate::draw::DiffuseCandidate],
    defs: &DefStore,
    scene: &Scene,
    library: &MaterialLibrary,
    fallback_pkg: Option<&Package>,
) -> Option<TextureAsset> {
    let non_stub: Vec<_> = candidates.iter().filter(|c| !c.stub && !is_stub_path(&c.path)).cloned().collect();
    if non_stub.is_empty() {
        return None;
    }
    let mut failed: Vec<String> = Vec::new();
    loop {
        let pick = pick_from(&non_stub, &|p| !failed.iter().any(|f| f == p))?;
        let path = pick.path.clone();
        if let Some(tex) = decode_texture_with_pkg_fallback(defs, scene, library, &path, fallback_pkg) {
            return Some(tex);
        }
        failed.push(path);
    }
}

/// Decodes a `Texture2D` into native GPU-ready [`GpuTexture`] form (BC1/BC3 compressed blocks with zero CPU
/// decompression, or RGBA8) either through `decode_gpu_texture_capped` (which automatically applies `DLC/Mancana`
/// Ultra HD `Remaster_*` overlays and multi-root DLC TFC discovery) or directly from `fallback_pkg`.
fn decode_gpu_texture_with_pkg_fallback(
    defs: &DefStore,
    scene: &Scene,
    library: &MaterialLibrary,
    path: &str,
    fallback_pkg: Option<&Package>,
    max_mip_dim: Option<u32>,
) -> Option<GpuTexture> {
    if is_stub_path(path) {
        return None;
    }
    if let Ok(tex) = decode_gpu_texture_capped(defs, scene, library, path, max_mip_dim) {
        return Some(tex);
    }
    let pkg = fallback_pkg?;
    let short = path.rsplit_once(':').map_or(path, |(_, tail)| tail);
    let leaf = short.rsplit('.').next().unwrap_or(short);
    let mut leaf_fallback: Option<i32> = None;
    let mut exact: Option<i32> = None;
    for idx in 1..=pkg.exports.len() {
        let Ok(exp) = i32::try_from(idx) else { break };
        let Ok(obj) = pkg.object(exp) else { continue };
        if obj.class == 0 {
            continue;
        }
        let Ok(cls) = pkg.path_of(obj.class) else { continue };
        if !cls.ends_with("Texture2D") {
            continue;
        }
        let Ok(exp_path) = pkg.path_of(exp) else { continue };
        if exp_path.eq_ignore_ascii_case(short) {
            exact = Some(exp);
            break;
        }
        let exp_leaf = exp_path.rsplit('.').next().unwrap_or(&exp_path);
        if leaf_fallback.is_none() && exp_leaf.eq_ignore_ascii_case(leaf) {
            leaf_fallback = Some(exp);
        }
    }
    let exp = exact.or(leaf_fallback)?;
    let tex = read_texture_for_gpu(pkg, exp, 4, &NoArrayTypes, &scene.assets.tfc_root).ok()?;
    let capped = match max_mip_dim.filter(|&d| d > 0) {
        Some(cap) => cap_gpu_texture_mips(tex, cap),
        None => tex,
    };
    Some(capped)
}

/// Picks the first decodable non-stub native GPU [`GpuTexture`] from `candidates`.
fn pick_decoded_gpu_texture(
    candidates: &[crate::draw::DiffuseCandidate],
    defs: &DefStore,
    scene: &Scene,
    library: &MaterialLibrary,
    fallback_pkg: Option<&Package>,
    max_mip_dim: Option<u32>,
) -> Option<GpuTexture> {
    let non_stub: Vec<_> = candidates.iter().filter(|c| !c.stub && !is_stub_path(&c.path)).cloned().collect();
    if non_stub.is_empty() {
        return None;
    }
    let mut failed: Vec<String> = Vec::new();
    loop {
        let pick = pick_from(&non_stub, &|p| !failed.iter().any(|f| f == p))?;
        let path = pick.path.clone();
        if let Some(tex) = decode_gpu_texture_with_pkg_fallback(
            defs,
            scene,
            library,
            &path,
            fallback_pkg,
            max_mip_dim,
        ) {
            return Some(tex);
        }
        failed.push(path);
    }
}

fn detail_channel_for_family(family: WeaponFamily) -> u32 {
    // Matches tools/render_weapon_previews.py DETAIL_CHANNELS (UNVERIFIED host approximation).
    match family {
        WeaponFamily::Pistol => 2,
        WeaponFamily::Shotgun => 1,
        WeaponFamily::Launcher => 0,
        WeaponFamily::AssaultRifle => 0,
        WeaponFamily::Smg => 1,
        WeaponFamily::SniperRifle => 2,
    }
}

/// Extracts optional specular intensity and power scalar overrides from a resolved `MIC` scalar list
/// (`p_SpecularIntensity` / `p_SpecIntensity` / `p_SpecScale` and `p_SpecPower` / `p_SpecularPower` / `p_Gloss`;
/// **UNVERIFIED** host approximation).
fn extract_specular_scalars(scalars: &[(String, f32)]) -> (Option<f32>, Option<f32>) {
    let find = |keys: &[&str], lo: f32, hi: f32| -> Option<f32> {
        for &key in keys {
            if let Some((_, v)) = scalars
                .iter()
                .rev()
                .find(|(n, _)| n.eq_ignore_ascii_case(key))
                && v.is_finite()
                && *v >= 0.0
            {
                return Some(v.clamp(lo, hi));
            }
        }
        None
    };
    let intensity = find(
        &["p_specularintensity", "p_specintensity", "p_specscale", "p_specstrength"],
        0.0,
        2.0,
    );
    let power = find(&["p_specpower", "p_specularpower", "p_gloss"], 2.0, 128.0);
    (intensity, power)
}

/// Pure helper assembling a live GPU [`SkinnedMaterialSpec`] from a resolved [`SkinnedMaterialResolved`] and its
/// decoded texture slots, wiring `Master_Gun` GPU parameters (`p_WeapClassSelect` static component mask with
/// `weapon_family` fallback for `detail_channel`), `p_Masks`, `p_Pattern`, `p_Decal`, `P_SimpleReflect`, installed
/// texture address modes, tangent-space normal maps, calibrated specular/Fresnel/rim parameters, and safe emissive
/// clamping (**UNVERIFIED**).
pub fn compose_skinned_material_spec(
    resolved: &SkinnedMaterialResolved,
    weapon_family: Option<WeaponFamily>,
    fallback_color: [f32; 3],
    diffuse: Option<TextureAsset>,
    normal: Option<TextureAsset>,
    emissive: Option<TextureAsset>,
    masks: Option<TextureAsset>,
    pattern: Option<TextureAsset>,
) -> SkinnedMaterialSpec {
    compose_skinned_material_spec_full(
        resolved,
        weapon_family,
        fallback_color,
        diffuse,
        normal,
        emissive,
        masks,
        pattern,
        resolved.decal_texture.clone(),
        resolved.reflect_texture.clone(),
    )
}

/// Full [`compose_skinned_material_spec`] accepting explicit decoded `decal` (`p_Decal`) and `reflect`
/// (`P_SimpleReflect`) textures (**UNVERIFIED**).
#[allow(clippy::too_many_arguments)]
pub fn compose_skinned_material_spec_full(
    resolved: &SkinnedMaterialResolved,
    weapon_family: Option<WeaponFamily>,
    fallback_color: [f32; 3],
    diffuse: Option<TextureAsset>,
    normal: Option<TextureAsset>,
    emissive: Option<TextureAsset>,
    masks: Option<TextureAsset>,
    pattern: Option<TextureAsset>,
    decal: Option<TextureAsset>,
    reflect: Option<TextureAsset>,
) -> SkinnedMaterialSpec {
    compose_skinned_material_spec_inner(
        resolved,
        weapon_family,
        false,
        fallback_color,
        diffuse,
        normal,
        emissive,
        masks,
        pattern,
        decal,
        reflect,
    )
}

/// Composes a live GPU [`SkinnedMaterialSpec`] for a non-weapon gear material (`Master_ShieldGrenade`,
/// `Master_ClassMod_02`, `Mat_ItemArtifact`, etc.), enabling [`MasterGunGpuParams`] when present without
/// requiring a [`WeaponFamily`] (**UNVERIFIED**).
#[allow(clippy::too_many_arguments)]
pub fn compose_gear_material_spec_full(
    resolved: &SkinnedMaterialResolved,
    fallback_color: [f32; 3],
    diffuse: Option<TextureAsset>,
    normal: Option<TextureAsset>,
    emissive: Option<TextureAsset>,
    masks: Option<TextureAsset>,
    pattern: Option<TextureAsset>,
    decal: Option<TextureAsset>,
    reflect: Option<TextureAsset>,
) -> SkinnedMaterialSpec {
    compose_skinned_material_spec_inner(
        resolved,
        None,
        true,
        fallback_color,
        diffuse,
        normal,
        emissive,
        masks,
        pattern,
        decal,
        reflect,
    )
}

#[allow(clippy::too_many_arguments)]
fn compose_skinned_material_spec_inner(
    resolved: &SkinnedMaterialResolved,
    weapon_family: Option<WeaponFamily>,
    allow_non_weapon_master_gun: bool,
    fallback_color: [f32; 3],
    diffuse: Option<TextureAsset>,
    normal: Option<TextureAsset>,
    emissive: Option<TextureAsset>,
    masks: Option<TextureAsset>,
    pattern: Option<TextureAsset>,
    decal: Option<TextureAsset>,
    reflect: Option<TextureAsset>,
) -> SkinnedMaterialSpec {
    let master_gun = if let Some(fam) = weapon_family {
        resolved.master_gun_params.map(|mut mg| {
            // Honour decoded `p_WeapClassSelect` static component mask (0/1/2); fall back to family table only if absent.
            if mg.detail_channel >= 3 {
                mg.detail_channel = detail_channel_for_family(fam);
            }
            mg.sanitized()
        })
    } else if allow_non_weapon_master_gun {
        resolved.master_gun_params.map(MasterGunGpuParams::sanitized)
    } else {
        None
    };

    let diffuse_tint = if master_gun.is_some() {
        // Live GPU Master_Gun shader folds manufacturer colours from MasterGunGpuParams.
        [1.0, 1.0, 1.0]
    } else {
        sanitize_rgb(resolved.diffuse_tint, [1.0, 1.0, 1.0])
    };
    let emissive_color = if emissive.is_some() {
        sanitize_rgb(resolved.emissive_color, [0.0, 0.0, 0.0])
    } else {
        [0.0, 0.0, 0.0]
    };
    let color_fallback = resolved
        .constant_color
        .map(|c| sanitize_rgb(c, fallback_color))
        .unwrap_or(fallback_color);

    let base = SkinnedMaterialInput {
        diffuse,
        normal,
        emissive,
        diffuse_tint,
        emissive_color,
        color_fallback,
        alpha_clip: resolved.alpha_clip,
    };

    let (spec_intensity_override, spec_power_override) = extract_specular_scalars(&resolved.scalars);
    if let Some(mut mg) = master_gun {
        // Metallic gun receivers/barrels and painted BL2 gear gleam cleanly with Fresnel + Blinn-Phong driven by MIC params.
        let spec_intensity = spec_intensity_override.unwrap_or(DEFAULT_WEAPON_SPECULAR_INTENSITY);
        let spec_power = spec_power_override.unwrap_or(mg.spec_power);
        mg.spec_power = spec_power;
        let metallic = (0.45 + 0.40 * mg.reflect_color_scale).clamp(0.0, 1.0);
        base.with_masks(masks)
            .with_pattern(pattern)
            .with_decal(decal)
            .with_reflect(reflect)
            .with_pattern_address(resolved.pattern_address)
            .with_decal_address(resolved.decal_address)
            .with_master_gun(Some(mg))
            .with_ink_strength(DEFAULT_WEAPON_INK_STRENGTH)
            .with_specular_intensity(spec_intensity)
            .with_specular_power(spec_power)
            .with_metallic(metallic)
            .with_rim_strength(DEFAULT_WEAPON_RIM_STRENGTH)
    } else if weapon_family.is_some() || allow_non_weapon_master_gun {
        // Non-Master_Gun weapon sections (scopes, sights, rail housings) and non-MIC gear (Relics): crisp sheen.
        let spec_intensity = spec_intensity_override.unwrap_or(0.40);
        let spec_power = spec_power_override.unwrap_or(34.0);
        base.into_spec()
            .with_ink_strength(DEFAULT_WEAPON_INK_STRENGTH)
            .with_specular_intensity(spec_intensity)
            .with_specular_power(spec_power)
            .with_metallic(0.50)
            .with_rim_strength(DEFAULT_WEAPON_RIM_STRENGTH)
    } else {
        // Maya's Siren arms/gloves and organic NPC meshes: soft satin specular (never plastic) + BL2 comic rim.
        base.into_spec()
            .with_ink_strength(DEFAULT_SKINNED_INK_STRENGTH)
            .with_specular_intensity(DEFAULT_SKINNED_SPECULAR_INTENSITY)
            .with_specular_power(DEFAULT_SKINNED_SPECULAR_POWER)
            .with_metallic(0.0)
            .with_rim_strength(DEFAULT_SKINNED_RIM_STRENGTH)
    }
}

/// Composes a live GPU [`SkinnedMaterialSpec`] using native GPU-ready [`GpuTexture`] slots (preserving raw
/// BC1/BC3 blocks from base or `DLC/Mancana` Ultra HD textures with zero CPU decompression; **UNVERIFIED**).
#[allow(clippy::too_many_arguments)]
pub fn compose_skinned_material_spec_gpu(
    resolved: &SkinnedMaterialResolved,
    weapon_family: Option<WeaponFamily>,
    fallback_color: [f32; 3],
    diffuse: Option<GpuTexture>,
    normal: Option<GpuTexture>,
    emissive: Option<GpuTexture>,
    masks: Option<GpuTexture>,
    pattern: Option<GpuTexture>,
    decal: Option<GpuTexture>,
    reflect: Option<GpuTexture>,
) -> SkinnedMaterialSpec {
    compose_skinned_material_spec_gpu_inner(
        resolved,
        weapon_family,
        false,
        fallback_color,
        diffuse,
        normal,
        emissive,
        masks,
        pattern,
        decal,
        reflect,
    )
}

/// Composes a live GPU [`SkinnedMaterialSpec`] for a non-weapon gear material (`Master_ShieldGrenade`,
/// `Master_ClassMod_02`, `Mat_ItemArtifact`, etc.) using native GPU-ready [`GpuTexture`] slots (**UNVERIFIED**).
#[allow(clippy::too_many_arguments)]
pub fn compose_gear_material_spec_gpu(
    resolved: &SkinnedMaterialResolved,
    fallback_color: [f32; 3],
    diffuse: Option<GpuTexture>,
    normal: Option<GpuTexture>,
    emissive: Option<GpuTexture>,
    masks: Option<GpuTexture>,
    pattern: Option<GpuTexture>,
    decal: Option<GpuTexture>,
    reflect: Option<GpuTexture>,
) -> SkinnedMaterialSpec {
    compose_skinned_material_spec_gpu_inner(
        resolved,
        None,
        true,
        fallback_color,
        diffuse,
        normal,
        emissive,
        masks,
        pattern,
        decal,
        reflect,
    )
}

#[allow(clippy::too_many_arguments)]
fn compose_skinned_material_spec_gpu_inner(
    resolved: &SkinnedMaterialResolved,
    weapon_family: Option<WeaponFamily>,
    allow_non_weapon_master_gun: bool,
    fallback_color: [f32; 3],
    diffuse: Option<GpuTexture>,
    normal: Option<GpuTexture>,
    emissive: Option<GpuTexture>,
    masks: Option<GpuTexture>,
    pattern: Option<GpuTexture>,
    decal: Option<GpuTexture>,
    reflect: Option<GpuTexture>,
) -> SkinnedMaterialSpec {
    let master_gun = if let Some(fam) = weapon_family {
        resolved.master_gun_params.map(|mut mg| {
            // Honour decoded `p_WeapClassSelect` static component mask (0/1/2); fall back to family table only if absent.
            if mg.detail_channel >= 3 {
                mg.detail_channel = detail_channel_for_family(fam);
            }
            mg.sanitized()
        })
    } else if allow_non_weapon_master_gun {
        resolved.master_gun_params.map(MasterGunGpuParams::sanitized)
    } else {
        None
    };

    let diffuse_tint = if master_gun.is_some() {
        [1.0, 1.0, 1.0]
    } else {
        sanitize_rgb(resolved.diffuse_tint, [1.0, 1.0, 1.0])
    };
    let emissive_color = if emissive.is_some() {
        sanitize_rgb(resolved.emissive_color, [0.0, 0.0, 0.0])
    } else {
        [0.0, 0.0, 0.0]
    };
    let color_fallback = resolved
        .constant_color
        .map(|c| sanitize_rgb(c, fallback_color))
        .unwrap_or(fallback_color);

    let base_spec = SkinnedMaterialInput {
        diffuse: None,
        normal: None,
        emissive: None,
        diffuse_tint,
        emissive_color,
        color_fallback,
        alpha_clip: resolved.alpha_clip,
    }
    .into_spec()
    .with_gpu_diffuse(diffuse)
    .with_gpu_normal(normal)
    .with_gpu_emissive(emissive);

    let (spec_intensity_override, spec_power_override) = extract_specular_scalars(&resolved.scalars);
    if let Some(mut mg) = master_gun {
        let spec_intensity = spec_intensity_override.unwrap_or(DEFAULT_WEAPON_SPECULAR_INTENSITY);
        let spec_power = spec_power_override.unwrap_or(mg.spec_power);
        mg.spec_power = spec_power;
        let metallic = (0.45 + 0.40 * mg.reflect_color_scale).clamp(0.0, 1.0);
        base_spec
            .with_gpu_masks(masks)
            .with_gpu_pattern(pattern)
            .with_gpu_decal(decal)
            .with_gpu_reflect(reflect)
            .with_pattern_address(resolved.pattern_address)
            .with_decal_address(resolved.decal_address)
            .with_master_gun(Some(mg))
            .with_ink_strength(DEFAULT_WEAPON_INK_STRENGTH)
            .with_specular_intensity(spec_intensity)
            .with_specular_power(spec_power)
            .with_metallic(metallic)
            .with_rim_strength(DEFAULT_WEAPON_RIM_STRENGTH)
    } else if weapon_family.is_some() || allow_non_weapon_master_gun {
        let spec_intensity = spec_intensity_override.unwrap_or(0.40);
        let spec_power = spec_power_override.unwrap_or(34.0);
        base_spec
            .with_ink_strength(DEFAULT_WEAPON_INK_STRENGTH)
            .with_specular_intensity(spec_intensity)
            .with_specular_power(spec_power)
            .with_metallic(0.50)
            .with_rim_strength(DEFAULT_WEAPON_RIM_STRENGTH)
    } else {
        base_spec
            .with_ink_strength(DEFAULT_SKINNED_INK_STRENGTH)
            .with_specular_intensity(DEFAULT_SKINNED_SPECULAR_INTENSITY)
            .with_specular_power(DEFAULT_SKINNED_SPECULAR_POWER)
            .with_metallic(0.0)
            .with_rim_strength(DEFAULT_SKINNED_RIM_STRENGTH)
    }
}

/// Applies per-part `MaterialVectorParameterValues` overrides (walked in `WEAPON_ALL_PARTS` order, later part
/// wins, case-insensitive) onto `resolved.vectors` and re-extracts `resolved.master_gun_params` so elemental
/// `p_EmissiveColor` and other part-level vector parameters flow into `MasterGunGpuParams`
/// (`docs/verification/NATIVE_WEAPON_VISUALS.md` section 1, **UNVERIFIED**).
pub fn apply_part_vector_overrides(
    resolved: &mut SkinnedMaterialResolved,
    overrides: &[(String, [f32; 4])],
) {
    if overrides.is_empty() {
        return;
    }
    let mut changed = false;
    for (name, value) in overrides {
        let trimmed = name.trim();
        if trimmed.is_empty()
            || trimmed.eq_ignore_ascii_case("None")
            || !value.iter().all(|c| c.is_finite())
        {
            continue;
        }
        if let Some(existing) = resolved
            .vectors
            .iter_mut()
            .find(|(n, _)| n.eq_ignore_ascii_case(trimmed))
        {
            existing.1 = *value;
        } else {
            resolved.vectors.push((trimmed.to_string(), *value));
        }
        changed = true;
    }
    if changed {
        resolved.master_gun_params = extract_master_gun_params_with_masks(
            resolved.base.as_deref(),
            &resolved.named_textures,
            &resolved.scalars,
            &resolved.vectors,
            &resolved.static_component_masks,
            resolved.emissive_color,
        );
    }
}

/// Returns whether section `section_index` of an assembled Gestalt weapon should receive the weapon's rolled
/// `Master_Gun` skin material (`slot.skin_material_path`) instead of keeping `mesh_material_path` (**UNVERIFIED**).
///
/// Section 0, null/`"None"` slots, and secondary sections whose default mesh material is itself a `Master_Gun`
/// body/part material (such as `GestaltDef_Pistol`'s section 1) receive the rolled skin; non-`Master_Gun` sections
/// (glass, scope lenses, holographic reticles) keep their own material.
pub fn should_apply_weapon_skin_to_section(
    section_index: usize,
    mesh_material_path: &str,
    mesh_material_is_master_gun: bool,
) -> bool {
    section_index == 0
        || mesh_material_path.is_empty()
        || mesh_material_path.eq_ignore_ascii_case("None")
        || mesh_material_is_master_gun
}

/// Builds a live GPU [`SkinnedMaterialSpec`] for one material path, strictly excluding `Common_Textures.Stub.*`,
/// applying optional per-part `MaterialVectorParameterValues` overrides, resolving native GPU `BC1/BC3` textures
/// (with automatic `DLC/Mancana` Ultra HD `Remaster_*` overlay via
/// [`MaterialLibrary::resolve_skinned_material_gpu_with_mip_cap`]), and passing full `Master_Gun` GPU shader
/// parameters + `p_Masks` + `p_Pattern` + `p_Decal` + `P_SimpleReflect` + `p_Diffuse` detail atlas + normal map
/// directly to `SkinnedMesh::new_with_specs` (**UNVERIFIED**).
#[allow(clippy::too_many_arguments)]
fn build_skinned_material_spec(
    mat_path: &str,
    weapon_family: Option<WeaponFamily>,
    part_vector_overrides: &[(String, [f32; 4])],
    fallback_color: [f32; 3],
    defs: &mut DefStore,
    space: &mut ObjectSpace,
    scene: &Scene,
    library: &mut MaterialLibrary,
    fallback_pkg: Option<&Package>,
) -> SkinnedMaterialSpec {
    if mat_path.is_empty() || mat_path.eq_ignore_ascii_case("None") {
        return SkinnedMaterialSpec::flat(fallback_color);
    }
    let max_mip_dim = library.max_decode_mip_dim();
    let mut resolved =
        library.resolve_skinned_material_gpu_with_mip_cap(defs, space, scene, mat_path, max_mip_dim);
    apply_part_vector_overrides(&mut resolved.material, part_vector_overrides);
    build_skinned_material_spec_gpu_from_resolved_inner(
        &resolved,
        weapon_family,
        false,
        fallback_color,
        defs,
        scene,
        library,
        fallback_pkg,
        max_mip_dim,
    )
}

/// Builds a live GPU [`SkinnedMaterialSpec`] from an already-resolved native-GPU non-weapon gear material
/// (`Master_ShieldGrenade`, `Master_ClassMod_02`, `Mat_ItemArtifact`, etc.), keeping BC1/BC3 textures native
/// with zero CPU decompression and enabling [`MasterGunGpuParams`] without gating on [`WeaponFamily`]
/// (**UNVERIFIED**).
#[allow(clippy::too_many_arguments)]
pub fn build_gear_skinned_material_spec_gpu_from_resolved(
    resolved: &SkinnedMaterialGpuResolved,
    fallback_color: [f32; 3],
    defs: &DefStore,
    scene: &Scene,
    library: &MaterialLibrary,
    fallback_pkg: Option<&Package>,
    max_mip_dim: Option<u32>,
) -> SkinnedMaterialSpec {
    build_skinned_material_spec_gpu_from_resolved_inner(
        resolved,
        None,
        true,
        fallback_color,
        defs,
        scene,
        library,
        fallback_pkg,
        max_mip_dim,
    )
}

#[allow(clippy::too_many_arguments)]
fn build_skinned_material_spec_gpu_from_resolved_inner(
    gpu_resolved: &SkinnedMaterialGpuResolved,
    weapon_family: Option<WeaponFamily>,
    allow_non_weapon_master_gun: bool,
    fallback_color: [f32; 3],
    defs: &DefStore,
    scene: &Scene,
    library: &MaterialLibrary,
    fallback_pkg: Option<&Package>,
    max_mip_dim: Option<u32>,
) -> SkinnedMaterialSpec {
    let resolved = &gpu_resolved.material;
    let is_live_master_gun =
        (weapon_family.is_some() || allow_non_weapon_master_gun) && resolved.master_gun_params.is_some();

    let diffuse = if is_live_master_gun {
        resolved
            .named_texture("p_diffuse")
            .and_then(|p| {
                decode_gpu_texture_with_pkg_fallback(defs, scene, library, p, fallback_pkg, max_mip_dim)
            })
            .or_else(|| {
                pick_decoded_gpu_texture(
                    &resolved.diffuse,
                    defs,
                    scene,
                    library,
                    fallback_pkg,
                    max_mip_dim,
                )
            })
    } else {
        pick_decoded_gpu_texture(
            &resolved.diffuse,
            defs,
            scene,
            library,
            fallback_pkg,
            max_mip_dim,
        )
    };

    let normal = gpu_resolved
        .normal_texture
        .clone()
        .or_else(|| {
            pick_decoded_gpu_texture(
                &resolved.normal,
                defs,
                scene,
                library,
                fallback_pkg,
                max_mip_dim,
            )
        })
        .or_else(|| {
            for key in [
                "p_normalscopesemissive",
                "p_normal",
                "p_normalmap",
                "p_nrm",
                "p_detailnormal",
                "normal",
            ] {
                if let Some(p) = resolved.named_texture(key)
                    && let Some(tex) = decode_gpu_texture_with_pkg_fallback(
                        defs,
                        scene,
                        library,
                        p,
                        fallback_pkg,
                        max_mip_dim,
                    )
                {
                    return Some(tex);
                }
            }
            None
        });
    let emissive = pick_decoded_gpu_texture(
        &resolved.emissive,
        defs,
        scene,
        library,
        fallback_pkg,
        max_mip_dim,
    );

    let masks = if is_live_master_gun {
        gpu_resolved.masks_texture.clone().or_else(|| {
            for key in ["p_masks", "masks", "p_mask", "mask_map"] {
                if let Some(p) = resolved.named_texture(key)
                    && let Some(tex) = decode_gpu_texture_with_pkg_fallback(
                        defs,
                        scene,
                        library,
                        p,
                        fallback_pkg,
                        max_mip_dim,
                    )
                {
                    return Some(tex);
                }
            }
            None
        })
    } else {
        None
    };

    let pattern = if is_live_master_gun {
        gpu_resolved.pattern_texture.clone().or_else(|| {
            for key in ["p_pattern", "p_camo", "p_patterntex", "pattern", "camo"] {
                if let Some(p) = resolved.named_texture(key)
                    && let Some(tex) = decode_gpu_texture_with_pkg_fallback(
                        defs,
                        scene,
                        library,
                        p,
                        fallback_pkg,
                        max_mip_dim,
                    )
                {
                    return Some(tex);
                }
            }
            None
        })
    } else {
        None
    };

    let decal = if is_live_master_gun {
        gpu_resolved.decal_texture.clone().or_else(|| {
            for key in ["p_decal", "decal"] {
                if let Some(p) = resolved.named_texture(key)
                    && let Some(tex) = decode_gpu_texture_with_pkg_fallback(
                        defs,
                        scene,
                        library,
                        p,
                        fallback_pkg,
                        max_mip_dim,
                    )
                {
                    return Some(tex);
                }
            }
            None
        })
    } else {
        None
    };

    let reflect = if is_live_master_gun {
        gpu_resolved.reflect_texture.clone().or_else(|| {
            for key in ["p_simplereflect", "simplereflect"] {
                if let Some(p) = resolved.named_texture(key)
                    && let Some(tex) = decode_gpu_texture_with_pkg_fallback(
                        defs,
                        scene,
                        library,
                        p,
                        fallback_pkg,
                        max_mip_dim,
                    )
                {
                    return Some(tex);
                }
            }
            None
        })
    } else {
        None
    };

    compose_skinned_material_spec_gpu_inner(
        resolved,
        weapon_family,
        allow_non_weapon_master_gun,
        fallback_color,
        diffuse,
        normal,
        emissive,
        masks,
        pattern,
        decal,
        reflect,
    )
}

/// Builds a live GPU [`SkinnedMaterialSpec`] from an already-resolved non-weapon gear material
/// (`Master_ShieldGrenade`, `Master_ClassMod_02`, `Mat_ItemArtifact`, etc.), enabling [`MasterGunGpuParams`]
/// when present without gating on [`WeaponFamily`] (**UNVERIFIED**).
pub fn build_gear_skinned_material_spec_from_resolved(
    resolved: &SkinnedMaterialResolved,
    fallback_color: [f32; 3],
    defs: &DefStore,
    scene: &Scene,
    library: &MaterialLibrary,
    fallback_pkg: Option<&Package>,
) -> SkinnedMaterialSpec {
    build_skinned_material_spec_from_resolved_inner(
        resolved,
        None,
        true,
        fallback_color,
        defs,
        scene,
        library,
        fallback_pkg,
    )
}

#[allow(clippy::too_many_arguments)]
fn build_skinned_material_spec_from_resolved_inner(
    resolved: &SkinnedMaterialResolved,
    weapon_family: Option<WeaponFamily>,
    allow_non_weapon_master_gun: bool,
    fallback_color: [f32; 3],
    defs: &DefStore,
    scene: &Scene,
    library: &MaterialLibrary,
    fallback_pkg: Option<&Package>,
) -> SkinnedMaterialSpec {
    let is_live_master_gun =
        (weapon_family.is_some() || allow_non_weapon_master_gun) && resolved.master_gun_params.is_some();

    let diffuse = if is_live_master_gun {
        resolved
            .named_texture("p_diffuse")
            .and_then(|p| decode_texture_with_pkg_fallback(defs, scene, library, p, fallback_pkg))
            .or_else(|| pick_decoded_texture(&resolved.diffuse, defs, scene, library, fallback_pkg))
    } else {
        pick_decoded_texture(&resolved.diffuse, defs, scene, library, fallback_pkg)
    };

    let normal = resolved
        .normal_texture
        .clone()
        .or_else(|| pick_decoded_texture(&resolved.normal, defs, scene, library, fallback_pkg))
        .or_else(|| {
            for key in [
                "p_normalscopesemissive",
                "p_normal",
                "p_normalmap",
                "p_nrm",
                "p_detailnormal",
                "normal",
            ] {
                if let Some(p) = resolved.named_texture(key)
                    && let Some(tex) = decode_texture_with_pkg_fallback(defs, scene, library, p, fallback_pkg)
                {
                    return Some(tex);
                }
            }
            None
        });
    let emissive = pick_decoded_texture(&resolved.emissive, defs, scene, library, fallback_pkg);

    let masks = if is_live_master_gun {
        resolved.masks_texture.clone().or_else(|| {
            for key in ["p_masks", "masks", "p_mask", "mask_map"] {
                if let Some(p) = resolved.named_texture(key)
                    && let Some(tex) = decode_texture_with_pkg_fallback(defs, scene, library, p, fallback_pkg)
                {
                    return Some(tex);
                }
            }
            None
        })
    } else {
        None
    };

    let pattern = if is_live_master_gun {
        resolved.pattern_texture.clone().or_else(|| {
            for key in ["p_pattern", "p_camo", "p_patterntex", "pattern", "camo"] {
                if let Some(p) = resolved.named_texture(key)
                    && let Some(tex) = decode_texture_with_pkg_fallback(defs, scene, library, p, fallback_pkg)
                {
                    return Some(tex);
                }
            }
            None
        })
    } else {
        None
    };

    let decal = if is_live_master_gun {
        resolved.decal_texture.clone().or_else(|| {
            for key in ["p_decal", "decal"] {
                if let Some(p) = resolved.named_texture(key)
                    && let Some(tex) = decode_texture_with_pkg_fallback(defs, scene, library, p, fallback_pkg)
                {
                    return Some(tex);
                }
            }
            None
        })
    } else {
        None
    };

    let reflect = if is_live_master_gun {
        resolved.reflect_texture.clone().or_else(|| {
            for key in ["p_simplereflect", "simplereflect"] {
                if let Some(p) = resolved.named_texture(key)
                    && let Some(tex) = decode_texture_with_pkg_fallback(defs, scene, library, p, fallback_pkg)
                {
                    return Some(tex);
                }
            }
            None
        })
    } else {
        None
    };

    compose_skinned_material_spec_inner(
        resolved,
        weapon_family,
        allow_non_weapon_master_gun,
        fallback_color,
        diffuse,
        normal,
        emissive,
        masks,
        pattern,
        decal,
        reflect,
    )
}

/// 3-zone `Master_Player` colour ramp decoded from `Char_Siren.Mati_Siren_Hands` in `GD_Siren_Streaming_SF.upk`
/// (**UNVERIFIED** clean-room host visual approximation matching `inventory_scene.rs`).
#[derive(Debug, Clone, Copy)]
struct ArmsMasterPlayerZone {
    midtone: [f32; 3],
    hilight: [f32; 3],
    shadow: [f32; 3],
}

#[derive(Debug, Clone, Copy)]
struct ArmsMasterPlayerParams {
    zone_a: ArmsMasterPlayerZone,
    zone_b: ArmsMasterPlayerZone,
    zone_c: ArmsMasterPlayerZone,
    shadows_intensity: f32,
    highlights_intensity: f32,
}

fn read_arms_master_player_params(pkg: &Package, mat_path: &str) -> Option<ArmsMasterPlayerParams> {
    let target = if mat_path.is_empty() || mat_path.eq_ignore_ascii_case("None") {
        "Char_Siren.Mati_Siren_Hands"
    } else {
        mat_path
    };
    let mut exp_idx = None;
    for i in 1..=pkg.exports.len() {
        let Ok(idx) = i32::try_from(i) else { break };
        let Ok(obj) = pkg.object(idx) else { continue };
        if obj.class == 0 {
            continue;
        }
        let Ok(cls) = pkg.path_of(obj.class) else { continue };
        if !cls.ends_with("MaterialInstanceConstant") {
            continue;
        }
        if pkg
            .path_of(idx)
            .is_ok_and(|p| p.eq_ignore_ascii_case(target) || p.eq_ignore_ascii_case("Char_Siren.Mati_Siren_Hands"))
        {
            exp_idx = Some(idx);
            break;
        }
    }
    let exp = exp_idx?;
    let mut typer = SchemaTyper::new_empty();
    let _ = typer.add_text(
        "VectorParameterValues=StructProperty:VectorParameterValue\n\
         ScalarParameterValues=StructProperty:ScalarParameterValue\n",
    );
    let walked = props::read_tagged(pkg, exp, 4, &typer).ok()?;

    let mut vectors: Vec<(String, [f32; 3])> = Vec::new();
    let mut scalars: Vec<(String, f32)> = Vec::new();
    for entry in &walked.entries {
        if entry.name == "VectorParameterValues"
            && let PropValue::Array(items) = &entry.value
        {
            for item in items {
                let PropValue::Struct { fields, .. } = item else { continue };
                let mut name = None;
                let mut rgb = None;
                for f in fields {
                    if f.name == "ParameterName"
                        && let PropValue::Name(n) = &f.value
                    {
                        name = Some(n.clone());
                    } else if f.name == "ParameterValue"
                        && let PropValue::Struct { fields: cf, .. } = &f.value
                    {
                        let mut r = 1.0f32;
                        let mut g = 1.0f32;
                        let mut b = 1.0f32;
                        for c in cf {
                            if let PropValue::Float(v) = c.value
                                && v.is_finite()
                            {
                                match c.name.as_str() {
                                    "R" => r = v.max(0.0),
                                    "G" => g = v.max(0.0),
                                    "B" => b = v.max(0.0),
                                    _ => {}
                                }
                            }
                        }
                        rgb = Some([r, g, b]);
                    }
                }
                if let (Some(n), Some(c)) = (name, rgb) {
                    vectors.push((n, c));
                }
            }
        } else if entry.name == "ScalarParameterValues"
            && let PropValue::Array(items) = &entry.value
        {
            for item in items {
                let PropValue::Struct { fields, .. } = item else { continue };
                let mut name = None;
                let mut val = None;
                for f in fields {
                    if f.name == "ParameterName"
                        && let PropValue::Name(n) = &f.value
                    {
                        name = Some(n.clone());
                    } else if f.name == "ParameterValue"
                        && let PropValue::Float(v) = f.value
                        && v.is_finite()
                    {
                        val = Some(v);
                    }
                }
                if let (Some(n), Some(v)) = (name, val) {
                    scalars.push((n, v));
                }
            }
        }
    }
    if vectors.is_empty() {
        return None;
    }
    let vec_param = |key: &str, default: [f32; 3]| -> [f32; 3] {
        vectors
            .iter()
            .rev()
            .find(|(n, _)| n.eq_ignore_ascii_case(key))
            .map_or(default, |(_, c)| *c)
    };
    let sca_param = |key: &str, default: f32| -> f32 {
        scalars
            .iter()
            .rev()
            .find(|(n, _)| n.eq_ignore_ascii_case(key))
            .map_or(default, |(_, v)| *v)
    };
    let zone = |letter: &str| -> ArmsMasterPlayerZone {
        let mid = vec_param(&format!("p_{letter}ColorMidtone"), [1.0, 1.0, 1.0]);
        let hi = vec_param(&format!("p_{letter}ColorHilight"), mid);
        let sh = vec_param(&format!("p_{letter}ColorShadow"), mid);
        ArmsMasterPlayerZone {
            midtone: mid,
            hilight: hi,
            shadow: sh,
        }
    };
    Some(ArmsMasterPlayerParams {
        zone_a: zone("A"),
        zone_b: zone("B"),
        zone_c: zone("C"),
        shadows_intensity: sca_param("p_ShadowsIntensity", 1.0).clamp(0.0, 2.5),
        highlights_intensity: sca_param("p_HighlightsIntensity", 1.0).clamp(0.0, 2.5),
    })
}

/// Bakes `Master_Player` 3-zone paint (`Mati_Siren_Hands` + two-half `SirenHands_Msk`) onto Maya's first-person
/// diffuse texture while leaving unmasked skin and blue Siren tattoo pixels untouched (**UNVERIFIED**).
fn bake_siren_hands_master_player_skin(
    diffuse: &mut TextureAsset,
    masks: &TextureAsset,
    params: &ArmsMasterPlayerParams,
) {
    let srgb_to_linear: [f32; 256] =
        std::array::from_fn(|i| pow_f32(f32::from(i as u8) / 255.0, 2.2));
    const LUT_STEPS: usize = 4096;
    let linear_to_srgb_lut: Vec<u8> = (0..=LUT_STEPS)
        .map(|i| {
            let s = pow_f32((i as f32 / LUT_STEPS as f32).clamp(0.0, 1.0), 1.0 / 2.2);
            trunc_i32_f64(f64::from(s) * 255.0 + 0.5).clamp(0, 255) as u8
        })
        .collect();
    let to_srgb = |v: f32| -> u8 {
        let idx = trunc_i32_f64(f64::from(v.clamp(0.0, 1.0)) * (LUT_STEPS as f64) + 0.5)
            .clamp(0, LUT_STEPS as i32) as usize;
        linear_to_srgb_lut[idx]
    };
    let lerp3 = |a: [f32; 3], b: [f32; 3], t: f32| -> [f32; 3] {
        let inv = 1.0 - t;
        [a[0] * inv + b[0] * t, a[1] * inv + b[1] * t, a[2] * inv + b[2] * t]
    };
    let eval_zone = |z: &ArmsMasterPlayerZone, high: f32, low: f32| -> [f32; 3] {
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

/// Resolves per-section native GPU [`SkinnedMaterialSpec`]s for Maya's first-person arms mesh (`Hands_Siren`),
/// preserving raw GPU `BC1/BC3` textures with automatic `DLC/Mancana` Ultra HD `Remaster_*` upgrade, baking
/// `Master_Player` 3-zone paint from `Mati_Siren_Hands` + `SirenHands_Msk` so Maya's Siren blue accents, glove,
/// yellow sleeve, and blue forearm tattoos render faithfully (**UNVERIFIED**).
pub fn resolve_arms_material_specs(
    cooked: &Path,
    material_paths: &[String],
    defs: &mut DefStore,
    space: &mut ObjectSpace,
    scene: &Scene,
    library: &mut MaterialLibrary,
    siren_pkg: Option<&Package>,
) -> Vec<SkinnedMaterialSpec> {
    let owned_pkg = if siren_pkg.is_none() {
        ow_core::install::resolve_or_join(cooked, SIREN_STREAMING_PACKAGE)
            .ok()
            .filter(|p| p.is_file())
            .and_then(|p| Package::load(&p).ok())
    } else {
        None
    };
    let pkg = siren_pkg.or(owned_pkg.as_deref());
    let max_mip_dim = library.max_decode_mip_dim();

    if material_paths.is_empty() {
        return vec![SkinnedMaterialSpec::flat(SKIN_COLOR)];
    }
    let mut out = Vec::with_capacity(material_paths.len());
    for mat_path in material_paths {
        let mut spec = build_skinned_material_spec(
            mat_path,
            None,
            &[],
            SKIN_COLOR,
            defs,
            space,
            scene,
            library,
            pkg,
        );
        // Direct Siren hands texture fallback when `Mati_Siren_Hands` wasn't indexed in DefStore yet
        // (checks `DLC/Mancana` `Remaster_Char_Siren.Texture.SirenHands_*` first, then `GD_Siren_Streaming_SF.upk`).
        let lower_mat = mat_path.to_ascii_lowercase();
        let is_siren_hands_mat = lower_mat.contains("siren_hands")
            || lower_mat.contains("hands_siren")
            || lower_mat.is_empty()
            || lower_mat == "none";
        if spec.gpu_diffuse.is_none() && spec.base.diffuse.is_none() && is_siren_hands_mat {
            spec = spec.with_gpu_diffuse(decode_gpu_texture_with_pkg_fallback(
                defs,
                scene,
                library,
                "Char_Siren.Texture.SirenHands_Dif",
                pkg,
                max_mip_dim,
            ));
        }
        if spec.gpu_normal.is_none() && spec.base.normal.is_none() && is_siren_hands_mat {
            spec = spec.with_gpu_normal(decode_gpu_texture_with_pkg_fallback(
                defs,
                scene,
                library,
                "Char_Siren.Texture.SirenHands_Nrm",
                pkg,
                max_mip_dim,
            ));
        }
        // Bake `Master_Player` 3-zone paint from `Mati_Siren_Hands` + `SirenHands_Msk` onto the diffuse map
        // while keeping unmasked skin and glowing blue Siren tattoos untouched (**UNVERIFIED**).
        if is_siren_hands_mat
            && let Some(sp) = pkg
            && let Some(skin_params) = read_arms_master_player_params(sp, mat_path)
            && let Some(masks_gpu) = decode_gpu_texture_with_pkg_fallback(
                defs,
                scene,
                library,
                "Char_Siren.Texture.SirenHands_Msk",
                pkg,
                max_mip_dim,
            )
            && let Ok(masks_rgba) = masks_gpu.to_rgba()
        {
            let diff_rgba = spec
                .base
                .diffuse
                .clone()
                .or_else(|| spec.gpu_diffuse.as_ref().and_then(|g| g.clone().to_rgba().ok()));
            if let Some(mut diff) = diff_rgba {
                bake_siren_hands_master_player_skin(&mut diff, &masks_rgba, &skin_params);
                spec = spec.with_gpu_diffuse(Some(GpuTexture::Rgba(diff)));
            }
        }
        out.push(spec);
    }
    out
}

/// Resolves per-section [`SkinnedMaterialInput`]s for Maya's first-person arms mesh (`Hands_Siren`), using
/// [`resolve_arms_material_specs`] (with automatic `DLC/Mancana` Ultra HD `Remaster_*` upgrade and direct fallback
/// to `GD_Siren_Streaming_SF.upk`) so existing `ArmsLayer::with_materials` callers remain 100% compatible.
pub fn resolve_arms_materials(
    cooked: &Path,
    material_paths: &[String],
    defs: &mut DefStore,
    space: &mut ObjectSpace,
    scene: &Scene,
    library: &mut MaterialLibrary,
    siren_pkg: Option<&Package>,
) -> Vec<SkinnedMaterialInput> {
    resolve_arms_material_specs(cooked, material_paths, defs, space, scene, library, siren_pkg)
        .into_iter()
        .map(|spec| {
            let mut base = spec.base;
            if base.diffuse.is_none()
                && let Some(gpu) = spec.gpu_diffuse
            {
                base.diffuse = gpu.to_rgba().ok();
            }
            if base.normal.is_none()
                && let Some(gpu) = spec.gpu_normal
            {
                base.normal = gpu.to_rgba().ok();
            }
            if base.emissive.is_none()
                && let Some(gpu) = spec.gpu_emissive
            {
                base.emissive = gpu.to_rgba().ok();
            }
            base
        })
        .collect()
}

fn weapon_family_for_anim_set(set_path: &str) -> Option<WeaponFamily> {
    let lower = set_path.to_ascii_lowercase();
    if lower.ends_with("1st_person_pistol") {
        Some(WeaponFamily::Pistol)
    } else if lower.ends_with("1st_person_smg") {
        Some(WeaponFamily::Smg)
    } else if lower.ends_with("1st_person_assaultrifle") {
        Some(WeaponFamily::AssaultRifle)
    } else if lower.ends_with("1st_person_shotgun") {
        Some(WeaponFamily::Shotgun)
    } else if lower.ends_with("1st_person_sniperrifle") {
        Some(WeaponFamily::SniperRifle)
    } else if lower.ends_with("1st_person_rocketlauncher") {
        Some(WeaponFamily::Launcher)
    } else {
        None
    }
}

fn bind_first_named(
    set: &AnimSet,
    mesh: &SkeletalMesh,
    candidates: &[&str],
) -> Option<ow_assets::animation::BoundClip> {
    for &want in candidates {
        if let Some(idx) = set
            .sequences
            .iter()
            .position(|s| s.name.eq_ignore_ascii_case(want))
            && let Ok(bound) = set.bind(idx, mesh)
        {
            return Some(bound);
        }
    }
    None
}

fn reload_candidates_for_family(family: WeaponFamily) -> &'static [&'static str] {
    // Ordered to match Maya's 4 starter rolled weapon manufacturers first, then common BL2 reload variants (UNVERIFIED).
    match family {
        WeaponFamily::Pistol => &[
            "Reload_Vladof",
            "Reload_Jakobs",
            "Reload_Dahl",
            "Reload_Hyperion",
            "Reload_Maliwan",
            "Reload_Torgue",
            "Reload_Tediore",
            "Reload_BanditMade",
            "Reload",
        ],
        WeaponFamily::Smg => &[
            "Reload_Dahl",
            "Reload_Maliwan",
            "Reload_Hyperion",
            "Reload_Tediore",
            "Reload_BanditMade",
            "Reload",
        ],
        WeaponFamily::AssaultRifle => &[
            "Reload_Jakobs",
            "Reload_Dahl",
            "Reload_Vladof",
            "Reload_Torgue",
            "Reload_BanditMade",
            "Reload",
        ],
        WeaponFamily::Shotgun => &[
            "Reload_Tediore",
            "Reload_Jakobs",
            "Reload_Hyperion",
            "Reload_Torgue",
            "Reload_BanditMade",
            "Reload",
        ],
        WeaponFamily::SniperRifle => &[
            "Reload_Jakobs",
            "Reload_Dahl",
            "Reload_Hyperion",
            "Reload_Maliwan",
            "Reload_Vladof",
            "Reload",
        ],
        WeaponFamily::Launcher => &[
            "Reload_Tediore",
            "Reload_Maliwan",
            "Reload_Torgue",
            "Reload_Vladof",
            "Reload_BanditMade",
            "Reload",
        ],
    }
}

/// Manufacturer key -> `(standard_reload_clip, fast_reload_clip)` mapping in `GD_Siren_Streaming_SF.upk`.
const MANUFACTURER_RELOAD_CLIP_SPECS: [(&str, &str, &str); 8] = [
    ("bandit", "Reload_BanditMade", "Reload_BanditMade_Fast"),
    ("dahl", "Reload_Dahl", "Reload_Dahl_Fast"),
    ("hyperion", "Reload_Hyperion", "Reload_Hyperion_Fast"),
    ("jakobs", "Reload_Jakobs", "Reload_Jakobs_Fast"),
    ("maliwan", "Reload_Maliwan", "Reload_Maliwan_Fast"),
    ("tediore", "Reload_Tediore", "Reload_Tediore_Fast"),
    ("torgue", "Reload_Torgue", "Reload_Torgue_Fast"),
    ("vladof", "Reload_Vladof", "Reload_Vladof_Fast"),
];

/// Binds all per-manufacturer reload clips (`Reload_<Manufacturer>` + `_Fast` variants across all 33
/// weapon types) and per-family ADS sight clips (`Sight_Idle`, `Sight_Walk_F`) from `GD_Siren_Streaming_SF.upk`
/// onto Maya's `Hands_Siren` mesh (**UNVERIFIED** in the running game).
pub fn build_native_hands_extended_clips(
    mesh: &SkeletalMesh,
    anim_sets: &[(String, AnimSet)],
) -> NativeHandsExtendedClips {
    let mut out = NativeHandsExtendedClips::default();
    for (set_path, set) in anim_sets {
        let Some(family) = weapon_family_for_anim_set(set_path) else {
            continue;
        };
        let entry = out.by_family.entry(family).or_default();
        if entry.sight_idle.is_none() {
            entry.sight_idle = bind_first_named(set, mesh, &["Sight_Idle"]);
        }
        if entry.sight_walk_f.is_none() {
            entry.sight_walk_f = bind_first_named(set, mesh, &["Sight_Walk_F"]);
        }
        if entry.sprint.is_none() {
            entry.sprint = bind_first_named(set, mesh, &["Sprint", "Run_F"]);
        }
        for &(mfr_key, normal_clip, fast_clip) in &MANUFACTURER_RELOAD_CLIP_SPECS {
            if !entry.reload_by_manufacturer.contains_key(mfr_key)
                && let Some(bound) = bind_first_named(set, mesh, &[normal_clip])
            {
                entry
                    .reload_by_manufacturer
                    .insert(mfr_key.to_string(), bound);
            }
            if !entry.reload_fast_by_manufacturer.contains_key(mfr_key)
                && let Some(bound) = bind_first_named(set, mesh, &[fast_clip])
            {
                entry
                    .reload_fast_by_manufacturer
                    .insert(mfr_key.to_string(), bound);
            }
        }
    }
    out
}

/// Binds both the base [`NativeHandsClips`] and extended [`NativeHandsExtendedClips`] (all 33 per-manufacturer
/// `Reload_<Manufacturer>` + `_Fast` clips and per-family `Sight_Idle` / `Sight_Walk_F` clips) in one pass.
pub fn build_native_hands_clips_full(
    mesh: &SkeletalMesh,
    anim_sets: &[(String, AnimSet)],
) -> (NativeHandsClips, NativeHandsExtendedClips) {
    (
        build_native_hands_clips(mesh, anim_sets),
        build_native_hands_extended_clips(mesh, anim_sets),
    )
}

/// Binds decoded native `.upk` `AnimSet`s (`ow_assets::anim_seq::load_siren_hands_anim_sets`) onto Maya's
/// `Hands_Siren` mesh for per-weapon-family `Idle`, `Draw` equip, `Fire` / `ADD_Fire_Recoil`, `Reload_*`,
/// `Phase_Lock_Lift`, and `Phase_Lock_Fail` playback (**UNVERIFIED** in the running game).
pub fn build_native_hands_clips(
    mesh: &SkeletalMesh,
    anim_sets: &[(String, AnimSet)],
) -> NativeHandsClips {
    let mut out = NativeHandsClips {
        anim_set_count: anim_sets.len(),
        sequence_count: anim_sets.iter().map(|(_, s)| s.sequences.len()).sum(),
        ..NativeHandsClips::default()
    };

    for (set_path, set) in anim_sets {
        let lower = set_path.to_ascii_lowercase();
        if lower.ends_with("1st_person_unarmed") {
            if out.unarmed_idle.is_none() {
                out.unarmed_idle = bind_first_named(set, mesh, &["Idle"]);
            }
            if out.unarmed_sprint.is_none() {
                out.unarmed_sprint = bind_first_named(set, mesh, &["Sprint", "Run_F", "Walk_F"]);
            }
            continue;
        }
        if lower.ends_with("siren_1st") {
            if out.melee.is_none() {
                out.melee = bind_first_named(set, mesh, &["Melee"]);
            }
            if out.phaselock_cast.is_none() {
                out.phaselock_cast = bind_first_named(set, mesh, &["Phase_Lock_Lift"]);
            }
            if out.phaselock_miss.is_none() {
                out.phaselock_miss = bind_first_named(set, mesh, &["Phase_Lock_Fail"]);
            }
            continue;
        }
        if let Some(family) = weapon_family_for_anim_set(set_path) {
            let idle = bind_first_named(set, mesh, &["Idle"]);
            let equip = bind_first_named(set, mesh, &["Draw", "PickUp_Equip"]);
            let fire = bind_first_named(set, mesh, &["ADD_Fire_Recoil", "ADD_Fire_Revolver_Recoil"])
                .map(NativeFireClip::Additive)
                .or_else(|| {
                    bind_first_named(set, mesh, &["Fire", "Fire_Pump"]).map(NativeFireClip::Full)
                });
            let reload = bind_first_named(set, mesh, reload_candidates_for_family(family)).or_else(|| {
                set.sequences
                    .iter()
                    .enumerate()
                    .find(|(_, s)| s.name.to_ascii_lowercase().starts_with("reload"))
                    .and_then(|(idx, _)| set.bind(idx, mesh).ok())
            });
            out.by_family.insert(
                family,
                NativeWeaponClips {
                    idle,
                    fire,
                    reload,
                    equip,
                },
            );
        }
    }
    out
}

fn is_glacial_scene(scene: &Scene) -> bool {
    scene.map.to_ascii_lowercase().starts_with("glacial")
        || scene
            .levels
            .iter()
            .any(|l| l.name.to_ascii_lowercase().starts_with("glacial_dynamic"))
}

/// Loads `Glacial_Dynamic.upk`'s cooked `Anim_Glacial.Anim_UnarmedHands.ClaptrapIntro` opening wake-up clip onto
/// Maya's `Hands_Siren` mesh when `scene` is Windshear Waste (`Glacial_P`), reusing the already-mounted
/// `Glacial_Dynamic` level package from `defs` when present (**UNVERIFIED** host mapping).
fn load_glacial_unarmed_intro_clip(
    cooked: &Path,
    defs: &DefStore,
    scene: &Scene,
    mesh: &SkeletalMesh,
) -> Option<ow_assets::animation::BoundClip> {
    if !is_glacial_scene(scene) {
        return None;
    }
    if let Some(level) = scene
        .levels
        .iter()
        .find(|l| l.name.to_ascii_lowercase().starts_with("glacial_dynamic"))
    {
        let pkg = defs.packages().get(level.package);
        if let Ok(set) = load_anim_set(pkg, GLACIAL_UNARMED_HANDS_SET)
            && let Some(bound) = bind_first_named(&set, mesh, &[GLACIAL_UNARMED_INTRO_CLIP])
        {
            return Some(bound);
        }
    }
    let path = ow_core::install::resolve_or_join(cooked, GLACIAL_DYNAMIC_PACKAGE)
        .ok()
        .filter(|p| p.is_file())?;
    let pkg = Package::load(&path).ok()?;
    let set = load_anim_set(&pkg, GLACIAL_UNARMED_HANDS_SET).ok()?;
    bind_first_named(&set, mesh, &[GLACIAL_UNARMED_INTRO_CLIP])
}

/// Extracts the full cooked `"Weapon"` `SkeletalMeshSocket` transform (`bone_name`, `relative_location`,
/// `relative_rotation`, and `relative_scale`) from `Hands_Siren`'s decoded sockets
/// (`Char_Siren.Hands_Siren.SkeletalMeshSocket_0` on `R_Weapon_Bone`), returning `None` when absent or invalid
/// (**UNVERIFIED**).
fn hands_weapon_socket(native: &NativeSkeletalMesh) -> Option<WeaponSocketTransform> {
    native
        .sockets
        .iter()
        .find(|s| s.socket_name.eq_ignore_ascii_case("Weapon"))
        .and_then(WeaponSocketTransform::from_skeletal_socket)
}

/// Decodes Maya's native first-person arms (`Char_Siren.Hands_Siren`) directly from `GD_Siren_Streaming_SF.upk`
/// using `ow_assets::skeletal_lods::lod0_to_skeletal_mesh`, binds native `.upk` `AnimSequence` clips via
/// `ow_assets::anim_seq::load_siren_hands_anim_sets` (falling back to procedural 2-bone IK only if native clip
/// loading fails), resolves diffuse + normal-map materials, and builds a textured [`ArmsLayer`] (**UNVERIFIED**).
pub fn load_native_maya_arms(
    cooked: &Path,
    defs: &mut DefStore,
    space: &mut ObjectSpace,
    scene: &Scene,
    library: &mut MaterialLibrary,
) -> Result<(ArmsLayer, NativeArmsReport), String> {
    let siren_upk = ow_core::install::resolve_or_join(cooked, SIREN_STREAMING_PACKAGE)
        .map_err(|e| format!("locating {SIREN_STREAMING_PACKAGE}: {e}"))?;
    if !siren_upk.is_file() {
        return Err(format!("missing {}", siren_upk.display()));
    }
    let pkg = Package::load(&siren_upk).map_err(|e| format!("loading {SIREN_STREAMING_PACKAGE}: {e}"))?;
    let hands_idx = (1..=pkg.exports.len())
        .filter_map(|i| i32::try_from(i).ok())
        .find(|&exp| {
            let cls = pkg
                .object(exp)
                .ok()
                .and_then(|e| if e.class != 0 { pkg.path_of(e.class).ok() } else { None })
                .unwrap_or_default();
            cls.ends_with("SkeletalMesh")
                && pkg.path_of(exp).is_ok_and(|p| p.eq_ignore_ascii_case(SIREN_HANDS_PATH))
        })
        .ok_or_else(|| format!("{SIREN_HANDS_PATH} SkeletalMesh export not found in {SIREN_STREAMING_PACKAGE}"))?;

    let native = lod0_to_skeletal_mesh(&pkg, hands_idx)
        .map_err(|e| format!("decoding {SIREN_HANDS_PATH}: {e}"))?;
    let skeleton = Skeleton::new(&native.mesh).map_err(|e| e.to_string())?;
    let camera_bone = native
        .mesh
        .bone_index(CAMERA_BONE)
        .ok_or_else(|| format!("{SIREN_HANDS_PATH} has no {CAMERA_BONE} bone"))?;

    let tree = load_tree(defs, space, HANDS_TREE).unwrap_or_else(|_| TreeDef::empty(HANDS_TREE));
    let material_specs = resolve_arms_material_specs(
        cooked,
        &native.material_paths,
        defs,
        space,
        scene,
        library,
        Some(&pkg),
    );
    let diffuse_textures = material_specs
        .iter()
        .filter(|m| m.base.diffuse.is_some() || m.gpu_diffuse.is_some())
        .count();
    let normal_textures = material_specs
        .iter()
        .filter(|m| m.base.normal.is_some() || m.gpu_normal.is_some())
        .count();

    let weapon_socket = hands_weapon_socket(&native);
    let unarmed_intro = load_glacial_unarmed_intro_clip(cooked, defs, scene, &native.mesh);
    if let Some(intro) = unarmed_intro.as_ref() {
        println!(
            "arms: Glacial opening wake-up clip bound ({GLACIAL_UNARMED_HANDS_SET}.{}, {} frames @ {} fps)",
            intro.name, intro.frame_count, intro.frame_rate
        );
    }

    let loaded_native_clips = load_siren_hands_anim_sets(cooked)
        .ok()
        .map(|sets| build_native_hands_clips_full(&native.mesh, &sets))
        .filter(|(clips, _)| clips.idle_for(WeaponFamily::Pistol).is_some());

    let (
        arms,
        procedural_pose,
        native_anim_sets,
        native_sequences,
        has_phaselock_lift,
        has_phaselock_fail,
        extended_clips,
    ) = if let Some((native_clips, extended_clips)) = loaded_native_clips {
        let set_n = native_clips.anim_set_count;
        let seq_n = native_clips.sequence_count;
        let has_pl = native_clips.phaselock_cast.is_some();
        let has_pl_fail = native_clips.phaselock_miss.is_some();
        let mfr_reloads = extended_clips.total_reload_clip_count();
        let sight_clips = extended_clips.total_sight_clip_count();
        println!(
            "arms: native AnimSequence clips loaded ({set_n} sets, {seq_n} sequences, {mfr_reloads} mfr reloads, {sight_clips} sight clips, Phase_Lock_Lift={has_pl}, Phase_Lock_Fail={has_pl_fail})"
        );
        let arms = Arms::from_native_clips(
            native.mesh,
            skeleton,
            tree,
            ClipLibrary::new(),
            native.normals,
            camera_bone,
            native_clips,
        )?;
        (arms, false, set_n, seq_n, has_pl, has_pl_fail, Some(extended_clips))
    } else {
        let arms = Arms::from_native_procedural(
            native.mesh,
            skeleton,
            tree,
            ClipLibrary::new(),
            native.normals,
            camera_bone,
        )?;
        (arms, true, 0, 0, false, false, None)
    };

    let report = NativeArmsReport {
        source: format!("{SIREN_STREAMING_PACKAGE}:{SIREN_HANDS_PATH}"),
        bones: arms.skeleton.bone_count(),
        vertices: arms.mesh.vertices.len(),
        triangles: arms.mesh.triangle_count(),
        materials: material_specs.len(),
        diffuse_textures,
        normal_textures,
        procedural_pose,
        native_anim_sets,
        native_sequences,
        has_phaselock_lift,
        has_phaselock_fail,
    };

    let mut layer = ArmsLayer::new(arms)
        .with_material_specs(material_specs)
        .with_weapon_socket(if procedural_pose { None } else { weapon_socket })
        .with_unarmed_intro_clip(unarmed_intro);
    if let Some(ext) = extended_clips {
        layer = layer.with_native_extended_clips(ext);
    }
    Ok((layer, report))
}

// ---------------------------------------------------------------------------------------------------------------
// Clean-room 2-bone analytical IK procedural first-person arms pose (UNVERIFIED host stand-in)
// ---------------------------------------------------------------------------------------------------------------

fn v3_add(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn v3_sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn v3_scale(a: [f64; 3], s: f64) -> [f64; 3] {
    [a[0] * s, a[1] * s, a[2] * s]
}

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

fn v3_len(a: [f64; 3]) -> f64 {
    sqrt_f64(v3_dot(a, a))
}

fn v3_norm(a: [f64; 3]) -> Option<[f64; 3]> {
    let l = v3_len(a);
    (l.is_finite() && l > 1e-8).then(|| [a[0] / l, a[1] / l, a[2] / l])
}

fn quat_from_axis_angle(axis: [f64; 3], rad: f64) -> Quat {
    let Some(u) = v3_norm(axis) else {
        return [0.0, 0.0, 0.0, 1.0];
    };
    let half = rad * 0.5;
    let s = sin_f64(half);
    let c = cos_f64(half);
    [u[0] * s, u[1] * s, u[2] * s, c]
}

/// Shortest-arc unit quaternion rotating unit vector `from` onto unit vector `to`.
fn quat_from_to(from: [f64; 3], to: [f64; 3]) -> Quat {
    let d = v3_dot(from, to).clamp(-1.0, 1.0);
    if d > 0.999_999 {
        return [0.0, 0.0, 0.0, 1.0];
    }
    if d < -0.999_999 {
        let ortho = if from[0].abs() < 0.9 { [1.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0] };
        let axis = v3_norm(v3_cross(from, ortho)).unwrap_or([0.0, 0.0, 1.0]);
        return [axis[0], axis[1], axis[2], 0.0];
    }
    let c = v3_cross(from, to);
    quat_norm([c[0], c[1], c[2], 1.0 + d]).unwrap_or([0.0, 0.0, 0.0, 1.0])
}

/// Converts a proper orthonormal row-basis (`rows[i]` = image of local axis `i`) into a unit quaternion.
fn quat_from_rows(rows: [[f64; 3]; 3]) -> Quat {
    // Column-vector matrix M has M[r][c] = rows[c][r].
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
    let q = if trace > 0.0 {
        let s = sqrt_f64(trace + 1.0) * 2.0;
        [(m21 - m12) / s, (m02 - m20) / s, (m10 - m01) / s, 0.25 * s]
    } else if m00 > m11 && m00 > m22 {
        let s = sqrt_f64(1.0 + m00 - m11 - m22) * 2.0;
        [0.25 * s, (m01 + m10) / s, (m02 + m20) / s, (m21 - m12) / s]
    } else if m11 > m22 {
        let s = sqrt_f64(1.0 + m11 - m00 - m22) * 2.0;
        [(m01 + m10) / s, 0.25 * s, (m12 + m21) / s, (m02 - m20) / s]
    } else {
        let s = sqrt_f64(1.0 + m22 - m00 - m11) * 2.0;
        [(m02 + m20) / s, (m12 + m21) / s, 0.25 * s, (m10 - m01) / s]
    };
    quat_norm(q).unwrap_or([0.0, 0.0, 0.0, 1.0])
}

/// Solves a 2-bone chain (`upper`, `fore`, `hand`) in model space using clean-room law-of-cosines IK so `hand`
/// reaches `hand_target_model` with elbow bent toward `pole_dir_model`, and sets `hand` to `hand_model_rot`
/// (**UNVERIFIED** host stand-in).
#[allow(clippy::too_many_arguments)]
fn solve_arm_ik(
    skeleton: &Skeleton,
    locals: &mut [Local],
    upper_idx: usize,
    fore_idx: usize,
    hand_idx: usize,
    hand_target_model: [f64; 3],
    pole_dir_model: [f64; 3],
    hand_model_rot: Quat,
) {
    let n = skeleton.bone_count();
    if upper_idx >= n
        || fore_idx >= n
        || hand_idx >= n
        || locals.len() != n
        || !hand_target_model.iter().all(|c| c.is_finite())
        || !pole_dir_model.iter().all(|c| c.is_finite())
        || !hand_model_rot.iter().all(|c| c.is_finite())
    {
        return;
    }
    let Ok(cur) = skeleton.pose_from_locals(locals.to_vec()) else {
        return;
    };
    let (Some(u_m), Some(f_m), Some(h_m)) = (
        cur.model.get(upper_idx),
        cur.model.get(fore_idx),
        cur.model.get(hand_idx),
    ) else {
        return;
    };
    let p_s = u_m.translation;
    let p_e = f_m.translation;
    let p_w = h_m.translation;
    let u_bind = v3_sub(p_e, p_s);
    let v_bind = v3_sub(p_w, p_e);
    let l1 = v3_len(u_bind);
    let l2 = v3_len(v_bind);
    if !(l1.is_finite() && l2.is_finite() && l1 > 1e-3 && l2 > 1e-3) {
        return;
    }

    let to_target = v3_sub(hand_target_model, p_s);
    let raw_dist = v3_len(to_target);
    let Some(dir) = v3_norm(to_target) else {
        return;
    };
    let max_d = (l1 + l2) * 0.985;
    let min_d = ((l1 - l2).abs() + 0.5).min(max_d * 0.99);
    if !(max_d.is_finite() && min_d.is_finite() && max_d > 1e-3 && min_d <= max_d) {
        return;
    }
    let dist = raw_dist.clamp(min_d, max_d);

    let raw_cos_a = (l1 * l1 + dist * dist - l2 * l2) / (2.0 * l1 * dist);
    if !raw_cos_a.is_finite() {
        return;
    }
    let cos_a = raw_cos_a.clamp(-1.0, 1.0);
    let angle_a = acos_f64(cos_a);

    // Build orthonormal bend plane using `pole_dir_model`.
    let pole_proj = v3_sub(pole_dir_model, v3_scale(dir, v3_dot(pole_dir_model, dir)));
    let bend = v3_norm(pole_proj)
        .or_else(|| v3_norm(v3_cross(dir, [0.0, 0.0, 1.0])))
        .unwrap_or([0.0, 0.0, -1.0]);

    let desired_u = v3_add(v3_scale(dir, cos_f64(angle_a)), v3_scale(bend, sin_f64(angle_a)));
    let Some(u_dir_cur) = v3_norm(u_bind) else {
        return;
    };
    let Some(u_dir_des) = v3_norm(desired_u) else {
        return;
    };
    let delta_upper = quat_from_to(u_dir_cur, u_dir_des);
    let upper_parent_q = skeleton
        .parents
        .get(upper_idx)
        .copied()
        .flatten()
        .and_then(|p| cur.model.get(p))
        .map(|m| quat_from_rows(m.rows))
        .unwrap_or([0.0, 0.0, 0.0, 1.0]);
    let upper_model_q = quat_from_rows(u_m.rows);
    let upper_new_model = quat_norm(quat_mul(delta_upper, upper_model_q)).unwrap_or(upper_model_q);
    if let Some(local_u) = locals.get_mut(upper_idx) {
        local_u.rotation =
            quat_norm(quat_mul(conjugate(upper_parent_q), upper_new_model)).unwrap_or(local_u.rotation);
    }

    // Recompute pose with updated upper arm so forearm aims exactly at the clamped target wrist.
    let Ok(mid) = skeleton.pose_from_locals(locals.to_vec()) else {
        return;
    };
    let (Some(mid_f), Some(mid_h)) = (mid.model.get(fore_idx), mid.model.get(hand_idx)) else {
        return;
    };
    let new_pe = mid_f.translation;
    let new_pw = mid_h.translation;
    let clamped_target = v3_add(p_s, v3_scale(dir, dist));
    let Some(v_cur) = v3_norm(v3_sub(new_pw, new_pe)) else {
        return;
    };
    let Some(v_des) = v3_norm(v3_sub(clamped_target, new_pe)) else {
        return;
    };
    let delta_fore = quat_from_to(v_cur, v_des);
    let fore_parent_q = skeleton
        .parents
        .get(fore_idx)
        .copied()
        .flatten()
        .and_then(|p| mid.model.get(p))
        .map(|m| quat_from_rows(m.rows))
        .unwrap_or([0.0, 0.0, 0.0, 1.0]);
    let fore_model_q = quat_from_rows(mid_f.rows);
    let fore_new_model = quat_norm(quat_mul(delta_fore, fore_model_q)).unwrap_or(fore_model_q);
    if let Some(local_f) = locals.get_mut(fore_idx) {
        local_f.rotation =
            quat_norm(quat_mul(conjugate(fore_parent_q), fore_new_model)).unwrap_or(local_f.rotation);
    }

    // Align wrist orientation cleanly in model space.
    let Ok(after_fore) = skeleton.pose_from_locals(locals.to_vec()) else {
        return;
    };
    let hand_parent_q = skeleton
        .parents
        .get(hand_idx)
        .copied()
        .flatten()
        .and_then(|p| after_fore.model.get(p))
        .map(|m| quat_from_rows(m.rows))
        .unwrap_or([0.0, 0.0, 0.0, 1.0]);
    if let Some(local_h) = locals.get_mut(hand_idx) {
        local_h.rotation =
            quat_norm(quat_mul(conjugate(hand_parent_q), hand_model_rot)).unwrap_or(local_h.rotation);
    }
}

/// Clean-room first-person combat viewmodel pose inputs for ADS iron-sight centering, melee slash arc, and
/// left-hand grenade toss weapon dip (lane WD1; **UNVERIFIED** host stand-in).
///
/// Defaults to all zeroes (`0.0`), keeping existing hip-fire viewmodel poses bit-for-bit unchanged.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct CombatViewmodelPose {
    /// Smooth ADS blend in `0.0..=1.0` (`0.0` = hip-fire, `1.0` = iron-sights centered).
    pub ads_blend: f32,
    /// Normalized melee swing progress in `0.0..=1.0` (`0.0` = idle).
    pub melee_t: f32,
    /// Normalized grenade throw progress in `0.0..=1.0` (`0.0` = idle).
    pub grenade_t: f32,
}

impl CombatViewmodelPose {
    pub fn new(ads_blend: f32, melee_t: f32, grenade_t: f32) -> Self {
        Self {
            ads_blend,
            melee_t,
            grenade_t,
        }
        .sanitized()
    }

    /// Clamps finite fields to `0.0..=1.0` and replaces any NaN/Inf with `0.0`.
    pub fn sanitized(self) -> Self {
        let clean = |v: f32| if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 };
        Self {
            ads_blend: clean(self.ads_blend),
            melee_t: clean(self.melee_t),
            grenade_t: clean(self.grenade_t),
        }
    }

    pub fn is_neutral(&self) -> bool {
        let s = self.sanitized();
        s.ads_blend <= 1e-6 && s.melee_t <= 1e-6 && s.grenade_t <= 1e-6
    }
}

fn combat_smoothstep(t: f32) -> f32 {
    let x = if t.is_finite() { t.clamp(0.0, 1.0) } else { 0.0 };
    x * x * (3.0 - 2.0 * x)
}

/// Live-calibrated (`ORACLE-LIVE-2` `sprint_viewmodel_truth.json` & `ref_pistol_sprint.png`) camera-space
/// `(pos_uu, [pitch, yaw, roll]_rad)` feel delta for first-person sprinting with native arms.
///
/// In running `Borderlands2.exe`, `PlayerViewOffset` stays unchanged during sprint (`[15.0, 4.0, 2.0]` for
/// Jakobs Pistol; `arms.Translation_cam_local` settles by `[+0.016, -0.014, -0.209]` uu with zero rotation
/// delta) while `Hands_Siren.Sprint` carries the pistol upright in Maya's right hand and foreground projection
/// stays locked at `FirstPersonMeshFOV = 45.0°` VFOV. An artificial `-0.15 rad` pitch around `R_Weapon_Bone`
/// previously lifted `L_Clav`/`R_Clav`/`L_Upperarm`/`R_Upperarm` upward onto screen, and an excessive `-3.4 uu`
/// drop broke sprint framing. The subtle `[-1.2, 0.0, -0.6] uu` pullback/settle (exact zero rotation; host
/// safety margin **UNVERIFIED** live for `X = 20.0` Dahl/Hyperion/Tediore/Vladof/Bandit pistols) guarantees all
/// four clavicle/upper-arm joints remain strictly below `y = 720` at `1280x720` across all manufacturers while
/// preserving upright sprint carry. Non-finite or non-positive `sprint_blend` returns zero; finite values clamp
/// to `0.0..=1.0`.
pub fn native_arms_sprint_feel_delta(sprint_blend: f32) -> ([f32; 3], [f32; 3]) {
    let sb = if sprint_blend.is_finite() {
        sprint_blend.clamp(0.0, 1.0)
    } else {
        0.0
    };
    if sb <= 1e-6 {
        return ([0.0; 3], [0.0; 3]);
    }
    ([-1.2 * sb, 0.0, -0.6 * sb], [0.0, 0.0, 0.0])
}

/// Maximum coaxial pitch/yaw correction angle (radians, `~12.6°`) applied to align non-coaxial cooked
/// `RearSight` and `FrontSight` sockets onto camera `+X` during full ADS (**UNVERIFIED** host calibration).
pub const ADS_COAXIAL_MAX_ROT_RAD: f32 = 0.22;

/// Complete coaxial ADS sight alignment solved for a weapon slot at hip rest (`UNVERIFIED` host calibration):
/// - `eye_cam_pos_uu`: camera-space sight anchor `[ex, ey, ez]` uu *after* `coaxial_rot_rad` pivots around the
///   weapon origin (matching `ArmsLayer::compute_placement_for_pose`), so translating by `(-ey, -ez)` places both
///   `RearSight` and `FrontSight` (or `EyeSocket1` on mounted optics) coaxially on `(Y = 0, Z = 0)`.
/// - `coaxial_rot_rad`: `[pitch, yaw, 0.0]` rad aligning the `RearSight -> FrontSight` line straight down camera `+X`
///   (`[0.0; 3]` when a single-point mounted optic socket such as `EyeSocket1` is active).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AdsSightAlignment {
    pub eye_cam_pos_uu: [f32; 3],
    pub coaxial_rot_rad: [f32; 3],
}

thread_local! {
    /// Exact-bit handoff pairing [`compute_eye_socket_camera_pos_uu`] with the immediately following
    /// [`ads_rig_camera_offset_for_arms`] call on the same thread (e.g. `PlayDrawer`), carrying the coaxial
    /// `[pitch, yaw, 0.0]` rotation without altering existing call signatures or leaking to unrelated synthetic calls.
    static LAST_COAXIAL_ADS_ROT: Cell<Option<([u32; 3], [f32; 3])>> = const { Cell::new(None) };
}

fn eval_weapon_socket_local_f64(slot: &WeaponVisualSlot, name: &str) -> Option<[f64; 3]> {
    let mapped = slot.assembled.socket(name).or_else(|| {
        slot.assembled.sockets.iter().find_map(|(alias, s)| {
            (alias.eq_ignore_ascii_case(name) || s.socket.socket_name.eq_ignore_ascii_case(name))
                .then_some(s)
        })
    })?;
    let relative = Placement::new(
        mapped.socket.relative_location,
        mapped.socket.relative_rotation,
        1.0,
        mapped.socket.relative_scale,
    );
    let local = socket_world_affine(
        &slot.skeleton,
        &slot.bind_pose,
        &Affine::IDENTITY,
        &mapped.socket.bone_name,
        &relative,
    )?;
    local
        .translation
        .iter()
        .all(|c| c.is_finite())
        .then_some(local.translation)
}

/// Evaluates one named weapon socket (e.g. `"EyeSocket1"`, `"RearSight"`, `"FrontSight"`, `"EyeSocket2"`) in
/// weapon-local space (`-Y` barrel forward, `+X` right, `+Z` up) (`UNVERIFIED`).
pub fn weapon_sight_socket_local_pos_uu(slot: &WeaponVisualSlot, name: &str) -> Option<[f32; 3]> {
    let p = eval_weapon_socket_local_f64(slot, name)?;
    let out = [p[0] as f32, p[1] as f32, p[2] as f32];
    out.iter().all(|c| c.is_finite()).then_some(out)
}

fn coaxial_rot_from_camera_delta(d_cam: [f64; 3]) -> [f32; 3] {
    if !d_cam.iter().all(|c| c.is_finite()) || d_cam[0] <= 1.0 {
        return [0.0; 3];
    }
    let max_rot = f64::from(ADS_COAXIAL_MAX_ROT_RAD);
    // In `rotator_axes(Rotator(p, y, 0))`, multiplying `[dx, dy, dz]` on the left yields:
    //   z' = dx*sin(p) + dz*cos(p) = 0  =>  p = -atan2(dz, dx)
    //   y' = r_xz*sin(y) + dy*cos(y) = 0  =>  y = -atan2(dy, sqrt(dx^2 + dz^2))
    let pitch = (-atan2_f64(d_cam[2], d_cam[0])).clamp(-max_rot, max_rot);
    let r_xz = sqrt_f64(d_cam[0] * d_cam[0] + d_cam[2] * d_cam[2]);
    if !(r_xz.is_finite() && r_xz > 1e-6) {
        return [0.0; 3];
    }
    let yaw = (-atan2_f64(d_cam[1], r_xz)).clamp(-max_rot, max_rot);
    let out = [
        if pitch.abs() > 1e-6 { pitch as f32 } else { 0.0 },
        if yaw.abs() > 1e-6 { yaw as f32 } else { 0.0 },
        0.0,
    ];
    if out.iter().all(|c| c.is_finite()) {
        out
    } else {
        [0.0; 3]
    }
}

/// Evaluates `slot`'s cooked sight-line socket in weapon-local space (`-Y` barrel forward, `+X` right, `+Z` up)
/// (**UNVERIFIED**):
/// 1. Explicit optic socket: `EyeSocket` / `Eye` / `SightSocket` / `EyeSocket1` (cooked lens socket mounted on all
///    `*_Scope_*` reflex and magnifying sight Gestalt fragments in `Startup.upk`),
/// 2. Iron sights: midpoint of `RearSight` + `FrontSight` (paired with [`weapon_sight_coaxial_rot_rad`] so both
///    align coaxially along camera `+X`), else single `FrontSight` or `RearSight`,
/// 3. Fallback: `EyeSocket2` (body camera-rear anchor when no front/rear sight exists).
pub fn weapon_sight_local_pos_uu(slot: &WeaponVisualSlot) -> Option<[f32; 3]> {
    let chosen = eval_weapon_socket_local_f64(slot, "EyeSocket")
        .or_else(|| eval_weapon_socket_local_f64(slot, "Eye"))
        .or_else(|| eval_weapon_socket_local_f64(slot, "SightSocket"))
        .or_else(|| eval_weapon_socket_local_f64(slot, "EyeSocket1"))
        .or_else(|| {
            match (
                eval_weapon_socket_local_f64(slot, "RearSight"),
                eval_weapon_socket_local_f64(slot, "FrontSight"),
            ) {
                (Some(r), Some(f)) => Some([
                    0.5 * (r[0] + f[0]),
                    0.5 * (r[1] + f[1]),
                    0.5 * (r[2] + f[2]),
                ]),
                (None, Some(f)) => Some(f),
                (Some(r), None) => Some(r),
                (None, None) => eval_weapon_socket_local_f64(slot, "EyeSocket2"),
            }
        })?;
    let out = [chosen[0] as f32, chosen[1] as f32, chosen[2] as f32];
    out.iter().all(|c| c.is_finite()).then_some(out)
}

/// Computes the weapon's intrinsic camera-space coaxial sight rotation `[pitch, yaw, 0.0]` rad aligning cooked
/// `RearSight -> FrontSight` along camera `+X` (assuming standard BL2 weapon axes `-Y -> +X`, `+X -> +Y`,
/// `+Z -> +Z`). Returns `[0.0; 3]` when a mounted optic socket (`EyeSocket` / `EyeSocket1`) is present or when
/// either iron sight is missing (**UNVERIFIED** host calibration).
pub fn weapon_sight_coaxial_rot_rad(slot: &WeaponVisualSlot) -> [f32; 3] {
    if eval_weapon_socket_local_f64(slot, "EyeSocket").is_some()
        || eval_weapon_socket_local_f64(slot, "Eye").is_some()
        || eval_weapon_socket_local_f64(slot, "SightSocket").is_some()
        || eval_weapon_socket_local_f64(slot, "EyeSocket1").is_some()
    {
        return [0.0; 3];
    }
    let (Some(r), Some(f)) = (
        eval_weapon_socket_local_f64(slot, "RearSight"),
        eval_weapon_socket_local_f64(slot, "FrontSight"),
    ) else {
        return [0.0; 3];
    };
    coaxial_rot_from_camera_delta([r[1] - f[1], f[0] - r[0], f[2] - r[2]])
}

/// Solves both the camera-space sight anchor and coaxial `[pitch, yaw, 0.0]` rotation for `slot` at hip rest
/// (`weapon_in_camera_space`), accounting for the exact weapon-origin-pivoted `Rotator` applied by
/// `ArmsLayer::compute_placement_for_pose` so BOTH `RearSight` and `FrontSight` (or `EyeSocket1` on mounted optics)
/// project coaxially onto camera `(Y = 0, Z = 0)` at `ads_blend = 1.0` (**UNVERIFIED** host calibration).
pub fn compute_ads_sight_alignment(
    weapon_in_camera_space: &Affine,
    slot: &WeaponVisualSlot,
) -> Option<AdsSightAlignment> {
    if !weapon_in_camera_space.is_finite() {
        return None;
    }
    let r = &weapon_in_camera_space.rows;
    let t = &weapon_in_camera_space.translation;
    let map_rel = |p: [f64; 3]| -> [f64; 3] {
        [
            p[0] * r[0][0] + p[1] * r[1][0] + p[2] * r[2][0],
            p[0] * r[0][1] + p[1] * r[1][1] + p[2] * r[2][1],
            p[0] * r[0][2] + p[1] * r[1][2] + p[2] * r[2][2],
        ]
    };

    let (local, coaxial_rot) = if let Some(optic) = eval_weapon_socket_local_f64(slot, "EyeSocket")
        .or_else(|| eval_weapon_socket_local_f64(slot, "Eye"))
        .or_else(|| eval_weapon_socket_local_f64(slot, "SightSocket"))
        .or_else(|| eval_weapon_socket_local_f64(slot, "EyeSocket1"))
    {
        (optic, [0.0; 3])
    } else if let (Some(rear), Some(front)) = (
        eval_weapon_socket_local_f64(slot, "RearSight"),
        eval_weapon_socket_local_f64(slot, "FrontSight"),
    ) {
        let d_cam = map_rel([front[0] - rear[0], front[1] - rear[1], front[2] - rear[2]]);
        let rot = coaxial_rot_from_camera_delta(d_cam);
        let mid = [
            0.5 * (rear[0] + front[0]),
            0.5 * (rear[1] + front[1]),
            0.5 * (rear[2] + front[2]),
        ];
        (mid, rot)
    } else if let Some(single) = eval_weapon_socket_local_f64(slot, "FrontSight")
        .or_else(|| eval_weapon_socket_local_f64(slot, "RearSight"))
        .or_else(|| eval_weapon_socket_local_f64(slot, "EyeSocket2"))
    {
        (single, [0.0; 3])
    } else {
        return None;
    };

    let mut rel_cam = map_rel(local);
    if coaxial_rot.iter().any(|&a| a.abs() > 1e-6) {
        // Apply the exact quantized `Rotator` that `ArmsLayer::compute_placement_for_pose` uses around the
        // weapon origin pivot so translation centering leaves zero quantization residual on screen.
        let rot_aff = feel_local_affine([0.0; 3], coaxial_rot);
        let rr = &rot_aff.rows;
        rel_cam = [
            rel_cam[0] * rr[0][0] + rel_cam[1] * rr[1][0] + rel_cam[2] * rr[2][0],
            rel_cam[0] * rr[0][1] + rel_cam[1] * rr[1][1] + rel_cam[2] * rr[2][1],
            rel_cam[0] * rr[0][2] + rel_cam[1] * rr[1][2] + rel_cam[2] * rr[2][2],
        ];
    }

    let eye_cam_pos_uu = [
        (rel_cam[0] + t[0]) as f32,
        (rel_cam[1] + t[1]) as f32,
        (rel_cam[2] + t[2]) as f32,
    ];
    if !eye_cam_pos_uu.iter().all(|c| c.is_finite()) {
        return None;
    }
    Some(AdsSightAlignment {
        eye_cam_pos_uu,
        coaxial_rot_rad: coaxial_rot,
    })
}

/// Transforms `slot`'s cooked `EyeSocket1` / iron-sight notch (`RearSight` / `FrontSight`) through the weapon's
/// hip-rest camera-space [`Affine`] (`weapon_in_camera_space`), returning `[ex, ey, ez]` uu for
/// [`ads_rig_camera_offset_for_arms`] so full ADS (`ads_blend = 1.0`) aligns the sight coaxially dead-on
/// `(Y = 0, Z = 0)` (**UNVERIFIED** host calibration).
pub fn compute_eye_socket_camera_pos_uu(
    weapon_in_camera_space: &Affine,
    slot: &WeaponVisualSlot,
) -> Option<[f32; 3]> {
    let aligned = compute_ads_sight_alignment(weapon_in_camera_space, slot)?;
    let has_rot = aligned.coaxial_rot_rad.iter().any(|&a| a.abs() > 1e-6);
    LAST_COAXIAL_ADS_ROT.with(|cell| {
        if has_rot {
            let key = [
                aligned.eye_cam_pos_uu[0].to_bits(),
                aligned.eye_cam_pos_uu[1].to_bits(),
                aligned.eye_cam_pos_uu[2].to_bits(),
            ];
            cell.set(Some((key, aligned.coaxial_rot_rad)));
        } else {
            cell.set(None);
        }
    });
    Some(aligned.eye_cam_pos_uu)
}

/// Data-driven per-family camera-space ADS centering delta `[dx_fwd, dy_right, dz_up]` in uu for the **locked
/// arms + weapon rig**, derived from `GD_Siren_Streaming_SF.upk` `Hands_Siren` resting `R_Weapon_Bone + Weapon`
/// socket positions (`+ PlayerViewOffset + CAMERA_BONE_OFFSET_UU`) and cooked `Startup.upk` `FrontSight`/`RearSight`
/// local Z heights so every weapon class centers onto `Y = 0.0` (screen center) with iron sights aligned on the
/// reticle (`UNVERIFIED` live in `Borderlands2.exe`).
fn ads_rig_center_delta_for_family(family: WeaponFamily) -> [f32; 3] {
    match family {
        // Pistol iron sights sit below the slide median on starter Dahl/Tediore Gestalt bodies; calibrated
        // fallback `dz = 7.35` lifts the iron-sight notch onto screen center `y = 360` at 1280x720 when no
        // per-weapon `eye_socket_camera_pos_uu` override is supplied (`UNVERIFIED` host calibration).
        WeaponFamily::Pistol => [-3.5, -12.47, 7.35],
        WeaponFamily::Smg => [-4.0, -19.02, 3.02],
        WeaponFamily::AssaultRifle => [-4.5, -17.35, 4.04],
        WeaponFamily::SniperRifle => [-5.0, -19.35, 3.35],
        WeaponFamily::Shotgun => [-4.0, -19.39, 2.63],
        WeaponFamily::Launcher => [-3.0, -35.61, 10.09],
    }
}

/// Computes camera-space `(pos_uu, [pitch, yaw, roll]_rad)` shift applied to the **entire locked arms + weapon rig**
/// so both hands remain welded to the weapon during ADS, melee slashes, and grenade throws
/// (**UNVERIFIED** host stand-in presentation).
///
/// `pose.ads_blend` is applied linearly (NOT smoothstepped a second time, because `PlayWorld` already feeds
/// `AdsState::smooth_blend()` into `pose.ads_blend`).
pub fn ads_rig_camera_offset(family: WeaponFamily, pose: CombatViewmodelPose) -> ([f32; 3], [f32; 3]) {
    ads_rig_camera_offset_for_arms_coaxial(family, pose, None, None, None)
}

/// Socket- and native-`Sight_Idle`-aware variant of [`ads_rig_camera_offset`]:
/// - When `eye_socket_camera_pos_uu` is `Some([ex, ey, ez])` (from [`compute_eye_socket_camera_pos_uu`]), centers
///   that sight anchor onto `(Y = 0, Z = 0)` with near-plane-safe X pull and applies any matching coaxial
///   `RearSight -> FrontSight` pitch/yaw alignment solved by [`compute_ads_sight_alignment`].
/// - When `native_sight_idle_delta_uu` is `Some(sight_delta)` (from [`Arms::native_sight_idle_weapon_delta`]),
///   subtracts any centering already performed by the native `Sight_Idle` clip so the rig does not double-shift.
/// - Applies `pose.ads_blend` linearly (no double smoothstep).
pub fn ads_rig_camera_offset_for_arms(
    family: WeaponFamily,
    pose: CombatViewmodelPose,
    native_sight_idle_delta_uu: Option<[f32; 3]>,
    eye_socket_camera_pos_uu: Option<[f32; 3]>,
) -> ([f32; 3], [f32; 3]) {
    let coaxial = eye_socket_camera_pos_uu.and_then(|pos| {
        let key = [pos[0].to_bits(), pos[1].to_bits(), pos[2].to_bits()];
        LAST_COAXIAL_ADS_ROT.with(|cell| {
            cell.get()
                .and_then(|(stored_key, rot)| (stored_key == key).then_some(rot))
        })
    });
    ads_rig_camera_offset_for_arms_coaxial(
        family,
        pose,
        native_sight_idle_delta_uu,
        eye_socket_camera_pos_uu,
        coaxial,
    )
}

/// Stateless coaxial variant of [`ads_rig_camera_offset_for_arms`] accepting explicit `coaxial_rot_rad`
/// (typically from [`compute_ads_sight_alignment`]) so both `RearSight` and `FrontSight` align coaxially down
/// camera `+X` at `(Y = 0, Z = 0)` with zero hand detachment (**UNVERIFIED** host calibration).
pub fn ads_rig_camera_offset_for_arms_coaxial(
    family: WeaponFamily,
    pose: CombatViewmodelPose,
    native_sight_idle_delta_uu: Option<[f32; 3]>,
    eye_socket_camera_pos_uu: Option<[f32; 3]>,
    coaxial_rot_rad: Option<[f32; 3]>,
) -> ([f32; 3], [f32; 3]) {
    let p = pose.sanitized();
    if p.is_neutral() {
        return ([0.0; 3], [0.0; 3]);
    }
    let mut dx = 0.0f32;
    let mut dy = 0.0f32;
    let mut dz = 0.0f32;
    let mut pitch = 0.0f32;
    let mut yaw = 0.0f32;
    let mut roll = 0.0f32;

    // 1. Melee slash arc (C1-smooth windup pull-back blending seamlessly into brisk forward-and-across lunge
    //    with zero discontinuity at the 0.14 transition; UNVERIFIED host feel).
    let melee_env = if p.melee_t > 0.0 && p.melee_t < 1.0 {
        (sin_f64(std::f64::consts::PI * f64::from(p.melee_t)) as f32).clamp(0.0, 1.0)
    } else {
        0.0
    };
    if p.melee_t > 0.0 && p.melee_t < 1.0 {
        let m = p.melee_t;
        if m < 0.14 {
            let w = combat_smoothstep(m / 0.14);
            dx -= 2.5 * w;
            dy += 3.2 * w;
            dz += 2.2 * w;
            pitch += 0.10 * w;
            roll += 0.14 * w;
        } else {
            let u = ((m - 0.14) / 0.86).clamp(0.0, 1.0);
            let windup_fade = 1.0 - combat_smoothstep((u / 0.22).min(1.0));
            let arc = (sin_f64(std::f64::consts::PI * f64::from(u)) as f32).clamp(0.0, 1.0);
            dx += -2.5 * windup_fade + 11.0 * arc;
            dy += 3.2 * windup_fade - 12.0 * arc;
            dz += 2.2 * windup_fade + (0.35 - u) * arc * 6.0;
            pitch += 0.10 * windup_fade - 0.24 * arc;
            yaw -= 0.30 * arc;
            roll += 0.14 * windup_fade - 0.38 * arc;
        }
    }

    // 2. Locked-rig ADS iron-sight & optic centering (linear in `p.ads_blend`, yielding smoothly to melee).
    if p.ads_blend > 0.0 {
        let ads_w = p.ads_blend * (1.0 - melee_env);
        let fallback = ads_rig_center_delta_for_family(family);
        let sight_delta = native_sight_idle_delta_uu.filter(|d| d.iter().all(|c| c.is_finite()));
        let subtract_aligned = |want: f32, already: f32| -> f32 {
            if want * already > 0.0 {
                // Already shifted in the desired direction: apply only the remaining residual.
                let rem = want - already;
                if rem * want > 0.0 { rem } else { 0.0 }
            } else {
                want
            }
        };
        let target = match eye_socket_camera_pos_uu {
            Some([ex, ey, ez]) if ex.is_finite() && ey.is_finite() && ez.is_finite() => {
                // Exact socket solve: `ey + sy + target_y == 0.0` and `ez + sz + target_z == 0.0` so
                // `EyeSocket1` or coaxially-rotated `RearSight` + `FrontSight` land dead-center on `(Y = 0, Z = 0)`.
                let (sx, sy, sz) = sight_delta.map(|d| (d[0], d[1], d[2])).unwrap_or((0.0, 0.0, 0.0));
                [
                    subtract_aligned(fallback[0], sx).clamp(VIEWMODEL_MIN_FORWARD_OFFSET_UU, 4.0),
                    (-ey - sy).clamp(-36.0, 36.0),
                    (-ez - sz).clamp(-18.0, 14.0),
                ]
            }
            _ => {
                let mut t = fallback;
                // Avoid double-shifting on top of native `Sight_Idle`'s built-in weapon centering.
                if let Some([sx, sy, sz]) = sight_delta {
                    t[0] = subtract_aligned(t[0], sx).clamp(VIEWMODEL_MIN_FORWARD_OFFSET_UU, 4.0);
                    t[1] = subtract_aligned(t[1], sy);
                    t[2] = subtract_aligned(t[2], sz);
                }
                t
            }
        };
        dx += target[0] * ads_w;
        dy += target[1] * ads_w;
        dz += target[2] * ads_w;
        if let Some([cp, cy, cr]) =
            coaxial_rot_rad.filter(|r| r.iter().all(|c| c.is_finite()))
        {
            pitch += cp.clamp(-ADS_COAXIAL_MAX_ROT_RAD, ADS_COAXIAL_MAX_ROT_RAD) * ads_w;
            yaw += cy.clamp(-ADS_COAXIAL_MAX_ROT_RAD, ADS_COAXIAL_MAX_ROT_RAD) * ads_w;
            roll += cr.clamp(-ADS_COAXIAL_MAX_ROT_RAD, ADS_COAXIAL_MAX_ROT_RAD) * ads_w;
        }
    }

    // 3. Grenade throw dip (weapon + arms dip smoothly down & slightly right while tossing).
    if p.grenade_t > 0.0 && p.grenade_t < 1.0 {
        let g_env = (sin_f64(std::f64::consts::PI * f64::from(p.grenade_t)) as f32).clamp(0.0, 1.0);
        dx -= 2.5 * g_env;
        dy += 3.0 * g_env;
        dz -= 6.5 * g_env;
        pitch -= 0.20 * g_env;
        roll += 0.18 * g_env;
    }

    ([dx, dy, dz], [pitch, yaw, roll])
}

/// Applies [`CombatViewmodelPose`] rigidly to `arms_root` in camera space (`rotator_axes(view.rotation)`) so Maya's
/// native `.upk` arms AND her bone-attached `R_Weapon_Bone` weapon move together as one locked unit with zero hand
/// detachment (lane WE1; **UNVERIFIED** host stand-in presentation).
///
/// - When `pose.is_neutral()`, returns `*arms_root` bit-identically.
/// - Non-finite `arms_root` or `view.eye` safely returns `*arms_root` unchanged.
/// - Callers that apply this to `arms_root` should keep `LoadoutVisuals::combat_pose` neutral so no offset is
///   double-applied to the bone-attached weapon.
pub fn apply_combat_pose_to_arms_root(
    view: &ViewPose,
    arms_root: &Affine,
    family: WeaponFamily,
    pose: CombatViewmodelPose,
) -> Affine {
    let p = pose.sanitized();
    if p.is_neutral() || !arms_root.is_finite() || !view.eye.iter().all(|c| c.is_finite()) {
        return *arms_root;
    }
    let (dpos, drot) = ads_rig_camera_offset(family, p);
    let has_rot = drot.iter().any(|&a| a.is_finite() && a.abs() > 1e-6);
    let shifted = if has_rot {
        let Some(eye) = Placement::new(view.eye, view.rotation, 1.0, [1.0; 3]).affine() else {
            return *arms_root;
        };
        let eye_inv = rigid_inverse(&eye);
        let cam_delta = feel_local_affine(dpos, drot);
        arms_root.then(&eye_inv).then(&cam_delta).then(&eye)
    } else {
        let [fwd, right, up] = rotator_axes(view.rotation);
        let mut out = *arms_root;
        for axis in 0..3 {
            out.translation[axis] += fwd[axis] * f64::from(dpos[0])
                + right[axis] * f64::from(dpos[1])
                + up[axis] * f64::from(dpos[2]);
        }
        out
    };
    if shifted.is_finite() {
        shifted
    } else {
        *arms_root
    }
}

/// Per-family camera-space ADS centering delta `[dx_fwd, dy_right, dz_up]` in uu (`UNVERIFIED` host stand-in):
/// pulls slightly back (`-X`), shifts left toward screen center (`-Y` cancelling hip right offset), and raises sight
/// line (`+Z`).
fn ads_center_delta_for_family(family: WeaponFamily) -> [f32; 3] {
    match family {
        WeaponFamily::Pistol => [-4.0, -11.5, 4.2],
        WeaponFamily::Smg => [-4.5, -11.6, 4.5],
        WeaponFamily::AssaultRifle => [-5.0, -11.8, 4.8],
        WeaponFamily::SniperRifle => [-6.0, -12.0, 5.2],
        WeaponFamily::Shotgun => [-4.2, -11.6, 4.4],
        WeaponFamily::Launcher => [-3.5, -10.5, 3.6],
    }
}

/// Computes camera-space `(pos_uu, [pitch, yaw, roll]_rad)` delta driven purely by [`CombatViewmodelPose`]
/// (**UNVERIFIED** host stand-in).
fn combat_pose_delta(family: WeaponFamily, pose: CombatViewmodelPose) -> ([f32; 3], [f32; 3]) {
    let p = pose.sanitized();
    let mut dx = 0.0f32;
    let mut dy = 0.0f32;
    let mut dz = 0.0f32;
    let mut pitch = 0.0f32;
    let mut yaw = 0.0f32;
    let mut roll = 0.0f32;

    // 1. Melee slash arc (C1-smooth windup pull-back blending seamlessly into brisk forward-and-across lunge
    //    with zero discontinuity at the 0.14 transition; UNVERIFIED host feel).
    let melee_env = if p.melee_t > 0.0 {
        (sin_f64(std::f64::consts::PI * f64::from(p.melee_t)) as f32).clamp(0.0, 1.0)
    } else {
        0.0
    };
    if p.melee_t > 0.0 && p.melee_t < 1.0 {
        let m = p.melee_t;
        if m < 0.14 {
            let w = combat_smoothstep(m / 0.14);
            dx -= 3.0 * w;
            dy += 4.0 * w;
            dz += 3.0 * w;
            pitch += 0.14 * w;
            roll += 0.20 * w;
        } else {
            let u = ((m - 0.14) / 0.86).clamp(0.0, 1.0);
            let windup_fade = 1.0 - combat_smoothstep((u / 0.22).min(1.0));
            let arc = (sin_f64(std::f64::consts::PI * f64::from(u)) as f32).clamp(0.0, 1.0);
            dx += -3.0 * windup_fade + 14.0 * arc;
            dy += 4.0 * windup_fade - 16.0 * arc;
            dz += 3.0 * windup_fade + (0.35 - u) * arc * 8.0;
            pitch += 0.14 * windup_fade - 0.34 * arc;
            yaw -= 0.45 * arc;
            roll += 0.20 * windup_fade - 0.58 * arc;
        }
    }

    // 2. ADS iron-sight centering (linear in `p.ads_blend` — `PlayWorld` already applies `smooth_blend()`; yields to melee).
    if p.ads_blend > 0.0 {
        let ads_w = p.ads_blend * (1.0 - melee_env);
        let center = ads_center_delta_for_family(family);
        dx += center[0] * ads_w;
        dy += center[1] * ads_w;
        dz += center[2] * ads_w;
    }

    // 3. Grenade throw dip (weapon dips down & slightly right while left hand tosses).
    if p.grenade_t > 0.0 && p.grenade_t < 1.0 {
        let g_env = (sin_f64(std::f64::consts::PI * f64::from(p.grenade_t)) as f32).clamp(0.0, 1.0);
        dx -= 3.0 * g_env;
        dy += 3.5 * g_env;
        dz -= 7.5 * g_env;
        pitch -= 0.24 * g_env;
        roll += 0.22 * g_env;
    }

    ([dx, dy, dz], [pitch, yaw, roll])
}

/// Applies [`CombatViewmodelPose`] onto a camera-space weapon `feel_offset` `(pos_uu, [pitch, yaw, roll]_rad)`
/// (**UNVERIFIED** host stand-in):
/// - Neutral pose (`0.0, 0.0, 0.0`) returns `feel_offset` unchanged.
/// - ADS damps walk bob/sway by `1.0 - 0.8 * ads_blend` and shifts the weapon toward screen center iron-sights.
/// - Melee drives a forward-and-across slash arc with pitch/roll kick.
/// - Grenade throw dips the weapon briefly while the left-hand toss plays.
pub fn apply_combat_pose_to_feel(
    family: WeaponFamily,
    feel_offset: ([f32; 3], [f32; 3]),
    pose: CombatViewmodelPose,
) -> ([f32; 3], [f32; 3]) {
    let clean = |v: f32| if v.is_finite() { v } else { 0.0 };
    let p = pose.sanitized();
    if p.is_neutral() {
        return (
            [clean(feel_offset.0[0]), clean(feel_offset.0[1]), clean(feel_offset.0[2])],
            [clean(feel_offset.1[0]), clean(feel_offset.1[1]), clean(feel_offset.1[2])],
        );
    }
    let damp = (1.0 - 0.8 * p.ads_blend).clamp(0.2, 1.0);
    let (dpos, drot) = combat_pose_delta(family, p);
    (
        [
            clean(feel_offset.0[0]) * damp + dpos[0],
            clean(feel_offset.0[1]) * damp + dpos[1],
            clean(feel_offset.0[2]) * damp + dpos[2],
        ],
        [
            clean(feel_offset.1[0]) * damp + drot[0],
            clean(feel_offset.1[1]) * damp + drot[1],
            clean(feel_offset.1[2]) * damp + drot[2],
        ],
    )
}

/// Convenience wrapper around [`apply_combat_pose_to_feel`] taking scalar `(ads_blend, melee_t, grenade_t)` weights
/// (**UNVERIFIED** host stand-in).
pub fn viewmodel_combat_offset(
    family: WeaponFamily,
    feel_offset: ([f32; 3], [f32; 3]),
    ads_blend: f32,
    melee_t: f32,
    grenade_t: f32,
) -> ([f32; 3], [f32; 3]) {
    apply_combat_pose_to_feel(
        family,
        feel_offset,
        CombatViewmodelPose::new(ads_blend, melee_t, grenade_t),
    )
}

// ---------------------------------------------------------------------------------------------------------------
// Weapon-Class ADS Framing, Sprint Lower & Critically-Damped Equip/Reload/Recoil Feel (W2-GUNPLAY-VM; UNVERIFIED)
// ---------------------------------------------------------------------------------------------------------------

/// Foreground camera near-plane safety floor in camera-space `+X` forward uu (`UNVERIFIED` host safety bound).
pub const VIEWMODEL_CAMERA_NEAR_PLANE_UU: f32 = 3.0;

/// Minimum camera-space forward offset delta (`dx_fwd`, uu) allowed by [`clamp_viewmodel_offset_near_plane_safe`]
/// so ADS pullback, recoil kickback, and reload/equip dips never push the receiver into the camera near plane
/// (`UNVERIFIED` host safety bound).
pub const VIEWMODEL_MIN_FORWARD_OFFSET_UU: f32 = -7.5;

/// Maximum camera-space forward offset delta (`dx_fwd`, uu) (`UNVERIFIED` host safety bound).
pub const VIEWMODEL_MAX_FORWARD_OFFSET_UU: f32 = 18.0;

/// Maximum camera-space lateral offset delta (`|dy_right|`, uu) (`UNVERIFIED` host safety bound).
pub const VIEWMODEL_MAX_LATERAL_OFFSET_UU: f32 = 20.0;

/// Maximum camera-space vertical offset delta (`|dz_up|`, uu) (`UNVERIFIED` host safety bound).
pub const VIEWMODEL_MAX_VERTICAL_OFFSET_UU: f32 = 18.0;

/// Maximum viewmodel local Euler rotation component magnitude, radians (`UNVERIFIED` host safety bound).
pub const VIEWMODEL_MAX_ROTATION_RAD: f32 = 1.25;

/// First-person weapon class for per-class ADS iron-sight framing, sprint-lower tuck, equip-raise, reload-dip,
/// and recoil spring tuning (`UNVERIFIED` host taxonomy).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum WeaponViewmodelClass {
    #[default]
    Pistol,
    Smg,
    Shotgun,
    AssaultRifle,
    SniperRifle,
    RocketLauncher,
}

impl WeaponViewmodelClass {
    /// All 6 Borderlands 2 first-person weapon classes in canonical order.
    pub const ALL: [WeaponViewmodelClass; 6] = [
        WeaponViewmodelClass::Pistol,
        WeaponViewmodelClass::Smg,
        WeaponViewmodelClass::Shotgun,
        WeaponViewmodelClass::AssaultRifle,
        WeaponViewmodelClass::SniperRifle,
        WeaponViewmodelClass::RocketLauncher,
    ];

    /// Lossless conversion from [`WeaponFamily`].
    pub const fn from_family(family: WeaponFamily) -> Self {
        match family {
            WeaponFamily::Pistol => Self::Pistol,
            WeaponFamily::Smg => Self::Smg,
            WeaponFamily::Shotgun => Self::Shotgun,
            WeaponFamily::AssaultRifle => Self::AssaultRifle,
            WeaponFamily::SniperRifle => Self::SniperRifle,
            WeaponFamily::Launcher => Self::RocketLauncher,
        }
    }

    /// Lossless conversion into [`WeaponFamily`].
    pub const fn to_family(self) -> WeaponFamily {
        match self {
            Self::Pistol => WeaponFamily::Pistol,
            Self::Smg => WeaponFamily::Smg,
            Self::Shotgun => WeaponFamily::Shotgun,
            Self::AssaultRifle => WeaponFamily::AssaultRifle,
            Self::SniperRifle => WeaponFamily::SniperRifle,
            Self::RocketLauncher => WeaponFamily::Launcher,
        }
    }
}

impl From<WeaponFamily> for WeaponViewmodelClass {
    fn from(family: WeaponFamily) -> Self {
        Self::from_family(family)
    }
}

impl From<WeaponViewmodelClass> for WeaponFamily {
    fn from(class: WeaponViewmodelClass) -> Self {
        class.to_family()
    }
}

/// Sanitizes and clamps a camera-space viewmodel offset `(pos_uu, [pitch, yaw, roll]_rad)` so no NaN/Inf or
/// extreme translation/rotation can clip the weapon into the camera near plane (`UNVERIFIED` host safety bound).
pub fn clamp_viewmodel_offset_near_plane_safe(
    pos_uu: [f32; 3],
    rot_rad: [f32; 3],
) -> ([f32; 3], [f32; 3]) {
    let clean = |v: f32, lo: f32, hi: f32| if v.is_finite() { v.clamp(lo, hi) } else { 0.0 };
    (
        [
            clean(pos_uu[0], VIEWMODEL_MIN_FORWARD_OFFSET_UU, VIEWMODEL_MAX_FORWARD_OFFSET_UU),
            clean(pos_uu[1], -VIEWMODEL_MAX_LATERAL_OFFSET_UU, VIEWMODEL_MAX_LATERAL_OFFSET_UU),
            clean(pos_uu[2], -VIEWMODEL_MAX_VERTICAL_OFFSET_UU, VIEWMODEL_MAX_VERTICAL_OFFSET_UU),
        ],
        [
            clean(rot_rad[0], -VIEWMODEL_MAX_ROTATION_RAD, VIEWMODEL_MAX_ROTATION_RAD),
            clean(rot_rad[1], -VIEWMODEL_MAX_ROTATION_RAD, VIEWMODEL_MAX_ROTATION_RAD),
            clean(rot_rad[2], -VIEWMODEL_MAX_ROTATION_RAD, VIEWMODEL_MAX_ROTATION_RAD),
        ],
    )
}

/// Guarantees an absolute camera-space position `[x_fwd, y_right, z_up]` stays strictly ahead of `near_plane_uu`
/// (floored at [`VIEWMODEL_CAMERA_NEAR_PLANE_UU`]) and replaces non-finite coordinates safely (`UNVERIFIED`).
pub fn ensure_camera_space_pos_past_near_plane(pos_uu: [f32; 3], near_plane_uu: f32) -> [f32; 3] {
    let floor_x = if near_plane_uu.is_finite() {
        near_plane_uu.max(VIEWMODEL_CAMERA_NEAR_PLANE_UU)
    } else {
        VIEWMODEL_CAMERA_NEAR_PLANE_UU
    };
    let x = if pos_uu[0].is_finite() {
        pos_uu[0].max(floor_x)
    } else {
        floor_x
    };
    let y = if pos_uu[1].is_finite() { pos_uu[1] } else { 0.0 };
    let z = if pos_uu[2].is_finite() { pos_uu[2] } else { 0.0 };
    [x, y, z]
}

/// Per-weapon-class ADS iron-sight framing, sprint-lower pose, equip-raise, reload-dip, and recoil spring
/// descriptor (`UNVERIFIED` host stand-in tuning).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ViewmodelClassFraming {
    /// Camera-space `[dx_fwd, dy_right, dz_up]` uu shift at full ADS (`ads_blend == 1.0`).
    pub ads_iron_sight_pos_uu: [f32; 3],
    /// Local `[pitch, yaw, roll]` rad iron-sight alignment at full ADS.
    pub ads_iron_sight_rot_rad: [f32; 3],
    /// Camera-space `[dx_fwd, dy_right, dz_up]` uu shift when fully lowered for sprint (`sprint_blend == 1.0`).
    pub sprint_lower_pos_uu: [f32; 3],
    /// Local `[pitch, yaw, roll]` rad cant when fully lowered for sprint.
    pub sprint_lower_rot_rad: [f32; 3],
    /// Downward Z offset (uu, negative) at the start of an equip-raise draw (`equip_blend == 1.0`).
    pub equip_dip_z_uu: f32,
    /// Downward pitch (rad, negative) at the start of an equip-raise draw.
    pub equip_pitch_rad: f32,
    /// Camera-space `[dx_fwd, dy_right, dz_up]` uu dip during reload (`reload_blend == 1.0`).
    pub reload_dip_pos_uu: [f32; 3],
    /// Local `[pitch, yaw, roll]` rad tilt during reload.
    pub reload_dip_rot_rad: [f32; 3],
    /// Critically-damped natural angular frequency (rad/s) for recoil recovery (heavier classes recover slower).
    pub recoil_stiffness: f32,
    /// Per-class recoil pitch response scale.
    pub recoil_pitch_scale: f32,
    /// Per-class recoil roll response scale.
    pub recoil_roll_scale: f32,
}

/// Returns per-weapon-class ADS iron-sight framing, sprint-lower, equip/reload, and recoil tuning (`UNVERIFIED`
/// host stand-in).
pub const fn viewmodel_class_framing(class: WeaponViewmodelClass) -> ViewmodelClassFraming {
    match class {
        WeaponViewmodelClass::Pistol => ViewmodelClassFraming {
            ads_iron_sight_pos_uu: [-2.2, -7.2, 2.7],
            ads_iron_sight_rot_rad: [0.005, 0.0, 0.0],
            sprint_lower_pos_uu: [1.2, 0.0, -4.6],
            sprint_lower_rot_rad: [-0.24, 0.0, 0.0],
            equip_dip_z_uu: -9.0,
            equip_pitch_rad: -0.45,
            reload_dip_pos_uu: [-0.8, -1.2, -5.5],
            reload_dip_rot_rad: [-0.26, -0.14, 0.34],
            recoil_stiffness: 22.0,
            recoil_pitch_scale: 1.0,
            recoil_roll_scale: 0.75,
        },
        WeaponViewmodelClass::Smg => ViewmodelClassFraming {
            ads_iron_sight_pos_uu: [-2.6, -7.8, 2.9],
            ads_iron_sight_rot_rad: [0.006, 0.0, 0.0],
            sprint_lower_pos_uu: [1.5, 0.0, -5.0],
            sprint_lower_rot_rad: [-0.25, 0.0, 0.0],
            equip_dip_z_uu: -10.0,
            equip_pitch_rad: -0.48,
            reload_dip_pos_uu: [-1.0, -1.6, -6.2],
            reload_dip_rot_rad: [-0.28, -0.18, 0.38],
            recoil_stiffness: 20.0,
            recoil_pitch_scale: 0.90,
            recoil_roll_scale: 0.85,
        },
        WeaponViewmodelClass::Shotgun => ViewmodelClassFraming {
            ads_iron_sight_pos_uu: [-2.8, -7.9, 2.8],
            ads_iron_sight_rot_rad: [0.008, 0.0, 0.0],
            sprint_lower_pos_uu: [1.8, 0.0, -5.4],
            sprint_lower_rot_rad: [-0.26, 0.0, 0.0],
            equip_dip_z_uu: -11.5,
            equip_pitch_rad: -0.52,
            reload_dip_pos_uu: [-1.2, -2.0, -6.8],
            reload_dip_rot_rad: [-0.22, -0.20, 0.42],
            recoil_stiffness: 15.0,
            recoil_pitch_scale: 1.45,
            recoil_roll_scale: 1.15,
        },
        WeaponViewmodelClass::AssaultRifle => ViewmodelClassFraming {
            ads_iron_sight_pos_uu: [-3.1, -8.2, 3.0],
            ads_iron_sight_rot_rad: [0.006, 0.0, 0.0],
            sprint_lower_pos_uu: [1.6, 0.0, -5.2],
            sprint_lower_rot_rad: [-0.26, 0.0, 0.0],
            equip_dip_z_uu: -11.0,
            equip_pitch_rad: -0.50,
            reload_dip_pos_uu: [-1.2, -1.8, -6.5],
            reload_dip_rot_rad: [-0.25, -0.18, 0.40],
            recoil_stiffness: 18.0,
            recoil_pitch_scale: 1.10,
            recoil_roll_scale: 0.95,
        },
        WeaponViewmodelClass::SniperRifle => ViewmodelClassFraming {
            ads_iron_sight_pos_uu: [-3.6, -8.5, 3.3],
            ads_iron_sight_rot_rad: [0.004, 0.0, 0.0],
            sprint_lower_pos_uu: [2.0, 0.0, -5.8],
            sprint_lower_rot_rad: [-0.28, 0.0, 0.0],
            equip_dip_z_uu: -12.5,
            equip_pitch_rad: -0.56,
            reload_dip_pos_uu: [-1.4, -2.2, -7.2],
            reload_dip_rot_rad: [-0.24, -0.22, 0.36],
            recoil_stiffness: 13.5,
            recoil_pitch_scale: 1.55,
            recoil_roll_scale: 1.05,
        },
        WeaponViewmodelClass::RocketLauncher => ViewmodelClassFraming {
            ads_iron_sight_pos_uu: [-2.0, -6.8, 2.3],
            ads_iron_sight_rot_rad: [0.005, 0.0, 0.0],
            sprint_lower_pos_uu: [2.2, 0.0, -6.2],
            sprint_lower_rot_rad: [-0.30, 0.0, 0.0],
            equip_dip_z_uu: -14.0,
            equip_pitch_rad: -0.60,
            reload_dip_pos_uu: [-1.0, -1.4, -7.8],
            reload_dip_rot_rad: [-0.32, -0.16, 0.30],
            recoil_stiffness: 11.0,
            recoil_pitch_scale: 1.70,
            recoil_roll_scale: 1.25,
        },
    }
}

/// Convenience wrapper returning [`ViewmodelClassFraming`] for a [`WeaponFamily`] (`UNVERIFIED`).
pub const fn viewmodel_family_framing(family: WeaponFamily) -> ViewmodelClassFraming {
    viewmodel_class_framing(WeaponViewmodelClass::from_family(family))
}

/// Computes near-plane-safe per-class ADS iron-sight framing offset `(pos_uu, rot_rad)` for `ads_blend` in
/// `0.0..=1.0` (`UNVERIFIED` host stand-in).
pub fn class_ads_framing_offset(class: WeaponViewmodelClass, ads_blend: f32) -> ([f32; 3], [f32; 3]) {
    let w = combat_smoothstep(ads_blend);
    if w <= 1e-6 {
        return ([0.0; 3], [0.0; 3]);
    }
    let f = viewmodel_class_framing(class);
    clamp_viewmodel_offset_near_plane_safe(
        [
            f.ads_iron_sight_pos_uu[0] * w,
            f.ads_iron_sight_pos_uu[1] * w,
            f.ads_iron_sight_pos_uu[2] * w,
        ],
        [
            f.ads_iron_sight_rot_rad[0] * w,
            f.ads_iron_sight_rot_rad[1] * w,
            f.ads_iron_sight_rot_rad[2] * w,
        ],
    )
}

/// Computes near-plane-safe per-class sprint-lower pose offset `(pos_uu, rot_rad)` with subtle natural figure-8
/// stride sway for `sprint_blend` in `0.0..=1.0` (clean forward lowered carry, zero sideways yaw twist;
/// `UNVERIFIED` host calibration).
pub fn class_sprint_lower_offset(
    class: WeaponViewmodelClass,
    sprint_blend: f32,
    stride_phase_rad: f32,
) -> ([f32; 3], [f32; 3]) {
    let w = combat_smoothstep(sprint_blend);
    if w <= 1e-6 {
        return ([0.0; 3], [0.0; 3]);
    }
    let f = viewmodel_class_framing(class);
    let phase = if stride_phase_rad.is_finite() { f64::from(stride_phase_rad) } else { 0.0 };
    let stride_y = (sin_f64(phase) as f32) * 0.75 * w;
    let stride_z = (cos_f64(phase * 2.0) as f32) * 0.50 * w;
    let stride_roll = (sin_f64(phase) as f32) * 0.012 * w;
    clamp_viewmodel_offset_near_plane_safe(
        [
            f.sprint_lower_pos_uu[0] * w,
            f.sprint_lower_pos_uu[1] * w + stride_y,
            f.sprint_lower_pos_uu[2] * w + stride_z,
        ],
        [
            f.sprint_lower_rot_rad[0] * w,
            f.sprint_lower_rot_rad[1] * w,
            f.sprint_lower_rot_rad[2] * w + stride_roll,
        ],
    )
}

/// Unconditionally stable analytical critically-damped scalar spring (`UNVERIFIED` host feel primitive):
/// integrates $y'' + 2\omega y' + \omega^2 y = 0$ in closed form using `exp_f64`, so it never overshoots,
/// oscillates, or produces NaN/Inf for any finite `dt`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CriticallyDampedSpring {
    pub value: f32,
    pub velocity: f32,
    pub natural_freq: f32,
}

impl Default for CriticallyDampedSpring {
    fn default() -> Self {
        Self::new(0.0, 14.0)
    }
}

impl CriticallyDampedSpring {
    const REST_EPS: f64 = 1e-5;
    const MAX_DT_S: f64 = VIEWMODEL_MAX_DT_S;

    pub fn new(initial: f32, natural_freq: f32) -> Self {
        Self {
            value: if initial.is_finite() { initial } else { 0.0 },
            velocity: 0.0,
            natural_freq: if natural_freq.is_finite() && natural_freq > 0.1 {
                natural_freq.clamp(0.1, 80.0)
            } else {
                14.0
            },
        }
    }

    /// Resets position to `value` and zeroes velocity (non-finite inputs map to `0.0`).
    pub fn reset(&mut self, value: f32) {
        self.value = if value.is_finite() { value } else { 0.0 };
        self.velocity = 0.0;
    }

    /// Adds a bounded velocity impulse (non-finite inputs ignored; self-heals non-finite velocity).
    pub fn add_impulse(&mut self, impulse_vel: f32) {
        if !self.velocity.is_finite() {
            self.velocity = 0.0;
        }
        if impulse_vel.is_finite() {
            let next = f64::from(self.velocity) + f64::from(impulse_vel);
            if next.is_finite() {
                self.velocity = (next.clamp(-200.0, 200.0)) as f32;
            }
        }
    }

    /// Advances the spring toward `target` by `dt` seconds and returns the new finite value.
    pub fn step(&mut self, target: f32, dt: f32) -> f32 {
        if !self.value.is_finite() {
            self.value = 0.0;
        }
        if !self.velocity.is_finite() {
            self.velocity = 0.0;
        }
        let tgt = if target.is_finite() { f64::from(target) } else { f64::from(self.value) };
        if !(dt.is_finite() && dt > 0.0) {
            return self.value;
        }
        let dt_f = f64::from(dt).min(Self::MAX_DT_S);
        let omega = if self.natural_freq.is_finite() && self.natural_freq > 0.1 {
            f64::from(self.natural_freq.clamp(0.1, 80.0))
        } else {
            14.0
        };

        let y0 = f64::from(self.value) - tgt;
        let v0 = f64::from(self.velocity);
        let decay = exp_f64(-omega * dt_f);
        let temp = v0 + omega * y0;
        let y_next = (y0 + temp * dt_f) * decay;
        let v_next = (v0 - omega * temp * dt_f) * decay;

        if !y_next.is_finite() || !v_next.is_finite() {
            self.value = tgt as f32;
            self.velocity = 0.0;
            return self.value;
        }
        if y_next.abs() < Self::REST_EPS && v_next.abs() < Self::REST_EPS {
            self.value = tgt as f32;
            self.velocity = 0.0;
        } else {
            self.value = (tgt + y_next) as f32;
            self.velocity = v_next as f32;
        }
        self.value
    }
}

/// Manufacturer- and class-calibrated critically-damped muzzle-kick spring producing punchy
/// backward kick (`-X`), upward pitch snap, and subtle yaw/roll recovery clamped strictly past
/// the camera near plane (`UNVERIFIED` host gun-feel presentation).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MuzzleKickSpring {
    class: WeaponViewmodelClass,
    manufacturer: WeaponManufacturerFeel,
    kick_x: CriticallyDampedSpring,
    kick_pitch: CriticallyDampedSpring,
    kick_roll: CriticallyDampedSpring,
    shot_parity: bool,
}

impl MuzzleKickSpring {
    pub fn new(class: WeaponViewmodelClass, manufacturer: WeaponManufacturerFeel) -> Self {
        let framing = viewmodel_class_framing(class);
        let freq_scale = match manufacturer {
            WeaponManufacturerFeel::Jakobs => 1.25,
            WeaponManufacturerFeel::Dahl => 1.15,
            WeaponManufacturerFeel::Vladof => 1.12,
            WeaponManufacturerFeel::Bandit => 0.82,
            WeaponManufacturerFeel::Maliwan => 0.95,
            _ => 1.0,
        };
        let omega = (framing.recoil_stiffness * freq_scale).clamp(6.0, 48.0);
        Self {
            class,
            manufacturer,
            kick_x: CriticallyDampedSpring::new(0.0, omega * 1.1),
            kick_pitch: CriticallyDampedSpring::new(0.0, omega),
            kick_roll: CriticallyDampedSpring::new(0.0, omega * 0.9),
            shot_parity: false,
        }
    }

    /// Constructs a [`MuzzleKickSpring`] from an optional Borderlands 2 manufacturer string
    /// (`"Bandit"`, `"Dahl"`, `"Hyperion"`, `"Jakobs"`, `"Maliwan"`, `"Tediore"`, `"Torgue"`,
    /// `"Vladof"`; `UNVERIFIED` host gun-feel presentation).
    pub fn for_manufacturer_name(class: WeaponViewmodelClass, manufacturer: Option<&str>) -> Self {
        Self::new(class, WeaponManufacturerFeel::from_name(manufacturer))
    }

    /// ADS recoil attenuation floor for `manufacturer` (`0.85` Maliwan, `0.35` default;
    /// `UNVERIFIED` host gun-feel presentation).
    pub const fn manufacturer_ads_recoil_floor(manufacturer: WeaponManufacturerFeel) -> f32 {
        match manufacturer {
            WeaponManufacturerFeel::Maliwan => 0.85,
            _ => 0.35,
        }
    }

    /// Injects one fired shot's muzzle kick impulse, damped cleanly during ADS by
    /// `ZoomedRecoilAnimScale` (`0.9` Maliwan, `0.1` default -> soft-clamped floor `0.35` so
    /// iron-sight shots remain crisp and tactile; `UNVERIFIED` host feel).
    pub fn on_shot(&mut self, ads_blend: f32) {
        let framing = viewmodel_class_framing(self.class);
        let ads = if ads_blend.is_finite() { ads_blend.clamp(0.0, 1.0) } else { 0.0 };
        let ads_floor = if self.manufacturer == WeaponManufacturerFeel::Maliwan {
            0.85
        } else {
            0.35
        };
        let ads_scale = 1.0 - (1.0 - ads_floor) * ads;
        let (x_imp, pitch_imp, roll_imp) = match self.manufacturer {
            WeaponManufacturerFeel::Jakobs => (-28.0, 1.45, 0.42),
            WeaponManufacturerFeel::Maliwan => (-15.0, 0.72, 0.24),
            WeaponManufacturerFeel::Dahl => (-16.0, 0.70, 0.18),
            WeaponManufacturerFeel::Tediore => (-18.0, 0.85, 0.28),
            WeaponManufacturerFeel::Vladof => (-17.5, 0.82, 0.30),
            WeaponManufacturerFeel::Bandit => (-22.0, 1.05, 0.56),
            WeaponManufacturerFeel::Torgue => (-26.0, 1.35, 0.48),
            WeaponManufacturerFeel::Hyperion | WeaponManufacturerFeel::Standard => (-18.0, 0.88, 0.26),
        };
        let sign = if self.shot_parity { 1.0 } else { -1.0 };
        self.shot_parity = !self.shot_parity;
        self.kick_x.add_impulse(x_imp * ads_scale);
        self.kick_pitch.add_impulse(pitch_imp * framing.recoil_pitch_scale * ads_scale);
        self.kick_roll.add_impulse(roll_imp * framing.recoil_roll_scale * ads_scale * sign);
    }

    /// Advances kick recovery over `dt` seconds and returns near-plane-safe camera-space
    /// `(pos_uu, [pitch, yaw, roll]_rad)` muzzle-kick offset (`UNVERIFIED`).
    ///
    /// Clamps `kick_x <= 0.0` (strictly rearward) and `kick_pitch >= 0.0` (never dips below rest)
    /// so rapid SMG/AR/Jakobs shots never jitter or overshoot below the resting sight line.
    pub fn step(&mut self, dt: f32) -> ([f32; 3], [f32; 3]) {
        let mut x = self.kick_x.step(0.0, dt);
        let mut pitch = self.kick_pitch.step(0.0, dt);
        let mut roll = self.kick_roll.step(0.0, dt);
        if !x.is_finite() || x > 0.0 {
            x = 0.0;
            self.kick_x.reset(0.0);
        }
        if !pitch.is_finite() || pitch < 0.0 {
            pitch = 0.0;
            self.kick_pitch.reset(0.0);
        }
        if !roll.is_finite() {
            roll = 0.0;
            self.kick_roll.reset(0.0);
        }
        clamp_viewmodel_offset_near_plane_safe([x, 0.0, pitch * 1.4], [pitch, 0.0, roll])
    }

    pub fn current_offset(&self) -> ([f32; 3], [f32; 3]) {
        clamp_viewmodel_offset_near_plane_safe(
            [self.kick_x.value, 0.0, self.kick_pitch.value * 1.4],
            [self.kick_pitch.value, 0.0, self.kick_roll.value],
        )
    }

    /// Weapon class driving this spring's stiffness and recoil scaling.
    pub const fn class(&self) -> WeaponViewmodelClass {
        self.class
    }

    /// Manufacturer feel driving this spring's recoil cadence and ADS floor.
    pub const fn manufacturer(&self) -> WeaponManufacturerFeel {
        self.manufacturer
    }

    /// True once all recoil spring axes have returned to rest (`value == 0.0` and `velocity == 0.0`).
    pub fn has_settled(&self) -> bool {
        self.kick_x.value == 0.0
            && self.kick_x.velocity == 0.0
            && self.kick_pitch.value == 0.0
            && self.kick_pitch.velocity == 0.0
            && self.kick_roll.value == 0.0
            && self.kick_roll.velocity == 0.0
    }

    pub fn reset(&mut self) {
        self.kick_x.reset(0.0);
        self.kick_pitch.reset(0.0);
        self.kick_roll.reset(0.0);
    }
}

/// Frame-rate-independent stow and raise speed profile (exponential decay rate in `1/s`) for a
/// [`WeaponViewmodelClass`] (`UNVERIFIED` host gun-feel tuning: snappy Pistol/SMG, medium AR/Shotgun,
/// weighty Sniper/RocketLauncher).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WeaponDrawSpeedProfile {
    /// Exponential rate (`1/s`) lowering the outgoing weapon to `draw_raise_blend = 0.0`.
    pub stow_rate_per_s: f32,
    /// Exponential rate (`1/s`) raising the incoming weapon to `draw_raise_blend = 1.0`.
    pub raise_rate_per_s: f32,
}

/// Per-weapon-class draw/stow exponential rate profile (`UNVERIFIED` host tuning).
pub const fn weapon_draw_speed_profile(class: WeaponViewmodelClass) -> WeaponDrawSpeedProfile {
    let (stow, raise) = match class {
        WeaponViewmodelClass::Pistol => (12.0, 9.5),
        WeaponViewmodelClass::Smg => (10.5, 8.5),
        WeaponViewmodelClass::AssaultRifle => (8.0, 6.2),
        WeaponViewmodelClass::Shotgun => (7.4, 5.6),
        WeaponViewmodelClass::SniperRifle => (5.8, 4.4),
        WeaponViewmodelClass::RocketLauncher => (4.8, 3.6),
    };
    WeaponDrawSpeedProfile { stow_rate_per_s: stow, raise_rate_per_s: raise }
}

/// Phase of a first-person weapon draw/stow switch transition (`UNVERIFIED` host state machine).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum WeaponDrawTransition {
    Stowed,
    Stowing,
    Raising,
    #[default]
    Ready,
}

/// Frame-rate-independent first-person weapon draw/stow state machine (`UNVERIFIED` host curve):
/// - `draw_raise_blend` is always finite in `0.0..=1.0` (`0.0 = stowed low/pitched down`, `1.0 = ready`).
/// - [`Self::request_switch`] drives `Ready/Raising -> Stowing -> swap active_class -> Raising -> Ready`.
/// - Uses analytical `exp(-rate * dt)` convergence clamped to [`VIEWMODEL_MAX_DT_S`] with full NaN/zero-dt guards.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WeaponDrawState {
    active_class: WeaponViewmodelClass,
    pending_class: Option<WeaponViewmodelClass>,
    draw_raise_blend: f32,
    phase: WeaponDrawTransition,
}

impl WeaponDrawState {
    /// Blend threshold where `Stowing` swaps to `pending_class` and flips to `Raising` (`UNVERIFIED`).
    const STOW_SWAP_EPS: f64 = 0.02;
    /// Blend threshold where `Raising` snaps cleanly to exact `1.0` (`Ready`, `UNVERIFIED`).
    const RAISE_READY_EPS: f64 = 0.005;

    /// Creates a newly equipped weapon state starting stowed (`draw_raise_blend = 0.0`) and raising.
    pub const fn new(class: WeaponViewmodelClass) -> Self {
        Self {
            active_class: class,
            pending_class: None,
            draw_raise_blend: 0.0,
            phase: WeaponDrawTransition::Raising,
        }
    }

    /// Creates a weapon state already fully raised at rest (`draw_raise_blend = 1.0`, `Ready`).
    pub const fn ready(class: WeaponViewmodelClass) -> Self {
        Self {
            active_class: class,
            pending_class: None,
            draw_raise_blend: 1.0,
            phase: WeaponDrawTransition::Ready,
        }
    }

    /// Requests a smooth switch (`stow -> swap -> raise`) to `target_class`.
    /// Requesting the already-active class cancels any pending swap and resumes raising.
    pub fn request_switch(&mut self, target_class: WeaponViewmodelClass) {
        if target_class == self.active_class {
            self.pending_class = None;
            if self.draw_raise_blend >= 1.0 - (Self::RAISE_READY_EPS as f32) {
                self.draw_raise_blend = 1.0;
                self.phase = WeaponDrawTransition::Ready;
            } else {
                self.phase = WeaponDrawTransition::Raising;
            }
            return;
        }
        self.pending_class = Some(target_class);
        if self.draw_raise_blend <= (Self::STOW_SWAP_EPS as f32) {
            self.active_class = target_class;
            self.pending_class = None;
            self.draw_raise_blend = 0.0;
            self.phase = WeaponDrawTransition::Raising;
        } else {
            self.phase = WeaponDrawTransition::Stowing;
        }
    }

    /// Advances the draw/stow transition by `dt` seconds (frame-rate-independent exponential curve;
    /// NaN/Inf/zero/negative `dt` is ignored safely). Returns the sanitized `draw_raise_blend` in `0.0..=1.0`.
    pub fn step(&mut self, dt: f32) -> f32 {
        if !self.draw_raise_blend.is_finite() {
            self.draw_raise_blend = 1.0;
            self.phase = WeaponDrawTransition::Ready;
            self.pending_class = None;
        } else {
            self.draw_raise_blend = self.draw_raise_blend.clamp(0.0, 1.0);
        }
        if !(dt.is_finite() && dt > 0.0) {
            return self.draw_raise_blend;
        }
        let dt_f = f64::from(dt).min(VIEWMODEL_MAX_DT_S);
        let profile = weapon_draw_speed_profile(self.active_class);
        match self.phase {
            WeaponDrawTransition::Ready => {
                self.draw_raise_blend = 1.0;
            }
            WeaponDrawTransition::Stowed => {
                if let Some(next) = self.pending_class.take() {
                    self.active_class = next;
                    self.draw_raise_blend = 0.0;
                    self.phase = WeaponDrawTransition::Raising;
                } else {
                    self.draw_raise_blend = 0.0;
                }
            }
            WeaponDrawTransition::Stowing => {
                let rate = f64::from(profile.stow_rate_per_s.max(0.5));
                let next = f64::from(self.draw_raise_blend) * exp_f64(-rate * dt_f);
                if !next.is_finite() || next <= Self::STOW_SWAP_EPS {
                    self.draw_raise_blend = 0.0;
                    if let Some(swap) = self.pending_class.take() {
                        self.active_class = swap;
                        self.phase = WeaponDrawTransition::Raising;
                    } else {
                        self.phase = WeaponDrawTransition::Stowed;
                    }
                } else {
                    self.draw_raise_blend = (next as f32).clamp(0.0, 1.0);
                }
            }
            WeaponDrawTransition::Raising => {
                let rate = f64::from(profile.raise_rate_per_s.max(0.5));
                let rem = (1.0 - f64::from(self.draw_raise_blend)).max(0.0) * exp_f64(-rate * dt_f);
                if !rem.is_finite() || rem <= Self::RAISE_READY_EPS {
                    self.draw_raise_blend = 1.0;
                    self.phase = WeaponDrawTransition::Ready;
                } else {
                    self.draw_raise_blend = ((1.0 - rem) as f32).clamp(0.0, 1.0);
                }
            }
        }
        self.draw_raise_blend
    }

    /// Evaluates the current near-plane-safe `(pos_uu, [pitch, yaw, roll]_rad)` draw/stow pose offset
    /// (`[0.0; 3]` at `draw_raise_blend == 1.0`; `UNVERIFIED`).
    pub fn pose_offset(&self) -> ([f32; 3], [f32; 3]) {
        evaluate_equip_holster_pose(self.active_class, self.draw_raise_blend, false)
    }

    /// Immediately resets to `class` fully ready (`draw_raise_blend = 1.0`).
    pub fn reset_ready(&mut self, class: WeaponViewmodelClass) {
        self.active_class = class;
        self.pending_class = None;
        self.draw_raise_blend = 1.0;
        self.phase = WeaponDrawTransition::Ready;
    }

    pub const fn active_class(&self) -> WeaponViewmodelClass {
        self.active_class
    }

    pub const fn pending_class(&self) -> Option<WeaponViewmodelClass> {
        self.pending_class
    }

    pub const fn draw_raise_blend(&self) -> f32 {
        self.draw_raise_blend
    }

    pub const fn phase(&self) -> WeaponDrawTransition {
        self.phase
    }

    pub const fn is_ready(&self) -> bool {
        matches!(self.phase, WeaponDrawTransition::Ready)
    }

    pub const fn is_stowing(&self) -> bool {
        matches!(self.phase, WeaponDrawTransition::Stowing)
    }
}

/// ADS sway damping floor for `(class, is_scoped)` (`UNVERIFIED` host tuning).
/// Scoped Sniper Rifles and Assault Rifles receive the strongest damping of walk-bob and look-lag
/// while preserving subtle organic breathing sway.
pub const fn scoped_ads_sway_damp_floor(class: WeaponViewmodelClass, is_scoped: bool) -> f32 {
    if is_scoped {
        match class {
            WeaponViewmodelClass::SniperRifle => 0.03,
            WeaponViewmodelClass::AssaultRifle => 0.05,
            WeaponViewmodelClass::Shotgun
            | WeaponViewmodelClass::RocketLauncher
            | WeaponViewmodelClass::Smg
            | WeaponViewmodelClass::Pistol => 0.07,
        }
    } else {
        match class {
            WeaponViewmodelClass::SniperRifle => 0.08,
            WeaponViewmodelClass::AssaultRifle
            | WeaponViewmodelClass::Shotgun
            | WeaponViewmodelClass::RocketLauncher => VIEW_MODEL_LEADING_ZOOMED_SCALE,
            WeaponViewmodelClass::Pistol | WeaponViewmodelClass::Smg => 0.14,
        }
    }
}

/// Damped look-lag, walk-bob, and organic breathing sway sample returned by
/// [`evaluate_ads_sway_and_breathing`] (`UNVERIFIED` host feel).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AdsSwayDampingSample {
    /// Multiplier in `0.03..=1.0` applied to mouse-turn viewmodel lag.
    pub look_lag_scale: f32,
    /// Damped walk-bob intensity after smooth ADS attenuation.
    pub walk_bob_scale: f32,
    /// Subtle organic breathing translation `[dx_fwd, dy_right, dz_up]` uu.
    pub breath_pos_uu: [f32; 3],
    /// Subtle organic breathing rotation `[pitch, yaw, roll]` rad.
    pub breath_rot_rad: [f32; 3],
}

/// Smoothly dampens procedural weapon walk-bob and mouse-turn lag as `ads_blend` approaches `1.0`,
/// with strongest damping on scoped Sniper/AR while keeping subtle organic breathing sway (`UNVERIFIED`).
pub fn evaluate_ads_sway_and_breathing(
    class: WeaponViewmodelClass,
    is_scoped: bool,
    ads_blend: f32,
    walk_bob_scale: f32,
    breath_time_s: f32,
) -> AdsSwayDampingSample {
    let smooth_ads = combat_smoothstep(ads_blend);
    let floor = scoped_ads_sway_damp_floor(class, is_scoped);
    let look_lag_scale = (1.0 - (1.0 - floor) * smooth_ads).clamp(floor, 1.0);
    let clean_walk = if walk_bob_scale.is_finite() { walk_bob_scale.clamp(0.0, 2.0) } else { 0.0 };
    let damped_walk_bob = (clean_walk * look_lag_scale).clamp(0.0, 2.0);
    let t = if breath_time_s.is_finite() { f64::from(breath_time_s) } else { 0.0 };
    // Slow organic breathing cycle (~0.27 Hz vertical, ~0.135 Hz lateral sway; UNVERIFIED).
    let breath_amp = if is_scoped {
        0.55 + 0.45 * (1.0 - smooth_ads)
    } else {
        0.40 + 0.60 * (1.0 - smooth_ads)
    };
    let v_wave = sin_f64(t * 1.7) as f32;
    let h_wave = sin_f64(t * 0.85) as f32;
    let (breath_pos_uu, breath_rot_rad) = clamp_viewmodel_offset_near_plane_safe(
        [0.0, h_wave * 0.08 * breath_amp, v_wave * 0.14 * breath_amp],
        [
            v_wave * 0.0032 * breath_amp,
            h_wave * 0.0020 * breath_amp,
            h_wave * 0.0012 * breath_amp,
        ],
    );
    AdsSwayDampingSample {
        look_lag_scale,
        walk_bob_scale: damped_walk_bob,
        breath_pos_uu,
        breath_rot_rad,
    }
}

/// Per-weapon-class sprint tilt/cant roll and pitch dip profile (`UNVERIFIED` host tuning).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SprintTiltProfile {
    /// Camera-space carry shift `[dx_fwd, dy_right, dz_up]` uu at full sprint tilt.
    pub pos_uu: [f32; 3],
    /// Downward pitch dip (rad, negative) at full sprint tilt.
    pub pitch_dip_rad: f32,
    /// Inward cant roll (rad, positive) at full sprint tilt.
    pub cant_roll_rad: f32,
    /// Slight yaw tuck (rad, negative) across the chest at full sprint tilt.
    pub yaw_tuck_rad: f32,
}

/// Returns per-weapon-class sprint tilt/cant roll and pitch dip tuning (`UNVERIFIED` host feel).
pub const fn sprint_tilt_profile(class: WeaponViewmodelClass) -> SprintTiltProfile {
    let (pos_uu, pitch_dip_rad, cant_roll_rad, yaw_tuck_rad) = match class {
        WeaponViewmodelClass::Pistol => ([0.8, -0.8, -2.6], -0.18, 0.16, -0.06),
        WeaponViewmodelClass::Smg => ([1.0, -1.0, -3.0], -0.20, 0.20, -0.08),
        WeaponViewmodelClass::AssaultRifle => ([1.2, -1.2, -3.4], -0.22, 0.24, -0.10),
        WeaponViewmodelClass::Shotgun => ([1.4, -1.4, -3.6], -0.24, 0.26, -0.11),
        WeaponViewmodelClass::SniperRifle => ([1.6, -1.5, -4.0], -0.26, 0.22, -0.12),
        WeaponViewmodelClass::RocketLauncher => ([1.8, -1.2, -4.4], -0.28, 0.18, -0.09),
    };
    SprintTiltProfile { pos_uu, pitch_dip_rad, cant_roll_rad, yaw_tuck_rad }
}

/// Evaluates near-plane-safe per-family sprint tilt/cant roll & pitch dip `(pos_uu, [pitch, yaw, roll]_rad)`,
/// smoothly attenuated by `ads_blend` and suppressed when `is_firing` (`UNVERIFIED` host feel).
pub fn evaluate_sprint_tilt_pose(
    class: WeaponViewmodelClass,
    sprint_blend: f32,
    ads_blend: f32,
    is_firing: bool,
    stride_phase_rad: f32,
) -> ([f32; 3], [f32; 3]) {
    if is_firing {
        return ([0.0; 3], [0.0; 3]);
    }
    let ads_gate = 1.0 - combat_smoothstep(ads_blend);
    let w = (combat_smoothstep(sprint_blend) * ads_gate).clamp(0.0, 1.0);
    if w <= 1e-6 {
        return ([0.0; 3], [0.0; 3]);
    }
    let prof = sprint_tilt_profile(class);
    let phase = if stride_phase_rad.is_finite() { f64::from(stride_phase_rad) } else { 0.0 };
    let stride_y = (sin_f64(phase) as f32) * 0.55 * w;
    let stride_z = (cos_f64(phase * 2.0) as f32) * 0.35 * w;
    let stride_roll = (sin_f64(phase) as f32) * 0.025 * w;
    clamp_viewmodel_offset_near_plane_safe(
        [
            prof.pos_uu[0] * w,
            prof.pos_uu[1] * w + stride_y,
            prof.pos_uu[2] * w + stride_z,
        ],
        [
            prof.pitch_dip_rad * w,
            prof.yaw_tuck_rad * w,
            prof.cant_roll_rad * w + stride_roll,
        ],
    )
}

/// Frame-rate-independent sprint tilt blend controller ensuring smooth exit when firing or ADSing
/// and smooth re-entry when resuming sprint (`UNVERIFIED` host gun-feel primitive).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct SprintTiltController {
    sprint_blend: f32,
}

impl SprintTiltController {
    /// Exponential blend-in rate (`1/s`) when entering sprint (`UNVERIFIED`).
    const ENTER_RATE_PER_S: f64 = 7.5;
    /// Faster exponential blend-out rate (`1/s`) when exiting sprint to fire or ADS (`UNVERIFIED`).
    const EXIT_RATE_PER_S: f64 = 16.0;

    pub const fn new() -> Self {
        Self { sprint_blend: 0.0 }
    }

    pub const fn blend(&self) -> f32 {
        self.sprint_blend
    }

    pub fn reset(&mut self) {
        self.sprint_blend = 0.0;
    }

    /// Steps `sprint_blend` toward `1.0` only when `sprinting && !is_firing && ads_blend < 0.05`,
    /// otherwise exits smoothly toward `0.0` at a faster rate so firing/ADS feel responsive.
    pub fn step(&mut self, dt: f32, sprinting: bool, ads_blend: f32, is_firing: bool) -> f32 {
        if !self.sprint_blend.is_finite() {
            self.sprint_blend = 0.0;
        } else {
            self.sprint_blend = self.sprint_blend.clamp(0.0, 1.0);
        }
        if !(dt.is_finite() && dt > 0.0) {
            return self.sprint_blend;
        }
        let ads = if ads_blend.is_finite() { ads_blend.clamp(0.0, 1.0) } else { 0.0 };
        let target = if sprinting && !is_firing && ads < 0.05 { 1.0 } else { 0.0 };
        let rate = if target > self.sprint_blend {
            Self::ENTER_RATE_PER_S
        } else {
            Self::EXIT_RATE_PER_S
        };
        let dt_f = f64::from(dt).min(VIEWMODEL_MAX_DT_S);
        let alpha = 1.0 - exp_f64(-rate * dt_f);
        let next = f64::from(self.sprint_blend) + (f64::from(target) - f64::from(self.sprint_blend)) * alpha;
        self.sprint_blend = if next.is_finite() {
            if (next - f64::from(target)).abs() < 1e-4 {
                target
            } else {
                (next as f32).clamp(0.0, 1.0)
            }
        } else {
            target
        };
        self.sprint_blend
    }

    /// Evaluates the current near-plane-safe sprint tilt `(pos_uu, rot_rad)` using this controller's blend.
    pub fn pose(&self, class: WeaponViewmodelClass, stride_phase_rad: f32) -> ([f32; 3], [f32; 3]) {
        evaluate_sprint_tilt_pose(class, self.sprint_blend, 0.0, false, stride_phase_rad)
    }
}

/// Four-beat procedural reload cadence phase (`dip -> mag-out/pump -> seat -> return`; `UNVERIFIED`
/// host fallback animation feel when a weapon lacks cooked reload anims).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ReloadCadencePhase {
    Dip,
    MagOutOrPump,
    Seat,
    Return,
}

/// Evaluated procedural reload cadence pose returned by [`evaluate_reload_cadence_pose`] (`UNVERIFIED`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ReloadCadencePose {
    pub phase: ReloadCadencePhase,
    pub pos_offset_uu: [f32; 3],
    pub rot_offset_rad: [f32; 3],
}

/// Evaluates a clean, non-clipping four-beat procedural reload cadence curve
/// (`Dip -> MagOutOrPump -> Seat -> Return`) across `progress_0_to_1 in 0.0..=1.0`, guaranteed zero
/// at both endpoints (`0.0` and `1.0`), safe for non-finite inputs, and clamped strictly near-plane-safe
/// (`UNVERIFIED` host gun-feel fallback).
pub fn evaluate_reload_cadence_pose(
    class: WeaponViewmodelClass,
    progress_0_to_1: f32,
) -> ReloadCadencePose {
    let p = if progress_0_to_1.is_finite() { progress_0_to_1.clamp(0.0, 1.0) } else { 0.0 };
    if p <= 1e-6 {
        return ReloadCadencePose {
            phase: ReloadCadencePhase::Dip,
            pos_offset_uu: [0.0; 3],
            rot_offset_rad: [0.0; 3],
        };
    }
    if p >= 1.0 - 1e-6 {
        return ReloadCadencePose {
            phase: ReloadCadencePhase::Return,
            pos_offset_uu: [0.0; 3],
            rot_offset_rad: [0.0; 3],
        };
    }
    let framing = viewmodel_class_framing(class);
    let is_shotgun = class == WeaponViewmodelClass::Shotgun;
    let (phase, raw_pos, raw_rot) = if p < 0.22 {
        // Beat 1: Dip smoothly into reload pocket.
        let u = combat_smoothstep(p / 0.22);
        (
            ReloadCadencePhase::Dip,
            [
                framing.reload_dip_pos_uu[0] * u,
                framing.reload_dip_pos_uu[1] * u,
                framing.reload_dip_pos_uu[2] * u,
            ],
            [
                framing.reload_dip_rot_rad[0] * u,
                framing.reload_dip_rot_rad[1] * u,
                framing.reload_dip_rot_rad[2] * u,
            ],
        )
    } else if p < 0.56 {
        // Beat 2: Mag-out drop & lateral pull (or tactile pump fore-and-aft cycle on Shotgun).
        let u = ((p - 0.22) / 0.34).clamp(0.0, 1.0);
        let wave = (sin_f64(std::f64::consts::PI * f64::from(u)) as f32).clamp(0.0, 1.0);
        let (dx, dy, dz, dpitch) = if is_shotgun {
            (-1.6 * wave, 0.35 * wave, 0.75 * wave, 0.09 * wave)
        } else {
            (-0.4 * wave, -0.85 * wave, -0.95 * wave, -0.06 * wave)
        };
        (
            ReloadCadencePhase::MagOutOrPump,
            [
                framing.reload_dip_pos_uu[0] + dx,
                framing.reload_dip_pos_uu[1] + dy,
                framing.reload_dip_pos_uu[2] + dz,
            ],
            [
                framing.reload_dip_rot_rad[0] + dpitch,
                framing.reload_dip_rot_rad[1],
                framing.reload_dip_rot_rad[2] + 0.06 * wave,
            ],
        )
    } else if p < 0.76 {
        // Beat 3: Firm upward seat tap locking the magazine/shell tube home.
        let u = ((p - 0.56) / 0.20).clamp(0.0, 1.0);
        let tap = (sin_f64(std::f64::consts::PI * f64::from(u)) as f32).clamp(0.0, 1.0);
        (
            ReloadCadencePhase::Seat,
            [
                framing.reload_dip_pos_uu[0] + 0.35 * tap,
                framing.reload_dip_pos_uu[1],
                framing.reload_dip_pos_uu[2] + 1.5 * tap,
            ],
            [
                framing.reload_dip_rot_rad[0] + 0.11 * tap,
                framing.reload_dip_rot_rad[1],
                framing.reload_dip_rot_rad[2] - 0.05 * tap,
            ],
        )
    } else {
        // Beat 4: Clean ease return back to ready sight picture (exact zero at p == 1.0).
        let u = combat_smoothstep((p - 0.76) / 0.24);
        let inv = 1.0 - u;
        let settle = (sin_f64(std::f64::consts::PI * f64::from(u)) as f32).clamp(0.0, 1.0);
        (
            ReloadCadencePhase::Return,
            [
                framing.reload_dip_pos_uu[0] * inv - 0.55 * settle,
                framing.reload_dip_pos_uu[1] * inv,
                framing.reload_dip_pos_uu[2] * inv + 0.35 * settle,
            ],
            [
                framing.reload_dip_rot_rad[0] * inv + 0.04 * settle,
                framing.reload_dip_rot_rad[1] * inv,
                framing.reload_dip_rot_rad[2] * inv,
            ],
        )
    };
    let (pos_offset_uu, rot_offset_rad) = clamp_viewmodel_offset_near_plane_safe(raw_pos, raw_rot);
    ReloadCadencePose {
        phase,
        pos_offset_uu,
        rot_offset_rad,
    }
}

/// Evaluates a smooth, monotonic, near-plane-safe equip-raise (`is_holster == false`, `progress 0 -> 1`
/// raises weapon from `equip_dip_z_uu` / `equip_pitch_rad` cleanly to `[0, 0, 0]`) or holster-stow
/// (`is_holster == true`, `progress 0 -> 1` lowers weapon smoothly from `[0, 0, 0]` into stow) offset
/// `(pos_uu, [pitch, yaw, roll]_rad)` (`UNVERIFIED` host gun-feel curve).
pub fn evaluate_equip_holster_pose(
    class: WeaponViewmodelClass,
    progress_0_to_1: f32,
    is_holster: bool,
) -> ([f32; 3], [f32; 3]) {
    let p = if progress_0_to_1.is_finite() { progress_0_to_1.clamp(0.0, 1.0) } else { 0.0 };
    let w = if is_holster {
        combat_smoothstep(p)
    } else {
        1.0 - combat_smoothstep(p)
    };
    if w <= 1e-6 {
        return ([0.0; 3], [0.0; 3]);
    }
    let framing = viewmodel_class_framing(class);
    clamp_viewmodel_offset_near_plane_safe(
        [-1.0 * w, 0.8 * w, framing.equip_dip_z_uu * w],
        [framing.equip_pitch_rad * w, -0.06 * w, 0.12 * w],
    )
}

/// Evaluates a C1-smooth, near-plane-safe camera-space melee swing offset `(pos_uu, [pitch, yaw, roll]_rad)`
/// across `melee_t in 0.0..=1.0` (exact `[0.0; 3]` at `<= 0.0`, `>= 1.0`, and non-finite inputs;
/// **UNVERIFIED** host gun-feel curve).
pub fn evaluate_melee_swing_pose(melee_t: f32) -> ([f32; 3], [f32; 3]) {
    if !melee_t.is_finite() || melee_t <= 0.0 || melee_t >= 1.0 {
        return ([0.0; 3], [0.0; 3]);
    }
    let (pos, rot) = ads_rig_camera_offset(WeaponFamily::Pistol, CombatViewmodelPose::new(0.0, melee_t, 0.0));
    clamp_viewmodel_offset_near_plane_safe(pos, rot)
}

/// Evaluates a C1-smooth, near-plane-safe camera-space viewmodel offset `(pos_uu, [pitch, yaw, roll]_rad)`
/// for Maya's Siren left-hand Phaselock cast (or miss fizzle), tilting the held weapon slightly right and
/// downward while her left hand snaps forward to cast (`UNVERIFIED` host gun-feel curve).
///
/// Exact `[0.0; 3]` for non-finite inputs, `elapsed_sec <= 0.0`, `elapsed_sec >= duration_sec`, or
/// non-positive `duration_sec`.
pub fn evaluate_phaselock_cast_offset(
    elapsed_sec: f64,
    duration_sec: f64,
    is_miss: bool,
) -> ([f32; 3], [f32; 3]) {
    let w = crate::anim::arms::phaselock_cast_envelope(
        elapsed_sec,
        duration_sec,
        crate::anim::arms::PHASELOCK_BLEND_IN_SECS,
        crate::anim::arms::PHASELOCK_BLEND_OUT_SECS,
    );
    if !(w.is_finite() && w > 1e-6) {
        return ([0.0; 3], [0.0; 3]);
    }
    let wf = w as f32;
    let notify = if is_miss {
        crate::anim::arms::PHASELOCK_MISS_HAND_FX_NOTIFY_SECS
    } else {
        crate::anim::arms::PHASELOCK_CAST_HAND_FX_NOTIFY_SECS
    };
    let snap_window = if is_miss { 0.09 } else { 0.14 };
    let dist = (elapsed_sec - notify).abs();
    let snap = if dist < snap_window {
        let u = (1.0 - dist / snap_window).clamp(0.0, 1.0);
        (u * u * (3.0 - 2.0 * u)) as f32
    } else { 0.0 };
    let scale = if is_miss { 0.65 } else { 1.0 };
    clamp_viewmodel_offset_near_plane_safe(
        [
            (-1.4 * wf + 0.6 * snap) * scale,
            (2.4 * wf + 0.5 * snap) * scale,
            (-2.0 * wf + 0.8 * snap) * scale,
        ],
        [
            (-0.08 * wf + 0.06 * snap) * scale,
            (0.07 * wf) * scale,
            (0.14 * wf + 0.04 * snap) * scale,
        ],
    )
}

/// Distinct phase within a weapon reload animation curve (`UNVERIFIED` host presentation).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ReloadAnimPhase {
    MagOut,
    MagSwap,
    BoltChamber,
    TedioreThrowPrep,
    TedioreThrowRelease,
    TedioreDigistructRise,
}

/// Evaluated reload-phase viewmodel pose returned by [`evaluate_reload_phase_pose`] (`UNVERIFIED`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ReloadPhasePose {
    pub phase: ReloadAnimPhase,
    pub pos_offset_uu: [f32; 3],
    pub rot_offset_rad: [f32; 3],
    /// Normalized throw-prep readiness in `0.0..=1.0` (`> 0.0` during Tediore throw windup/release).
    pub throw_prep_weight: f32,
}

/// Evaluates a smooth multi-phase reload animation offset `(pos_offset_uu, rot_offset_rad)` across
/// `progress_0_to_1 in 0.0..=1.0` for standard mag-swap reloads (`MagOut -> MagSwap -> BoltChamber`)
/// and Tediore reload-throw reloads (`TedioreThrowPrep -> TedioreThrowRelease -> TedioreDigistructRise`),
/// clamped strictly near-plane-safe (`UNVERIFIED` host feel).
pub fn evaluate_reload_phase_pose(
    class: WeaponViewmodelClass,
    progress_0_to_1: f32,
    refill_pct: f32,
    is_tediore_throw: bool,
) -> ReloadPhasePose {
    let p = if progress_0_to_1.is_finite() { progress_0_to_1.clamp(0.0, 1.0) } else { 0.0 };
    let refill = if refill_pct.is_finite() {
        refill_pct.clamp(0.35, 0.90)
    } else {
        0.75
    };
    let framing = viewmodel_class_framing(class);

    if is_tediore_throw {
        let (phase, raw_pos, raw_rot, prep_w) = if p < 0.24 {
            let u = combat_smoothstep(p / 0.24);
            (
                ReloadAnimPhase::TedioreThrowPrep,
                [-2.4 * u, 2.2 * u, 3.2 * u],
                [0.26 * u, -0.18 * u, 0.22 * u],
                u,
            )
        } else if p < 0.48 {
            let u = combat_smoothstep((p - 0.24) / 0.24);
            (
                ReloadAnimPhase::TedioreThrowRelease,
                [-2.4 + 10.4 * u, 2.2 - 4.2 * u, 3.2 - 5.2 * u],
                [0.26 - 0.62 * u, -0.18 + 0.10 * u, 0.22 - 0.36 * u],
                1.0 - u,
            )
        } else {
            let u = combat_smoothstep((p - 0.48) / 0.52);
            let inv = 1.0 - u;
            (
                ReloadAnimPhase::TedioreDigistructRise,
                [-1.2 * inv, 0.0, framing.equip_dip_z_uu * inv],
                [framing.equip_pitch_rad * inv, 0.0, 0.14 * inv],
                0.0,
            )
        };
        let (pos_offset_uu, rot_offset_rad) = clamp_viewmodel_offset_near_plane_safe(raw_pos, raw_rot);
        return ReloadPhasePose {
            phase,
            pos_offset_uu,
            rot_offset_rad,
            throw_prep_weight: prep_w,
        };
    }

    let (phase, raw_pos, raw_rot) = if p < 0.28 {
        let u = combat_smoothstep(p / 0.28);
        (
            ReloadAnimPhase::MagOut,
            [
                framing.reload_dip_pos_uu[0] * u,
                framing.reload_dip_pos_uu[1] * u,
                framing.reload_dip_pos_uu[2] * u,
            ],
            [
                framing.reload_dip_rot_rad[0] * u,
                framing.reload_dip_rot_rad[1] * u,
                framing.reload_dip_rot_rad[2] * u,
            ],
        )
    } else if p < refill {
        let span = (refill - 0.28).max(0.05);
        let u = ((p - 0.28) / span).clamp(0.0, 1.0);
        // Subtle tactile mag-seat bump near the end of MagSwap.
        let seat_bump = (sin_f64(std::f64::consts::PI * f64::from(u)) as f32).clamp(0.0, 1.0) * 1.1;
        (
            ReloadAnimPhase::MagSwap,
            [
                framing.reload_dip_pos_uu[0],
                framing.reload_dip_pos_uu[1],
                framing.reload_dip_pos_uu[2] + seat_bump,
            ],
            [
                framing.reload_dip_rot_rad[0] + seat_bump * 0.05,
                framing.reload_dip_rot_rad[1],
                framing.reload_dip_rot_rad[2],
            ],
        )
    } else {
        let span = (1.0 - refill).max(0.05);
        let u = combat_smoothstep((p - refill) / span);
        let inv = 1.0 - u;
        let bolt_rack = (sin_f64(std::f64::consts::PI * f64::from(u)) as f32).clamp(0.0, 1.0);
        (
            ReloadAnimPhase::BoltChamber,
            [
                framing.reload_dip_pos_uu[0] * inv - 1.2 * bolt_rack,
                framing.reload_dip_pos_uu[1] * inv,
                framing.reload_dip_pos_uu[2] * inv + 0.6 * bolt_rack,
            ],
            [
                framing.reload_dip_rot_rad[0] * inv + 0.06 * bolt_rack,
                framing.reload_dip_rot_rad[1] * inv,
                framing.reload_dip_rot_rad[2] * inv,
            ],
        )
    };
    let (pos_offset_uu, rot_offset_rad) = clamp_viewmodel_offset_near_plane_safe(raw_pos, raw_rot);
    ReloadPhasePose {
        phase,
        pos_offset_uu,
        rot_offset_rad,
        throw_prep_weight: 0.0,
    }
}

/// Unified ADS FOV + viewmodel offset + sway-damping interpolation sample returned by
/// [`evaluate_ads_viewmodel_lerp`] (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AdsViewmodelLerpSample {
    pub smooth_blend: f32,
    pub effective_fov_deg: f32,
    pub pos_offset_uu: [f32; 3],
    pub rot_offset_rad: [f32; 3],
    pub sway_damp_scale: f32,
}

/// Evaluates a smooth, monotonic, near-plane-safe ADS transition across `ads_blend in 0.0..=1.0`,
/// pairing [`AdsState::effective_fov_deg_with_aspect`] with [`class_ads_framing_offset`] and
/// `LeadingZoomedScale = 0.1` sway damping (`UNVERIFIED` host gun-feel helper).
pub fn evaluate_ads_viewmodel_lerp(
    family: WeaponFamily,
    ads_blend: f32,
    base_fov_deg: f32,
    zoom_fov_deg: f32,
    aspect: f32,
) -> AdsViewmodelLerpSample {
    let clean_blend = if ads_blend.is_finite() { ads_blend.clamp(0.0, 1.0) } else { 0.0 };
    let clean_base_fov = if base_fov_deg.is_finite() { base_fov_deg.clamp(20.0, 140.0) } else { 90.0 };
    let clean_zoom_fov = if zoom_fov_deg.is_finite() { zoom_fov_deg.clamp(10.0, 120.0) } else { clean_base_fov };
    let mut ads = AdsState::new(family);
    ads.set_zoom_fov_deg(clean_zoom_fov);
    ads.blend = clean_blend;
    let smooth_blend = ads.smooth_blend();
    let eff_aspect = if aspect.is_finite() && aspect > 0.1 { aspect } else { 16.0 / 9.0 };
    let effective_fov_deg = ads.effective_fov_deg_with_aspect(clean_base_fov, eff_aspect);
    let (pos_offset_uu, rot_offset_rad) =
        class_ads_framing_offset(WeaponViewmodelClass::from_family(family), clean_blend);
    let floor = VIEW_MODEL_LEADING_ZOOMED_SCALE;
    let sway_damp_scale = (1.0 - (1.0 - floor) * smooth_blend).clamp(floor, 1.0);
    AdsViewmodelLerpSample {
        smooth_blend,
        effective_fov_deg,
        pos_offset_uu,
        rot_offset_rad,
        sway_damp_scale,
    }
}

/// Builds a clean-room procedural first-person pose for Maya's native `Hands_Siren` skeleton (**UNVERIFIED** host
/// stand-in when no UModel `.psa` clips are loaded).
///
/// Places Maya's shoulders behind and below the `Camera` bone, aims her right hand and `R_Weapon_Bone` cleanly into
/// the lower-right hip-fire pocket with forward alignment, supports the weapon's foregrip with her left hand, and
/// animates subtle idle breathing, fire kick, reload sweep, and Siren left-hand Phaselock cast!
pub fn evaluate_procedural_arms_pose(
    skeleton: &Skeleton,
    camera_bone: usize,
    time_s: f64,
    action: ArmsAction,
    action_progress: f64,
    family: WeaponFamily,
) -> Result<Pose, String> {
    evaluate_procedural_arms_pose_inner(
        skeleton,
        camera_bone,
        time_s,
        action,
        action_progress,
        family,
        CombatViewmodelPose::default(),
        false,
    )
}

/// [`evaluate_procedural_arms_pose`] extended with Maya's `unarmed` stance flag so procedural fallback places her
/// Siren-tattooed left forearm and open hand prominently in the lower-left foreground when unarmed (**UNVERIFIED**).
pub fn evaluate_procedural_arms_pose_for_stance(
    skeleton: &Skeleton,
    camera_bone: usize,
    time_s: f64,
    action: ArmsAction,
    action_progress: f64,
    family: WeaponFamily,
    unarmed: bool,
) -> Result<Pose, String> {
    evaluate_procedural_arms_pose_inner(
        skeleton,
        camera_bone,
        time_s,
        action,
        action_progress,
        family,
        CombatViewmodelPose::default(),
        unarmed,
    )
}

/// [`evaluate_procedural_arms_pose`] extended with [`CombatViewmodelPose`] for ADS iron-sight centering (with
/// `1.0 - 0.8 * ads_blend` breathing/sway damping), melee forward-and-across slash arc, and left-hand grenade toss
/// with right-hand weapon dip (lane WD1; **UNVERIFIED** host stand-in).
pub fn evaluate_procedural_arms_pose_with_combat(
    skeleton: &Skeleton,
    camera_bone: usize,
    time_s: f64,
    action: ArmsAction,
    action_progress: f64,
    family: WeaponFamily,
    combat: CombatViewmodelPose,
) -> Result<Pose, String> {
    evaluate_procedural_arms_pose_inner(
        skeleton,
        camera_bone,
        time_s,
        action,
        action_progress,
        family,
        combat,
        false,
    )
}

#[allow(clippy::too_many_arguments)]
fn evaluate_procedural_arms_pose_inner(
    skeleton: &Skeleton,
    camera_bone: usize,
    time_s: f64,
    action: ArmsAction,
    action_progress: f64,
    family: WeaponFamily,
    combat: CombatViewmodelPose,
    unarmed: bool,
) -> Result<Pose, String> {
    let mut locals = skeleton.bind.clone();
    let find = |name: &str| {
        skeleton
            .names
            .iter()
            .position(|n| n.eq_ignore_ascii_case(name))
    };

    let (Some(ru), Some(rf), Some(rh), Some(lu), Some(lf), Some(lh)) = (
        find("R_Upperarm"),
        find("R_Forearm"),
        find("R_Hand"),
        find("L_Upperarm"),
        find("L_Forearm"),
        find("L_Hand"),
    ) else {
        return Ok(skeleton.bind_pose());
    };

    // Anchor torso relative to the bind Camera bone so shoulders sit slightly behind & below the eye (Camera space:
    // +X forward, +Y right, +Z up; Camera is at bind_model[camera_bone]).
    let Some(cam_bind_model) = skeleton.bind_model.get(camera_bone) else {
        return Ok(skeleton.bind_pose());
    };
    let cam_pos = cam_bind_model.translation;
    if let Some(spine) = find("Spine3")
        && let Some(spine_bind) = skeleton.bind_model.get(spine)
        && let Some(spine_local) = locals.get_mut(spine)
    {
        // Shift Spine3 backward and up so R_Upperarm/L_Upperarm sit around [-8, +/-18, -22] in Camera space.
        let bind_spine = spine_bind.translation;
        let desired_spine = v3_add(cam_pos, [-10.0, 0.0, -34.0]);
        let spine_delta = v3_sub(desired_spine, bind_spine);
        spine_local.translation = v3_add(spine_local.translation, spine_delta);
    }

    let combat = combat.sanitized();
    let ads_damp = f64::from((1.0 - 0.8 * combat.ads_blend).clamp(0.2, 1.0));
    let safe_time_s = if time_s.is_finite() { time_s } else { 0.0 };

    // Subtle idle breathing wave (damped by `1.0 - 0.8 * ads_blend` while aiming down sights).
    let breath_z = sin_f64(safe_time_s * 1.9) * 0.45 * ads_damp;
    let breath_y = cos_f64(safe_time_s * 0.95) * 0.25 * ads_damp;

    // Action envelopes (0..1 smooth curves, NaN/Inf-guarded).
    let p = if action_progress.is_finite() {
        action_progress.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let env = sin_f64(std::f64::consts::PI * p).clamp(0.0, 1.0);

    // Right hand grip target in Camera space (+X forward, +Y right, +Z up).
    // When unarmed, sweep Maya's Siren-tattooed left forearm and open hand boldly across the lower-left foreground
    // (**UNVERIFIED** host procedural framing).
    let (mut r_cam, mut l_cam) = if unarmed {
        ([24.0, 12.5, -17.5], [26.0, -9.0, -8.5])
    } else {
        match family {
            WeaponFamily::Pistol => ([31.0, 12.8, -13.0], [27.0, 6.5, -15.5]),
            WeaponFamily::Smg => ([30.5, 12.2, -13.5], [38.0, 4.5, -14.0]),
            WeaponFamily::AssaultRifle | WeaponFamily::SniperRifle => {
                ([30.0, 12.5, -14.0], [41.0, 4.5, -13.5])
            }
            WeaponFamily::Shotgun | WeaponFamily::Launcher => {
                ([29.5, 12.8, -14.2], [40.0, 4.0, -14.5])
            }
        }
    };

    r_cam[1] += breath_y;
    r_cam[2] += breath_z;
    l_cam[1] += breath_y * 0.8;
    l_cam[2] += breath_z * 0.8;

    let mut r_pitch = 0.0f64;
    let mut r_roll = 0.0f64;
    let mut l_splay = if unarmed { 0.65f64 } else { 0.0f64 };

    match action {
        ArmsAction::Fire => {
            let kick = sin_f64(std::f64::consts::PI * p.min(1.0));
            r_cam[0] -= 2.0 * kick;
            r_cam[2] += 0.8 * kick;
            l_cam[0] -= 1.5 * kick;
            r_pitch = 0.08 * kick;
        }
        ArmsAction::Reload => {
            // Mirror real BL2 Pistol `Reload_Dahl` trajectory: lift and cant the weapon slightly inward/upward
            // so the gun and magazine swap remain clearly visible inside the viewport instead of dipping off-screen.
            r_cam[0] += 2.0 * env;
            r_cam[1] -= 2.5 * env;
            r_cam[2] += 2.2 * env;
            r_pitch = 0.16 * env;
            r_roll = -0.35 * env;
            // Left hand drops toward belt and slaps magazine back up into receiver.
            let dip = sin_f64(std::f64::consts::PI * p);
            l_cam[0] -= 3.0 * dip;
            l_cam[1] -= 2.5 * dip;
            l_cam[2] -= 8.0 * dip;
        }
        ArmsAction::PhaselockCast => {
            // Siren Phaselock cast: left hand sweeps up prominently into left-center of screen with fingers open.
            let lift = sin_f64(std::f64::consts::PI * p).clamp(0.0, 1.0);
            l_cam = [
                l_cam[0] + (31.0 - l_cam[0]) * lift,
                l_cam[1] + (-8.5 - l_cam[1]) * lift,
                l_cam[2] + (-4.5 - l_cam[2]) * lift,
            ];
            l_splay = lift;
            // Right arm drops slightly out of the way during the cast.
            r_cam[2] -= 2.5 * lift;
        }
        ArmsAction::PhaselockMiss => {
            // Siren Phaselock fizzle: shorter left-hand raise and quick fizzle pull-back.
            let lift = sin_f64(std::f64::consts::PI * p).clamp(0.0, 1.0);
            l_cam = [
                l_cam[0] + (28.0 - l_cam[0]) * lift,
                l_cam[1] + (-7.0 - l_cam[1]) * lift,
                l_cam[2] + (-7.5 - l_cam[2]) * lift,
            ];
            l_splay = 0.75 * lift;
            r_cam[2] -= 1.5 * lift;
        }
        ArmsAction::Equip => {
            let dip = f64::from(1.0 - combat_smoothstep(p as f32));
            r_cam[2] -= 10.0 * dip;
            l_cam[2] -= 8.0 * dip;
            r_pitch = -0.30 * dip;
        }
        ArmsAction::Melee => {
            let punch = sin_f64(std::f64::consts::PI * p).clamp(0.0, 1.0);
            l_cam = [
                l_cam[0] + (36.0 - l_cam[0]) * punch,
                l_cam[1] + (-2.0 - l_cam[1]) * punch,
                l_cam[2] + (-4.0 - l_cam[2]) * punch,
            ];
            r_cam[2] -= 3.5 * punch;
        }
        ArmsAction::Idle => {}
    }

    // Combat pose overlays (ADS centering, melee slash arc, left-hand grenade toss + right-hand weapon dip).
    if !combat.is_neutral() {
        let (dpos, drot) = combat_pose_delta(family, combat);
        r_cam[0] += f64::from(dpos[0]);
        r_cam[1] += f64::from(dpos[1]);
        r_cam[2] += f64::from(dpos[2]);
        r_pitch += f64::from(drot[0]);
        r_roll += f64::from(drot[2]);

        if combat.ads_blend > 0.0 {
            let melee_env = if combat.melee_t > 0.0 && combat.melee_t < 1.0 {
                sin_f64(std::f64::consts::PI * f64::from(combat.melee_t)).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let ads_w = f64::from(combat_smoothstep(combat.ads_blend)) * (1.0 - melee_env);
            let center = ads_center_delta_for_family(family);
            l_cam[0] += f64::from(center[0]) * ads_w;
            l_cam[1] += f64::from(center[1]) * ads_w;
            l_cam[2] += f64::from(center[2]) * ads_w;
        }
        if combat.melee_t > 0.0 && combat.melee_t < 1.0 {
            let m_env = sin_f64(std::f64::consts::PI * f64::from(combat.melee_t)).clamp(0.0, 1.0);
            l_cam[0] -= 4.0 * m_env;
            l_cam[1] -= 5.0 * m_env;
            l_cam[2] -= 3.5 * m_env;
        }
        if combat.grenade_t > 0.0 && combat.grenade_t < 1.0 {
            // Left hand sweeps back, arcs upward/forward to toss grenade, and releases with open palm.
            let g = f64::from(combat.grenade_t);
            let toss_env = sin_f64(std::f64::consts::PI * g).clamp(0.0, 1.0);
            let fwd_arc = sin_f64(std::f64::consts::PI * ((g - 0.15).clamp(0.0, 0.85) / 0.85)).clamp(0.0, 1.0);
            l_cam[0] += -6.0 * (1.0 - fwd_arc) * toss_env + 12.0 * fwd_arc;
            l_cam[1] += (-9.5 - l_cam[1]) * toss_env;
            l_cam[2] += (-2.5 - l_cam[2]) * toss_env;
            l_splay = l_splay.max(fwd_arc);
        }
    }

    // Build clean model-space wrist rotations for holding a weapon (+X forward, +Y right, +Z up).
    // In Hands_Siren's bind pose, R_Hand's +X runs down the fingers (-Z world) and +Z runs out the thumb (+X world).
    // Rotating bind R_Hand by -90 deg around Y brings +X (fingers) forward (+X) and keeps palm inward.
    let base_r_hand = quat_from_rows([
        [0.0, 0.0, -1.0],
        [0.0, 1.0, 0.0],
        [1.0, 0.0, 0.0],
    ]);
    let r_action_q = quat_mul(
        quat_from_axis_angle([0.0, 1.0, 0.0], -r_pitch),
        quat_from_axis_angle([1.0, 0.0, 0.0], r_roll),
    );
    let r_hand_q = quat_norm(quat_mul(r_action_q, base_r_hand)).unwrap_or(base_r_hand);

    let base_l_hand = if l_splay > 0.01 {
        // Open Siren palm angled slightly toward the camera/forward during Phaselock cast.
        let pitch_q = quat_from_axis_angle([0.0, 1.0, 0.0], -0.45 * l_splay);
        let roll_q = quat_from_axis_angle([1.0, 0.0, 0.0], 0.55 * l_splay);
        quat_mul(
            quat_mul(pitch_q, roll_q),
            quat_from_rows([
                [1.0, 0.0, 0.0],
                [0.0, -1.0, 0.0],
                [0.0, 0.0, -1.0],
            ]),
        )
    } else {
        quat_from_rows([
            [0.85, 0.52, 0.0],
            [-0.52, 0.85, 0.0],
            [0.0, 0.0, 1.0],
        ])
    };
    let l_hand_q = quat_norm(base_l_hand).unwrap_or([0.0, 0.0, 0.0, 1.0]);

    let r_target = v3_add(cam_pos, r_cam);
    let l_target = v3_add(cam_pos, l_cam);

    solve_arm_ik(skeleton, &mut locals, ru, rf, rh, r_target, [0.0, 0.65, -0.76], r_hand_q);
    solve_arm_ik(skeleton, &mut locals, lu, lf, lh, l_target, [0.0, -0.65, -0.76], l_hand_q);

    // Orient R_Weapon_Bone cleanly in model space so its +X is forward, +Y is right, +Z is up (+ subtle action tilt).
    if let Some(wb) = find("R_Weapon_Bone")
        && let Ok(posed_hands) = skeleton.pose_from_locals(locals.clone())
        && let Some(rh_model) = posed_hands.model.get(rh)
        && let Some(wb_local) = locals.get_mut(wb)
    {
        let parent_q = skeleton
            .parents
            .get(wb)
            .copied()
            .flatten()
            .and_then(|pi| posed_hands.model.get(pi))
            .map(|m| quat_from_rows(m.rows))
            .unwrap_or([0.0, 0.0, 0.0, 1.0]);
        let weapon_model_q = quat_norm(r_action_q).unwrap_or([0.0, 0.0, 0.0, 1.0]);
        wb_local.rotation =
            quat_norm(quat_mul(conjugate(parent_q), weapon_model_q)).unwrap_or(wb_local.rotation);
        // Position R_Weapon_Bone right in the palm grip pocket (slightly ahead and above R_Hand).
        let hand_pos = rh_model.translation;
        let desired_wb = v3_add(hand_pos, [2.0, -1.0, 4.0]);
        let delta_world = v3_sub(desired_wb, hand_pos);
        wb_local.translation = quat_rotate(conjugate(parent_q), delta_world);
    }

    // Natural finger curl on right grip and left support (left fingers open during PhaselockCast).
    let r_curl = quat_from_axis_angle([0.0, 1.0, 0.0], 0.55);
    let l_curl = quat_from_axis_angle([0.0, 1.0, 0.0], 0.45 * (1.0 - l_splay));
    for (i, name) in skeleton.names.iter().enumerate() {
        let Some(local_i) = locals.get_mut(i) else {
            break;
        };
        if name.starts_with("R_finger") && !name.starts_with("R_finger0") {
            local_i.rotation = quat_norm(quat_mul(local_i.rotation, r_curl)).unwrap_or(local_i.rotation);
        } else if name.starts_with("L_finger") && !name.starts_with("L_finger0") {
            local_i.rotation = quat_norm(quat_mul(local_i.rotation, l_curl)).unwrap_or(local_i.rotation);
        }
    }

    // Keep Camera bone fixed at its bind transform so Arms::placement anchors reliably to the eye.
    if let (Some(cam_dst), Some(cam_src)) = (locals.get_mut(camera_bone), skeleton.bind.get(camera_bone)) {
        *cam_dst = *cam_src;
    }

    skeleton.pose_from_locals(locals).map_err(|e| e.to_string())
}

// ---------------------------------------------------------------------------------------------------------------
// 3D Gestalt weapon slot visuals & LoadoutVisuals renderer
// ---------------------------------------------------------------------------------------------------------------

/// Fingerprint identifying one weapon's 3D Gestalt assembly so `LoadoutVisuals::sync_slots` only rebuilds slots
/// whose weapon actually changed when picking up, buying, or selling weapons (lane I2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WeaponVisualKey {
    pub title: String,
    pub balance_path: Option<String>,
    pub gestalt_def_path: Option<String>,
    pub gestalt_fragments: Vec<String>,
    pub nongestalt_meshes: Vec<String>,
    pub skin_material_path: Option<String>,
}

impl WeaponVisualKey {
    pub fn from_slot(slot: &LoadoutSlot) -> Self {
        Self {
            title: slot.formatted_title(),
            balance_path: slot.balance_path.clone(),
            gestalt_def_path: slot.gestalt_def_path.clone(),
            gestalt_fragments: slot.gestalt_fragments.clone(),
            nongestalt_meshes: slot.nongestalt_meshes.clone(),
            skin_material_path: slot.skin_material_path.clone(),
        }
    }
}

/// Bound cooked weapon `AnimSequence` clips for a [`WeaponVisualSlot`], decoded from its cooked
/// `WeaponAnimSet` (e.g. `Startup.upk` `Anim_1st_Person.{Pistol,SMG,AssaultRifle,Shotgun,SniperRifle,RocketLauncher}`
/// or a custom DLC `WeaponTypeDefinition.WeaponAnimSet`).
///
/// **Status (`AGENTS.md` rule 7):** Cooked sequence binding and host playback sync remain **UNVERIFIED** in the
/// running game.
#[derive(Debug, Clone, Default)]
pub struct WeaponAnimClips {
    pub fire_clip: Option<BoundClip>,
    pub reload_clip: Option<BoundClip>,
    pub reload_fast_clip: Option<BoundClip>,
    pub idle_clip: Option<BoundClip>,
    pub equip_clip: Option<BoundClip>,
    /// Source `AnimSet` UE3 object path from which these clips were bound, when resolved.
    pub anim_set_path: Option<String>,
}

impl WeaponAnimClips {
    /// Whether at least one cooked weapon clip (`fire`, `reload`, `reload_fast`, `idle`, or `equip`) is bound.
    pub fn has_any(&self) -> bool {
        self.fire_clip.is_some()
            || self.reload_clip.is_some()
            || self.reload_fast_clip.is_some()
            || self.idle_clip.is_some()
            || self.equip_clip.is_some()
    }

    pub fn has_fire_clip(&self) -> bool {
        self.fire_clip.is_some()
    }

    pub fn has_reload_clip(&self) -> bool {
        self.reload_clip.is_some() || self.reload_fast_clip.is_some()
    }

    pub fn has_idle_clip(&self) -> bool {
        self.idle_clip.is_some()
    }

    /// Selects the normal vs `_Fast` reload clip matching `Arms`'s `reload_for_manufacturer` timing heuristic
    /// so weapon magazine/cylinder/slide motion stays in lockstep with Maya's hands (**UNVERIFIED** live).
    pub fn select_reload_clip(&self, duration_sec: f64) -> Option<&BoundClip> {
        match (self.reload_clip.as_ref(), self.reload_fast_clip.as_ref()) {
            (Some(normal), Some(fast)) => {
                if duration_sec.is_finite() && duration_sec > 0.0 {
                    let n_dur = weapon_clip_duration_secs(normal);
                    let f_dur = weapon_clip_duration_secs(fast);
                    if f_dur > 0.0 && f_dur < n_dur * 0.95 && duration_sec <= f_dur * 1.15 {
                        return Some(fast);
                    }
                }
                Some(normal)
            }
            (Some(normal), None) => Some(normal),
            (None, Some(fast)) => Some(fast),
            (None, None) => None,
        }
    }
}

/// Default `Startup.upk` first-person weapon `AnimSet` path for each [`WeaponFamily`] (`WeaponTypeDefinition.WeaponAnimSet`).
pub const fn default_weapon_anim_set_path(family: WeaponFamily) -> &'static str {
    match family {
        WeaponFamily::Pistol => "Anim_1st_Person.Pistol",
        WeaponFamily::Smg => "Anim_1st_Person.SMG",
        WeaponFamily::AssaultRifle => "Anim_1st_Person.AssaultRifle",
        WeaponFamily::Shotgun => "Anim_1st_Person.Shotgun",
        WeaponFamily::SniperRifle => "Anim_1st_Person.SniperRifle",
        WeaponFamily::Launcher => "Anim_1st_Person.RocketLauncher",
    }
}

fn weapon_anim_manufacturer_token(manufacturer: &str) -> Option<&'static str> {
    match canonical_weapon_manufacturer_key(manufacturer)? {
        "bandit" => Some("BanditMade"),
        "dahl" => Some("Dahl"),
        "hyperion" => Some("Hyperion"),
        "jakobs" => Some("Jakobs"),
        "maliwan" => Some("Maliwan"),
        "tediore" => Some("Tediore"),
        "torgue" => Some("Torgue"),
        "vladof" => Some("Vladof"),
        _ => None,
    }
}

fn weapon_clip_duration_secs(clip: &BoundClip) -> f64 {
    let rate = f64::from(clip.frame_rate);
    if clip.frame_count == 0 || !(rate.is_finite() && rate > 0.0) {
        return 0.0;
    }
    if clip.frame_count <= 1 {
        return 1.0 / rate;
    }
    ((clip.frame_count - 1) as f64) / rate
}

/// Binds sequence `seq_idx` of a cooked weapon `AnimSet` onto `mesh`.
///
/// Tries exact [`AnimSet::bind`] first; if a track bone differs only in ASCII case or is absent on a
/// non-Gestalt weapon skeleton, falls back to tolerant case-insensitive binding using the exact same
/// parent-conjugated [`BoneTransform`] convention as [`AnimSet::bind`], requiring at least one matched track.
pub fn bind_weapon_anim_sequence(
    set: &AnimSet,
    seq_idx: usize,
    mesh: &SkeletalMesh,
) -> Option<BoundClip> {
    if let Ok(bound) = set.bind(seq_idx, mesh) {
        return Some(bound);
    }
    let seq = set.sequences.get(seq_idx)?;
    if seq.frame_count == 0 || !(seq.frame_rate.is_finite() && seq.frame_rate > 0.0) {
        return None;
    }
    let tracks_n = set.track_bones.len();
    if tracks_n == 0 || seq.keys.len() < seq.frame_count.saturating_mul(tracks_n) {
        return None;
    }
    let mut exact_by_name: DetMap<&str, usize> = DetMap::new();
    let mut lower_by_name: DetMap<String, usize> = DetMap::new();
    for (idx, bone) in mesh.bones.iter().enumerate() {
        exact_by_name.insert(bone.name.as_str(), idx);
        lower_by_name
            .entry(bone.name.to_ascii_lowercase())
            .or_insert(idx);
    }
    let mut tracks: Vec<Option<Vec<BoneTransform>>> = vec![None; mesh.bones.len()];
    let mut matched_tracks = 0usize;
    for (t, name) in set.track_bones.iter().enumerate() {
        let Some(&bone) = exact_by_name
            .get(name.as_str())
            .or_else(|| lower_by_name.get(&name.to_ascii_lowercase()))
        else {
            continue;
        };
        if tracks[bone].is_some() {
            continue;
        }
        let mut keys = Vec::with_capacity(seq.frame_count);
        for frame in 0..seq.frame_count {
            let k = seq.key(frame, t, tracks_n)?;
            let rotation = if mesh.bones[bone].parent.is_some() {
                [-k.rotation[0], -k.rotation[1], -k.rotation[2], k.rotation[3]]
            } else {
                k.rotation
            };
            keys.push(BoneTransform::new(rotation, k.translation));
        }
        tracks[bone] = Some(keys);
        matched_tracks += 1;
    }
    if matched_tracks == 0 {
        return None;
    }
    Some(BoundClip::new(
        seq.name.clone(),
        seq.frame_rate,
        seq.frame_count,
        tracks,
    ))
}

fn bind_first_weapon_named(
    set: &AnimSet,
    mesh: &SkeletalMesh,
    candidates: &[&str],
) -> Option<BoundClip> {
    for &want in candidates {
        if let Some(idx) = set
            .sequences
            .iter()
            .position(|s| s.name.eq_ignore_ascii_case(want))
            && let Some(bound) = bind_weapon_anim_sequence(set, idx, mesh)
        {
            return Some(bound);
        }
    }
    None
}

fn is_procedural_slide_or_bolt_bone(lower: &str) -> bool {
    if lower == "root" || lower == "weaponoffset" || lower.contains("scope") || lower.contains("release")
    {
        return false;
    }
    matches!(
        lower,
        "slide" | "slider" | "bolt" | "charginghandle" | "chargehandle" | "pump"
    ) || lower.contains("slide")
        || lower.contains("bolt")
        || lower.contains("charginghandle")
        || lower.contains("chargehandle")
}

fn is_procedural_cylinder_bone(lower: &str) -> bool {
    if lower == "root" || lower == "weaponoffset" {
        return false;
    }
    lower == "cylinder"
        || lower.contains("cylinder")
        || lower.contains("spinner")
        || lower == "hyperion_shellrotate"
}

fn is_procedural_mag_bone(lower: &str) -> bool {
    if lower == "root"
        || lower == "weaponoffset"
        || lower.contains("release")
        || lower.contains("spinner")
        || lower.contains("bullet")
    {
        return false;
    }
    lower == "mag"
        || lower == "clip"
        || lower.starts_with("mag")
        || lower.starts_with("clip_")
        || lower.ends_with("_clip")
        || lower.ends_with("_mag")
}

/// Procedural recoil slide-kick / cylinder-advance / mag-drop fallback (**UNVERIFIED** stand-in) used ONLY when
/// no cooked `AnimSequence` clip was bound for the requested action AND the weapon skeleton contains a
/// recognizable non-root `Slide` / `Bolt` / `Cylinder` / `Mag` bone.
fn procedural_weapon_action_pose(
    skeleton: &Skeleton,
    action: ArmsAction,
    frac: f64,
) -> Option<Pose> {
    if !frac.is_finite() || frac <= 1e-6 || frac >= 1.0 - 1e-6 {
        return None;
    }
    let mut locals = skeleton.bind.clone();
    let mut modified = false;
    match action {
        ArmsAction::Fire => {
            // Fast blowback peak at 25% of action duration, smooth return to battery at 100% (UNVERIFIED stand-in).
            let kick = if frac < 0.25 {
                sin_f64(std::f64::consts::FRAC_PI_2 * (frac / 0.25))
            } else {
                sin_f64(std::f64::consts::FRAC_PI_2 * ((1.0 - frac) / 0.75))
            }
            .clamp(0.0, 1.0);
            if kick <= 1e-6 {
                return None;
            }
            for (idx, name) in skeleton.names.iter().enumerate() {
                if idx == 0 || skeleton.parents.get(idx).copied().flatten().is_none() {
                    continue;
                }
                let Some(local_i) = locals.get_mut(idx) else {
                    break;
                };
                let lower = name.to_ascii_lowercase();
                if is_procedural_slide_or_bolt_bone(&lower) {
                    // BL2 weapon barrel points along -Y, so +Y kicks the slide/bolt cleanly toward the shooter.
                    local_i.translation[1] += 3.2 * kick;
                    modified = true;
                } else if is_procedural_cylinder_bone(&lower) {
                    let spin = quat_from_axis_angle([0.0, 1.0, 0.0], (std::f64::consts::PI / 3.0) * kick);
                    if let Some(rot) = quat_norm(quat_mul(local_i.rotation, spin)) {
                        local_i.rotation = rot;
                        modified = true;
                    }
                }
            }
        }
        ArmsAction::Reload => {
            let env = sin_f64(std::f64::consts::PI * frac).clamp(0.0, 1.0);
            if env <= 1e-6 {
                return None;
            }
            for (idx, name) in skeleton.names.iter().enumerate() {
                if idx == 0 || skeleton.parents.get(idx).copied().flatten().is_none() {
                    continue;
                }
                let Some(local_i) = locals.get_mut(idx) else {
                    break;
                };
                let lower = name.to_ascii_lowercase();
                if is_procedural_mag_bone(&lower) {
                    local_i.translation[2] -= 5.5 * env;
                    modified = true;
                } else if is_procedural_cylinder_bone(&lower) {
                    let spin = quat_from_axis_angle([0.0, 1.0, 0.0], std::f64::consts::PI * env);
                    if let Some(rot) = quat_norm(quat_mul(local_i.rotation, spin)) {
                        local_i.rotation = rot;
                        modified = true;
                    }
                } else if is_procedural_slide_or_bolt_bone(&lower) && frac > 0.72 && frac < 0.96 {
                    let rack_u = (frac - 0.72) / 0.24;
                    let rack = sin_f64(std::f64::consts::PI * rack_u).clamp(0.0, 1.0);
                    if rack > 1e-6 {
                        local_i.translation[1] += 3.0 * rack;
                        modified = true;
                    }
                }
            }
        }
        _ => return None,
    }
    if !modified {
        return None;
    }
    skeleton.pose_from_locals(locals).ok()
}

/// One weapon slot's assembled 3D Gestalt mesh, live GPU material specs, skeleton, cooked weapon animation
/// clips, and lazily uploaded GPU [`SkinnedMesh`].
pub struct WeaponVisualSlot {
    pub title: String,
    pub family: WeaponFamily,
    pub key: Option<WeaponVisualKey>,
    pub assembled: AssembledGestaltMesh,
    pub skeleton: Skeleton,
    pub bind_pose: Pose,
    pub bind_palette: Vec<Mat4>,
    /// Live per-frame GPU bone skinning palette updated by [`WeaponVisualSlot::sync_action_animation`]
    /// (initialized to [`Self::bind_palette`]; resets cleanly to [`Self::bind_palette`] when idle).
    pub anim_palette: Vec<Mat4>,
    /// Bound cooked weapon `AnimSequence` clips (`fire_clip`, `reload_clip`, `reload_fast_clip`, `idle_clip`,
    /// `equip_clip`) decoded from `WeaponAnimSet` (**UNVERIFIED**).
    pub anim_clips: WeaponAnimClips,
    anim_pose: Option<Pose>,
    pub materials: Vec<SkinnedMaterialSpec>,
    gpu: Option<SkinnedMesh>,
    directional_shadow: (Mat4, [f32; 4]),
    directional_shadow_map_bound: bool,
}

impl WeaponVisualSlot {
    /// Builds a CPU-side [`WeaponVisualSlot`] from an [`AssembledGestaltMesh`] and per-section material specs.
    pub fn from_assembled(
        title: impl Into<String>,
        family: WeaponFamily,
        assembled: AssembledGestaltMesh,
        materials: Vec<SkinnedMaterialSpec>,
    ) -> Result<Self, String> {
        let skeleton = Skeleton::new(&assembled.mesh).map_err(|e| e.to_string())?;
        let bind_pose = skeleton.bind_pose();
        let bind_palette: Vec<Mat4> = skin_matrices(&skeleton, &bind_pose)
            .iter()
            .map(Affine::to_engine)
            .collect();
        let anim_palette = bind_palette.clone();
        Ok(Self {
            title: title.into(),
            family,
            key: None,
            assembled,
            skeleton,
            bind_pose,
            bind_palette,
            anim_palette,
            anim_clips: WeaponAnimClips::default(),
            anim_pose: None,
            materials,
            gpu: None,
            directional_shadow: (Mat4::IDENTITY, [0.0; 4]),
            directional_shadow_map_bound: false,
        })
    }

    pub fn with_key(mut self, key: WeaponVisualKey) -> Self {
        self.key = Some(key);
        self
    }

    /// Attaches bound cooked weapon `AnimSequence` clips (`fire_clip`, `reload_clip`, `idle_clip`, etc.).
    pub fn with_anim_clips(mut self, clips: WeaponAnimClips) -> Self {
        self.anim_clips = clips;
        self
    }

    /// Replaces the bound cooked weapon `AnimSequence` clips on this slot and resets live skinning to bind pose.
    pub fn set_anim_clips(&mut self, clips: WeaponAnimClips) {
        self.anim_clips = clips;
        self.reset_anim_to_bind();
    }

    /// Bound cooked weapon `AnimSequence` clips on this slot.
    pub fn anim_clips(&self) -> &WeaponAnimClips {
        &self.anim_clips
    }

    /// Active bone skinning palette for GPU upload (`&self.anim_palette` when populated and matching bone count,
    /// cleanly falling back to `&self.bind_palette`).
    pub fn active_palette(&self) -> &[Mat4] {
        if self.anim_palette.len() == self.bind_palette.len() && !self.anim_palette.is_empty() {
            &self.anim_palette
        } else {
            &self.bind_palette
        }
    }

    /// Resets the weapon's live animation palette and pose cleanly back to bind pose.
    pub fn reset_anim_to_bind(&mut self) {
        self.anim_palette.clone_from(&self.bind_palette);
        self.anim_pose = None;
    }

    fn sample_weapon_clip_pose(
        &self,
        clip: &BoundClip,
        elapsed_sec: f64,
        duration_sec: f64,
        wrap: Wrap,
    ) -> Option<Pose> {
        let clip_dur = weapon_clip_duration_secs(clip);
        if !(clip_dur.is_finite() && clip_dur > 0.0) {
            return None;
        }
        let sample_t = match wrap {
            Wrap::Loop => elapsed_sec,
            Wrap::Clamp => {
                if duration_sec > 1e-6 {
                    (elapsed_sec / duration_sec).clamp(0.0, 1.0) * clip_dur
                } else {
                    elapsed_sec.clamp(0.0, clip_dur)
                }
            }
        };
        self.skeleton.sample(clip, sample_t, wrap).ok()
    }

    fn apply_pose_to_anim_palette(&mut self, pose: Pose) {
        let matrices = skin_matrices(&self.skeleton, &pose);
        if matrices.len() != self.bind_palette.len() || !matrices.iter().all(Affine::is_finite) {
            self.reset_anim_to_bind();
            return;
        }
        self.anim_palette.clear();
        self.anim_palette.extend(matrices.iter().map(Affine::to_engine));
        self.anim_pose = Some(pose);
    }

    /// Evaluates the weapon's bone animation for `(action, elapsed_sec, duration_sec)` into `self.anim_palette`:
    /// - `ArmsAction::Fire`: samples cooked `fire_clip` (scaled to `duration_sec`), falling back to procedural
    ///   slide/bolt/cylinder recoil (`UNVERIFIED` stand-in) only when no cooked clip is bound and a recognizable
    ///   bone exists, else `&self.bind_palette`.
    /// - `ArmsAction::Reload`: samples cooked `reload_clip` / `reload_fast_clip` (scaled to `duration_sec`),
    ///   falling back to procedural mag/cylinder/slide motion (`UNVERIFIED` stand-in) when no cooked clip is
    ///   bound, else `&self.bind_palette`.
    /// - `ArmsAction::Equip`: samples cooked `equip_clip` if bound, else resets cleanly to bind pose.
    /// - `ArmsAction::Idle` (or non-weapon actions): samples looping `idle_clip` when `elapsed_sec > 0.0` and
    ///   bound, else resets cleanly to `bind_palette`.
    pub fn sync_action_animation(
        &mut self,
        action: ArmsAction,
        elapsed_sec: f64,
        duration_sec: f64,
    ) {
        if !elapsed_sec.is_finite() || elapsed_sec < 0.0 || !duration_sec.is_finite() {
            self.reset_anim_to_bind();
            return;
        }
        let frac = if duration_sec > 1e-6 {
            (elapsed_sec / duration_sec).clamp(0.0, 1.0)
        } else {
            0.0
        };
        match action {
            ArmsAction::Fire => {
                if let Some(clip) = self.anim_clips.fire_clip.as_ref()
                    && let Some(pose) =
                        self.sample_weapon_clip_pose(clip, elapsed_sec, duration_sec, Wrap::Clamp)
                {
                    self.apply_pose_to_anim_palette(pose);
                    return;
                }
                if let Some(pose) =
                    procedural_weapon_action_pose(&self.skeleton, ArmsAction::Fire, frac)
                {
                    self.apply_pose_to_anim_palette(pose);
                } else {
                    self.reset_anim_to_bind();
                }
            }
            ArmsAction::Reload => {
                if let Some(clip) = self.anim_clips.select_reload_clip(duration_sec)
                    && let Some(pose) =
                        self.sample_weapon_clip_pose(clip, elapsed_sec, duration_sec, Wrap::Clamp)
                {
                    self.apply_pose_to_anim_palette(pose);
                    return;
                }
                if let Some(pose) =
                    procedural_weapon_action_pose(&self.skeleton, ArmsAction::Reload, frac)
                {
                    self.apply_pose_to_anim_palette(pose);
                } else {
                    self.reset_anim_to_bind();
                }
            }
            ArmsAction::Equip => {
                if let Some(clip) = self.anim_clips.equip_clip.as_ref()
                    && let Some(pose) =
                        self.sample_weapon_clip_pose(clip, elapsed_sec, duration_sec, Wrap::Clamp)
                {
                    self.apply_pose_to_anim_palette(pose);
                } else {
                    self.reset_anim_to_bind();
                }
            }
            ArmsAction::Idle => {
                if elapsed_sec > 0.0
                    && let Some(clip) = self.anim_clips.idle_clip.as_ref()
                    && let Some(pose) =
                        self.sample_weapon_clip_pose(clip, elapsed_sec, 0.0, Wrap::Loop)
                {
                    self.apply_pose_to_anim_palette(pose);
                } else {
                    self.reset_anim_to_bind();
                }
            }
            ArmsAction::Melee | ArmsAction::PhaselockCast | ArmsAction::PhaselockMiss => {
                self.reset_anim_to_bind();
            }
        }
    }

    /// Returns the first sight/scope Gestalt fragment name bound on this weapon slot, if any.
    pub fn sight_fragment_hint(&self) -> Option<&str> {
        let is_sight_hint = |name: &str| {
            let lower = name.to_ascii_lowercase();
            lower.contains("sight")
                || lower.contains("scope")
                || lower.contains("reflex")
                || lower.contains("holo")
                || lower.contains("reddot")
                || lower.contains("red_dot")
        };
        let key_frags = self
            .key
            .as_ref()
            .map(|k| k.gestalt_fragments.as_slice())
            .unwrap_or(&[]);
        key_frags
            .iter()
            .chain(self.assembled.kept_fragments.iter())
            .find(|frag| is_sight_hint(frag))
            .map(String::as_str)
    }

    /// Infers this weapon slot's [`WeaponOpticKind`] from its weapon family, Gestalt sight fragments, or title,
    /// matching all 40/40 live-confirmed `bScoped` sight parts in `Borderlands2.exe`
    /// (`docs/verification/WAVE_DE_REALGAME_PARITY.md` — including cooked `*_Scope_*` Gestalt fragments that represent
    /// unscoped reflex sights such as `Pistol_Scope_Dahl`, `SMG_Scope_Hyperion`, `SG_Scope_Torgue`,
    /// `AR_Scope_Torgue`/`Vladof`, and `L_Scope_Torgue`).
    pub fn optic_kind(&self) -> WeaponOpticKind {
        if matches!(self.family, WeaponFamily::SniperRifle) {
            let key_frags = self
                .key
                .as_ref()
                .map(|k| k.gestalt_fragments.as_slice())
                .unwrap_or(&[]);
            let has_unscoped = key_frags
                .iter()
                .chain(self.assembled.kept_fragments.iter())
                .any(|f| {
                    gestalt_sight_fragment_optic_kind(WeaponFamily::SniperRifle, f)
                        == WeaponOpticKind::IronSights
                });
            return if has_unscoped {
                WeaponOpticKind::IronSights
            } else {
                WeaponOpticKind::MagnifyingScope
            };
        }
        let is_sight_hint = |name: &str| {
            let lower = name.to_ascii_lowercase();
            lower.contains("sight")
                || lower.contains("scope")
                || lower.contains("reflex")
                || lower.contains("holo")
                || lower.contains("reddot")
                || lower.contains("red_dot")
        };
        let key_frags = self
            .key
            .as_ref()
            .map(|k| k.gestalt_fragments.as_slice())
            .unwrap_or(&[]);
        let mut saw_sight_fragment = false;
        let mut best = WeaponOpticKind::IronSights;
        for frag in key_frags.iter().chain(self.assembled.kept_fragments.iter()) {
            if !is_sight_hint(frag) {
                continue;
            }
            saw_sight_fragment = true;
            match gestalt_sight_fragment_optic_kind(self.family, frag) {
                WeaponOpticKind::MagnifyingScope => return WeaponOpticKind::MagnifyingScope,
                WeaponOpticKind::ReflexSight => best = WeaponOpticKind::ReflexSight,
                WeaponOpticKind::IronSights => {}
            }
        }
        if saw_sight_fragment {
            return best;
        }
        infer_weapon_optic_kind(self.family, Some(&self.title))
    }

    /// Resolves real-game ADS zoom timing, `ZoomedEndFOV`, `ZoomedFOVLerpPct`, scope overlay handoff, and viewmodel
    /// hide threshold for this weapon slot (`exact_scoped_pistol_trace.json`, `ads_and_use_ground_truth.json`,
    /// `docs/verification/WAVE_DE_REALGAME_PARITY.md`).
    pub fn scoped_ads_handoff(&self, manufacturer_hint: Option<&str>) -> ScopedAdsHandoff {
        let optic_kind = self.optic_kind();
        let sight_hint = self.sight_fragment_hint();
        let is_scoped = optic_kind == WeaponOpticKind::MagnifyingScope;
        let zoomed_end_fov_deg =
            zoom_fov_for_sight_and_manufacturer(self.family, manufacturer_hint, sight_hint);
        // Confirmed in running Borderlands2.exe (`ads_and_use_ground_truth.json`): scoped Assault Rifle sights
        // (`AR_Sight_Bandit`, `AR_Sight_Dahl`, `AR_Sight_Jakobs`) use `ZoomedFOVLerpPct = 0.0`; all other loaded
        // sights use `0.35` (`ADS_FOV_LERP_PCT`).
        let zoomed_fov_lerp_pct = if self.family == WeaponFamily::AssaultRifle && is_scoped {
            0.0
        } else {
            ADS_FOV_LERP_PCT
        };
        ScopedAdsHandoff {
            optic_kind,
            is_scoped,
            zoom_time_s: ADS_IN_DURATION_S,
            zoomed_fov_lerp_pct,
            zoomed_end_fov_deg,
            scope_overlay_start_blend: SCOPED_OVERLAY_START_BLEND,
            scope_overlay_full_blend: SCOPED_OVERLAY_FULL_BLEND,
            viewmodel_hide_blend: is_scoped.then_some(SCOPED_VIEWMODEL_HIDE_BLEND),
        }
    }

    /// Uploads this weapon's mesh and full live GPU `Master_Gun` + normal-map material specs via
    /// [`SkinnedMesh::new_with_specs`].
    pub fn attach(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        format: wgpu::TextureFormat,
    ) -> Result<(), String> {
        let gpu = SkinnedMesh::new_with_specs(
            device,
            queue,
            format,
            &self.assembled.mesh,
            Some(&self.assembled.normals),
            &self.materials,
        )?;
        self.gpu = Some(gpu);
        self.directional_shadow_map_bound = false;
        Ok(())
    }

    /// Whether this weapon slot's GPU [`SkinnedMesh`] has been uploaded.
    pub fn is_attached(&self) -> bool {
        self.gpu.is_some()
    }

    /// Uploads merged frame dynamic point/spot lights to this weapon slot's GPU light buffer.
    /// Returns the active light count packed (`0` when not yet attached; **UNVERIFIED**).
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

    /// Number of active dynamic point/spot lights currently uploaded to this weapon slot's GPU buffer.
    pub fn dynamic_light_count(&self) -> usize {
        self.gpu.as_ref().map_or(0, SkinnedMesh::dynamic_light_count)
    }

    /// Binds the scene's directional sun shadow map and comparison sampler to this weapon slot's
    /// globals bind group and applies any stored eye-anchored shadow parameters (**UNVERIFIED**).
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

    /// Applies pre-computed eye-anchored directional shadow `(anchored_vp, anchored_params)` to
    /// this slot, keeping `1.0` sunlit fallback whenever no shadow map is bound (**UNVERIFIED**).
    fn apply_anchored_directional_shadow(&mut self, anchored: (Mat4, [f32; 4])) {
        self.directional_shadow = anchored;
        if let Some(gpu) = self.gpu.as_mut() {
            if self.directional_shadow_map_bound {
                gpu.set_directional_shadow(anchored.0, anchored.1);
            } else {
                gpu.set_directional_shadow(Mat4::IDENTITY, [0.0; 4]);
            }
        }
    }

    /// Updates this weapon slot's eye-anchored directional sun shadow lookup at `eye` (**UNVERIFIED**).
    pub fn set_directional_shadow(
        &mut self,
        shadow_vp: Mat4,
        shadow_params: [f32; 4],
        eye: [f32; 3],
    ) {
        let anchored = eye_anchored_viewmodel_shadow(shadow_vp, shadow_params, eye);
        self.apply_anchored_directional_shadow(anchored);
    }

    /// Clears directional sun shadow occlusion on this weapon slot back to `1.0` sunlit fallback.
    pub fn clear_directional_shadow(&mut self) {
        self.apply_anchored_directional_shadow((Mat4::IDENTITY, [0.0; 4]));
    }

    /// Active directional shadow parameters `[strength, bias, inv_dim, active]` currently pushed
    /// to this slot's GPU (`[0.0; 4]` when unbound or cleared).
    pub fn directional_shadow_params(&self) -> [f32; 4] {
        if self.directional_shadow_map_bound {
            self.directional_shadow.1
        } else {
            [0.0; 4]
        }
    }

    /// Finds the active weapon's cooked muzzle socket (`"Muzzle"` exact, case-insensitive
    /// `"muzzle"`, or any barrel socket ending with / containing `"muzzle"`, e.g.
    /// `"Pistol_Barrel_Bandit_Muzzle"`, `"SMG_Barrel_*_Muzzle"`, `"Shotgun_Barrel_*_Muzzle"`).
    pub fn find_muzzle_socket(&self) -> Option<&ow_assets::gestalt_mesh::ResolvedGestaltSocket> {
        self.assembled
            .socket("Muzzle")
            .or_else(|| {
                self.assembled.sockets.iter().find_map(|(alias, s)| {
                    (alias.eq_ignore_ascii_case("muzzle")
                        || s.socket.socket_name.eq_ignore_ascii_case("muzzle"))
                    .then_some(s)
                })
            })
            .or_else(|| {
                self.assembled.sockets.iter().find_map(|(alias, s)| {
                    let a = alias.to_ascii_lowercase();
                    let n = s.socket.socket_name.to_ascii_lowercase();
                    (a.ends_with("muzzle") || n.ends_with("muzzle")).then_some(s)
                })
            })
            .or_else(|| {
                self.assembled.sockets.iter().find_map(|(alias, s)| {
                    let a = alias.to_ascii_lowercase();
                    let n = s.socket.socket_name.to_ascii_lowercase();
                    (a.contains("muzzle") || n.contains("muzzle")).then_some(s)
                })
            })
    }

    /// Computes this weapon's world-space muzzle position via [`socket_world_affine`] on its mapped `"Muzzle"`
    /// (or barrel `*Muzzle`) socket when present (tracking animated barrel bones when
    /// [`Self::sync_action_animation`] is active).
    pub fn muzzle_world_position(&self, weapon_world: &Affine) -> Option<[f32; 3]> {
        let muzzle = self.find_muzzle_socket()?;
        let relative = Placement::new(
            muzzle.socket.relative_location,
            muzzle.socket.relative_rotation,
            1.0,
            muzzle.socket.relative_scale,
        );
        let pose = self.anim_pose.as_ref().unwrap_or(&self.bind_pose);
        let world = socket_world_affine(
            &self.skeleton,
            pose,
            weapon_world,
            &muzzle.socket.bone_name,
            &relative,
        )?;
        let pos = [
            world.translation[0] as f32,
            world.translation[1] as f32,
            world.translation[2] as f32,
        ];
        pos.iter().all(|c| c.is_finite()).then_some(pos)
    }

    /// Computes this weapon's full world-space muzzle-flash anchor (position + unit barrel forward/up
    /// axes + resolved socket name) via [`socket_world_affine`] on its cooked `"Muzzle"` / `*Muzzle`
    /// socket when present, or a finite per-family barrel-tip fallback when no socket exists
    /// (**UNVERIFIED** host approximation). Returns `None` if `weapon_world` is non-finite.
    pub fn muzzle_flash_anchor(&self, weapon_world: &Affine) -> Option<MuzzleFlashAnchor> {
        if !weapon_world.is_finite() {
            return None;
        }
        let normalize_dir = |v: [f64; 3], fallback: [f32; 3]| -> [f32; 3] {
            let len = sqrt_f64(v[0] * v[0] + v[1] * v[1] + v[2] * v[2]);
            if len.is_finite() && len > 1e-6 {
                let out = [(v[0] / len) as f32, (v[1] / len) as f32, (v[2] / len) as f32];
                if out.iter().all(|c| c.is_finite()) {
                    return out;
                }
            }
            fallback
        };
        // Weapon local -Y is barrel forward, +Z is barrel up.
        let barrel_forward_world =
            normalize_dir(weapon_world.direction([0.0, -1.0, 0.0]), [1.0, 0.0, 0.0]);
        let barrel_up_world =
            normalize_dir(weapon_world.direction([0.0, 0.0, 1.0]), [0.0, 0.0, 1.0]);

        if let Some(muzzle) = self.find_muzzle_socket() {
            let relative = Placement::new(
                muzzle.socket.relative_location,
                muzzle.socket.relative_rotation,
                1.0,
                muzzle.socket.relative_scale,
            );
            let pose = self.anim_pose.as_ref().unwrap_or(&self.bind_pose);
            if let Some(world) = socket_world_affine(
                &self.skeleton,
                pose,
                weapon_world,
                &muzzle.socket.bone_name,
                &relative,
            ) {
                let pos = [
                    world.translation[0] as f32,
                    world.translation[1] as f32,
                    world.translation[2] as f32,
                ];
                if pos.iter().all(|c| c.is_finite()) {
                    return Some(MuzzleFlashAnchor {
                        world_pos_uu: pos,
                        barrel_forward_world,
                        barrel_up_world,
                        socket_name: Some(muzzle.socket.socket_name.clone()),
                        from_cooked_socket: true,
                    });
                }
            }
        }
        let local_tip = muzzle_fallback_local_offset(self.family);
        let pt = weapon_world.point([
            f64::from(local_tip[0]),
            f64::from(local_tip[1]),
            f64::from(local_tip[2]),
        ]);
        let pos = [pt[0] as f32, pt[1] as f32, pt[2] as f32];
        pos.iter().all(|c| c.is_finite()).then_some(MuzzleFlashAnchor {
            world_pos_uu: pos,
            barrel_forward_world,
            barrel_up_world,
            socket_name: None,
            from_cooked_socket: false,
        })
    }

    /// Finds the active weapon's cooked shell ejection port socket (`"Shell"`, `"Eject"`,
    /// `"ShellEject"`, `"EjectionPort"`, case-insensitive exact or suffix/substring match on
    /// `"shell"`, `"eject"`, `"casing"`, excluding `"muzzle"`).
    pub fn find_eject_socket(&self) -> Option<&ow_assets::gestalt_mesh::ResolvedGestaltSocket> {
        const EXACT_KEYS: [&str; 4] = ["Shell", "Eject", "ShellEject", "EjectionPort"];
        for key in EXACT_KEYS {
            if let Some(s) = self.assembled.socket(key) {
                return Some(s);
            }
        }
        let is_exact_ci = |text: &str| {
            let l = text.to_ascii_lowercase();
            matches!(
                l.as_str(),
                "shell" | "eject" | "shelleject" | "ejection" | "ejectionport" | "casing"
            )
        };
        if let Some(s) = self.assembled.sockets.iter().find_map(|(alias, s)| {
            (is_exact_ci(alias) || is_exact_ci(&s.socket.socket_name)).then_some(s)
        }) {
            return Some(s);
        }
        let matches_suffix = |text: &str| {
            let l = text.to_ascii_lowercase();
            !l.contains("muzzle")
                && (l.ends_with("shell") || l.ends_with("eject") || l.ends_with("casing"))
        };
        if let Some(s) = self.assembled.sockets.iter().find_map(|(alias, s)| {
            (matches_suffix(alias) || matches_suffix(&s.socket.socket_name)).then_some(s)
        }) {
            return Some(s);
        }
        let matches_contains = |text: &str| {
            let l = text.to_ascii_lowercase();
            !l.contains("muzzle")
                && (l.contains("shell") || l.contains("eject") || l.contains("casing"))
        };
        self.assembled.sockets.iter().find_map(|(alias, s)| {
            (matches_contains(alias) || matches_contains(&s.socket.socket_name)).then_some(s)
        })
    }

    /// Computes this weapon's world-space shell ejection port position via [`socket_world_affine`]
    /// on its cooked `Shell`/`Eject` socket when present, falling back cleanly to a per-family
    /// breech/port local offset ([`eject_fallback_local_offset`]) transformed by `weapon_world`
    /// (**UNVERIFIED** host approximation). Returns `None` if `weapon_world` is non-finite.
    pub fn eject_socket_world_position(&self, weapon_world: &Affine) -> Option<[f32; 3]> {
        if !weapon_world.is_finite() {
            return None;
        }
        if let Some(eject) = self.find_eject_socket() {
            let relative = Placement::new(
                eject.socket.relative_location,
                eject.socket.relative_rotation,
                1.0,
                eject.socket.relative_scale,
            );
            let pose = self.anim_pose.as_ref().unwrap_or(&self.bind_pose);
            if let Some(world) = socket_world_affine(
                &self.skeleton,
                pose,
                weapon_world,
                &eject.socket.bone_name,
                &relative,
            ) {
                let pos = [
                    world.translation[0] as f32,
                    world.translation[1] as f32,
                    world.translation[2] as f32,
                ];
                if pos.iter().all(|c| c.is_finite()) {
                    return Some(pos);
                }
            }
        }
        let local = eject_fallback_local_offset(self.family);
        let pt = weapon_world.point([
            f64::from(local[0]),
            f64::from(local[1]),
            f64::from(local[2]),
        ]);
        let pos = [pt[0] as f32, pt[1] as f32, pt[2] as f32];
        pos.iter().all(|c| c.is_finite()).then_some(pos)
    }
}

/// Clean weapon-local (`-Y` barrel forward, `+X` right, `+Z` up) fallback muzzle-tip offset in uu
/// when no cooked `Muzzle` / `*Muzzle` socket is present on the assembled Gestalt mesh
/// (**UNVERIFIED** host approximation).
pub const fn muzzle_fallback_local_offset(family: WeaponFamily) -> [f32; 3] {
    match family {
        WeaponFamily::Pistol => [0.0, -24.0, 5.0],
        WeaponFamily::Smg => [0.0, -32.0, 5.0],
        WeaponFamily::Shotgun => [0.0, -40.0, 5.5],
        WeaponFamily::AssaultRifle => [0.0, -44.0, 5.5],
        WeaponFamily::SniperRifle => [0.0, -56.0, 5.5],
        WeaponFamily::Launcher => [0.0, -46.0, 6.0],
    }
}

/// World-space muzzle-flash anchor resolved from a weapon's cooked `"Muzzle"` / `*Muzzle` socket
/// (or near-plane-safe fallback) with unit barrel forward and up axes (**UNVERIFIED** host helper).
#[derive(Debug, Clone, PartialEq)]
pub struct MuzzleFlashAnchor {
    pub world_pos_uu: [f32; 3],
    pub barrel_forward_world: [f32; 3],
    pub barrel_up_world: [f32; 3],
    pub socket_name: Option<String>,
    pub from_cooked_socket: bool,
}

/// World-space elemental barrel-glow anchor pairing the active weapon's muzzle/barrel socket
/// transform with its sanitized `p_EmissiveScale` and normalized `[0.0, 1.0]` glow intensity
/// (**UNVERIFIED** host helper).
#[derive(Debug, Clone, PartialEq)]
pub struct ElementalBarrelGlowAnchor {
    pub world_pos_uu: [f32; 3],
    pub barrel_forward_world: [f32; 3],
    pub emissive_scale: f32,
    pub glow_intensity_0_to_1: f32,
    pub socket_name: Option<String>,
    pub from_cooked_socket: bool,
}

/// Clean weapon-local (`-Y` barrel forward, `+X` right, `+Z` up) fallback shell ejection / vent
/// port offset in uu for all 6 Borderlands 2 weapon families when no cooked `Shell`/`Eject` socket
/// is present on the assembled Gestalt mesh (**UNVERIFIED** host approximation).
pub const fn eject_fallback_local_offset(family: WeaponFamily) -> [f32; 3] {
    match family {
        WeaponFamily::Pistol => [3.5, -6.0, 4.5],
        WeaponFamily::Smg => [4.2, -9.0, 4.0],
        WeaponFamily::Shotgun => [5.0, -12.0, 4.5],
        WeaponFamily::AssaultRifle => [4.8, -14.0, 4.8],
        WeaponFamily::SniperRifle => [4.5, -16.0, 5.0],
        WeaponFamily::Launcher => [6.0, 10.0, 4.0],
    }
}

/// ADS blend threshold at which the magnifying scope overlay begins fading in (matching
/// [`AdsState::scope_overlay_alpha`]; `UNVERIFIED` host transition curve).
pub const SCOPED_OVERLAY_START_BLEND: f32 = 0.72;
/// ADS blend threshold at which the magnifying scope overlay reaches full opacity (matching
/// [`AdsState::scope_overlay_alpha`]; `UNVERIFIED` host transition curve).
pub const SCOPED_OVERLAY_FULL_BLEND: f32 = 0.92;
/// ADS blend threshold at which [`AdsState::should_hide_viewmodel`] (`scope_overlay_alpha() >= 0.55`) hides the
/// first-person arms and weapon mesh on scoped weapons (`0.72 + 0.5335 * 0.20 ≈ 0.8267`; confirmed in
/// `WillowWeapon.DisplayScope` that arms + weapon mesh hide together when scope engages, host blend curve
/// `UNVERIFIED`).
pub const SCOPED_VIEWMODEL_HIDE_BLEND: f32 = 0.827;

/// Classifies a cooked Borderlands 2 Gestalt sight/scope fragment name (`*_Scope_<Mfr>` or `*_Sight_<Mfr>`) into
/// [`WeaponOpticKind`], matching all 40/40 live-confirmed `bScoped` sight parts in `Borderlands2.exe`
/// (`docs/verification/WAVE_DE_REALGAME_PARITY.md`).
///
/// Cooked `Startup.upk` Gestalt meshes name every mounted sight fragment `*_Scope_<Mfr>` even when the sight is an
/// unscoped reflex optic (`bScoped = false`: Pistol Dahl/Jakobs/Maliwan/Torgue, SMG Dahl/Hyperion/Maliwan, Shotgun
/// Torgue, AR Torgue/Vladof, Launcher Torgue). Normalizing `*_scope_<known>` to `*_sight_<known>` before delegating
/// to [`infer_weapon_optic_kind`] prevents reflex optics from falsely triggering magnifying scope overlays and
/// viewmodel hiding.
pub fn gestalt_sight_fragment_optic_kind(family: WeaponFamily, fragment: &str) -> WeaponOpticKind {
    let lower = fragment.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return infer_weapon_optic_kind(family, None);
    }
    const KNOWN_SIGHT_SUFFIXES: [&str; 12] = [
        "bandit",
        "dahl",
        "hyperion",
        "jakobs",
        "maliwan",
        "tedior",
        "torgue",
        "vladof",
        "none",
        "buffalo",
        "longbow",
        "fremington",
    ];
    if lower.contains("_scope_") && KNOWN_SIGHT_SUFFIXES.iter().any(|s| lower.contains(s)) {
        let normalized = lower.replace("_scope_", "_sight_");
        return infer_weapon_optic_kind(family, Some(&normalized));
    }
    infer_weapon_optic_kind(family, Some(fragment))
}

/// Per-weapon scoped / reflex / iron-sight ADS timing, `ZoomedEndFOV`, `ZoomedFOVLerpPct`, and scope overlay handoff
/// parameters resolved from a [`WeaponVisualSlot`].
///
/// Confirmed in running `Borderlands2.exe` (`docs/verification/WAVE_DE_REALGAME_PARITY.md`):
/// - `zoom_time_s = 0.20` (`WeaponTypeDefinition.ZoomTime` across all 6 weapon families),
/// - `zoomed_end_fov_deg = base / (1 + 0.13 * GradeIncrease)` (`Pistol_Sight_Hyperion = 14.9701°`,
///   `Pistol_Sight_Dahl = 26.1780°`, `SG_Sight_Hyperion = 17.9641°`),
/// - `zoomed_fov_lerp_pct = 0.0` on scoped Assault Rifle sights (`AR_Sight_{Bandit,Dahl,Jakobs}`), `0.35` otherwise,
/// - `is_scoped` matches all 40/40 loaded sight parts' `bScoped` flag.
/// The host smoothstep overlay ramp (`0.72..=0.92`, viewmodel hide at `0.827`) matches [`AdsState`] and remains
/// `UNVERIFIED` as the exact frame-level GFx fade curve.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScopedAdsHandoff {
    pub optic_kind: WeaponOpticKind,
    pub is_scoped: bool,
    pub zoom_time_s: f32,
    pub zoomed_fov_lerp_pct: f32,
    pub zoomed_end_fov_deg: f32,
    pub scope_overlay_start_blend: f32,
    pub scope_overlay_full_blend: f32,
    pub viewmodel_hide_blend: Option<f32>,
}

impl ScopedAdsHandoff {
    /// Scope overlay opacity in `0.0..=1.0` at `ads_blend`, matching [`AdsState::scope_overlay_alpha`].
    pub fn scope_overlay_alpha(&self, ads_blend: f32) -> f32 {
        if !self.is_scoped || !ads_blend.is_finite() {
            return 0.0;
        }
        let span = self.scope_overlay_full_blend - self.scope_overlay_start_blend;
        if !(span.is_finite() && span > 1e-6) {
            return if ads_blend >= self.scope_overlay_full_blend { 1.0 } else { 0.0 };
        }
        let t = ((ads_blend - self.scope_overlay_start_blend) / span).clamp(0.0, 1.0);
        combat_smoothstep(t)
    }

    /// Whether the 1st-person arms + weapon viewmodel should hide at `ads_blend`, matching
    /// [`AdsState::should_hide_viewmodel`] (`scope_overlay_alpha >= 0.55` on scoped weapons, `false` otherwise).
    pub fn should_hide_viewmodel(&self, ads_blend: f32) -> bool {
        self.is_scoped && self.scope_overlay_alpha(ads_blend) >= 0.55
    }

    /// Constructs a synchronized [`AdsState`] configured with this weapon's optic kind and exact `zoomed_end_fov_deg`.
    pub fn configured_ads_state(&self, family: WeaponFamily) -> AdsState {
        let mut ads = AdsState::new(family);
        ads.set_weapon_family_and_optic(family, self.optic_kind);
        ads.zoom_fov_deg = self.zoomed_end_fov_deg;
        ads
    }
}

/// Local weapon-to-bone alignment converting Borderlands 2's weapon-mesh axes (`-Y` barrel forward, `+X` right,
/// `+Z` up) onto a forward-pointing weapon bone (`+X` forward, `+Y` right, `+Z` up) for procedural IK fallback
/// (**UNVERIFIED**).
pub fn weapon_bone_local_alignment(family: WeaponFamily) -> Affine {
    // +90 deg yaw (+16384 rotator units) maps local -Y -> +X (forward), +X -> +Y (right), +Z -> +Z (up), det = +1.
    let offset = match family {
        WeaponFamily::Pistol => [4.0, 0.0, -2.0],
        WeaponFamily::Smg => [6.0, 0.0, -2.5],
        WeaponFamily::AssaultRifle | WeaponFamily::SniperRifle => [8.0, 0.0, -2.5],
        WeaponFamily::Shotgun | WeaponFamily::Launcher => [8.0, 0.0, -2.0],
    };
    Placement::new(offset, Rotator::new(0, 16384, 0), 1.0, [1.0, 1.0, 1.0])
        .affine()
        .unwrap_or(Affine::IDENTITY)
}

/// Pure axis-alignment helper converting Borderlands 2's weapon-mesh axes (`-Y` barrel forward, `+X` right,
/// `+Z` up) onto `+X` forward (`+90°` yaw, matching `Hands_Siren.SkeletalMeshSocket_0` `"Weapon"`'s cooked
/// `RelativeRotation`), used by standalone callers such as `inventory_thumbs` and socketless fallbacks
/// (**UNVERIFIED**).
///
/// First-person rendering via [`ArmsLayer::weapon_attachment`] already composes the full cooked `"Weapon"`
/// [`WeaponSocketTransform`] (`bone_name`, `relative_location`, `relative_rotation`, `relative_scale`), so
/// [`LoadoutVisuals::compute_weapon_world_aligned`] does **not** reapply this yaw when `native_arms == true`.
pub fn native_weapon_bone_alignment() -> Affine {
    Placement::new([0.0, 0.0, 0.0], Rotator::new(0, 16384, 0), 1.0, [1.0, 1.0, 1.0])
        .affine()
        .unwrap_or(Affine::IDENTITY)
}

/// Converts a `WeaponFeel::local_offset()` `(pos_uu, [pitch, yaw, roll]_rad)` into a camera-space [`Affine`]
/// (**UNVERIFIED** host approximation).
pub fn feel_local_affine(pos: [f32; 3], rot_rad: [f32; 3]) -> Affine {
    if !pos.iter().all(|c| c.is_finite()) || !rot_rad.iter().all(|c| c.is_finite()) {
        return Affine::IDENTITY;
    }
    let rad_to_ru = |rad: f32| -> i32 {
        let ru = f64::from(rad) * (32768.0 / std::f64::consts::PI);
        if ru.is_finite() {
            ow_core::num::trunc_i32_f64(ru)
        } else {
            0
        }
    };
    let rot = Rotator::new(rad_to_ru(rot_rad[0]), rad_to_ru(rot_rad[1]), rad_to_ru(rot_rad[2]));
    Placement::new(pos, rot, 1.0, [1.0, 1.0, 1.0])
        .affine()
        .unwrap_or(Affine::IDENTITY)
}

/// All 4 weapon slots' assembled 3D Gestalt meshes, synced with the active loadout slot and rendered into Maya's
/// shared first-person reverse-Z depth buffer (`PlayDrawer`).
pub struct LoadoutVisuals {
    slots: Vec<Option<WeaponVisualSlot>>,
    active: usize,
    last_weapon_world: Option<Affine>,
    combat_pose: CombatViewmodelPose,
    /// Optional preferred colour attachment format (e.g. `wgpu::TextureFormat::Rgba16Float` for HDR scene passes).
    preferred_target_format: Option<wgpu::TextureFormat>,
    /// Optional explicit horizontal first-person `ForegroundFOV` override in degrees (`10.0..=120.0`).
    viewmodel_fov_override_deg: Option<f32>,
    /// Per-shot emissive glow impulse state (`p_EmissiveScale`, `NATIVE_WEAPON_VISUALS.md` section 2).
    glow_impulse: FiringGlowImpulse,
    /// Last sanitized `p_EmissiveScale` uploaded onto the active weapon GPU `SkinnedMesh`.
    last_uploaded_emissive_scale: f32,
    /// Eye-anchored directional sun shadow matrix and parameters forwarded to every attached slot.
    directional_shadow: (Mat4, [f32; 4]),
}

impl LoadoutVisuals {
    pub fn new(slots: Vec<Option<WeaponVisualSlot>>) -> Self {
        Self {
            slots,
            active: 0,
            last_weapon_world: None,
            combat_pose: CombatViewmodelPose::default(),
            preferred_target_format: None,
            viewmodel_fov_override_deg: None,
            glow_impulse: FiringGlowImpulse::default(),
            last_uploaded_emissive_scale: 1.0,
            directional_shadow: (Mat4::IDENTITY, [0.0; 4]),
        }
    }

    /// Sets a preferred render target format (e.g. `wgpu::TextureFormat::Rgba16Float` for HDR scene rendering)
    /// honored by [`LoadoutVisuals::attach`] and [`LoadoutVisuals::sync_slots`].
    pub fn with_target_format(mut self, format: wgpu::TextureFormat) -> Self {
        self.preferred_target_format = Some(format);
        self
    }

    /// Updates or clears the preferred render target format before GPU attachment.
    pub fn set_target_format(&mut self, format: Option<wgpu::TextureFormat>) {
        self.preferred_target_format = format;
    }

    /// Returns the attached active weapon GPU pipeline's target format, or the configured preferred target format.
    pub fn target_format(&self) -> Option<wgpu::TextureFormat> {
        self.active_slot()
            .and_then(|s| s.gpu.as_ref())
            .map(|g| g.shared_pipelines().target_format())
            .or(self.preferred_target_format)
    }

    /// Overrides the horizontal first-person `ForegroundFOV` in degrees (`10.0..=120.0`), or pass `None` to match
    /// Borderlands 2's cooked per-family `FirstPersonMeshFOV` (`45°` Pistol/Shotgun/AR, `50°` SMG).
    pub fn set_viewmodel_fov_deg(&mut self, fov_deg: Option<f32>) {
        self.viewmodel_fov_override_deg =
            fov_deg.filter(|f| f.is_finite() && *f >= 10.0 && *f <= 120.0);
    }

    /// Active horizontal first-person `ForegroundFOV` in degrees matching [`ArmsLayer::effective_viewmodel_fov_deg`].
    pub fn effective_viewmodel_fov_deg(&self) -> f32 {
        self.viewmodel_fov_override_deg
            .unwrap_or_else(|| foreground_fov_for_stance(self.active_family(), false))
    }

    /// Triggers one shot's firing glow impulse (`+0.25`, cap `5.0`, `0.2 s` delay; `NATIVE_WEAPON_VISUALS.md` sec 2).
    pub fn on_weapon_fired(&mut self) {
        self.glow_impulse.on_shot();
    }

    /// Advances the firing glow impulse decay by `dt` seconds, returning `Some(p_emissive_scale)` on update.
    pub fn tick_glow_impulse(&mut self, dt: f32) -> Option<f32> {
        self.glow_impulse.tick(dt)
    }

    /// Current weapon `p_EmissiveScale` multiplier (`BaseGlowScale * (1.0 + GlowImpulseScale)`).
    pub fn emissive_scale(&self) -> f32 {
        self.glow_impulse.emissive_scale()
    }

    /// Last sanitized `p_EmissiveScale` multiplier uploaded onto the active weapon's GPU
    /// `SkinnedMesh` during [`LoadoutVisuals::encode_with_arms_mode`] (baseline `1.0`; **UNVERIFIED** live).
    pub fn last_uploaded_emissive_scale(&self) -> f32 {
        self.last_uploaded_emissive_scale
    }

    /// Read-only access to the weapon's [`FiringGlowImpulse`] state.
    pub fn glow_impulse(&self) -> &FiringGlowImpulse {
        &self.glow_impulse
    }

    /// Mutable access to the weapon's [`FiringGlowImpulse`] state.
    pub fn glow_impulse_mut(&mut self) -> &mut FiringGlowImpulse {
        &mut self.glow_impulse
    }

    /// Builder setting ADS iron-sight centering, melee slash arc, and grenade throw dip weights
    /// (lane WD1; **UNVERIFIED** host stand-in).
    pub fn with_combat_pose(mut self, ads_blend: f32, melee_t: f32, grenade_t: f32) -> Self {
        self.combat_pose = CombatViewmodelPose::new(ads_blend, melee_t, grenade_t);
        self
    }

    /// Updates ADS, melee, and grenade throw combat pose weights in place (**UNVERIFIED** host stand-in).
    pub fn set_combat_pose(&mut self, ads_blend: f32, melee_t: f32, grenade_t: f32) {
        self.combat_pose = CombatViewmodelPose::new(ads_blend, melee_t, grenade_t);
    }

    /// Current sanitized [`CombatViewmodelPose`] applied during weapon placement.
    pub fn combat_pose(&self) -> CombatViewmodelPose {
        self.combat_pose
    }

    pub fn slot_count(&self) -> usize {
        self.slots.len()
    }

    pub fn assembled_count(&self) -> usize {
        self.slots.iter().filter(|s| s.is_some()).count()
    }

    pub fn set_active(&mut self, index: usize) {
        if index < self.slots.len() && self.active != index {
            if let Some(prev) = self.slots.get_mut(self.active).and_then(Option::as_mut) {
                prev.reset_anim_to_bind();
                if let Some(gpu) = prev.gpu.as_mut() {
                    gpu.set_emissive_scale(1.0);
                }
            }
            self.active = index;
            if let Some(next) = self.slots.get_mut(self.active).and_then(Option::as_mut) {
                next.reset_anim_to_bind();
                if let Some(gpu) = next.gpu.as_mut() {
                    gpu.set_emissive_scale(1.0);
                }
            }
            self.glow_impulse.reset();
            self.last_uploaded_emissive_scale = 1.0;
        }
    }

    /// Synchronizes the active weapon slot's skeletal bone animation (`Fire` slide blowback/bolt/pump/cylinder,
    /// `Reload` mag eject/insert, `Equip`, or `Idle` reset) to `(action, elapsed_sec, duration_sec)` from
    /// [`ArmsLayer::active_action_anim_state`] (**UNVERIFIED** in the running game).
    pub fn sync_action_animation(
        &mut self,
        action: ArmsAction,
        elapsed_sec: f64,
        duration_sec: f64,
    ) {
        if let Some(slot) = self.slots.get_mut(self.active).and_then(Option::as_mut) {
            slot.sync_action_animation(action, elapsed_sec, duration_sec);
        }
    }

    pub fn active_index(&self) -> usize {
        self.active
    }

    pub fn active_slot(&self) -> Option<&WeaponVisualSlot> {
        self.slots.get(self.active).and_then(Option::as_ref)
    }

    /// Returns the assembled 3D weapon visual for equipped slot `index` (`0..4`), if loaded.
    pub fn slot(&self, index: usize) -> Option<&WeaponVisualSlot> {
        self.slots.get(index).and_then(Option::as_ref)
    }

    pub fn active_family(&self) -> WeaponFamily {
        self.active_slot()
            .map(|s| s.family)
            .unwrap_or(WeaponFamily::Pistol)
    }

    /// Infers the active weapon slot's [`WeaponOpticKind`] (`IronSights`, `ReflexSight`, or `MagnifyingScope`)
    /// from its sight/part names or weapon family via [`gestalt_sight_fragment_optic_kind`]
    /// (matching all 40/40 live-confirmed `bScoped` sight parts in `Borderlands2.exe`).
    pub fn active_optic_kind(&self) -> WeaponOpticKind {
        self.active_slot()
            .map(WeaponVisualSlot::optic_kind)
            .unwrap_or(WeaponOpticKind::IronSights)
    }

    /// Resolves real-game scoped/reflex/iron ADS zoom timing, `ZoomedEndFOV`, `ZoomedFOVLerpPct`, and viewmodel hide
    /// handoff for the active weapon slot.
    pub fn active_scoped_ads_handoff(&self) -> ScopedAdsHandoff {
        if let Some(slot) = self.active_slot() {
            slot.scoped_ads_handoff(Some(&slot.title))
        } else {
            ScopedAdsHandoff {
                optic_kind: WeaponOpticKind::IronSights,
                is_scoped: false,
                zoom_time_s: ADS_IN_DURATION_S,
                zoomed_fov_lerp_pct: ADS_FOV_LERP_PCT,
                zoomed_end_fov_deg: zoom_fov_for_sight_and_manufacturer(
                    WeaponFamily::Pistol,
                    None,
                    None,
                ),
                scope_overlay_start_blend: SCOPED_OVERLAY_START_BLEND,
                scope_overlay_full_blend: SCOPED_OVERLAY_FULL_BLEND,
                viewmodel_hide_blend: None,
            }
        }
    }

    /// Uploads every assembled weapon slot to the GPU, honoring [`LoadoutVisuals::with_target_format`]
    /// (including HDR `wgpu::TextureFormat::Rgba16Float`).
    pub fn attach(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        format: wgpu::TextureFormat,
    ) -> Result<(), String> {
        let effective_format = self.preferred_target_format.unwrap_or(format);
        for slot in self.slots.iter_mut().flatten() {
            slot.attach(device, queue, effective_format)?;
        }
        Ok(())
    }

    /// Uploads merged frame dynamic point/spot lights (static map lamps/fire barrels + transient
    /// muzzle flash / explosion / Phaselock lights) to every attached weapon slot so switching
    /// slots between upload frames stays immediately lit. Returns the active slot's packed light
    /// count (or the max uploaded count across attached slots when the active slot is empty;
    /// **UNVERIFIED**).
    pub fn set_dynamic_lights(
        &self,
        queue: &wgpu::Queue,
        lights: &[crate::lighting::DynamicLight],
        max_lights: usize,
    ) -> usize {
        let mut max_uploaded = 0usize;
        for slot in self.slots.iter().flatten() {
            let count = slot.set_dynamic_lights(queue, lights, max_lights);
            if count > max_uploaded {
                max_uploaded = count;
            }
        }
        self.active_slot()
            .filter(|s| s.is_attached())
            .map_or(max_uploaded, WeaponVisualSlot::dynamic_light_count)
    }

    /// Number of active dynamic point/spot lights currently uploaded to the active weapon slot.
    pub fn dynamic_light_count(&self) -> usize {
        self.active_slot()
            .map_or(0, WeaponVisualSlot::dynamic_light_count)
    }

    /// Returns `true` if any attached weapon slot still has `0` dynamic lights uploaded and needs
    /// seeding from the frame's dynamic light list.
    pub fn needs_dynamic_light_seed(&self) -> bool {
        self.slots
            .iter()
            .flatten()
            .any(|s| s.is_attached() && s.dynamic_light_count() == 0)
    }

    /// Binds the scene's directional sun shadow map and comparison sampler to every attached
    /// weapon slot and pushes any stored eye-anchored shadow parameters (**UNVERIFIED**).
    pub fn set_directional_shadow_map(
        &mut self,
        device: &wgpu::Device,
        view: &wgpu::TextureView,
        sampler: &wgpu::Sampler,
    ) {
        let stored = self.directional_shadow;
        for slot in self.slots.iter_mut().flatten() {
            slot.directional_shadow = stored;
            slot.set_directional_shadow_map(device, view, sampler);
        }
    }

    /// Updates eye-anchored directional sun shadow parameters across all weapon slots from the
    /// world frame's `(shadow_vp, shadow_params)` at `eye`. Degrades safely to `1.0` sunlit when
    /// `eye`/inputs are non-finite or when no directional shadow map is bound (**UNVERIFIED**).
    pub fn set_directional_shadow(
        &mut self,
        shadow_vp: Mat4,
        shadow_params: [f32; 4],
        eye: [f32; 3],
    ) {
        let anchored = eye_anchored_viewmodel_shadow(shadow_vp, shadow_params, eye);
        self.directional_shadow = anchored;
        for slot in self.slots.iter_mut().flatten() {
            slot.apply_anchored_directional_shadow(anchored);
        }
    }

    /// Clears directional sun shadow occlusion across all weapon slots back to `1.0` sunlit fallback.
    pub fn clear_directional_shadow(&mut self) {
        self.directional_shadow = (Mat4::IDENTITY, [0.0; 4]);
        for slot in self.slots.iter_mut().flatten() {
            slot.clear_directional_shadow();
        }
    }

    /// Active directional shadow parameters `[strength, bias, inv_dim, active]` on the active
    /// weapon slot (`[0.0; 4]` when unbound or cleared).
    pub fn directional_shadow_params(&self) -> [f32; 4] {
        self.active_slot()
            .map_or([0.0; 4], WeaponVisualSlot::directional_shadow_params)
    }

    /// Synchronizes `self.slots` to match `updated_slots` after a loot pickup, vendor purchase, or weapon sale
    /// (lane I2). Existing GPU-uploaded slots with matching [`WeaponVisualKey`] are reused with zero re-upload;
    /// newly acquired weapons are assembled via `builder` and uploaded to the GPU in place.
    pub fn sync_slots(
        &mut self,
        updated_slots: &[LoadoutSlot],
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        format: wgpu::TextureFormat,
        builder: &mut dyn FnMut(usize, &LoadoutSlot) -> Result<WeaponVisualSlot, String>,
    ) {
        let effective_format = self.preferred_target_format.unwrap_or(format);
        let mut old: Vec<Option<WeaponVisualSlot>> = std::mem::take(&mut self.slots);
        let mut next: Vec<Option<WeaponVisualSlot>> = Vec::with_capacity(updated_slots.len());
        for (idx, slot) in updated_slots.iter().enumerate() {
            let wanted_key = WeaponVisualKey::from_slot(slot);
            if let Some(pos) = old.iter().position(|entry| {
                entry
                    .as_ref()
                    .and_then(|v| v.key.as_ref())
                    .is_some_and(|k| k == &wanted_key)
            }) {
                next.push(old[pos].take());
                continue;
            }
            match builder(idx, slot) {
                Ok(mut visual) => {
                    visual.key = Some(wanted_key);
                    if visual.attach(device, queue, effective_format).is_ok() {
                        next.push(Some(visual));
                    } else {
                        next.push(None);
                    }
                }
                Err(_) => next.push(None),
            }
        }
        self.slots = next;
        if self.active >= self.slots.len() {
            self.active = self.slots.len().saturating_sub(1);
        }
    }

    /// Computes the active weapon's world [`Affine`], preferring `arms_weapon_bone` (`R_Weapon_Bone`) when Maya's
    /// arms are present, else placing the gun directly in camera space with `feel_offset`.
    pub fn compute_weapon_world(
        &self,
        view: &ViewPose,
        arms_weapon_bone: Option<&Affine>,
        feel_offset: ([f32; 3], [f32; 3]),
    ) -> Option<Affine> {
        self.compute_weapon_world_aligned(view, arms_weapon_bone, false, feel_offset)
    }

    /// Computes the active weapon's world [`Affine`]. When `arms_weapon_bone` is supplied:
    /// - For natively animated arms (`native_arms = true`), `arms_weapon_bone` comes from
    ///   [`ArmsLayer::weapon_attachment`] and already carries the full cooked `"Weapon"` [`WeaponSocketTransform`]
    ///   (`bone_name`, `relative_location`, `relative_rotation`, `relative_scale`), so no extra hardcoded `+90°` yaw
    ///   is applied (preventing double-rotation while honoring any cooked socket rotation and scale).
    /// - For procedural IK fallback (`native_arms = false`), [`weapon_bone_local_alignment`] aligns the weapon onto
    ///   the synthetic `+X`-forward weapon bone.
    pub fn compute_weapon_world_aligned(
        &self,
        view: &ViewPose,
        arms_weapon_bone: Option<&Affine>,
        native_arms: bool,
        feel_offset: ([f32; 3], [f32; 3]),
    ) -> Option<Affine> {
        let family = self.active_family();
        if let Some(bone_world) = arms_weapon_bone {
            let align = if native_arms {
                Affine::IDENTITY
            } else {
                weapon_bone_local_alignment(family)
            };
            if self.combat_pose.is_neutral() {
                let world = align.then(bone_world);
                return world.is_finite().then_some(world);
            }
            let (dpos, drot) = combat_pose_delta(family, self.combat_pose);
            let local_rot = feel_local_affine([0.0, 0.0, 0.0], drot);
            let mut world = align.then(&local_rot).then(bone_world);
            let [fwd, right, up] = rotator_axes(view.rotation);
            for axis in 0..3 {
                world.translation[axis] += fwd[axis] * f64::from(dpos[0])
                    + right[axis] * f64::from(dpos[1])
                    + up[axis] * f64::from(dpos[2]);
            }
            return world.is_finite().then_some(world);
        }
        let align = weapon_bone_local_alignment(family);
        let eye = Placement::new(view.eye, view.rotation, 1.0, [1.0; 3]).affine()?;
        // Lower-right 3/4 FPS pocket when no arms rig drives `R_Weapon_Bone` (**UNVERIFIED**):
        // hipfire uses a subtle inward cant (~0.75-1.0 deg) that blends smoothly to exact 0 deg yaw in ADS,
        // and lateral Y matches `-ads_center_delta_for_family(family)[1]` so full ADS centers cleanly at Y=0.
        let ads_w = self.combat_pose.sanitized().ads_blend;
        let (base_pos, hip_yaw_ru) = match family {
            WeaponFamily::Pistol => ([39.0, 11.5, -12.0], -180i32),
            WeaponFamily::Smg => ([36.0, 11.6, -13.0], -135i32),
            WeaponFamily::Shotgun => ([37.0, 11.6, -13.0], -135i32),
            WeaponFamily::AssaultRifle => ([37.5, 11.8, -13.0], -135i32),
            WeaponFamily::SniperRifle => ([37.5, 12.0, -13.0], -135i32),
            WeaponFamily::Launcher => ([37.5, 10.5, -13.0], -135i32),
        };
        let yaw_ru = trunc_i32_f64(f64::from(hip_yaw_ru) * f64::from(1.0 - ads_w));
        let base_rot = Rotator::new(0, yaw_ru, 0);
        let base_cam = Placement::new(base_pos, base_rot, 1.0, [1.0; 3]).affine()?;
        let effective_feel = apply_combat_pose_to_feel(family, feel_offset, self.combat_pose);
        let feel = feel_local_affine(effective_feel.0, effective_feel.1);
        let world = align.then(&base_cam).then(&feel).then(&eye);
        world.is_finite().then_some(world)
    }

    /// Skins and draws the currently equipped 3D Gestalt weapon. When `arms_depth` is `Some`, draws via
    /// [`SkinnedMesh::draw_into_depth`] so the gun occludes cleanly against Maya's hands without clipping into world
    /// geometry.
    #[allow(clippy::too_many_arguments)]
    pub fn encode(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        size: (u32, u32),
        view: &ViewPose,
        lighting: &Lighting,
        arms_weapon_bone: Option<&Affine>,
        arms_depth: Option<&wgpu::TextureView>,
        feel_offset: ([f32; 3], [f32; 3]),
    ) -> Result<(), String> {
        self.encode_with_arms_mode(
            device,
            queue,
            encoder,
            target,
            size,
            view,
            lighting,
            arms_weapon_bone,
            false,
            arms_depth,
            feel_offset,
        )
    }

    /// [`LoadoutVisuals::encode`] with explicit `native_arms` indicator so natively animated `R_Weapon_Bone` poses
    /// use zero-offset BL2 bone attachment ([`native_weapon_bone_alignment`]).
    #[allow(clippy::too_many_arguments)]
    pub fn encode_with_arms_mode(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        size: (u32, u32),
        view: &ViewPose,
        lighting: &Lighting,
        arms_weapon_bone: Option<&Affine>,
        native_arms: bool,
        arms_depth: Option<&wgpu::TextureView>,
        feel_offset: ([f32; 3], [f32; 3]),
    ) -> Result<(), String> {
        let Some(weapon_world) =
            self.compute_weapon_world_aligned(view, arms_weapon_bone, native_arms, feel_offset)
        else {
            return Ok(());
        };
        self.last_weapon_world = Some(weapon_world);
        let arms_fov = f64::from(self.effective_viewmodel_fov_deg());
        let emissive_scale = sanitize_weapon_emissive_scale(self.glow_impulse.emissive_scale());
        let Some(slot) = self.slots.get_mut(self.active).and_then(Option::as_mut) else {
            return Ok(());
        };
        let Some(gpu) = slot.gpu.as_mut() else {
            return Ok(());
        };
        gpu.set_emissive_scale(emissive_scale);
        self.last_uploaded_emissive_scale = emissive_scale;
        let Some(arms_vp) = ArmsLayer::view_projection_with_fov(view, size, arms_fov) else {
            return Ok(());
        };
        let palette: &[Mat4] =
            if slot.anim_palette.len() == slot.bind_palette.len() && !slot.anim_palette.is_empty() {
                &slot.anim_palette
            } else {
                &slot.bind_palette
            };
        gpu.skin(queue, encoder, palette, &weapon_world.to_engine())?;
        if let Some(depth) = arms_depth {
            gpu.draw_into_depth(queue, encoder, target, depth, &arms_vp, lighting);
        } else {
            gpu.draw(device, queue, encoder, target, size, &arms_vp, lighting);
        }
        Ok(())
    }

    /// Computes the active weapon's world-space muzzle position using `Muzzle` (or barrel `*Muzzle`)
    /// socket attachment, ensuring the returned point stays safely ahead of the world near clip
    /// plane (`>= 16.0 uu` along camera forward) so muzzle flashes and tracers never clip, and
    /// falling back to an ADS-aware eye-forward offset when the socket or placement is unavailable.
    pub fn active_muzzle_world(&self, view: &ViewPose) -> [f32; 3] {
        if !view.eye.iter().all(|c| c.is_finite()) {
            return [0.0; 3];
        }
        let [fwd, right, up] = rotator_axes(view.rotation);
        if let (Some(slot), Some(world)) = (self.active_slot(), self.last_weapon_world.as_ref())
            && let Some(mut pos) = slot.muzzle_world_position(world)
        {
            let dx = f64::from(pos[0] - view.eye[0]);
            let dy = f64::from(pos[1] - view.eye[1]);
            let dz = f64::from(pos[2] - view.eye[2]);
            let fwd_dist = dx * fwd[0] + dy * fwd[1] + dz * fwd[2];
            if fwd_dist.is_finite() && fwd_dist < 16.0 {
                let push = 16.0 - fwd_dist;
                pos[0] += (fwd[0] * push) as f32;
                pos[1] += (fwd[1] * push) as f32;
                pos[2] += (fwd[2] * push) as f32;
            }
            if pos.iter().all(|c| c.is_finite()) {
                return pos;
            }
        }
        let ads = f64::from(self.combat_pose.sanitized().ads_blend);
        let right_off = 11.0 * (1.0 - ads);
        let up_off = -10.0 + 4.5 * ads;
        let out = [
            view.eye[0] + (fwd[0] * 48.0 + right[0] * right_off + up[0] * up_off) as f32,
            view.eye[1] + (fwd[1] * 48.0 + right[1] * right_off + up[1] * up_off) as f32,
            view.eye[2] + (fwd[2] * 48.0 + right[2] * right_off + up[2] * up_off) as f32,
        ];
        if out.iter().all(|c| c.is_finite()) { out } else { [0.0; 3] }
    }

    /// Computes the active weapon's full near-plane-safe world-space [`MuzzleFlashAnchor`]
    /// (position `>= 16.0 uu` ahead of camera + unit barrel forward/up axes + socket metadata),
    /// falling back cleanly to camera forward/up axes when no weapon placement is cached yet
    /// (**UNVERIFIED** host helper).
    pub fn active_muzzle_flash_anchor(&self, view: &ViewPose) -> MuzzleFlashAnchor {
        let [fwd, _, up] = rotator_axes(view.rotation);
        let cam_fwd = [fwd[0] as f32, fwd[1] as f32, fwd[2] as f32];
        let cam_up = [up[0] as f32, up[1] as f32, up[2] as f32];
        if view.eye.iter().all(|c| c.is_finite())
            && let (Some(slot), Some(world)) = (self.active_slot(), self.last_weapon_world.as_ref())
            && let Some(mut anchor) = slot.muzzle_flash_anchor(world)
        {
            let dx = f64::from(anchor.world_pos_uu[0] - view.eye[0]);
            let dy = f64::from(anchor.world_pos_uu[1] - view.eye[1]);
            let dz = f64::from(anchor.world_pos_uu[2] - view.eye[2]);
            let fwd_dist = dx * fwd[0] + dy * fwd[1] + dz * fwd[2];
            if fwd_dist.is_finite() && fwd_dist < 16.0 {
                let push = 16.0 - fwd_dist;
                anchor.world_pos_uu[0] += (fwd[0] * push) as f32;
                anchor.world_pos_uu[1] += (fwd[1] * push) as f32;
                anchor.world_pos_uu[2] += (fwd[2] * push) as f32;
            }
            if anchor.world_pos_uu.iter().all(|c| c.is_finite()) {
                return anchor;
            }
        }
        MuzzleFlashAnchor {
            world_pos_uu: self.active_muzzle_world(view),
            barrel_forward_world: if cam_fwd.iter().all(|c| c.is_finite()) { cam_fwd } else { [1.0, 0.0, 0.0] },
            barrel_up_world: if cam_up.iter().all(|c| c.is_finite()) { cam_up } else { [0.0, 0.0, 1.0] },
            socket_name: None,
            from_cooked_socket: false,
        }
    }

    /// Computes the active weapon's world-space [`ElementalBarrelGlowAnchor`], pairing
    /// [`Self::active_muzzle_flash_anchor`] with its sanitized `p_EmissiveScale` and normalized
    /// `[0.0, 1.0]` glow intensity driven by [`FiringGlowImpulse`] (**UNVERIFIED** host helper).
    pub fn active_elemental_barrel_glow_anchor(&self, view: &ViewPose) -> ElementalBarrelGlowAnchor {
        let muzzle = self.active_muzzle_flash_anchor(view);
        let emissive_scale = sanitize_weapon_emissive_scale(self.glow_impulse.emissive_scale());
        let cap = if self.glow_impulse.max_glow_impulse_scale.is_finite()
            && self.glow_impulse.max_glow_impulse_scale > 1e-6
        {
            self.glow_impulse.max_glow_impulse_scale
        } else {
            MAX_GLOW_IMPULSE_SCALE
        };
        let raw_imp = if self.glow_impulse.glow_impulse_scale.is_finite()
            && self.glow_impulse.glow_impulse_scale > 0.0
        { self.glow_impulse.glow_impulse_scale } else { 0.0 };
        let glow_intensity_0_to_1 = (raw_imp / cap).clamp(0.0, 1.0);
        ElementalBarrelGlowAnchor {
            world_pos_uu: muzzle.world_pos_uu,
            barrel_forward_world: muzzle.barrel_forward_world,
            emissive_scale,
            glow_intensity_0_to_1,
            socket_name: muzzle.socket_name,
            from_cooked_socket: muzzle.from_cooked_socket,
        }
    }

    /// Computes the active weapon's world-space shell ejection port position, resolving cooked
    /// `Shell`/`Eject` sockets via [`WeaponVisualSlot::eject_socket_world_position`] when mounted
    /// and falling back cleanly to a per-family camera-space breech offset when no weapon placement
    /// is cached yet (**UNVERIFIED** host approximation).
    pub fn eject_socket_world_position(&self, view: &ViewPose) -> Option<[f32; 3]> {
        if !view.eye.iter().all(|c| c.is_finite()) {
            return None;
        }
        let [fwd, right, up] = rotator_axes(view.rotation);
        if let (Some(slot), Some(world)) = (self.active_slot(), self.last_weapon_world.as_ref())
            && let Some(pos) = slot.eject_socket_world_position(world)
        {
            return Some(pos);
        }
        let family = self.active_family();
        let ads = f64::from(self.combat_pose.sanitized().ads_blend);
        let (fwd_off, right_base, up_base) = match family {
            WeaponFamily::Pistol => (30.0_f64, 13.5_f64, -7.5_f64),
            WeaponFamily::Smg => (30.0_f64, 14.0_f64, -8.5_f64),
            WeaponFamily::Shotgun => (32.0_f64, 14.8_f64, -8.0_f64),
            WeaponFamily::AssaultRifle => (33.0_f64, 14.6_f64, -8.0_f64),
            WeaponFamily::SniperRifle => (34.0_f64, 14.5_f64, -7.8_f64),
            WeaponFamily::Launcher => (18.0_f64, 15.0_f64, -8.5_f64),
        };
        let right_off = right_base * (1.0 - 0.65 * ads) + 3.5 * ads;
        let up_off = up_base + 4.0 * ads;
        let pos = [
            view.eye[0] + (fwd[0] * fwd_off + right[0] * right_off + up[0] * up_off) as f32,
            view.eye[1] + (fwd[1] * fwd_off + right[1] * right_off + up[1] * up_off) as f32,
            view.eye[2] + (fwd[2] * fwd_off + right[2] * right_off + up[2] * up_off) as f32,
        ];
        pos.iter().all(|c| c.is_finite()).then_some(pos)
    }
}

/// Assembles 3D Gestalt weapon meshes and resolves manufacturer skin materials for every slot in `loadout`
/// (**UNVERIFIED** in the running game).
pub fn load_loadout_visuals(
    loadout: &PlayLoadout,
    defs: &mut DefStore,
    space: &mut ObjectSpace,
    scene: &Scene,
    library: &mut MaterialLibrary,
) -> (LoadoutVisuals, Vec<WeaponVisualReport>) {
    let mut base_cache: DetMap<String, NativeSkeletalMesh> = DetMap::new();
    let mut anim_cache: DetMap<String, Option<AnimSet>> = DetMap::new();
    let mut slots: Vec<Option<WeaponVisualSlot>> = Vec::with_capacity(loadout.len());
    let mut reports: Vec<WeaponVisualReport> = Vec::with_capacity(loadout.len());

    for (idx, slot) in loadout.slots.iter().enumerate() {
        match assemble_slot_visual(
            idx,
            slot,
            defs,
            space,
            scene,
            library,
            &mut base_cache,
            &mut anim_cache,
        ) {
            Ok((visual, rep)) => {
                slots.push(Some(visual));
                reports.push(rep);
            }
            Err(reason) => {
                slots.push(None);
                reports.push(WeaponVisualReport {
                    slot_index: idx,
                    title: slot.formatted_title(),
                    weapon_type: slot.weapon_type.label().to_string(),
                    note: Some(reason),
                    ..WeaponVisualReport::default()
                });
            }
        }
    }

    (LoadoutVisuals::new(slots), reports)
}

/// Converts a decoded non-Gestalt weapon [`NativeSkeletalMesh`] (e.g. DLC / unique `NongestaltSkeletalMesh`
/// exports with `bIsGestaltMode == false`) into an [`AssembledGestaltMesh`], preserving every non-empty triangle
/// section, normal, material slot, and skeletal socket (aliasing any `*muzzle` socket onto `"Muzzle"` when no
/// exact `"Muzzle"` socket exists; **UNVERIFIED**).
pub fn native_skeletal_weapon_to_assembled(
    native: &NativeSkeletalMesh,
) -> Result<AssembledGestaltMesh, String> {
    let parts: Vec<GestaltPartInfo> = native
        .mesh
        .sections
        .iter()
        .filter(|s| s.triangle_count > 0)
        .map(|s| GestaltPartInfo::new("Mesh", s.material, s.first_index, s.triangle_count))
        .collect();
    if parts.is_empty() {
        return Err("non-Gestalt SkeletalMesh has no non-empty triangle sections".into());
    }
    let mut socket_mappings: Vec<GestaltSocketMapping> = native
        .sockets
        .iter()
        .map(|s| GestaltSocketMapping::new("Mesh", s.socket_name.clone(), s.socket_name.clone()))
        .collect();
    if !native
        .sockets
        .iter()
        .any(|s| s.socket_name.eq_ignore_ascii_case("Muzzle"))
        && let Some(m) = native
            .sockets
            .iter()
            .find(|s| s.socket_name.to_ascii_lowercase().ends_with("muzzle"))
    {
        socket_mappings.push(GestaltSocketMapping::new(
            "Mesh",
            "Muzzle",
            m.socket_name.clone(),
        ));
    }
    let def = DecodedGestaltDef::new(1, None, parts, Vec::new(), socket_mappings);
    filter_gestalt_mesh(native, &def, &["Mesh"])
        .map_err(|e| format!("converting non-Gestalt SkeletalMesh to AssembledGestaltMesh: {e}"))
}

fn load_cached_skeletal_mesh(
    mesh_path: &str,
    defs: &mut DefStore,
    space: &mut ObjectSpace,
    base_cache: &mut DetMap<String, NativeSkeletalMesh>,
) -> Result<String, String> {
    let cache_key = mesh_path.to_ascii_lowercase();
    if base_cache.contains_key(&cache_key) {
        return Ok(cache_key);
    }
    let parsed = ObjectPath::parse(mesh_path)
        .map_err(|e| format!("bad SkeletalMesh path {mesh_path}: {e}"))?;
    let mesh_obj = defs
        .find(space, &parsed)
        .map_err(|e| format!("resolving SkeletalMesh {mesh_path}: {e}"))?
        .ok_or_else(|| format!("SkeletalMesh {mesh_path} not found in installed packages"))?;
    let Origin::Export {
        package: m_pkg_id,
        index: m_idx,
    } = space.heap.get(mesh_obj).map_err(|e| e.to_string())?.origin
    else {
        return Err(format!("SkeletalMesh {mesh_path} is not a package export"));
    };
    let decoded = lod0_to_skeletal_mesh(defs.packages().get(m_pkg_id), m_idx)
        .map_err(|e| format!("decoding SkeletalMesh {mesh_path}: {e}"))?;
    base_cache.insert(cache_key.clone(), decoded);
    Ok(cache_key)
}

fn try_assemble_gestalt_slot(
    slot: &LoadoutSlot,
    defs: &mut DefStore,
    space: &mut ObjectSpace,
    base_cache: &mut DetMap<String, NativeSkeletalMesh>,
) -> Result<AssembledGestaltMesh, String> {
    let Some(def_path) = slot.gestalt_def_path.as_deref() else {
        return Err("slot has no GestaltMesh definition path".into());
    };
    if slot.gestalt_fragments.is_empty() {
        return Err("slot has no gestalt fragment names".into());
    }
    let def_obj_path =
        ObjectPath::parse(def_path).map_err(|e| format!("bad GestaltMesh path {def_path}: {e}"))?;
    let def_obj = defs
        .find(space, &def_obj_path)
        .map_err(|e| format!("resolving {def_path}: {e}"))?
        .ok_or_else(|| format!("GestaltMesh {def_path} not found in installed packages"))?;
    let Origin::Export {
        package: def_pkg_id,
        index: def_idx,
    } = space.heap.get(def_obj).map_err(|e| e.to_string())?.origin
    else {
        return Err(format!("GestaltMesh {def_path} is not a package export"));
    };

    let frags: Vec<&str> = slot.gestalt_fragments.iter().map(String::as_str).collect();
    let def_pkg = defs.packages().get(def_pkg_id);
    match assemble_gestalt_weapon(def_pkg, def_idx, &frags) {
        Ok(a) => Ok(a),
        Err(GestaltMeshError::ExternalSkeletalMesh { path, .. }) => {
            let def = decode_gestalt_def(def_pkg, def_idx).map_err(|e| e.to_string())?;
            let cache_key = load_cached_skeletal_mesh(&path, defs, space, base_cache)?;
            let base = base_cache
                .get(&cache_key)
                .ok_or_else(|| format!("cached mesh {path} missing"))?;
            filter_gestalt_mesh(base, &def, &frags).map_err(|e| e.to_string())
        }
        Err(e) => Err(format!("assembling {def_path}: {e}")),
    }
}

fn try_assemble_nongestalt_slot(
    slot: &LoadoutSlot,
    defs: &mut DefStore,
    space: &mut ObjectSpace,
    base_cache: &mut DetMap<String, NativeSkeletalMesh>,
) -> Result<AssembledGestaltMesh, String> {
    let mut last_err = String::from("slot has no non-Gestalt SkeletalMesh paths");
    for mesh_path in &slot.nongestalt_meshes {
        let trimmed = mesh_path.trim();
        if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("None") {
            continue;
        }
        match load_cached_skeletal_mesh(trimmed, defs, space, base_cache) {
            Ok(cache_key) => {
                if let Some(native) = base_cache.get(&cache_key) {
                    match native_skeletal_weapon_to_assembled(native) {
                        Ok(assembled) => return Ok(assembled),
                        Err(e) => last_err = e,
                    }
                }
            }
            Err(e) => last_err = e,
        }
    }
    Err(last_err)
}

#[derive(Debug, Default)]
struct CookedWeaponAnimSpec {
    anim_set_path: Option<String>,
    fire_entries: Vec<(String, Option<String>)>,
    reload_normal_entries: Vec<(String, Option<String>)>,
    reload_fast_entries: Vec<(String, Option<String>)>,
    idle_entries: Vec<(String, Option<String>)>,
    equip_entries: Vec<(String, Option<String>)>,
}

fn read_weapon_type_anim_spec(
    wt_path: &str,
    defs: &mut DefStore,
    space: &mut ObjectSpace,
) -> Option<CookedWeaponAnimSpec> {
    let parsed = ObjectPath::parse(wt_path).ok()?;
    let wt_obj = defs.find(space, &parsed).ok()??;
    let Origin::Export {
        package: wt_pkg_id,
        index: wt_idx,
    } = space.heap.get(wt_obj).ok()?.origin
    else {
        return None;
    };
    let wt_pkg = defs.packages().get(wt_pkg_id);
    let mut typer = SchemaTyper::new_empty();
    let _ = typer.add_text(
        "WeaponIdleAnimations=StructProperty:WeaponAnimationData\n\
         WeaponFireAnimations=StructProperty:WeaponAnimationData\n\
         WeaponReloadAnimations=StructProperty:WeaponAnimationData\n\
         WeaponEquipAnimations=StructProperty:WeaponAnimationData\n",
    );
    let walked = props::read_tagged(wt_pkg, wt_idx, 4, &typer).ok()?;

    let extract_anim_array = |items: &[PropValue]| -> Vec<(String, Option<String>, bool)> {
        let mut out = Vec::new();
        for item in items {
            let PropValue::Struct { fields, .. } = item else {
                continue;
            };
            let mut anim_name: Option<String> = None;
            let mut override_set: Option<String> = None;
            let mut has_expr = false;
            for f in fields {
                match (f.name.as_str(), &f.value) {
                    ("AnimationName", PropValue::Name(n))
                        if !n.is_empty() && !n.eq_ignore_ascii_case("None") =>
                    {
                        anim_name = Some(n.clone());
                    }
                    ("AnimSet", PropValue::Object(r)) if *r != 0 => {
                        if let Ok(path) = wt_pkg.path_of(*r)
                            && !path.is_empty()
                        {
                            override_set = Some(path);
                        }
                    }
                    ("Expression", PropValue::Object(r)) if *r != 0 => {
                        has_expr = true;
                    }
                    _ => {}
                }
            }
            if let Some(name) = anim_name {
                out.push((name, override_set, has_expr));
            }
        }
        out
    };

    let sort_unconditional_first = |mut list: Vec<(String, Option<String>, bool)>| -> Vec<(String, Option<String>)> {
        list.sort_by_key(|(name, _, has_expr)| {
            let is_var = name.to_ascii_lowercase().contains("_var");
            (*has_expr, is_var)
        });
        list.into_iter().map(|(n, s, _)| (n, s)).collect()
    };

    let mut spec = CookedWeaponAnimSpec::default();
    for entry in &walked.entries {
        match (entry.name.as_str(), &entry.value) {
            ("WeaponAnimSet", PropValue::Object(r)) if *r != 0 => {
                if let Ok(path) = wt_pkg.path_of(*r)
                    && !path.is_empty()
                {
                    spec.anim_set_path = Some(path);
                }
            }
            ("WeaponFireAnimations", PropValue::Array(items)) => {
                spec.fire_entries = sort_unconditional_first(extract_anim_array(items));
            }
            ("WeaponIdleAnimations", PropValue::Array(items)) => {
                spec.idle_entries = sort_unconditional_first(extract_anim_array(items));
            }
            ("WeaponEquipAnimations", PropValue::Array(items)) => {
                spec.equip_entries = sort_unconditional_first(extract_anim_array(items));
            }
            ("WeaponGrabAnimation", PropValue::Name(n))
                if !n.is_empty() && !n.eq_ignore_ascii_case("None") =>
            {
                spec.equip_entries.push((n.clone(), None));
            }
            ("WeaponReloadAnimations", PropValue::Array(items)) => {
                let mut normal = Vec::new();
                let mut fast = Vec::new();
                for row in extract_anim_array(items) {
                    if row.0.to_ascii_lowercase().contains("_fast") {
                        fast.push(row);
                    } else {
                        normal.push(row);
                    }
                }
                spec.reload_normal_entries = sort_unconditional_first(normal);
                spec.reload_fast_entries = sort_unconditional_first(fast);
            }
            _ => {}
        }
    }
    Some(spec)
}

fn load_cached_weapon_anim_set<'a>(
    set_path: &str,
    defs: &mut DefStore,
    space: &mut ObjectSpace,
    anim_cache: &'a mut DetMap<String, Option<AnimSet>>,
) -> Option<&'a AnimSet> {
    let key = set_path.to_ascii_lowercase();
    if !anim_cache.contains_key(&key) {
        let loaded = ObjectPath::parse(set_path)
            .ok()
            .and_then(|parsed| defs.find(space, &parsed).ok().flatten())
            .and_then(|obj| match space.heap.get(obj).ok()?.origin {
                Origin::Export { package, .. } => {
                    load_anim_set(defs.packages().get(package), set_path).ok()
                }
                _ => None,
            });
        anim_cache.insert(key.clone(), loaded);
    }
    anim_cache.get(&key).and_then(Option::as_ref)
}

/// Discovers and binds cooked weapon `AnimSequence` clips (`fire_clip`, `reload_clip`, `reload_fast_clip`,
/// `idle_clip`, `equip_clip`) from the weapon's `WeaponTypeDefinition.WeaponAnimSet` (or `Startup.upk`
/// `Anim_1st_Person.<Family>` default) onto `mesh`. Returns [`WeaponAnimClips::default`] cleanly when no
/// cooked `AnimSet` or matching skeleton track is available (**UNVERIFIED** in the running game).
pub fn bind_weapon_anim_clips(
    slot: &LoadoutSlot,
    mesh: &SkeletalMesh,
    defs: &mut DefStore,
    space: &mut ObjectSpace,
    anim_cache: &mut DetMap<String, Option<AnimSet>>,
) -> WeaponAnimClips {
    let spec = slot
        .weapon_type_path
        .as_deref()
        .and_then(|wt| read_weapon_type_anim_spec(wt, defs, space));
    let primary_set_path = spec
        .as_ref()
        .and_then(|s| s.anim_set_path.clone())
        .unwrap_or_else(|| default_weapon_anim_set_path(slot.weapon_type).to_string());

    let bind_from_entries = |entries: &[(String, Option<String>)],
                             primary: &str,
                             defs: &mut DefStore,
                             space: &mut ObjectSpace,
                             cache: &mut DetMap<String, Option<AnimSet>>|
     -> Option<BoundClip> {
        for (seq_name, override_set) in entries {
            let target_set = override_set.as_deref().unwrap_or(primary);
            if let Some(set) = load_cached_weapon_anim_set(target_set, defs, space, cache)
                && let Some(bound) = bind_first_weapon_named(set, mesh, &[seq_name.as_str()])
            {
                return Some(bound);
            }
        }
        None
    };

    let mfr_tok = weapon_anim_manufacturer_token(&slot.manufacturer);
    let mut clips = WeaponAnimClips::default();

    if let Some(ref s) = spec {
        clips.fire_clip = bind_from_entries(&s.fire_entries, &primary_set_path, defs, space, anim_cache);
        clips.reload_clip =
            bind_from_entries(&s.reload_normal_entries, &primary_set_path, defs, space, anim_cache);
        clips.reload_fast_clip =
            bind_from_entries(&s.reload_fast_entries, &primary_set_path, defs, space, anim_cache);
        clips.idle_clip = bind_from_entries(&s.idle_entries, &primary_set_path, defs, space, anim_cache);
        clips.equip_clip =
            bind_from_entries(&s.equip_entries, &primary_set_path, defs, space, anim_cache);
    }

    if let Some(set) = load_cached_weapon_anim_set(&primary_set_path, defs, space, anim_cache) {
        if clips.fire_clip.is_none() {
            let mut cands: Vec<String> = Vec::new();
            if let Some(tok) = mfr_tok {
                cands.push(format!("Fire_{tok}"));
            }
            cands.push("Fire".to_string());
            cands.push("Fire_1".to_string());
            let refs: Vec<&str> = cands.iter().map(String::as_str).collect();
            clips.fire_clip = bind_first_weapon_named(set, mesh, &refs);
        }
        if clips.reload_clip.is_none() {
            let mut cands: Vec<String> = Vec::new();
            if let Some(tok) = mfr_tok {
                cands.push(format!("Reload_{tok}"));
            }
            cands.push("Reload".to_string());
            let refs: Vec<&str> = cands.iter().map(String::as_str).collect();
            clips.reload_clip = bind_first_weapon_named(set, mesh, &refs);
        }
        if clips.reload_fast_clip.is_none()
            && let Some(tok) = mfr_tok
        {
            let fast_name = format!("Reload_{tok}_Fast");
            clips.reload_fast_clip = bind_first_weapon_named(set, mesh, &[fast_name.as_str()]);
        }
        if clips.idle_clip.is_none() {
            let mut cands: Vec<String> = Vec::new();
            if let Some(tok) = mfr_tok {
                cands.push(format!("Idle_{tok}"));
            }
            cands.push("Idle".to_string());
            let refs: Vec<&str> = cands.iter().map(String::as_str).collect();
            clips.idle_clip = bind_first_weapon_named(set, mesh, &refs);
        }
        if clips.equip_clip.is_none() {
            clips.equip_clip = bind_first_weapon_named(set, mesh, &["Draw", "PickUp_Equip"]);
        }
        if clips.has_any() {
            clips.anim_set_path = Some(primary_set_path);
        }
    } else if clips.has_any() {
        clips.anim_set_path = Some(primary_set_path);
    }

    clips
}

#[allow(clippy::too_many_arguments)]
fn assemble_slot_visual(
    slot_index: usize,
    slot: &LoadoutSlot,
    defs: &mut DefStore,
    space: &mut ObjectSpace,
    scene: &Scene,
    library: &mut MaterialLibrary,
    base_cache: &mut DetMap<String, NativeSkeletalMesh>,
    anim_cache: &mut DetMap<String, Option<AnimSet>>,
) -> Result<(WeaponVisualSlot, WeaponVisualReport), String> {
    let assembled = match try_assemble_gestalt_slot(slot, defs, space, base_cache) {
        Ok(a) => a,
        Err(gestalt_err) if !slot.nongestalt_meshes.is_empty() => {
            try_assemble_nongestalt_slot(slot, defs, space, base_cache).map_err(|ng_err| {
                format!("{gestalt_err}; non-Gestalt fallback failed: {ng_err}")
            })?
        }
        Err(gestalt_err) => return Err(gestalt_err),
    };

    // Resolve per-section materials via native GPU BC1/BC3 + `DLC/Mancana` UHD remaster overlay:
    // apply `slot.skin_material_path` to section 0, any `"None"` slot, and any secondary section whose
    // default mesh material is itself a `Master_Gun` body/part material (while preserving glass,
    // scope-lens, and sight materials on non-`Master_Gun` sections). Decode the rolled skin once per slot.
    let skin_spec = slot.skin_material_path.as_deref().map(|skin_path| {
        build_skinned_material_spec(
            skin_path,
            Some(slot.weapon_type),
            &slot.part_vector_overrides,
            WEAPON_FALLBACK_COLOR,
            defs,
            space,
            scene,
            library,
            None,
        )
    });
    let max_mip_dim = library.max_decode_mip_dim();
    let mat_count = assembled.material_paths.len().max(1);
    let mut materials = Vec::with_capacity(mat_count);
    for m_idx in 0..mat_count {
        let mesh_mat = assembled.material_paths.get(m_idx).map(String::as_str).unwrap_or("None");
        let mat_spec = if let Some(skin) = skin_spec.as_ref() {
            if should_apply_weapon_skin_to_section(m_idx, mesh_mat, false) {
                skin.clone()
            } else {
                let lower = mesh_mat.to_ascii_lowercase();
                if lower.starts_with("common_gunmaterials.") || lower.contains("master_gun") {
                    skin.clone()
                } else {
                    let mut gpu_resolved = library.resolve_skinned_material_gpu_with_mip_cap(
                        defs,
                        space,
                        scene,
                        mesh_mat,
                        max_mip_dim,
                    );
                    let is_mg = gpu_resolved.material.master_gun_params.is_some()
                        || gpu_resolved
                            .material
                            .base
                            .as_deref()
                            .is_some_and(|b| b.to_ascii_lowercase().contains("master_gun"));
                    if should_apply_weapon_skin_to_section(m_idx, mesh_mat, is_mg) {
                        skin.clone()
                    } else {
                        apply_part_vector_overrides(
                            &mut gpu_resolved.material,
                            &slot.part_vector_overrides,
                        );
                        build_skinned_material_spec_gpu_from_resolved_inner(
                            &gpu_resolved,
                            Some(slot.weapon_type),
                            false,
                            WEAPON_FALLBACK_COLOR,
                            defs,
                            scene,
                            library,
                            None,
                            max_mip_dim,
                        )
                    }
                }
            }
        } else {
            build_skinned_material_spec(
                mesh_mat,
                Some(slot.weapon_type),
                &slot.part_vector_overrides,
                WEAPON_FALLBACK_COLOR,
                defs,
                space,
                scene,
                library,
                None,
            )
        };
        materials.push(mat_spec);
    }

    let diffuse_textures = materials
        .iter()
        .filter(|m| m.base.diffuse.is_some() || m.gpu_diffuse.is_some())
        .count();
    let normal_textures = materials
        .iter()
        .filter(|m| m.base.normal.is_some() || m.gpu_normal.is_some())
        .count();
    let master_gun_sections = materials
        .iter()
        .filter(|m| m.master_gun.is_some_and(|p| p.enabled))
        .count();
    let masks_textures = materials
        .iter()
        .filter(|m| m.masks.is_some() || m.gpu_masks.is_some())
        .count();
    let pattern_textures = materials
        .iter()
        .filter(|m| m.pattern.is_some() || m.gpu_pattern.is_some())
        .count();
    let report = WeaponVisualReport {
        slot_index,
        title: slot.formatted_title(),
        weapon_type: slot.weapon_type.label().to_string(),
        vertices: assembled.vertex_count,
        triangles: assembled.triangle_count,
        sections: assembled.mesh.sections.len(),
        materials: materials.len(),
        diffuse_textures,
        normal_textures,
        master_gun_sections,
        masks_textures,
        pattern_textures,
        has_muzzle_socket: assembled.socket("Muzzle").is_some()
            || assembled.sockets.iter().any(|(alias, s)| {
                alias.to_ascii_lowercase().contains("muzzle")
                    || s.socket.socket_name.to_ascii_lowercase().contains("muzzle")
            }),
        note: if assembled.missing_fragments.is_empty() {
            None
        } else {
            Some(format!("missing fragments: {:?}", assembled.missing_fragments))
        },
    };
    let anim_clips = bind_weapon_anim_clips(slot, &assembled.mesh, defs, space, anim_cache);
    let visual = WeaponVisualSlot::from_assembled(slot.formatted_title(), slot.weapon_type, assembled, materials)?
        .with_key(WeaponVisualKey::from_slot(slot))
        .with_anim_clips(anim_clips);
    Ok((visual, report))
}

/// Assembles a single newly acquired [`LoadoutSlot`] (from chest loot or Marcus Munitions purchase) into a CPU-side
/// [`WeaponVisualSlot`] ready for [`WeaponVisualSlot::attach`] (lane I2; **UNVERIFIED**).
pub fn assemble_weapon_slot_visual(
    slot_index: usize,
    slot: &LoadoutSlot,
    defs: &mut DefStore,
    space: &mut ObjectSpace,
    scene: &Scene,
    library: &mut MaterialLibrary,
    base_cache: &mut DetMap<String, NativeSkeletalMesh>,
) -> Result<(WeaponVisualSlot, WeaponVisualReport), String> {
    let mut anim_cache: DetMap<String, Option<AnimSet>> = DetMap::new();
    assemble_slot_visual(
        slot_index,
        slot,
        defs,
        space,
        scene,
        library,
        base_cache,
        &mut anim_cache,
    )
}

pub mod tactile;
pub use tactile::{
    TACTILE_ADS_SWAY_DAMP_FACTOR, TACTILE_ADS_SWAY_MIN_SCALE, TACTILE_MAX_LAND_IMPACT_UU_S,
    ViewmodelTactileInput, ViewmodelTactileOffset, ViewmodelTactileState, ViewmodelWeaponInertia,
    viewmodel_family_inertia, viewmodel_weapon_inertia,
};

#[cfg(test)]
mod tests;

#[cfg(test)]
mod w2_tests {
    use ow_assets::skeletal::{Bone, BoneTransform, Influence, SkeletalMesh, SkinSection, SkinVertex};
    use ow_assets::skeletal_lods::{NativeSkeletalMesh, SkeletalSocket};
    use ow_assets::texture::GpuTexture;
    use ow_core::ParityMode;
    use ow_defs::identity::IdentityPolicy;

    use super::*;
    use crate::loadout::GestaltParts;
    use crate::scene::SceneAssets;
    use crate::weapon::WeaponStats;

    fn synthetic_nongestalt_native_mesh() -> NativeSkeletalMesh {
        let mesh = SkeletalMesh::new(
            vec![Bone::new("Root", None, BoneTransform::IDENTITY)],
            vec![
                SkinVertex::new([0.0, 0.0, 0.0], [0.0, 0.0], 0, vec![Influence::new(0, 1.0)]),
                SkinVertex::new([2.0, -35.0, 0.0], [1.0, 0.0], 1, vec![Influence::new(0, 1.0)]),
                SkinVertex::new([0.0, -35.0, 8.0], [0.0, 1.0], 2, vec![Influence::new(0, 1.0)]),
            ],
            vec![0, 1, 2],
            vec![SkinSection::new(0, 0, 1)],
            vec!["None".to_string()],
        );
        NativeSkeletalMesh::new(
            mesh,
            vec![[0.0, 0.0, 1.0]; 3],
            vec!["None".to_string()],
            vec![SkeletalSocket::new(
                "Barrel_Muzzle",
                "Root",
                [0.0, -35.0, 4.0],
                Rotator::default(),
                [1.0, 1.0, 1.0],
            )],
            [0.0, -17.5, 4.0],
            [2.0, 17.5, 4.0],
        )
    }

    #[test]
    fn nongestalt_weapon_fallback_assembles_when_gestalt_absent_or_missing() {
        let dir = std::env::temp_dir().join(format!(
            "ow-host-nongestalt-fallback-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create temp dir");

        let mut defs = DefStore::open(
            dir.clone(),
            IdentityPolicy::FirstInScanOrder,
            ParityMode::Off,
        )
        .expect("empty DefStore");
        let mut space = ObjectSpace::new();
        let scene = Scene::empty("NonGestaltTest", SceneAssets::new(dir.clone()));
        let mut library = MaterialLibrary::default();

        let mesh_path = "DLC_Synth.Weapons.Skel_UniqueSmg";
        let mut base_cache = DetMap::new();
        base_cache.insert(
            mesh_path.to_ascii_lowercase(),
            synthetic_nongestalt_native_mesh(),
        );

        // Case 1: Pure non-Gestalt slot (`gestalt_def_path = None`, `nongestalt_meshes` populated).
        let mut gp_pure = GestaltParts::default();
        gp_pure.nongestalt_meshes = vec![mesh_path.to_string()];
        let slot_pure = LoadoutSlot::new(
            "Synthetic DLC SMG",
            "Hyperion",
            WeaponFamily::Smg,
            "Legendary",
            50,
            WeaponStats::new(100.0, 0.1, Some(1.5), Some(8000.0)),
            gp_pure,
        );
        let (vis1, rep1) = assemble_weapon_slot_visual(
            0,
            &slot_pure,
            &mut defs,
            &mut space,
            &scene,
            &mut library,
            &mut base_cache,
        )
        .expect("pure non-Gestalt slot must assemble cleanly");
        assert_eq!(vis1.assembled.vertex_count, 3);
        assert_eq!(vis1.assembled.triangle_count, 1);
        assert!(
            rep1.has_muzzle_socket,
            "Barrel_Muzzle must alias onto Muzzle for non-Gestalt weapons"
        );
        assert_eq!(
            vis1.key.as_ref().map(|k| k.nongestalt_meshes.as_slice()),
            Some(&[mesh_path.to_string()][..])
        );

        // Case 2: Missing Gestalt definition falls back to non-Gestalt mesh cleanly.
        let mut gp_fallback = GestaltParts::default();
        gp_fallback.gestalt_def_path = Some("MissingPkg.MissingGestaltDef".to_string());
        gp_fallback.gestalt_fragments = vec!["Body_Missing".to_string()];
        gp_fallback.nongestalt_meshes = vec![mesh_path.to_string()];
        let slot_fallback = LoadoutSlot::new(
            "Fallback DLC SMG",
            "Maliwan",
            WeaponFamily::Smg,
            "Rare",
            50,
            WeaponStats::new(80.0, 0.1, Some(1.5), Some(8000.0)),
            gp_fallback,
        );
        let (vis2, rep2) = assemble_weapon_slot_visual(
            1,
            &slot_fallback,
            &mut defs,
            &mut space,
            &scene,
            &mut library,
            &mut base_cache,
        )
        .expect("failed Gestalt must fall back to non-Gestalt mesh");
        assert_eq!(vis2.assembled.triangle_count, 1);
        assert!(rep2.has_muzzle_socket);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn compose_skinned_material_spec_gpu_preserves_native_bc1_without_cpu_decode() {
        use ow_package::testkit::{PackageBuilder, words};

        let make_bc1 = |name: &str| -> GpuTexture {
            let mut b = PackageBuilder::new_empty();
            b.names(["None"]);
            let class = b.add_import("Core", "Class", 0, "Texture2D");
            let mut payload = words(&[0]);
            let detail = b.fname("EPixelFormat", 0);
            let value = b.fname("PF_DXT1", 0);
            payload.extend(b.tag_detail("Format", "ByteProperty", &detail, &value));
            payload.extend(b.none());
            payload.extend(vec![0u8; 16]);
            // 1 inline 4x4 BC1 mip (8 bytes).
            payload.extend(words(&[1, 0, 8, 8, 0]));
            payload.extend_from_slice(&[0u8; 8]);
            payload.extend(words(&[4, 4]));
            b.add_export(class, name, payload);
            let pkg = Package::from_decoded(Default::default(), "synth".into(), b.build()).unwrap();
            read_texture_for_gpu(&pkg, 1, 4, &NoArrayTypes, Path::new(".")).unwrap()
        };

        let mut mg = MasterGunGpuParams::default();
        mg.enabled = true;
        mg.detail_channel = 3;
        let resolved = SkinnedMaterialResolved {
            base: Some("Common_Materials.Weapons.Master_Gun".to_string()),
            diffuse: Vec::new(),
            normal: Vec::new(),
            emissive: Vec::new(),
            diffuse_tint: [1.0, 1.0, 1.0],
            emissive_color: [0.0, 0.0, 0.0],
            constant_color: None,
            alpha_clip: None,
            named_textures: DetMap::new(),
            scalars: Vec::new(),
            vectors: Vec::new(),
            static_component_masks: Vec::new(),
            normal_texture: None,
            masks_texture: None,
            pattern_texture: None,
            decal_texture: None,
            reflect_texture: None,
            pattern_address: [crate::material::TexAddressMode::Wrap; 2],
            decal_address: [crate::material::TexAddressMode::Clamp; 2],
            master_gun_params: Some(mg),
        };

        let spec = compose_skinned_material_spec_gpu(
            &resolved,
            Some(WeaponFamily::SniperRifle),
            WEAPON_FALLBACK_COLOR,
            Some(make_bc1("Remaster_Common_GunMaterials.Diff")),
            Some(make_bc1("Remaster_Common_GunMaterials.Nrm")),
            None,
            Some(make_bc1("Remaster_Common_GunMaterials.Msk")),
            Some(make_bc1("Remaster_Common_GunMaterials.Pat")),
            Some(make_bc1("Remaster_Common_GunMaterials.Dec")),
            Some(make_bc1("Remaster_Common_GunMaterials.Refl")),
        );
        assert!(matches!(spec.gpu_diffuse, Some(GpuTexture::Compressed(_))));
        assert!(matches!(spec.gpu_normal, Some(GpuTexture::Compressed(_))));
        assert!(matches!(spec.gpu_masks, Some(GpuTexture::Compressed(_))));
        assert!(matches!(spec.gpu_pattern, Some(GpuTexture::Compressed(_))));
        assert!(matches!(spec.gpu_decal, Some(GpuTexture::Compressed(_))));
        assert!(matches!(spec.gpu_reflect, Some(GpuTexture::Compressed(_))));
        assert!(spec.base.diffuse.is_none());
        assert!(spec.base.normal.is_none());
        assert_eq!(spec.master_gun.unwrap().detail_channel, 2);
    }

    #[test]
    fn combat_viewmodel_pose_ads_centering_bob_damping_melee_slash_and_grenade_dip() {
        let base_feel = ([1.0f32, 2.0, -1.5], [0.1, -0.05, 0.08]);

        // 1. Neutral pose leaves feel_offset bit-for-bit unchanged.
        let neutral = apply_combat_pose_to_feel(WeaponFamily::AssaultRifle, base_feel, CombatViewmodelPose::default());
        assert_eq!(neutral, base_feel);

        // 2. Full ADS centers weapon horizontally (-Y), raises sights (+Z), pulls back (-X),
        //    and damps walk bob/sway by `1.0 - 0.8 * 1.0 = 0.2`.
        let ads_only_no_bob = viewmodel_combat_offset(WeaponFamily::SniperRifle, ([0.0; 3], [0.0; 3]), 1.0, 0.0, 0.0);
        assert!(ads_only_no_bob.0[0] < -4.0, "ADS pulls weapon slightly back");
        assert!((ads_only_no_bob.0[1] - (-12.0)).abs() < 1e-4, "ADS cancels right offset toward center");
        assert!(ads_only_no_bob.0[2] > 4.0, "ADS raises sight line");

        let ads_with_bob = viewmodel_combat_offset(WeaponFamily::SniperRifle, base_feel, 1.0, 0.0, 0.0);
        let damped_bob_x = ads_with_bob.0[0] - ads_only_no_bob.0[0];
        let damped_bob_y = ads_with_bob.0[1] - ads_only_no_bob.0[1];
        let damped_rot_p = ads_with_bob.1[0] - ads_only_no_bob.1[0];
        assert!((damped_bob_x - base_feel.0[0] * 0.2).abs() < 1e-4);
        assert!((damped_bob_y - base_feel.0[1] * 0.2).abs() < 1e-4);
        assert!((damped_rot_p - base_feel.1[0] * 0.2).abs() < 1e-4);

        // 3. Melee slash drives forward (+X) and across-screen (-Y) lunge with negative pitch/roll kick.
        let melee_mid = viewmodel_combat_offset(WeaponFamily::Pistol, ([0.0; 3], [0.0; 3]), 0.0, 0.45, 0.0);
        assert!(melee_mid.0[0] > 8.0, "melee slash thrusts forward, got {}", melee_mid.0[0]);
        assert!(melee_mid.0[1] < -8.0, "melee slash sweeps across left, got {}", melee_mid.0[1]);
        assert!(melee_mid.1[0] < -0.15, "melee slash kicks pitch, got {}", melee_mid.1[0]);
        assert!(melee_mid.1[2] < -0.25, "melee slash kicks roll, got {}", melee_mid.1[2]);

        // 4. Grenade throw dips weapon down (-Z) and pitches muzzle down while left hand tosses.
        let nade_mid = viewmodel_combat_offset(WeaponFamily::Smg, ([0.0; 3], [0.0; 3]), 0.0, 0.0, 0.5);
        assert!(nade_mid.0[2] < -5.0, "grenade toss dips weapon down, got {}", nade_mid.0[2]);
        assert!(nade_mid.1[0] < -0.15, "grenade toss pitches muzzle down, got {}", nade_mid.1[0]);

        // 5. LoadoutVisuals::with_combat_pose shifts world placement cleanly (both camera fallback and bone attached)
        //    and sanitizes NaN/Inf inputs safely.
        let view = ViewPose {
            eye: [0.0, 0.0, 100.0],
            rotation: Rotator::default(),
            fly: false,
        };
        let hip_vis = LoadoutVisuals::new(Vec::new());
        let hip_world = hip_vis
            .compute_weapon_world(&view, None, ([0.0; 3], [0.0; 3]))
            .expect("hip weapon world");

        let ads_vis = LoadoutVisuals::new(Vec::new()).with_combat_pose(1.0, 0.0, 0.0);
        let ads_world = ads_vis
            .compute_weapon_world(&view, None, ([0.0; 3], [0.0; 3]))
            .expect("ads weapon world");
        assert!(ads_world.translation[1].abs() < hip_world.translation[1].abs());
        assert!(ads_world.translation[2] > hip_world.translation[2]);
        assert!(ads_world.translation[0] < hip_world.translation[0]);

        // Bone-attached mode applies combat pose delta in camera space too.
        let fake_bone = Placement::new([34.0, 12.0, 86.0], Rotator::default(), 1.0, [1.0; 3])
            .affine()
            .unwrap();
        let bone_hip = hip_vis.compute_weapon_world(&view, Some(&fake_bone), ([0.0; 3], [0.0; 3])).unwrap();
        let bone_ads = ads_vis.compute_weapon_world(&view, Some(&fake_bone), ([0.0; 3], [0.0; 3])).unwrap();
        assert!(bone_ads.translation[1] < bone_hip.translation[1] - 10.0);
        assert!(bone_ads.translation[2] > bone_hip.translation[2] + 3.0);

        // NaN/Inf inputs sanitize back to neutral without poisoning transforms.
        let mut nan_vis = LoadoutVisuals::new(Vec::new());
        nan_vis.set_combat_pose(f32::NAN, f32::INFINITY, -2.0);
        assert!(nan_vis.combat_pose().is_neutral());
        let nan_world = nan_vis.compute_weapon_world(&view, None, ([0.0; 3], [0.0; 3])).unwrap();
        assert_eq!(nan_world, hip_world);
    }

    #[test]
    fn ads_rig_camera_offset_and_apply_combat_pose_to_arms_root_move_locked_rig_rigidly() {
        let expected_ads = [
            (WeaponFamily::Pistol, [-3.5f32, -12.47, 7.35]),
            (WeaponFamily::Smg, [-4.0, -19.02, 3.02]),
            (WeaponFamily::AssaultRifle, [-4.5, -17.35, 4.04]),
            (WeaponFamily::SniperRifle, [-5.0, -19.35, 3.35]),
            (WeaponFamily::Shotgun, [-4.0, -19.39, 2.63]),
            (WeaponFamily::Launcher, [-3.0, -35.61, 10.09]),
        ];
        for (family, want_pos) in expected_ads {
            let (pos, rot) = ads_rig_camera_offset(family, CombatViewmodelPose::new(1.0, 0.0, 0.0));
            assert!((pos[0] - want_pos[0]).abs() < 1e-5, "{family:?} dx");
            assert!((pos[1] - want_pos[1]).abs() < 1e-5, "{family:?} dy");
            assert!((pos[2] - want_pos[2]).abs() < 1e-5, "{family:?} dz");
            assert_eq!(rot, [0.0, 0.0, 0.0]);
        }

        // Melee slash and grenade dip produce smooth finite non-zero offsets.
        let (melee_pos, melee_rot) = ads_rig_camera_offset(WeaponFamily::Pistol, CombatViewmodelPose::new(0.0, 0.45, 0.0));
        assert!(melee_pos.iter().all(|c| c.is_finite()) && melee_rot.iter().all(|c| c.is_finite()));
        assert!(melee_pos[0] > 5.0 && melee_pos[1] < -5.0 && melee_rot[2] < -0.15);

        let (nade_pos, nade_rot) = ads_rig_camera_offset(WeaponFamily::Smg, CombatViewmodelPose::new(0.0, 0.0, 0.5));
        assert!(nade_pos.iter().all(|c| c.is_finite()) && nade_rot.iter().all(|c| c.is_finite()));
        assert!(nade_pos[2] < -4.0 && nade_rot[0] < -0.1);

        // Rotated camera view: yaw +90 deg (+16384 ru), pitch -15 deg (-2731 ru).
        let view = ViewPose {
            eye: [120.0, -45.0, 210.0],
            rotation: Rotator::new(-2731, 16384, 0),
            fly: false,
        };
        let arms_root = Placement::new([110.0, -25.0, 195.0], Rotator::new(1000, 16384, 500), 1.0, [1.0; 3])
            .affine()
            .expect("valid arms_root");

        // 1. Neutral pose returns `arms_root` bit-identically.
        let neutral = apply_combat_pose_to_arms_root(&view, &arms_root, WeaponFamily::AssaultRifle, CombatViewmodelPose::default());
        assert_eq!(neutral, arms_root);

        // 2. NaN/Inf combat poses sanitize back to neutral (bit-identical `arms_root`).
        let nan_pose = CombatViewmodelPose {
            ads_blend: f32::NAN,
            melee_t: f32::INFINITY,
            grenade_t: f32::NEG_INFINITY,
        };
        assert_eq!(
            apply_combat_pose_to_arms_root(&view, &arms_root, WeaponFamily::Pistol, nan_pose),
            arms_root
        );

        // 3. Full ADS translates arms_root strictly along camera axes (`rotator_axes(view.rotation)`).
        let ads_root = apply_combat_pose_to_arms_root(
            &view,
            &arms_root,
            WeaponFamily::AssaultRifle,
            CombatViewmodelPose::new(1.0, 0.0, 0.0),
        );
        assert!(ads_root.is_finite());
        assert_eq!(ads_root.rows, arms_root.rows);
        let [fwd, right, up] = rotator_axes(view.rotation);
        for axis in 0..3 {
            let expected = arms_root.translation[axis]
                + fwd[axis] * (-4.5)
                + right[axis] * (-17.35)
                + up[axis] * 4.04;
            assert!(
                (ads_root.translation[axis] - expected).abs() < 1e-6,
                "axis {axis}: got {}, expected {expected}",
                ads_root.translation[axis]
            );
        }

        // 4. Locked-rig rigidity: distance between Maya's hand and bone-attached weapon grip stays invariant
        //    under ADS, melee slash (with camera-space rotation), and grenade throw dip.
        let hand_model = Placement::new([28.0, 11.0, -12.0], Rotator::default(), 1.0, [1.0; 3])
            .affine()
            .unwrap();
        let weapon_bone_model = Placement::new([30.0, 10.0, -8.0], Rotator::default(), 1.0, [1.0; 3])
            .affine()
            .unwrap();
        let weapon_align = native_weapon_bone_alignment();
        let dist3 = |a: [f64; 3], b: [f64; 3]| -> f64 {
            let dx = a[0] - b[0];
            let dy = a[1] - b[1];
            let dz = a[2] - b[2];
            sqrt_f64(dx * dx + dy * dy + dz * dz)
        };
        let base_hand_w = hand_model.then(&arms_root).translation;
        let base_gun_w = weapon_align.then(&weapon_bone_model).then(&arms_root).translation;
        let base_sep = dist3(base_hand_w, base_gun_w);

        for pose in [
            CombatViewmodelPose::new(1.0, 0.0, 0.0),
            CombatViewmodelPose::new(0.0, 0.45, 0.0),
            CombatViewmodelPose::new(0.0, 0.0, 0.5),
            CombatViewmodelPose::new(0.6, 0.3, 0.4),
        ] {
            let shifted_root = apply_combat_pose_to_arms_root(&view, &arms_root, WeaponFamily::Smg, pose);
            assert!(shifted_root.is_finite());
            let hand_w = hand_model.then(&shifted_root).translation;
            let gun_w = weapon_align.then(&weapon_bone_model).then(&shifted_root).translation;
            let sep = dist3(hand_w, gun_w);
            assert!(
                (sep - base_sep).abs() < 1e-5,
                "hand-to-weapon separation drifted for {pose:?}: base={base_sep}, shifted={sep}"
            );
        }

        // Non-finite view.eye returns arms_root unchanged when rotation path runs.
        let bad_view = ViewPose {
            eye: [f32::NAN, 0.0, 0.0],
            rotation: Rotator::default(),
            fly: false,
        };
        assert_eq!(
            apply_combat_pose_to_arms_root(
                &bad_view,
                &arms_root,
                WeaponFamily::Pistol,
                CombatViewmodelPose::new(0.0, 0.45, 0.0),
            ),
            arms_root
        );
    }

    #[test]
    fn procedural_arms_pose_keeps_constant_hand_distance_during_ads() {
        let bone = |name: &str, parent: Option<usize>, pos: [f32; 3]| {
            Bone::new(name, parent, BoneTransform::new([0.0, 0.0, 0.0, 1.0], pos))
        };
        let bones = vec![
            bone("Root", None, [0.0, 0.0, 0.0]),
            bone("Camera", Some(0), [0.0, 0.0, 165.0]),
            bone("R_UpperArm", Some(0), [5.0, 15.0, 145.0]),
            bone("R_Forearm", Some(2), [0.0, 5.0, -25.0]),
            bone("R_Hand", Some(3), [0.0, 0.0, -24.0]),
            bone("R_Weapon_Bone", Some(4), [0.0, 0.0, 0.0]),
            bone("L_UpperArm", Some(0), [5.0, -15.0, 145.0]),
            bone("L_Forearm", Some(6), [0.0, -5.0, -25.0]),
            bone("L_Hand", Some(7), [0.0, 0.0, -24.0]),
        ];
        let v = |i: usize, p: [f32; 3]| SkinVertex::new(p, [0.0, 0.0], i, vec![Influence::new(0, 1.0)]);
        let mesh = SkeletalMesh::new(
            bones,
            vec![v(0, [0.0, 0.0, 0.0]), v(1, [1.0, 0.0, 0.0]), v(2, [0.0, 1.0, 0.0])],
            vec![0, 1, 2],
            vec![SkinSection::new(0, 0, 1)],
            vec!["Mat0".to_string()],
        );
        let skel = Skeleton::new(&mesh).expect("synthetic arms skeleton");
        let cam = mesh.bone_index("Camera").unwrap();
        let rh = mesh.bone_index("R_Hand").unwrap();
        let lh = mesh.bone_index("L_Hand").unwrap();

        let dist3 = |a: [f64; 3], b: [f64; 3]| -> f64 {
            let dx = a[0] - b[0];
            let dy = a[1] - b[1];
            let dz = a[2] - b[2];
            sqrt_f64(dx * dx + dy * dy + dz * dz)
        };

        for family in WeaponFamily::ALL {
            let hip = evaluate_procedural_arms_pose_with_combat(
                &skel,
                cam,
                0.0,
                ArmsAction::Idle,
                0.0,
                family,
                CombatViewmodelPose::new(0.0, 0.0, 0.0),
            )
            .expect("hip pose");
            let ads = evaluate_procedural_arms_pose_with_combat(
                &skel,
                cam,
                0.0,
                ArmsAction::Idle,
                0.0,
                family,
                CombatViewmodelPose::new(1.0, 0.0, 0.0),
            )
            .expect("ads pose");

            let r_shift = dist3(hip.model[rh].translation, ads.model[rh].translation);
            let l_shift = dist3(hip.model[lh].translation, ads.model[lh].translation);
            assert!(
                r_shift > 8.0 && l_shift > 8.0,
                "both hands must visibly move into ADS for {family:?}: r_shift={r_shift}, l_shift={l_shift}"
            );

            let hip_sep = dist3(hip.model[lh].translation, hip.model[rh].translation);
            let ads_sep = dist3(ads.model[lh].translation, ads.model[rh].translation);
            assert!(
                (ads_sep - hip_sep).abs() < 0.1,
                "L_Hand <-> R_Hand distance must stay locked across ADS for {family:?}: hip={hip_sep}, ads={ads_sep}"
            );
        }
    }

    #[test]
    fn loadout_visuals_active_optic_kind_detects_scoped_reflex_and_iron_sights() {
        let make_slot = |title: &str, family: WeaponFamily, frags: Vec<&str>| -> WeaponVisualSlot {
            let assembled = native_skeletal_weapon_to_assembled(&synthetic_nongestalt_native_mesh())
                .expect("synthetic weapon assembled");
            let mut visual = WeaponVisualSlot::from_assembled(title, family, assembled, Vec::new())
                .expect("weapon visual slot");
            visual.key = Some(WeaponVisualKey {
                title: title.to_string(),
                balance_path: None,
                gestalt_def_path: None,
                gestalt_fragments: frags.into_iter().map(String::from).collect(),
                nongestalt_meshes: Vec::new(),
                skin_material_path: None,
            });
            visual
        };

        // Empty visuals fall back to IronSights.
        let empty = LoadoutVisuals::new(Vec::new());
        assert_eq!(empty.active_optic_kind(), WeaponOpticKind::IronSights);

        let mut visuals = LoadoutVisuals::new(vec![
            Some(make_slot("Synthetic Sniper", WeaponFamily::SniperRifle, vec!["Body_Jakobs"])),
            Some(make_slot("Scoped AR", WeaponFamily::AssaultRifle, vec!["Body_Dahl", "AR_Sight_Hyperion"])),
            Some(make_slot("Iron AR", WeaponFamily::AssaultRifle, vec!["Body_Vladof", "AR_Sight_None"])),
            Some(make_slot("Reflex Pistol", WeaponFamily::Pistol, vec!["Body_Jakobs", "Pistol_Sight_Jakobs"])),
            Some(make_slot("Scoped Pistol", WeaponFamily::Pistol, vec!["Body_Hyperion", "Pistol_Scope_Hyperion"])),
            Some(make_slot("Basic SMG", WeaponFamily::Smg, vec!["Body_Bandit"])),
        ]);

        let expected = [
            WeaponOpticKind::MagnifyingScope,
            WeaponOpticKind::MagnifyingScope,
            WeaponOpticKind::IronSights,
            WeaponOpticKind::ReflexSight,
            WeaponOpticKind::MagnifyingScope,
            WeaponOpticKind::IronSights,
        ];
        for (idx, want) in expected.into_iter().enumerate() {
            visuals.set_active(idx);
            assert_eq!(visuals.active_optic_kind(), want, "slot {idx}");
        }
    }

    #[test]
    fn p3_firing_glow_impulse_matches_native_scale_cap_delay_and_decay() {
        let mut glow = FiringGlowImpulse::new(2.0);
        assert_eq!(GLOW_SCALE_MATERIAL_PARAM_NAME, "p_EmissiveScale");
        assert!((glow.emissive_scale() - 2.0).abs() < 1e-6);

        // One shot: +0.25 impulse -> Base * (1 + 0.25) = 2.5.
        glow.on_shot();
        assert!((glow.glow_impulse_scale - 0.25).abs() < 1e-6);
        assert!((glow.emissive_scale() - 2.5).abs() < 1e-6);

        // Hold for 0.15 s (< 0.2 s delay): stays at 2.5, returns None.
        assert_eq!(glow.tick(0.15), None);
        assert!((glow.emissive_scale() - 2.5).abs() < 1e-6);

        // Another 0.10 s -> 0.05 s past delay -> decays by 3.5 * 0.05 = 0.175 -> impulse = 0.075 -> scale = 2.15.
        let updated = glow.tick(0.10).expect("scale must update after delay");
        assert!((glow.glow_impulse_scale - 0.075).abs() < 1e-5);
        assert!((updated - 2.15).abs() < 1e-4);

        // Rapid burst saturates cleanly at MaxGlowImpulseScale = 5.0 -> scale = Base * 6.0 = 12.0.
        for _ in 0..40 {
            glow.on_shot();
        }
        assert!((glow.glow_impulse_scale - 5.0).abs() < 1e-6);
        assert!((glow.emissive_scale() - 12.0).abs() < 1e-5);

        // Non-finite / negative dt are safe no-ops; full decay returns cleanly to Base = 2.0.
        assert_eq!(glow.tick(f32::NAN), None);
        assert_eq!(glow.tick(-1.0), None);
        let _ = glow.tick(3.0);
        assert_eq!(glow.glow_impulse_scale, 0.0);
        assert!((glow.emissive_scale() - 2.0).abs() < 1e-6);
    }

    #[test]
    fn p3_viewmodel_sway_tracks_look_lag_damps_in_ads_and_converges_to_rest() {
        let mut hip = ViewModelSway::new();
        let mut ads = ViewModelSway::new();
        assert_eq!(hip.rotation_origin_offset, [150.0, 0.0, 0.0]);
        assert_eq!(hip.rotation_amt, 3.0);
        assert_eq!(hip.translation_amt, 3.0);
        assert_eq!(hip.leading_speed, 6.0);
        assert!(hip.is_at_rest());

        hip.step(1.0 / 60.0, 0.12, 0.06, 0.0);
        ads.step(1.0 / 60.0, 0.12, 0.06, 1.0);
        let (hp, hr) = hip.local_offset();
        let (ap, ar) = ads.local_offset();
        assert!(hp[1].abs() > 0.0 && hr[1].abs() > 0.0 && hr[0].abs() > 0.0);
        assert!(ap[1].abs() < hp[1].abs() && ar[1].abs() < hr[1].abs());

        // Non-finite inputs are safe no-ops.
        hip.step(f32::NAN, f32::INFINITY, f32::NEG_INFINITY, f32::NAN);
        assert!(hip.local_offset().0.iter().all(|v| v.is_finite()));
        assert!(hip.local_offset().1.iter().all(|v| v.is_finite()));

        // Converges cleanly to rest after settling.
        for _ in 0..240 {
            hip.step(1.0 / 60.0, 0.0, 0.0, 0.0);
        }
        assert!(hip.is_at_rest());
        assert_eq!(hip.local_offset(), ([0.0; 3], [0.0; 3]));
    }

    #[test]
    fn cooked_viewmodel_sway_clamps_to_256_ru_and_damps_to_tenth_in_ads() {
        let expected_max_rad = (256.0_f64 * (std::f64::consts::TAU / 65536.0)) as f32;
        let sway = ViewModelSway::new();
        assert_eq!(sway.leading_speed, 6.0);
        assert!(
            (sway.max_yaw_lead_rad - expected_max_rad).abs() < 1e-6,
            "max_yaw_lead_rad must match 256 ru ({expected_max_rad}), got {}",
            sway.max_yaw_lead_rad
        );
        assert!(
            (sway.max_pitch_lead_rad - expected_max_rad).abs() < 1e-6,
            "max_pitch_lead_rad must match 256 ru ({expected_max_rad}), got {}",
            sway.max_pitch_lead_rad
        );

        // Large look spike must clamp strictly at or below 256 ru (1.40625 deg ≈ 0.02454 rad).
        let mut clamped = ViewModelSway::new();
        clamped.step(1.0 / 60.0, 0.5, 0.5, 0.0);
        let (_, rot_clamped) = clamped.local_offset();
        assert!(
            rot_clamped[0].abs() <= expected_max_rad + 1e-6,
            "pitch sway ({}) must clamp to 256 ru ({expected_max_rad})",
            rot_clamped[0]
        );
        assert!(
            rot_clamped[1].abs() <= expected_max_rad + 1e-6,
            "yaw sway ({}) must clamp to 256 ru ({expected_max_rad})",
            rot_clamped[1]
        );

        // Small sub-clamp look delta: full ADS (ads_blend=1.0) must scale lead by exact 0.1x (`LeadingZoomedScale`).
        let mut hip = ViewModelSway::new();
        let mut ads = ViewModelSway::new();
        hip.step(1.0 / 60.0, 0.04, 0.04, 0.0);
        ads.step(1.0 / 60.0, 0.04, 0.04, 1.0);
        let (hp, hr) = hip.local_offset();
        let (ap, ar) = ads.local_offset();
        assert!((ar[1] / hr[1] - 0.1).abs() < 1e-5, "ADS yaw ratio={}", ar[1] / hr[1]);
        assert!((ar[0] / hr[0] - 0.1).abs() < 1e-5, "ADS pitch ratio={}", ar[0] / hr[0]);
        assert!((ap[1] / hp[1] - 0.1).abs() < 1e-5, "ADS translate ratio={}", ap[1] / hp[1]);
    }

    #[test]
    fn p3_loadout_visuals_uses_per_family_foreground_fov_glow_and_hdr_format() {
        let make_slot = |title: &str, family: WeaponFamily| -> WeaponVisualSlot {
            let assembled = native_skeletal_weapon_to_assembled(&synthetic_nongestalt_native_mesh())
                .expect("synthetic weapon assembled");
            WeaponVisualSlot::from_assembled(title, family, assembled, Vec::new()).expect("slot")
        };
        let mut visuals = LoadoutVisuals::new(vec![
            Some(make_slot("Starter Pistol", WeaponFamily::Pistol)),
            Some(make_slot("Hyperion SMG", WeaponFamily::Smg)),
        ])
        .with_target_format(wgpu::TextureFormat::Rgba16Float);

        assert_eq!(visuals.target_format(), Some(wgpu::TextureFormat::Rgba16Float));
        assert_eq!(visuals.effective_viewmodel_fov_deg(), 45.0);
        visuals.on_weapon_fired();
        assert!((visuals.emissive_scale() - 1.25).abs() < 1e-6);

        // Switching to SMG updates ForegroundFOV to 50.0 and resets glow impulse.
        visuals.set_active(1);
        assert_eq!(visuals.effective_viewmodel_fov_deg(), 50.0);
        assert!((visuals.emissive_scale() - 1.0).abs() < 1e-6);

        // Headless HDR attachment check when a GPU adapter is present.
        if let Some((device, queue, _errors)) = crate::anim::gpu::tests::headless() {
            visuals
                .attach(&device, &queue, wgpu::TextureFormat::Bgra8UnormSrgb)
                .expect("HDR Rgba16Float LoadoutVisuals attach");
            assert_eq!(visuals.target_format(), Some(wgpu::TextureFormat::Rgba16Float));
        }
    }

    #[test]
    fn hands_weapon_socket_and_glacial_scene_detection_work_on_synthetic_data() {
        let mut native = synthetic_nongestalt_native_mesh();
        assert!(hands_weapon_socket(&native).is_none());

        native.sockets.push(SkeletalSocket::new(
            "Weapon",
            "R_Weapon_Bone",
            [-0.25, -0.30, -0.60],
            Rotator::new(1024, 16384, -512),
            [0.95, 1.05, 1.0],
        ));
        let sock = hands_weapon_socket(&native).expect("decoded Weapon socket");
        assert_eq!(sock.bone_name, "R_Weapon_Bone");
        assert_eq!(sock.relative_location, [-0.25, -0.30, -0.60]);
        assert_eq!(sock.relative_rotation, Rotator::new(1024, 16384, -512));
        assert_eq!(sock.relative_scale, [0.95, 1.05, 1.0]);

        // Non-finite socket coordinates or zero scale fall back safely to None.
        native.sockets.last_mut().unwrap().relative_location = [f32::NAN, 0.0, 0.0];
        assert!(hands_weapon_socket(&native).is_none());
        native.sockets.last_mut().unwrap().relative_location = [-0.25, -0.30, -0.60];
        native.sockets.last_mut().unwrap().relative_scale = [1.0, 0.0, 1.0];
        assert!(hands_weapon_socket(&native).is_none());

        let glacial = Scene::empty("Glacial_P", SceneAssets::new(std::path::PathBuf::from(".")));
        let sanctuary = Scene::empty("Sanctuary_P", SceneAssets::new(std::path::PathBuf::from(".")));
        assert!(is_glacial_scene(&glacial));
        assert!(!is_glacial_scene(&sanctuary));
    }

    #[test]
    fn native_weapon_socket_alignment_avoids_double_rotation_and_preserves_rotation_and_scale() {
        let assembled = native_skeletal_weapon_to_assembled(&synthetic_nongestalt_native_mesh())
            .expect("synthetic weapon assembled");
        let slot = WeaponVisualSlot::from_assembled("Synthetic Pistol", WeaponFamily::Pistol, assembled, Vec::new())
            .expect("slot");
        let vis = LoadoutVisuals::new(vec![Some(slot)]);
        let view = ViewPose {
            eye: [0.0; 3],
            rotation: Rotator::default(),
            fly: false,
        };

        // 1. Standard +90 deg yaw socket on R_Weapon_Bone: native_arms=true must NOT double-rotate.
        let bone_world = Placement::new([80.0, 12.0, -14.0], Rotator::default(), 1.0, [1.0; 3])
            .affine()
            .unwrap();
        let std_sock = WeaponSocketTransform::new(
            "R_Weapon_Bone",
            [-0.5, -0.25, -0.75],
            Rotator::new(0, 16384, 0),
            [1.0, 1.0, 1.0],
        )
        .unwrap();
        let sock_world = std_sock.affine().unwrap().then(&bone_world);
        let world = vis
            .compute_weapon_world_aligned(&view, Some(&sock_world), true, ([0.0; 3], [0.0; 3]))
            .expect("weapon world");
        assert!(
            crate::anim::math::max_difference(&world, &sock_world) < 1e-6,
            "native_arms=true must preserve full socket world without extra yaw: got {world:?}, expected {sock_world:?}"
        );
        // Weapon local -Y barrel direction maps to world +X forward (not rotated 180 deg).
        let fwd = world.direction([0.0, -1.0, 0.0]);
        assert!(
            (fwd[0] - 1.0).abs() < 1e-6 && fwd[1].abs() < 1e-6 && fwd[2].abs() < 1e-6,
            "weapon barrel -Y must point along +X forward, got {fwd:?}"
        );

        // 2. Non-identity pitch/roll and non-uniform scale on the cooked socket survive unchanged.
        let custom_sock = WeaponSocketTransform::new(
            "R_Weapon_Bone",
            [1.5, -2.0, 0.5],
            Rotator::new(4096, 16384, -2048),
            [0.85, 1.15, 0.95],
        )
        .unwrap();
        let custom_world = custom_sock.affine().unwrap().then(&bone_world);
        let placed = vis
            .compute_weapon_world_aligned(&view, Some(&custom_world), true, ([0.0; 3], [0.0; 3]))
            .expect("custom weapon world");
        assert!(crate::anim::math::max_difference(&placed, &custom_world) < 1e-6);
        let row_len = |r: [f64; 3]| sqrt_f64(r[0] * r[0] + r[1] * r[1] + r[2] * r[2]);
        assert!((row_len(placed.rows[0]) - 0.85).abs() < 1e-5);
        assert!((row_len(placed.rows[1]) - 1.15).abs() < 1e-5);
        assert!((row_len(placed.rows[2]) - 0.95).abs() < 1e-5);
    }

    #[test]
    fn assembled_pistol_fragments_preserve_shared_bind_frame_and_sockets() {
        use ow_assets::gestalt_mesh::{DecodedGestaltDef, GestaltPartInfo, GestaltSocketMapping, filter_gestalt_mesh};
        use ow_assets::skeletal::{Bone, BoneTransform, Influence, SkeletalMesh, SkinSection, SkinVertex};
        use ow_assets::skeletal_lods::{NativeSkeletalMesh, SkeletalSocket};

        // Synthetic 3-fragment Gestalt pistol (Body + Grip + Barrel) in BL2 weapon axes (-Y forward, +X right, +Z up).
        let id = [0.0, 0.0, 0.0, 1.0];
        let bones = vec![
            Bone::new("Root", None, BoneTransform::new(id, [0.0; 3])),
            Bone::new("WeaponOffset", Some(0), BoneTransform::new(id, [0.0; 3])),
            Bone::new("Slide", Some(1), BoneTransform::new(id, [0.0, 8.0, 8.0])),
            Bone::new("Clip", Some(1), BoneTransform::new(id, [0.0, 6.0, -4.0])),
            Bone::new("Barrel", Some(1), BoneTransform::new(id, [0.0, -12.0, 6.0])),
        ];
        let v = |i: usize, pos: [f32; 3], bone: usize| {
            SkinVertex::new(pos, [0.0, 0.0], i, vec![Influence::new(bone, 1.0)])
        };
        // 3 fragments (1 triangle each) + 1 unselected decoy fragment.
        let vertices = vec![
            // Body (Y in [-6..+12], Z in [2..10])
            v(0, [-2.0, 12.0, 2.0], 2),
            v(1, [2.0, 12.0, 10.0], 2),
            v(2, [0.0, -6.0, 6.0], 1),
            // Grip (Y in [-16..+14], Z in [-12..+2])
            v(3, [-2.0, 14.0, -12.0], 3),
            v(4, [2.0, 14.0, 2.0], 3),
            v(5, [0.0, -16.0, -4.0], 1),
            // Barrel (Y in [-24..-6], Z in [2..9])
            v(6, [-2.0, -6.0, 2.0], 4),
            v(7, [2.0, -6.0, 9.0], 4),
            v(8, [0.0, -24.0, 6.0], 4),
            // Decoy scope (not requested)
            v(9, [0.0, 0.0, 25.0], 1),
            v(10, [1.0, 0.0, 25.0], 1),
            v(11, [0.0, -1.0, 25.0], 1),
        ];
        let indices: Vec<u32> = (0..12).collect();
        let base_mesh = SkeletalMesh::new(
            bones,
            vertices,
            indices,
            vec![SkinSection::new(0, 0, 4)],
            vec!["Synth.Mat_Common".to_string()],
        );
        let base = NativeSkeletalMesh::new(
            base_mesh,
            vec![[0.0, 0.0, 1.0]; 12],
            vec!["Synth.Mat_Common".to_string()],
            vec![
                SkeletalSocket::new("Barrel_Muzzle", "Barrel", [0.0, -14.0, 1.0], Rotator::default(), [1.0; 3]),
                SkeletalSocket::new("Body_RearSight", "Root", [0.0, 10.0, 11.0], Rotator::new(0, -16384, 0), [1.0; 3]),
                SkeletalSocket::new("Barrel_FrontSight", "Root", [0.0, -20.0, 11.0], Rotator::new(0, -16384, 0), [1.0; 3]),
            ],
            [0.0, -4.0, 0.0],
            [2.0, 20.0, 14.0],
        );
        let def = DecodedGestaltDef::new(
            1,
            Some("Synth.GestaltPistol".to_string()),
            vec![
                GestaltPartInfo::new("Body_Synth", 0, 0, 1),
                GestaltPartInfo::new("Grip_Synth", 0, 3, 1),
                GestaltPartInfo::new("Barrel_Synth", 0, 6, 1),
                GestaltPartInfo::new("Scope_Unused", 0, 9, 1),
            ],
            Vec::new(),
            vec![
                GestaltSocketMapping::new("Barrel_Synth", "Muzzle", "Barrel_Muzzle"),
                GestaltSocketMapping::new("Body_Synth", "RearSight", "Body_RearSight"),
                GestaltSocketMapping::new("Barrel_Synth", "FrontSight", "Barrel_FrontSight"),
            ],
        );

        let assembled = filter_gestalt_mesh(&base, &def, &["Body_Synth", "Grip_Synth", "Barrel_Synth"])
            .expect("assemble 3-fragment synthetic pistol");
        assert_eq!(assembled.triangle_count, 3);
        assert_eq!(assembled.vertex_count, 9);
        assert!(assembled.missing_fragments.is_empty());
        assert_eq!(assembled.kept_fragments, vec!["Body_Synth", "Grip_Synth", "Barrel_Synth"]);
        // Decoy scope at Z=25 must be excluded.
        assert!(assembled.mesh.vertices.iter().all(|v| v.position[2] < 15.0));

        // Composing through a cooked +90 deg yaw WeaponSocketTransform places Muzzle ahead of RearSight along +X.
        let slot = WeaponVisualSlot::from_assembled("Synth Starter", WeaponFamily::Pistol, assembled, Vec::new())
            .expect("slot");
        let vis = LoadoutVisuals::new(vec![Some(slot)]);
        let view = ViewPose {
            eye: [0.0; 3],
            rotation: Rotator::default(),
            fly: false,
        };
        let bone_world = Placement::new([70.0, 10.0, -12.0], Rotator::default(), 1.0, [1.0; 3])
            .affine()
            .unwrap();
        let sock = WeaponSocketTransform::new(
            "R_Weapon_Bone",
            [-0.25, -0.30, -0.60],
            Rotator::new(0, 16384, 0),
            [1.0; 3],
        )
        .unwrap();
        let sock_world = sock.affine().unwrap().then(&bone_world);
        let world = vis
            .compute_weapon_world_aligned(&view, Some(&sock_world), true, ([0.0; 3], [0.0; 3]))
            .expect("weapon world");
        assert!((world.determinant() - 1.0).abs() < 1e-6, "proper unmirrored weapon frame");
        let muzzle = vis.active_slot().unwrap().muzzle_world_position(&world).expect("muzzle");
        // Barrel bone at local Y=-12 + Muzzle relative Y=-14 -> local Y=-26 -> +26 uu ahead along +X!
        assert!(
            f64::from(muzzle[0]) > world.translation[0] + 25.0,
            "muzzle must project ahead of weapon origin along +X: muzzle={muzzle:?}, origin={:?}",
            world.translation
        );
    }

    #[test]
    #[ignore = "requires local Borderlands 2 installation"]
    fn real_install_verifies_glacial_wakeup_clip_and_dahl_starter_pistol_socket() {
        use std::path::PathBuf;

        let root = std::env::var_os("OPENWILLOW_BL2")
            .or_else(|| std::env::var_os("OW_BL2_ROOT"))
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2"));
        let cooked = ow_core::install::cooked_or_join(&root).expect("cooked dir");
        let mut defs = DefStore::open(
            cooked.clone(),
            IdentityPolicy::FirstInScanOrder,
            ParityMode::Off,
        )
        .expect("DefStore");
        let mut space = ObjectSpace::new();
        let scene = Scene::empty("Glacial_P", SceneAssets::new(cooked.clone()));
        let mut library = MaterialLibrary::default();

        let (mut arms_layer, _rep) =
            load_native_maya_arms(&cooked, &mut defs, &mut space, &scene, &mut library)
                .expect("load_native_maya_arms on Glacial_P");
        assert!(
            arms_layer.has_unarmed_intro_clip(),
            "Glacial_P must bind Anim_Glacial.Anim_UnarmedHands.ClaptrapIntro"
        );
        let full_sock = arms_layer
            .weapon_socket()
            .expect("Hands_Siren must bind full cooked Weapon socket");
        assert_eq!(full_sock.bone_name, "R_Weapon_Bone");
        assert_eq!(full_sock.relative_rotation, Rotator::new(0, 16384, 0));
        assert_eq!(full_sock.relative_scale, [1.0, 1.0, 1.0]);
        let sock = arms_layer.arms().weapon_socket_offset();
        assert!(
            (sock[2] - (-0.63329196)).abs() < 1e-4,
            "Hands_Siren Weapon socket Z offset must match cooked SkeletalMeshSocket_0, got {sock:?}"
        );

        // Unarmed entry automatically plays ClaptrapIntro at UNARMED_PLAYER_VIEW_OFFSET_UU = [0,0,0].
        arms_layer.set_unarmed(true);
        assert_eq!(arms_layer.active_action().action, ArmsAction::Equip);
        assert_eq!(
            arms_layer.active_action().clip.as_deref(),
            Some(GLACIAL_UNARMED_INTRO_CLIP)
        );
        assert_eq!(arms_layer.effective_player_view_offset(), [0.0, 0.0, 0.0]);

        // Advance past the 30.07 s clip -> settles onto normal unarmed idle (hands off-screen).
        let _ = arms_layer.arms_mut().advance_steps(1900, 1.0 / 60.0).expect("finish intro");
        assert_eq!(arms_layer.action(), ArmsAction::Idle);

        // Equipping Dahl starter pistol uses cooked [20, 4, 2] PlayerViewOffset & valid Muzzle socket.
        arms_layer.set_unarmed(false);
        arms_layer.set_weapon_family(WeaponFamily::Pistol);
        assert_eq!(arms_layer.effective_player_view_offset(), [20.0, 4.0, 2.0]);
        let slot = crate::loadout::roll_bl2_starter_pistol(&cooked, 1, crate::loadout::DEFAULT_LOADOUT_SEED)
            .expect("roll starter pistol");
        let mut base_cache = DetMap::new();
        let (weap_slot, wrep) = assemble_weapon_slot_visual(
            0,
            &slot,
            &mut defs,
            &mut space,
            &scene,
            &mut library,
            &mut base_cache,
        )
        .expect("assemble starter pistol");
        assert!(wrep.has_muzzle_socket);
        let vis = LoadoutVisuals::new(vec![Some(weap_slot)]);
        let view = ViewPose {
            eye: [0.0; 3],
            rotation: Rotator::default(),
            fly: false,
        };
        let pose = arms_layer.arms_mut().advance_steps(30, 1.0 / 60.0).expect("pistol idle");
        let placement = arms_layer.arms().placement(&pose, &view).expect("placement");
        let full_sock = arms_layer.weapon_socket().cloned().expect("weapon_socket");
        let sock_world = socket_world_affine(
            &arms_layer.arms().skeleton,
            &pose,
            &placement,
            &full_sock.bone_name,
            &full_sock.placement(),
        )
        .expect("Weapon socket world");
        let world = vis
            .compute_weapon_world_aligned(&view, Some(&sock_world), true, ([0.0; 3], [0.0; 3]))
            .expect("weapon world");
        assert!(world.is_finite());
        let muzzle = vis
            .active_slot()
            .unwrap()
            .muzzle_world_position(&world)
            .expect("muzzle world position");
        assert!(
            f64::from(muzzle[0]) > world.translation[0] + 20.0,
            "muzzle must project ahead of weapon origin along +X: muzzle={muzzle:?}, origin={:?}",
            world.translation
        );
    }
}

#[cfg(test)]
mod w2_viewmodel_feel_tests {
    use super::*;

    #[test]
    fn per_class_ads_framing_and_sprint_lower_cover_all_six_weapon_classes() {
        for class in WeaponViewmodelClass::ALL {
            assert_eq!(WeaponViewmodelClass::from_family(class.to_family()), class);

            // Neutral blend returns exact zero offset.
            assert_eq!(class_ads_framing_offset(class, 0.0), ([0.0; 3], [0.0; 3]));
            assert_eq!(class_sprint_lower_offset(class, 0.0, 1.0), ([0.0; 3], [0.0; 3]));

            // Full ADS shifts left (-Y toward screen center), raises (+Z), pulls slightly back (-X) within near-plane floor.
            let (ads_pos, ads_rot) = class_ads_framing_offset(class, 1.0);
            assert!(ads_pos.iter().all(|c| c.is_finite()) && ads_rot.iter().all(|c| c.is_finite()));
            assert!(ads_pos[0] >= VIEWMODEL_MIN_FORWARD_OFFSET_UU);
            assert!(ads_pos[1] < -5.0, "{class:?} ADS must shift left toward screen center: {ads_pos:?}");
            assert!(ads_pos[2] > 1.5, "{class:?} ADS must raise sight line: {ads_pos:?}");

            // Full sprint lowers weapon (-Z) with clean forward muzzle pitch (-pitch) and zero crooked sideways
            // yaw twist or excessive roll cant.
            let (spr_pos, spr_rot) = class_sprint_lower_offset(class, 1.0, 0.5);
            assert!(spr_pos.iter().all(|c| c.is_finite()) && spr_rot.iter().all(|c| c.is_finite()));
            assert!(spr_pos[0] >= VIEWMODEL_MIN_FORWARD_OFFSET_UU);
            assert!(spr_pos[2] < -3.5, "{class:?} sprint must lower viewmodel: {spr_pos:?}");
            assert!(spr_rot[0] < -0.2, "{class:?} sprint must pitch down: {spr_rot:?}");
            assert!(
                spr_rot[1].abs() <= 1e-6,
                "{class:?} sprint must not yaw sideways crookedly: {spr_rot:?}"
            );
            assert!(
                spr_rot[2].abs() <= 0.02,
                "{class:?} sprint roll stride must stay minimal (<= 0.02 rad): {spr_rot:?}"
            );
        }

        // Distinct classes produce distinct framing profiles (e.g. SniperRifle vs Pistol vs RocketLauncher).
        assert_ne!(
            class_ads_framing_offset(WeaponViewmodelClass::SniperRifle, 1.0),
            class_ads_framing_offset(WeaponViewmodelClass::Pistol, 1.0)
        );
        assert_ne!(
            class_sprint_lower_offset(WeaponViewmodelClass::RocketLauncher, 1.0, 0.0),
            class_sprint_lower_offset(WeaponViewmodelClass::Smg, 1.0, 0.0)
        );
    }

    #[test]
    fn critically_damped_spring_converges_monotonically_without_overshoot_or_nan() {
        let mut spring = CriticallyDampedSpring::new(1.0, 14.0);
        let mut prev = spring.value;
        for _ in 0..120 {
            let v = spring.step(0.0, 1.0 / 60.0);
            assert!(v.is_finite());
            assert!(v >= 0.0, "critically-damped decay must not overshoot below 0.0, got {v}");
            assert!(v <= prev + 1e-6, "critically-damped decay must decrease monotonically: {prev} -> {v}");
            prev = v;
        }
        assert_eq!(spring.value, 0.0, "spring must settle cleanly to 0.0");

        // NaN / Inf / negative dt are safe and preserve finiteness.
        spring.add_impulse(f32::NAN);
        spring.add_impulse(f32::INFINITY);
        let v_nan = spring.step(f32::NAN, f32::NAN);
        let v_neg = spring.step(1.0, -0.5);
        assert!(v_nan.is_finite() && v_neg.is_finite());
    }

    #[test]
    fn near_plane_safety_clamps_extreme_and_nan_viewmodel_offsets() {
        // Extreme / NaN inputs never clip past the camera near plane or produce NaN.
        let (clamped_pos, clamped_rot) = clamp_viewmodel_offset_near_plane_safe(
            [-999.0, f32::NAN, f32::INFINITY],
            [f32::NEG_INFINITY, 99.0, f32::NAN],
        );
        assert_eq!(clamped_pos[0], VIEWMODEL_MIN_FORWARD_OFFSET_UU);
        assert_eq!(clamped_pos[1], 0.0);
        assert_eq!(clamped_pos[2], 0.0);
        assert_eq!(clamped_rot[0], 0.0);
        assert_eq!(clamped_rot[1], VIEWMODEL_MAX_ROTATION_RAD);
        assert_eq!(clamped_rot[2], 0.0);

        let safe_abs = ensure_camera_space_pos_past_near_plane([-10.0, f32::NAN, 5.0], 3.0);
        assert_eq!(safe_abs, [VIEWMODEL_CAMERA_NEAR_PLANE_UU, 0.0, 5.0]);
    }

    #[test]
    fn ads_rig_camera_offset_does_not_double_smoothstep() {
        for family in [
            WeaponFamily::Pistol,
            WeaponFamily::Smg,
            WeaponFamily::AssaultRifle,
            WeaponFamily::SniperRifle,
            WeaponFamily::Shotgun,
            WeaponFamily::Launcher,
        ] {
            let (full_pos, full_rot) = ads_rig_camera_offset(family, CombatViewmodelPose::new(1.0, 0.0, 0.0));
            assert_eq!(full_rot, [0.0; 3]);
            // At ads_blend = 0.25, linear weight must equal exact 0.25 * full_pos (NOT smoothstep(0.25) = 0.15625!).
            let (q_pos, _) = ads_rig_camera_offset(family, CombatViewmodelPose::new(0.25, 0.0, 0.0));
            for axis in 0..3 {
                let expected = full_pos[axis] * 0.25;
                assert!(
                    (q_pos[axis] - expected).abs() < 1e-5,
                    "{family:?} axis {axis}: ads_rig_camera_offset must NOT double-smoothstep (expected {expected}, got {})",
                    q_pos[axis]
                );
            }
            // At ads_blend = 0.75, exact 0.75 * full_pos (NOT smoothstep(0.75) = 0.84375!).
            let (t_pos, _) = ads_rig_camera_offset(family, CombatViewmodelPose::new(0.75, 0.0, 0.0));
            for axis in 0..3 {
                let expected = full_pos[axis] * 0.75;
                assert!(
                    (t_pos[axis] - expected).abs() < 1e-5,
                    "{family:?} axis {axis}: expected linear 0.75x ({expected}), got {}",
                    t_pos[axis]
                );
            }
        }

        // Socket-aware + native Sight_Idle deduplication avoids double-shifting on top of Sight_Idle.
        let (sock_pos, _) = ads_rig_camera_offset_for_arms(
            WeaponFamily::Pistol,
            CombatViewmodelPose::new(1.0, 0.0, 0.0),
            Some([-1.0, -4.0, 1.5]),
            Some([25.0, 10.0, -4.0]),
        );
        // EyeSocket at Y=+10, Z=-4 wants [-10, +4] total; Sight_Idle already gave [-4, +1.5], so residual is [-6, +2.5].
        assert!((sock_pos[1] - (-6.0)).abs() < 1e-5, "dy residual={}", sock_pos[1]);
        assert!((sock_pos[2] - 2.5).abs() < 1e-5, "dz residual={}", sock_pos[2]);
    }

    #[test]
    fn native_arms_suppresses_procedural_reload_and_equip_dip_and_no_double_sway() {
        use crate::anim::arms::{Arms, ArmsLayer, NativeHandsClips, NativeWeaponClips};
        use crate::anim::pose::Skeleton;
        use crate::anim::tree::{ClipLibrary, TreeDef};
        use crate::loadout::WeaponFeel;
        use ow_assets::animation::BoundClip;
        use ow_assets::skeletal::{Bone, BoneTransform, SkeletalMesh};

        // 1. WeaponFeel suppresses procedural reload_offset and equip_dip when native_arms_active is true.
        let mut feel = WeaponFeel::new();
        feel.set_native_arms_active(true);
        feel.kick_equip();
        feel.set_reload_progress(Some(0.5));
        let (feel_pos, feel_rot) = feel.local_offset();
        assert_eq!(feel_pos, [0.0; 3], "native arms must zero procedural reload/equip translation");
        assert_eq!(feel_rot, [0.0; 3], "native arms must zero procedural reload/equip rotation");

        // 2. PlayWorld's single ADS-damped ViewModelSway is damped to 0.1x at full ADS.
        let mut hip_sway = ViewModelSway::new();
        let mut ads_sway = ViewModelSway::new();
        hip_sway.step(1.0 / 60.0, 0.04, 0.02, 0.0);
        ads_sway.step(1.0 / 60.0, 0.04, 0.02, 1.0);
        let (hip_sp, hip_sr) = hip_sway.local_offset();
        let (ads_sp, ads_sr) = ads_sway.local_offset();
        assert!((ads_sr[1] / hip_sr[1] - 0.1).abs() < 1e-4, "ADS sway yaw must be damped to 0.1x");
        assert!((ads_sp[1] / hip_sp[1] - 0.1).abs() < 1e-4, "ADS sway pos must be damped to 0.1x");

        // 3. ArmsLayer::combined_camera_offset applies PlayWorld's feel_offset ONCE with NO second undamped sway!
        let id = [0.0f32, 0.0, 0.0, 1.0];
        let mesh = SkeletalMesh::new(
            vec![Bone::new("Camera", None, BoneTransform::new(id, [0.0; 3]))],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
        );
        let skeleton = Skeleton::new(&mesh).expect("skeleton");
        let idle = BoundClip::new("Idle", 30.0, 2, vec![Some(vec![BoneTransform::new(id, [0.0; 3]); 2])]);
        let mut by_family = DetMap::new();
        by_family.insert(
            WeaponFamily::Pistol,
            NativeWeaponClips {
                idle: Some(idle),
                ..NativeWeaponClips::default()
            },
        );
        let arms = Arms::from_native_clips(
            mesh,
            skeleton,
            TreeDef::empty("Syn.NoDoubleSway"),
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
        .expect("native arms");
        let mut layer = ArmsLayer::new(arms);
        // Even if the retained compat sway struct were stepped, ArmsLayer must NOT add a duplicate sway on top!
        layer.viewmodel_sway_mut().step(1.0 / 60.0, 0.08, 0.04, 0.0);
        layer.set_feel_offset((ads_sp, ads_sr));
        let origin = layer.effective_arms_origin_offset();
        let (comb_pos, comb_rot) = layer.combined_camera_offset();
        for axis in 0..3 {
            assert!(
                (comb_pos[axis] - (origin[axis] + ads_sp[axis])).abs() < 1e-6,
                "ArmsLayer must apply feel_offset once without duplicate sway on pos[{axis}]"
            );
            assert!(
                (comb_rot[axis] - ads_sr[axis]).abs() < 1e-6,
                "ArmsLayer must apply feel_offset once without duplicate sway on rot[{axis}]"
            );
        }
    }

    #[test]
    fn no_arms_fallback_aligns_straight_in_ads_and_natural_in_hipfire_for_all_six_classes() {
        use ow_assets::skeletal::{Bone, BoneTransform, Influence, SkinSection, SkinVertex};
        use ow_assets::skeletal_lods::{NativeSkeletalMesh, SkeletalSocket};
        use ow_core::num::atan2_f64;

        let view = ViewPose {
            eye: [0.0; 3],
            rotation: Rotator::default(),
            fly: false,
        };
        let make_slot = |family: WeaponFamily| -> WeaponVisualSlot {
            let mesh = SkeletalMesh::new(
                vec![Bone::new("Root", None, BoneTransform::IDENTITY)],
                vec![
                    SkinVertex::new([0.0, 0.0, 0.0], [0.0, 0.0], 0, vec![Influence::new(0, 1.0)]),
                    SkinVertex::new([2.0, -35.0, 0.0], [1.0, 0.0], 1, vec![Influence::new(0, 1.0)]),
                    SkinVertex::new([0.0, -35.0, 8.0], [0.0, 1.0], 2, vec![Influence::new(0, 1.0)]),
                ],
                vec![0, 1, 2],
                vec![SkinSection::new(0, 0, 1)],
                vec!["None".to_string()],
            );
            let native = NativeSkeletalMesh::new(
                mesh,
                vec![[0.0, 0.0, 1.0]; 3],
                vec!["None".to_string()],
                vec![SkeletalSocket::new(
                    "Muzzle",
                    "Root",
                    [0.0, -35.0, 4.0],
                    Rotator::default(),
                    [1.0; 3],
                )],
                [0.0, -17.5, 4.0],
                [2.0, 17.5, 4.0],
            );
            let assembled = native_skeletal_weapon_to_assembled(&native).expect("synthetic weapon");
            WeaponVisualSlot::from_assembled("Synth Gun", family, assembled, Vec::new()).expect("slot")
        };

        for family in [
            WeaponFamily::Pistol,
            WeaponFamily::Smg,
            WeaponFamily::AssaultRifle,
            WeaponFamily::Shotgun,
            WeaponFamily::SniperRifle,
            WeaponFamily::Launcher,
        ] {
            // Hipfire: natural subtle yaw within [-1.5 deg, +1.5 deg], no broken 10-15 deg leftward cant.
            let hip_vis = LoadoutVisuals::new(vec![Some(make_slot(family))]);
            let hip_w = hip_vis
                .compute_weapon_world(&view, None, ([0.0; 3], [0.0; 3]))
                .expect("hip world");
            let hip_fwd = hip_w.direction([0.0, -1.0, 0.0]);
            let hip_yaw_deg = atan2_f64(hip_fwd[1], hip_fwd[0]).to_degrees();
            assert!(
                hip_yaw_deg.abs() <= 1.5,
                "{family:?} hipfire yaw must stay within 1.5 deg, got {hip_yaw_deg:?}"
            );

            // Full ADS: barrel straight down +X (< 1.5 deg yaw/pitch) and centered horizontally (Y ~ 0).
            let ads_vis = LoadoutVisuals::new(vec![Some(make_slot(family))])
                .with_combat_pose(1.0, 0.0, 0.0);
            let ads_w = ads_vis
                .compute_weapon_world(&view, None, ([0.0; 3], [0.0; 3]))
                .expect("ads world");
            let ads_fwd = ads_w.direction([0.0, -1.0, 0.0]);
            let ads_horiz = sqrt_f64(ads_fwd[0] * ads_fwd[0] + ads_fwd[1] * ads_fwd[1]);
            let ads_yaw_deg = atan2_f64(ads_fwd[1], ads_fwd[0]).to_degrees();
            let ads_pitch_deg = atan2_f64(ads_fwd[2], ads_horiz).to_degrees();
            assert!(
                ads_yaw_deg.abs() < 0.05 && ads_pitch_deg.abs() < 0.05,
                "{family:?} ADS barrel must align straight ahead: yaw={ads_yaw_deg:?} pitch={ads_pitch_deg:?}"
            );
            assert!(
                ads_w.translation[1].abs() < 1e-4,
                "{family:?} ADS weapon must center horizontally on Y=0, got {:?}",
                ads_w.translation
            );
        }
    }

    #[test]
    fn procedural_reload_keeps_weapon_visible_inside_viewport_with_motion() {
        use ow_assets::skeletal::{Bone, BoneTransform, Influence, SkinSection, SkinVertex};

        let bone = |name: &str, parent: Option<usize>, pos: [f32; 3]| {
            Bone::new(name, parent, BoneTransform::new([0.0, 0.0, 0.0, 1.0], pos))
        };
        let bones = vec![
            bone("Root", None, [0.0, 0.0, 0.0]),
            bone("Camera", Some(0), [0.0, 0.0, 165.0]),
            bone("R_UpperArm", Some(0), [5.0, 15.0, 145.0]),
            bone("R_Forearm", Some(2), [0.0, 5.0, -25.0]),
            bone("R_Hand", Some(3), [0.0, 0.0, -24.0]),
            bone("R_Weapon_Bone", Some(4), [0.0, 0.0, 0.0]),
            bone("L_UpperArm", Some(0), [5.0, -15.0, 145.0]),
            bone("L_Forearm", Some(6), [0.0, -5.0, -25.0]),
            bone("L_Hand", Some(7), [0.0, 0.0, -24.0]),
        ];
        let v = |i: usize, p: [f32; 3]| SkinVertex::new(p, [0.0, 0.0], i, vec![Influence::new(0, 1.0)]);
        let mesh = SkeletalMesh::new(
            bones,
            vec![v(0, [0.0; 3]), v(1, [1.0, 0.0, 0.0]), v(2, [0.0, 1.0, 0.0])],
            vec![0, 1, 2],
            vec![SkinSection::new(0, 0, 1)],
            vec!["Mat0".to_string()],
        );
        let skel = Skeleton::new(&mesh).expect("skeleton");
        let cam = mesh.bone_index("Camera").unwrap();
        let wb = mesh.bone_index("R_Weapon_Bone").unwrap();
        let view = ViewPose {
            eye: [0.0; 3],
            rotation: Rotator::default(),
            fly: false,
        };
        let vp = ArmsLayer::view_projection_with_fov(&view, (1280, 720), 60.0).expect("vp");

        let mut min_z = f64::INFINITY;
        let mut max_z = f64::NEG_INFINITY;
        for step in 0..=8 {
            let prog = f64::from(step) / 8.0;
            let pose = evaluate_procedural_arms_pose(
                &skel,
                cam,
                0.0,
                ArmsAction::Reload,
                prog,
                WeaponFamily::Pistol,
            )
            .expect("reload pose");
            let cam_m = pose.model[cam];
            let wb_cam = pose.model[wb].then(&rigid_inverse(&cam_m));
            let p = wb_cam.translation;
            assert!(p[0] > 15.0, "reload weapon must remain well ahead of camera near plane: {p:?}");
            let clip = vp.apply([p[0] as f32, p[1] as f32, p[2] as f32, 1.0]);
            let ndc_x = clip[0] / clip[3];
            let ndc_y = clip[1] / clip[3];
            assert!(
                ndc_x.abs() < 1.0 && ndc_y.abs() < 1.0,
                "procedural reload progress={prog:?} must keep weapon inside viewport: ndc=({ndc_x:?}, {ndc_y:?})"
            );
            min_z = min_z.min(p[2]);
            max_z = max_z.max(p[2]);
        }
        assert!(
            max_z - min_z > 1.5,
            "reload must produce visible vertical motion, delta_z={:?}",
            max_z - min_z
        );
    }

    #[test]
    fn real_install_siren_pistol_and_all_classes_align_straight_in_ads_and_hipfire() {
        use std::path::PathBuf;
        use ow_core::num::atan2_f64;

        let root = std::env::var_os("OPENWILLOW_BL2")
            .or_else(|| std::env::var_os("OW_BL2_ROOT"))
            .or_else(|| std::env::var_os("OW_GAME_DIR"))
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2"));
        let Ok(cooked) = ow_core::install::cooked_or_join(&root) else {
            return;
        };
        let Ok(siren_upk) = ow_core::install::resolve_or_join(&cooked, SIREN_STREAMING_PACKAGE) else {
            return;
        };
        if !siren_upk.is_file() {
            return;
        }
        let pkg = Package::load(&siren_upk).expect("load GD_Siren_Streaming_SF.upk");
        let hands_idx = (1..=pkg.exports.len())
            .filter_map(|i| i32::try_from(i).ok())
            .find(|&exp| {
                let cls = pkg
                    .object(exp)
                    .ok()
                    .and_then(|e| if e.class != 0 { pkg.path_of(e.class).ok() } else { None })
                    .unwrap_or_default();
                cls.ends_with("SkeletalMesh")
                    && pkg.path_of(exp).is_ok_and(|p| p.eq_ignore_ascii_case(SIREN_HANDS_PATH))
            })
            .expect("Hands_Siren export");
        let native = lod0_to_skeletal_mesh(&pkg, hands_idx).expect("decode Hands_Siren");
        let skeleton = Skeleton::new(&native.mesh).expect("skeleton");
        let camera_bone = native.mesh.bone_index(CAMERA_BONE).expect("Camera bone");
        let r_hand_idx = native.mesh.bone_index("R_Hand").expect("R_Hand bone");
        let weapon_socket = hands_weapon_socket(&native).expect("cooked Weapon socket");
        let anim_sets = load_siren_hands_anim_sets(&cooked).expect("load siren hands anim sets");
        let (native_clips, extended_clips) = build_native_hands_clips_full(&native.mesh, &anim_sets);

        let arms = Arms::from_native_clips(
            native.mesh,
            skeleton,
            TreeDef::empty(HANDS_TREE),
            ClipLibrary::new(),
            native.normals,
            camera_bone,
            native_clips,
        )
        .expect("native arms");
        let mut layer = ArmsLayer::new(arms)
            .with_weapon_socket(Some(weapon_socket.clone()))
            .with_native_extended_clips(extended_clips);

        let view = ViewPose {
            eye: [0.0; 3],
            rotation: Rotator::default(),
            fly: false,
        };
        let dist3 = |a: [f64; 3], b: [f64; 3]| -> f64 {
            let dx = a[0] - b[0];
            let dy = a[1] - b[1];
            let dz = a[2] - b[2];
            sqrt_f64(dx * dx + dy * dy + dz * dz)
        };

        for family in [
            WeaponFamily::Pistol,
            WeaponFamily::Smg,
            WeaponFamily::AssaultRifle,
            WeaponFamily::Shotgun,
            WeaponFamily::SniperRifle,
            WeaponFamily::Launcher,
        ] {
            layer.set_unarmed(false);
            layer.set_weapon_family(family);
            layer.set_weapon_manufacturer(Some("Tediore"));
            let _ = layer.trigger_action(ArmsAction::Idle);

            // 1. Hipfire (`ads_blend == 0.0`): natural orientation, no excessive sideways-left cant.
            layer.set_ads_blend(0.0);
            layer.set_feel_offset(([0.0; 3], [0.0; 3]));
            let hip_pose = layer.arms_mut().advance_steps(30, 1.0 / 60.0).expect("hip pose");
            let hip_place = layer
                .compute_placement_for_pose(&hip_pose, &view)
                .expect("hip placement");
            let hip_w = socket_world_affine(
                &layer.arms().skeleton,
                &hip_pose,
                &hip_place,
                &weapon_socket.bone_name,
                &weapon_socket.placement(),
            )
            .expect("hip weapon affine");
            let hip_fwd = hip_w.direction([0.0, -1.0, 0.0]);
            let hip_horiz = sqrt_f64(hip_fwd[0] * hip_fwd[0] + hip_fwd[1] * hip_fwd[1]);
            let hip_yaw = atan2_f64(hip_fwd[1], hip_fwd[0]).to_degrees();
            let hip_pitch = atan2_f64(hip_fwd[2], hip_horiz).to_degrees();
            // Native hipfire preserves BL2's authentic cooked slight inward cant (Pistol -3.85 deg yaw /
            // +3.51 deg pitch; no hipfire R_Weapon_Bone-pivoted straightening that levers L_Upperarm).
            assert!(
                hip_yaw.abs() < 6.0 && hip_pitch.abs() < 6.0,
                "{family:?} hipfire must stay within authentic cooked cant bounds: yaw={hip_yaw:?} pitch={hip_pitch:?}"
            );
            let hip_hand_sep = dist3(
                hip_pose.model[r_hand_idx].then(&hip_place).translation,
                hip_w.translation,
            );

            // 2. Full ADS (`ads_blend == 1.0`, matching `drawer.rs` locked-rig path):
            //    straight ahead (< 1.5 deg yaw/pitch/roll), centered horizontally on screen, rigid hand lock.
            layer.set_ads_blend(1.0);
            let (ads_dpos, ads_drot) = ads_rig_camera_offset_for_arms(
                family,
                CombatViewmodelPose::new(1.0, 0.0, 0.0),
                layer.native_sight_idle_weapon_delta(),
                None,
            );
            layer.set_feel_offset((ads_dpos, ads_drot));
            let ads_pose = layer.arms_mut().advance_steps(30, 1.0 / 60.0).expect("ads pose");
            let ads_place = layer
                .compute_placement_for_pose(&ads_pose, &view)
                .expect("ads placement");
            let ads_w = socket_world_affine(
                &layer.arms().skeleton,
                &ads_pose,
                &ads_place,
                &weapon_socket.bone_name,
                &weapon_socket.placement(),
            )
            .expect("ads weapon affine");
            let ads_fwd = ads_w.direction([0.0, -1.0, 0.0]);
            let ads_right = ads_w.direction([1.0, 0.0, 0.0]);
            let ads_up = ads_w.direction([0.0, 0.0, 1.0]);
            let ads_horiz = sqrt_f64(ads_fwd[0] * ads_fwd[0] + ads_fwd[1] * ads_fwd[1]);
            let ads_yaw = atan2_f64(ads_fwd[1], ads_fwd[0]).to_degrees();
            let ads_pitch = atan2_f64(ads_fwd[2], ads_horiz).to_degrees();
            let ads_roll = atan2_f64(ads_right[2], ads_up[2]).to_degrees();
            assert!(
                ads_yaw.abs() < 1.5 && ads_pitch.abs() < 1.5 && ads_roll.abs() < 1.5,
                "{family:?} ADS barrel must point straight ahead: yaw={ads_yaw:?} pitch={ads_pitch:?} roll={ads_roll:?}"
            );
            assert!(
                ads_w.translation[1].abs() < 0.25,
                "{family:?} ADS weapon must center horizontally on crosshair Y=0, got {:?}",
                ads_w.translation
            );
            let ads_hand_sep = dist3(
                ads_pose.model[r_hand_idx].then(&ads_place).translation,
                ads_w.translation,
            );
            assert!(
                (ads_hand_sep - hip_hand_sep).abs() < 0.15,
                "{family:?} R_Hand must remain locked to weapon from hip to ADS: hip={hip_hand_sep:?} ads={ads_hand_sep:?}"
            );
        }

        // 3. Manufacturer-specific PlayerViewOffset (e.g. Bandit Pistol [20, 8, 2]) also centers to Y=0 in ADS.
        layer.set_weapon_family(WeaponFamily::Pistol);
        layer.set_weapon_manufacturer(Some("Bandit"));
        layer.set_ads_blend(1.0);
        let (ads_dpos, ads_drot) = ads_rig_camera_offset_for_arms(
            WeaponFamily::Pistol,
            CombatViewmodelPose::new(1.0, 0.0, 0.0),
            layer.native_sight_idle_weapon_delta(),
            None,
        );
        layer.set_feel_offset((ads_dpos, ads_drot));
        let bandit_pose = layer.arms_mut().advance_steps(30, 1.0 / 60.0).expect("bandit ads");
        let bandit_place = layer
            .compute_placement_for_pose(&bandit_pose, &view)
            .expect("bandit placement");
        let bandit_w = socket_world_affine(
            &layer.arms().skeleton,
            &bandit_pose,
            &bandit_place,
            &weapon_socket.bone_name,
            &weapon_socket.placement(),
        )
        .expect("bandit weapon");
        assert!(
            bandit_w.translation[1].abs() < 0.25,
            "Bandit Pistol ADS must center onto Y=0 despite PlayerViewOffset Y=8, got {:?}",
            bandit_w.translation
        );

        // 4. Reload (Dahl Pistol): weapon stays clearly visible inside 1280x720 viewport with animated motion.
        layer.set_weapon_manufacturer(Some("Dahl"));
        layer.set_ads_blend(0.0);
        layer.set_feel_offset(([0.0; 3], [0.0; 3]));
        let vp = ArmsLayer::view_projection_with_fov(&view, (1280, 720), 45.0).expect("vp");
        let mut min_py = f64::INFINITY;
        let mut max_py = f64::NEG_INFINITY;
        for tick in [0u32, 18, 36, 54, 72, 90, 105] {
            let _ = layer.trigger_reload_with_duration(1.8).expect("trigger Dahl reload");
            let rpose = layer.arms_mut().advance_steps(tick, 1.0 / 60.0).expect("reload pose");
            let rplace = layer
                .compute_placement_for_pose(&rpose, &view)
                .expect("reload placement");
            let rw = socket_world_affine(
                &layer.arms().skeleton,
                &rpose,
                &rplace,
                &weapon_socket.bone_name,
                &weapon_socket.placement(),
            )
            .expect("reload weapon");
            let c = vp.apply([
                rw.translation[0] as f32,
                rw.translation[1] as f32,
                rw.translation[2] as f32,
                1.0,
            ]);
            let nx = f64::from(c[0]) / f64::from(c[3]);
            let ny = f64::from(c[1]) / f64::from(c[3]);
            let py = (0.5 - ny * 0.5) * 720.0;
            assert!(
                rw.translation[0] > 10.0 && nx.abs() < 1.0 && ny.abs() < 1.0,
                "Dahl Pistol reload tick={tick:?} must stay visible in viewport: pos={:?} ndc=({nx:?}, {ny:?})",
                rw.translation
            );
            min_py = min_py.min(py);
            max_py = max_py.max(py);
        }
        assert!(
            max_py - min_py > 40.0,
            "Dahl Pistol reload must visibly animate in viewport, py span={:?}",
            max_py - min_py
        );
    }

    #[test]
    fn sprint_feel_delta_has_near_zero_roll_and_eye_socket_centers_ads_dead_on() {
        // 1. Live ORACLE-LIVE-2 calibrated sprint feel delta: zero/NaN/negative -> zero; full sprint -> subtle
        //    -0.20 uu settle matching live `Translation_cam_local` (2.000 -> 1.792 uu) with exact zero rotation
        //    so weapon-pivot pitch never lifts shoulders/clavicles onto screen.
        assert_eq!(native_arms_sprint_feel_delta(0.0), ([0.0; 3], [0.0; 3]));
        assert_eq!(native_arms_sprint_feel_delta(-0.5), ([0.0; 3], [0.0; 3]));
        assert_eq!(native_arms_sprint_feel_delta(f32::NAN), ([0.0; 3], [0.0; 3]));
        assert_eq!(native_arms_sprint_feel_delta(f32::INFINITY), ([0.0; 3], [0.0; 3]));

        let (sp, sr) = native_arms_sprint_feel_delta(1.0);
        assert!((sp[0] - (-1.2)).abs() < 1e-6 && sp[1].abs() < 1e-6 && (sp[2] - (-0.6)).abs() < 1e-6);
        assert!(sr[0].abs() < 1e-6 && sr[1].abs() < 1e-6 && sr[2].abs() < 1e-6);
        assert_eq!(native_arms_sprint_feel_delta(2.5), (sp, sr));

        // 2. ViewModelSway roll amplitude stays tightly bounded (<= 0.015 rad) on hard hipfire turns.
        let mut sway = ViewModelSway::new();
        sway.step(1.0 / 60.0, 0.5, 0.25, 0.0);
        let (_, sway_rot) = sway.local_offset();
        assert!(
            sway_rot[2].abs() <= 0.015 + 1e-6,
            "hipfire look-sway roll must stay <= 0.015 rad, got {:?}",
            sway_rot[2]
        );

        // 3. compute_eye_socket_camera_pos_uu + ads_rig_camera_offset_for_arms places RearSight/FrontSight
        //    dead-center on (Y = 0, Z = 0) at ads_blend = 1.0 even with opposing native Sight_Idle Z shift.
        use ow_assets::skeletal_lods::SkeletalSocket;
        let mesh = ow_assets::skeletal::SkeletalMesh::new(
            vec![ow_assets::skeletal::Bone::new(
                "Root",
                None,
                ow_assets::skeletal::BoneTransform::IDENTITY,
            )],
            vec![
                ow_assets::skeletal::SkinVertex::new(
                    [0.0, 0.0, 0.0],
                    [0.0, 0.0],
                    0,
                    vec![ow_assets::skeletal::Influence::new(0, 1.0)],
                ),
                ow_assets::skeletal::SkinVertex::new(
                    [2.0, -35.0, 0.0],
                    [1.0, 0.0],
                    1,
                    vec![ow_assets::skeletal::Influence::new(0, 1.0)],
                ),
                ow_assets::skeletal::SkinVertex::new(
                    [0.0, -35.0, 8.0],
                    [0.0, 1.0],
                    2,
                    vec![ow_assets::skeletal::Influence::new(0, 1.0)],
                ),
            ],
            vec![0, 1, 2],
            vec![ow_assets::skeletal::SkinSection::new(0, 0, 1)],
            vec!["None".to_string()],
        );
        let native = NativeSkeletalMesh::new(
            mesh,
            vec![[0.0, 0.0, 1.0]; 3],
            vec!["None".to_string()],
            vec![
                SkeletalSocket::new("RearSight", "Root", [0.0, 4.0, 6.5], Rotator::default(), [1.0; 3]),
                SkeletalSocket::new("FrontSight", "Root", [0.0, -16.0, 6.5], Rotator::default(), [1.0; 3]),
            ],
            [0.0, -17.5, 4.0],
            [2.0, 17.5, 4.0],
        );
        let assembled = native_skeletal_weapon_to_assembled(&native).expect("assembled weapon");
        let slot = WeaponVisualSlot::from_assembled("Synth Pistol", WeaponFamily::Pistol, assembled, Vec::new())
            .expect("slot");

        // Hip-rest weapon in camera space: +90 deg yaw aligns local -Y forward -> +X, placed at [42, 12.5, -13.5].
        let weapon_in_cam = Placement::new([42.0, 12.5, -13.5], Rotator::new(0, 16384, 0), 1.0, [1.0; 3])
            .affine()
            .expect("weapon_in_cam");
        let eye_cam = compute_eye_socket_camera_pos_uu(&weapon_in_cam, &slot).expect("eye_cam");
        // Midpoint of RearSight (y=+4, z=6.5) and FrontSight (y=-16, z=6.5) is local [0, -6, 6.5]
        // -> rotated +90 deg yaw to [+6, 0, +6.5] + [42, 12.5, -13.5] = [48.0, 12.5, -7.0].
        assert!((eye_cam[0] - 48.0).abs() < 1e-3, "ex={:?}", eye_cam[0]);
        assert!((eye_cam[1] - 12.5).abs() < 1e-3, "ey={:?}", eye_cam[1]);
        assert!((eye_cam[2] - (-7.0)).abs() < 1e-3, "ez={:?}", eye_cam[2]);

        let sight_delta = [-0.5f32, -2.0, -1.25];
        let (ads_pos, ads_rot) = ads_rig_camera_offset_for_arms(
            WeaponFamily::Pistol,
            CombatViewmodelPose::new(1.0, 0.0, 0.0),
            Some(sight_delta),
            Some(eye_cam),
        );
        assert_eq!(ads_rot, [0.0; 3]);
        let final_y = eye_cam[1] + sight_delta[1] + ads_pos[1];
        let final_z = eye_cam[2] + sight_delta[2] + ads_pos[2];
        assert!(
            final_y.abs() < 1e-4 && final_z.abs() < 1e-4,
            "ADS sight must land dead-center (Y=0, Z=0), got final_y={final_y:?} final_z={final_z:?}"
        );
    }

    #[test]
    fn weapon_clip_sampling_updates_palette_during_fire_and_reload_and_resets_on_idle() {
        use ow_assets::skeletal::{Bone, BoneTransform, Influence, SkinSection, SkinVertex};
        use ow_assets::skeletal_lods::{NativeSkeletalMesh, SkeletalSocket};

        let id = [0.0f32, 0.0, 0.0, 1.0];
        let mesh = SkeletalMesh::new(
            vec![
                Bone::new("Root", None, BoneTransform::new(id, [0.0; 3])),
                Bone::new("Slide", Some(0), BoneTransform::new(id, [0.0, -4.0, 4.0])),
                Bone::new("Mag", Some(0), BoneTransform::new(id, [0.0, 1.0, -3.0])),
            ],
            vec![
                SkinVertex::new([0.0, 0.0, 0.0], [0.0, 0.0], 0, vec![Influence::new(0, 1.0)]),
                SkinVertex::new([0.0, -4.0, 4.0], [1.0, 0.0], 1, vec![Influence::new(1, 1.0)]),
                SkinVertex::new([0.0, 1.0, -3.0], [0.0, 1.0], 2, vec![Influence::new(2, 1.0)]),
            ],
            vec![0, 1, 2],
            vec![SkinSection::new(0, 0, 1)],
            vec!["None".to_string()],
        );
        let native = NativeSkeletalMesh::new(
            mesh,
            vec![[0.0, 0.0, 1.0]; 3],
            vec!["None".to_string()],
            vec![SkeletalSocket::new("Muzzle", "Slide", [0.0, -10.0, 0.0], Rotator::default(), [1.0; 3])],
            [0.0; 3],
            [10.0; 3],
        );
        let assembled = native_skeletal_weapon_to_assembled(&native).expect("assembled");
        let fire_clip = BoundClip::new(
            "Fire_Dahl",
            30.0,
            3,
            vec![
                Some(vec![BoneTransform::new(id, [0.0; 3]); 3]),
                Some(vec![
                    BoneTransform::new(id, [0.0, -4.0, 4.0]),
                    BoneTransform::new(id, [0.0, 1.0, 4.0]),
                    BoneTransform::new(id, [0.0, -4.0, 4.0]),
                ]),
                None,
            ],
        );
        let reload_clip = BoundClip::new(
            "Reload_Dahl",
            30.0,
            3,
            vec![
                Some(vec![BoneTransform::new(id, [0.0; 3]); 3]),
                None,
                Some(vec![
                    BoneTransform::new(id, [0.0, 1.0, -3.0]),
                    BoneTransform::new(id, [0.0, 1.0, -11.0]),
                    BoneTransform::new(id, [0.0, 1.0, -3.0]),
                ]),
            ],
        );
        let clips = WeaponAnimClips {
            fire_clip: Some(fire_clip),
            reload_clip: Some(reload_clip),
            ..WeaponAnimClips::default()
        };
        let slot0 = WeaponVisualSlot::from_assembled("Synth Dahl", WeaponFamily::Pistol, assembled.clone(), Vec::new())
            .expect("slot0")
            .with_anim_clips(clips);
        let slot1 = WeaponVisualSlot::from_assembled("Synth Backup", WeaponFamily::Smg, assembled, Vec::new())
            .expect("slot1");
        let mut visuals = LoadoutVisuals::new(vec![Some(slot0), Some(slot1)]);

        // Initially at bind pose.
        let s0 = visuals.active_slot().unwrap();
        assert_eq!(s0.active_palette(), s0.bind_palette.as_slice());

        // Mid-Fire: Slide bone palette entry differs from bind_palette while Root stays identical.
        visuals.sync_action_animation(ArmsAction::Fire, 0.125, 0.25);
        let s0 = visuals.active_slot().unwrap();
        assert_ne!(
            s0.active_palette(),
            s0.bind_palette.as_slice(),
            "Fire clip sampling must deform weapon palette away from bind_palette"
        );
        assert_eq!(s0.active_palette()[0], s0.bind_palette[0]);
        assert_ne!(s0.active_palette()[1], s0.bind_palette[1]);

        // Mid-Reload: Mag bone palette entry differs from bind_palette.
        visuals.sync_action_animation(ArmsAction::Reload, 0.90, 1.80);
        let s0 = visuals.active_slot().unwrap();
        assert_ne!(
            s0.active_palette(),
            s0.bind_palette.as_slice(),
            "Reload clip sampling must deform weapon palette away from bind_palette"
        );
        assert_ne!(s0.active_palette()[2], s0.bind_palette[2]);

        // Idle: cleanly resets back to bind_palette.
        visuals.sync_action_animation(ArmsAction::Idle, 0.0, 0.0);
        let s0 = visuals.active_slot().unwrap();
        assert_eq!(
            s0.active_palette(),
            s0.bind_palette.as_slice(),
            "Idle must cleanly reset weapon palette back to bind_palette"
        );

        // Non-finite inputs reset cleanly to bind_palette without panicking.
        visuals.sync_action_animation(ArmsAction::Fire, 0.125, 0.25);
        visuals.sync_action_animation(ArmsAction::Fire, f64::NAN, 0.25);
        assert_eq!(
            visuals.active_slot().unwrap().active_palette(),
            visuals.active_slot().unwrap().bind_palette.as_slice()
        );

        // Switching slots resets previous slot back to bind_palette.
        visuals.sync_action_animation(ArmsAction::Fire, 0.125, 0.25);
        visuals.set_active(1);
        assert_eq!(
            visuals.slot(0).unwrap().active_palette(),
            visuals.slot(0).unwrap().bind_palette.as_slice()
        );
    }

    #[test]
    fn procedural_weapon_recoil_fallback_animates_slide_bolt_cylinder_mag_only_when_no_cooked_clip() {
        use ow_assets::skeletal::{Bone, BoneTransform, Influence, SkinSection, SkinVertex};
        use ow_assets::skeletal_lods::NativeSkeletalMesh;

        let id = [0.0f32, 0.0, 0.0, 1.0];
        let build_slot = |bones: Vec<Bone>| -> WeaponVisualSlot {
            let mesh = SkeletalMesh::new(
                bones,
                vec![
                    SkinVertex::new([0.0, 0.0, 0.0], [0.0, 0.0], 0, vec![Influence::new(0, 1.0)]),
                    SkinVertex::new([1.0, 0.0, 0.0], [1.0, 0.0], 1, vec![Influence::new(0, 1.0)]),
                    SkinVertex::new([0.0, 1.0, 0.0], [0.0, 1.0], 2, vec![Influence::new(0, 1.0)]),
                ],
                vec![0, 1, 2],
                vec![SkinSection::new(0, 0, 1)],
                vec!["None".to_string()],
            );
            let native = NativeSkeletalMesh::new(
                mesh,
                vec![[0.0, 0.0, 1.0]; 3],
                vec!["None".to_string()],
                Vec::new(),
                [0.0; 3],
                [5.0; 3],
            );
            let assembled = native_skeletal_weapon_to_assembled(&native).expect("assembled");
            WeaponVisualSlot::from_assembled("Synth Fallback", WeaponFamily::Pistol, assembled, Vec::new())
                .expect("slot")
        };

        // 1. Skeleton with Slide, Bolt, Cylinder, Mag and NO cooked clips uses procedural fallback.
        let mut rig = build_slot(vec![
            Bone::new("Root", None, BoneTransform::new(id, [0.0; 3])),
            Bone::new("Slide", Some(0), BoneTransform::new(id, [0.0, -2.0, 3.0])),
            Bone::new("Bolt", Some(0), BoneTransform::new(id, [0.0, 0.0, 2.5])),
            Bone::new("Cylinder", Some(0), BoneTransform::new(id, [0.0, -3.0, 1.5])),
            Bone::new("Mag", Some(0), BoneTransform::new(id, [0.0, 1.0, -4.0])),
        ]);
        rig.sync_action_animation(ArmsAction::Fire, 0.05, 0.20); // frac = 0.25 peak
        assert_eq!(rig.active_palette()[0], rig.bind_palette[0]);
        assert_ne!(rig.active_palette()[1], rig.bind_palette[1], "Slide must recoil on Fire");
        assert_ne!(rig.active_palette()[2], rig.bind_palette[2], "Bolt must recoil on Fire");
        assert_ne!(rig.active_palette()[3], rig.bind_palette[3], "Cylinder must advance on Fire");
        assert_eq!(rig.active_palette()[4], rig.bind_palette[4], "Mag stays still on Fire");

        rig.sync_action_animation(ArmsAction::Reload, 0.50, 1.00);
        assert_ne!(rig.active_palette()[4], rig.bind_palette[4], "Mag must move on Reload");
        assert_ne!(rig.active_palette()[3], rig.bind_palette[3], "Cylinder must spin on Reload");

        rig.sync_action_animation(ArmsAction::Fire, 0.0, 0.20);
        assert_eq!(rig.active_palette(), rig.bind_palette.as_slice());
        rig.sync_action_animation(ArmsAction::Fire, 0.20, 0.20);
        assert_eq!(rig.active_palette(), rig.bind_palette.as_slice());
        rig.sync_action_animation(ArmsAction::Idle, 0.0, 0.0);
        assert_eq!(rig.active_palette(), rig.bind_palette.as_slice());

        // 2. Skeleton with NO recognizable moving bones stays cleanly at bind_palette.
        let mut plain = build_slot(vec![
            Bone::new("Root", None, BoneTransform::new(id, [0.0; 3])),
            Bone::new("Body", Some(0), BoneTransform::new(id, [0.0, -2.0, 0.0])),
        ]);
        plain.sync_action_animation(ArmsAction::Fire, 0.05, 0.20);
        assert_eq!(plain.active_palette(), plain.bind_palette.as_slice());
        plain.sync_action_animation(ArmsAction::Reload, 0.50, 1.00);
        assert_eq!(plain.active_palette(), plain.bind_palette.as_slice());
    }

    #[test]
    #[ignore = "requires local Borderlands 2 installation"]
    fn real_install_binds_cooked_weapon_anim_sequences_for_all_six_families_and_frames_reload_hand() {
        use std::path::PathBuf;
        use ow_core::ParityMode;
        use ow_defs::identity::IdentityPolicy;
        use crate::loadout::{GestaltParts, LoadoutSlot};
        use crate::scene::SceneAssets;
        use crate::weapon::WeaponStats;

        let root = std::env::var_os("OPENWILLOW_BL2")
            .or_else(|| std::env::var_os("OW_BL2_ROOT"))
            .or_else(|| std::env::var_os("OW_GAME_DIR"))
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2"));
        let cooked = ow_core::install::cooked_or_join(&root).expect("cooked dir");
        let mut defs = DefStore::open(
            cooked.clone(),
            IdentityPolicy::FirstInScanOrder,
            ParityMode::Off,
        )
        .expect("DefStore");
        let mut space = ObjectSpace::new();
        let mut anim_cache: DetMap<String, Option<AnimSet>> = DetMap::new();

        // 1. Verify cooked weapon AnimSequence binding + live palette deformation for all 6 weapon families.
        let families: [(WeaponFamily, &str, &str, &str); 6] = [
            (
                WeaponFamily::Pistol,
                "Dahl",
                "GD_Weap_Pistol.A_Weapons.WeaponType_Dahl_Pistol",
                "Weap_Pistol.GestaltDef_Pistol",
            ),
            (
                WeaponFamily::Smg,
                "Dahl",
                "GD_Weap_SMG.A_Weapons.WT_SMG_Dahl",
                "Weap_SMG.GestaltDef_SMG",
            ),
            (
                WeaponFamily::AssaultRifle,
                "Dahl",
                "GD_Weap_AssaultRifle.A_Weapons.WT_Dahl_AssaultRifle",
                "Weap_AssaultRifles.GestaltDef_AssaultRifle",
            ),
            (
                WeaponFamily::Shotgun,
                "Jakobs",
                "GD_Weap_Shotgun.A_Weapons.WT_Jakobs_Shotgun",
                "Weap_Shotguns.GestaltDef_Shotgun",
            ),
            (
                WeaponFamily::SniperRifle,
                "Jakobs",
                "GD_Weap_SniperRifles.A_Weapons.WeaponType_Jakobs_Sniper",
                "Weap_SniperRifles.GestaltDef_SniperRifle",
            ),
            (
                WeaponFamily::Launcher,
                "Torgue",
                "GD_Weap_Launchers.A_Weapons.WT_Torgue_Launcher",
                "Weap_Launchers.GestaltDef_Launcher",
            ),
        ];

        for (family, mfr, wt_path, gestalt_path) in families {
            let def_parsed = ObjectPath::parse(gestalt_path).expect("gestalt path");
            let def_obj = defs
                .find(&mut space, &def_parsed)
                .expect("find gestalt")
                .expect("gestalt exists");
            let Origin::Export { package: def_pkg_id, index: def_idx } =
                space.heap.get(def_obj).expect("heap").origin
            else {
                panic!("gestalt def {gestalt_path} not export");
            };
            let def_pkg = defs.packages().get(def_pkg_id);
            let def = decode_gestalt_def(def_pkg, def_idx).expect("decode gestalt def");
            let mesh_ref = def.skeletal_mesh_ref;
            assert!(mesh_ref > 0, "expected local skeletal mesh export for {gestalt_path}");
            let native = lod0_to_skeletal_mesh(def_pkg, mesh_ref).expect("decode base mesh");
            let assembled = native_skeletal_weapon_to_assembled(&native).expect("assembled base mesh");

            let mut slot = LoadoutSlot::new(
                format!("{mfr} {}", family.label()),
                mfr,
                family,
                "Common",
                1,
                WeaponStats::new(50.0, 0.2, Some(1.8), Some(5000.0)),
                GestaltParts::default(),
            );
            slot.weapon_type_path = Some(wt_path.to_string());

            let clips = bind_weapon_anim_clips(&slot, &assembled.mesh, &mut defs, &mut space, &mut anim_cache);
            assert!(
                clips.fire_clip.is_some(),
                "{family:?} ({mfr}) must bind cooked fire_clip from {:?}",
                clips.anim_set_path
            );
            assert!(
                clips.reload_clip.is_some(),
                "{family:?} ({mfr}) must bind cooked reload_clip from {:?}",
                clips.anim_set_path
            );

            let mut visual =
                WeaponVisualSlot::from_assembled(slot.formatted_title(), family, assembled, Vec::new())
                    .expect("visual slot")
                    .with_anim_clips(clips);
            visual.sync_action_animation(ArmsAction::Fire, 0.12, 0.30);
            assert_ne!(
                visual.active_palette(),
                visual.bind_palette.as_slice(),
                "{family:?} cooked fire_clip must animate weapon bones"
            );
            visual.sync_action_animation(ArmsAction::Reload, 0.90, 2.00);
            assert_ne!(
                visual.active_palette(),
                visual.bind_palette.as_slice(),
                "{family:?} cooked reload_clip must animate weapon bones"
            );
            visual.sync_action_animation(ArmsAction::Idle, 0.0, 0.0);
            assert_eq!(
                visual.active_palette(),
                visual.bind_palette.as_slice(),
                "{family:?} Idle must cleanly reset weapon palette to bind_palette"
            );
        }

        // 2. Verify Maya's left mag-swap hand & tilted pistol both stay on-screen (1280x720) during Dahl Pistol reload.
        let scene = Scene::empty("Sanctuary_P", SceneAssets::new(cooked.clone()));
        let mut library = MaterialLibrary::default();
        let (mut arms_layer, _rep) =
            load_native_maya_arms(&cooked, &mut defs, &mut space, &scene, &mut library)
                .expect("load_native_maya_arms");
        arms_layer.set_unarmed(false);
        arms_layer.set_weapon_family(WeaponFamily::Pistol);
        arms_layer.set_weapon_manufacturer(Some("Dahl"));
        arms_layer.set_ads_blend(0.0);
        arms_layer.set_feel_offset(([0.0; 3], [0.0; 3]));
        let view = ViewPose {
            eye: [0.0; 3],
            rotation: Rotator::default(),
            fly: false,
        };
        let vp = ArmsLayer::view_projection_with_fov(&view, (1280, 720), 45.0).expect("vp");
        let l_hand_idx = arms_layer
            .arms()
            .skeleton
            .names
            .iter()
            .position(|n| n.eq_ignore_ascii_case("L_Hand") || n.eq_ignore_ascii_case("L_Weapon_Bone"))
            .expect("Maya left hand bone");
        let weapon_socket = arms_layer.weapon_socket().cloned().expect("weapon socket");
        let mut max_lhand_py = f64::NEG_INFINITY;
        let mut min_lhand_py = f64::INFINITY;
        for tick in [0u32, 18, 36, 54, 72, 90, 105] {
            let _ = arms_layer
                .trigger_reload_with_duration(1.8)
                .expect("trigger Dahl reload");
            let pose = arms_layer.arms_mut().advance_steps(tick, 1.0 / 60.0).expect("pose");
            let place = arms_layer
                .compute_placement_for_pose(&pose, &view)
                .expect("placement");
            let lh = pose.model[l_hand_idx].then(&place).translation;
            let lc = vp.apply([lh[0] as f32, lh[1] as f32, lh[2] as f32, 1.0]);
            let l_py = (0.5 - (f64::from(lc[1]) / f64::from(lc[3])) * 0.5) * 720.0;
            let rw = socket_world_affine(
                &arms_layer.arms().skeleton,
                &pose,
                &place,
                &weapon_socket.bone_name,
                &weapon_socket.placement(),
            )
            .expect("weapon socket");
            let wc = vp.apply([
                rw.translation[0] as f32,
                rw.translation[1] as f32,
                rw.translation[2] as f32,
                1.0,
            ]);
            let w_py = (0.5 - (f64::from(wc[1]) / f64::from(wc[3])) * 0.5) * 720.0;
            if (18..=90).contains(&tick) {
                max_lhand_py = max_lhand_py.max(l_py);
                min_lhand_py = min_lhand_py.min(l_py);
            }
            assert!(
                w_py > 0.0 && w_py < 720.0,
                "tilted pistol tick={tick:?} must stay in 0..720, got w_py={w_py:?}"
            );
        }
        assert!(
            min_lhand_py < 700.0,
            "Maya's left mag-swap hand must enter and stay framed inside 1280x720 during reload: min={min_lhand_py:?}, max={max_lhand_py:?}"
        );
    }
}

#[cfg(test)]
mod tests_p5_03_ads_parity {
    use super::*;

    fn synthetic_weapon_slot_with_sockets(
        title: &str,
        family: WeaponFamily,
        sockets: Vec<ow_assets::skeletal_lods::SkeletalSocket>,
        gestalt_fragments: Vec<&str>,
    ) -> WeaponVisualSlot {
        let mesh = ow_assets::skeletal::SkeletalMesh::new(
            vec![ow_assets::skeletal::Bone::new(
                "Root",
                None,
                ow_assets::skeletal::BoneTransform::IDENTITY,
            )],
            vec![
                ow_assets::skeletal::SkinVertex::new(
                    [0.0, 0.0, 0.0],
                    [0.0, 0.0],
                    0,
                    vec![ow_assets::skeletal::Influence::new(0, 1.0)],
                ),
                ow_assets::skeletal::SkinVertex::new(
                    [2.0, -35.0, 0.0],
                    [1.0, 0.0],
                    1,
                    vec![ow_assets::skeletal::Influence::new(0, 1.0)],
                ),
                ow_assets::skeletal::SkinVertex::new(
                    [0.0, -35.0, 8.0],
                    [0.0, 1.0],
                    2,
                    vec![ow_assets::skeletal::Influence::new(0, 1.0)],
                ),
            ],
            vec![0, 1, 2],
            vec![ow_assets::skeletal::SkinSection::new(0, 0, 1)],
            vec!["None".to_string()],
        );
        let native = NativeSkeletalMesh::new(
            mesh,
            vec![[0.0, 0.0, 1.0]; 3],
            vec!["None".to_string()],
            sockets,
            [0.0, -17.5, 4.0],
            [2.0, 17.5, 4.0],
        );
        let assembled = native_skeletal_weapon_to_assembled(&native).expect("assembled weapon");
        let mut slot =
            WeaponVisualSlot::from_assembled(title, family, assembled, Vec::new()).expect("slot");
        slot.key = Some(WeaponVisualKey {
            title: title.to_string(),
            balance_path: None,
            gestalt_def_path: None,
            gestalt_fragments: gestalt_fragments.into_iter().map(String::from).collect(),
            nongestalt_meshes: Vec::new(),
            skin_material_path: None,
        });
        slot
    }

    fn project_weapon_socket_1280x720(
        vp: &Mat4,
        weapon_world: &Affine,
        slot: &WeaponVisualSlot,
        socket_name: &str,
    ) -> Option<(f64, f64, f64, f64)> {
        let loc = weapon_sight_socket_local_pos_uu(slot, socket_name)?;
        let p = [f64::from(loc[0]), f64::from(loc[1]), f64::from(loc[2])];
        let r = &weapon_world.rows;
        let t = &weapon_world.translation;
        let cam = [
            p[0] * r[0][0] + p[1] * r[1][0] + p[2] * r[2][0] + t[0],
            p[0] * r[0][1] + p[1] * r[1][1] + p[2] * r[2][1] + t[1],
            p[0] * r[0][2] + p[1] * r[1][2] + p[2] * r[2][2] + t[2],
        ];
        let clip = vp.apply([cam[0] as f32, cam[1] as f32, cam[2] as f32, 1.0]);
        if !clip.iter().all(|c| c.is_finite()) || clip[3].abs() <= 1e-6 {
            return None;
        }
        let ndc_x = f64::from(clip[0]) / f64::from(clip[3]);
        let ndc_y = f64::from(clip[1]) / f64::from(clip[3]);
        let px = (ndc_x * 0.5 + 0.5) * 1280.0;
        let py = (0.5 - ndc_y * 0.5) * 720.0;
        Some((ndc_x, ndc_y, px, py))
    }

    #[test]
    fn coaxial_iron_sight_alignment_centers_misaligned_rear_and_front_sights_within_one_pixel() {
        use ow_assets::skeletal_lods::SkeletalSocket;

        let view = ViewPose {
            eye: [0.0; 3],
            rotation: Rotator::default(),
            fly: false,
        };
        let vp = ArmsLayer::view_projection_with_fov(&view, (1280, 720), 45.0).expect("vp");

        // 1. Iron-sight weapon with BOTH vertical (2.5 uu) AND lateral (3.0 uu) height/offset mismatch between
        //    RearSight and FrontSight (mirroring mixed-manufacturer pistols, shotguns, snipers, and launchers).
        let iron_slot = synthetic_weapon_slot_with_sockets(
            "Synth Mixed Iron",
            WeaponFamily::Pistol,
            vec![
                SkeletalSocket::new("RearSight", "Root", [1.8, -8.0, 14.5], Rotator::default(), [1.0; 3]),
                SkeletalSocket::new("FrontSight", "Root", [-1.2, -32.0, 12.0], Rotator::default(), [1.0; 3]),
                SkeletalSocket::new("EyeSocket2", "Root", [0.0, 20.0, 18.0], Rotator::default(), [1.0; 3]),
            ],
            vec!["Pistol_Body_Dahl", "Pistol_Barrel_Tediore"],
        );
        let weapon_ref = Placement::new([25.0, 12.5, -18.0], Rotator::new(0, 16384, 0), 1.0, [1.0; 3])
            .affine()
            .expect("weapon_ref");
        let sight_delta = [-1.5f32, -3.2, 2.4];

        let eye_cam = compute_eye_socket_camera_pos_uu(&weapon_ref, &iron_slot).expect("eye_cam");
        let (dpos, drot) = ads_rig_camera_offset_for_arms(
            WeaponFamily::Pistol,
            CombatViewmodelPose::new(1.0, 0.0, 0.0),
            Some(sight_delta),
            Some(eye_cam),
        );
        assert!(
            drot[0].abs() > 0.05 && drot[1].abs() > 0.05 && drot[2].abs() < 1e-6,
            "non-coaxial iron sights must solve both pitch and yaw with zero roll: {drot:?}"
        );

        // Apply the exact weapon-origin-pivoted feel transform used by `ArmsLayer::compute_placement_for_pose`.
        let pivot = [
            weapon_ref.translation[0] + f64::from(sight_delta[0]),
            weapon_ref.translation[1] + f64::from(sight_delta[1]),
            weapon_ref.translation[2] + f64::from(sight_delta[2]),
        ];
        let mut weapon_pre_feel = weapon_ref;
        weapon_pre_feel.translation = pivot;
        let rot_only = feel_local_affine([0.0; 3], drot);
        let to_pivot = Affine {
            rows: Affine::IDENTITY.rows,
            translation: [-pivot[0], -pivot[1], -pivot[2]],
        };
        let from_pivot = Affine {
            rows: Affine::IDENTITY.rows,
            translation: [
                pivot[0] + f64::from(dpos[0]),
                pivot[1] + f64::from(dpos[1]),
                pivot[2] + f64::from(dpos[2]),
            ],
        };
        let weapon_ads = weapon_pre_feel.then(&to_pivot).then(&rot_only).then(&from_pivot);

        let (r_nx, r_ny, r_px, r_py) =
            project_weapon_socket_1280x720(&vp, &weapon_ads, &iron_slot, "RearSight").expect("rear");
        let (f_nx, f_ny, f_px, f_py) =
            project_weapon_socket_1280x720(&vp, &weapon_ads, &iron_slot, "FrontSight").expect("front");
        assert!(
            r_nx.abs() < 0.005 && r_ny.abs() < 0.005 && (r_px - 640.0).abs() <= 1.0 && (r_py - 360.0).abs() <= 1.0,
            "RearSight must project within 1 px of (640, 360): ndc=({r_nx:?},{r_ny:?}) px=({r_px:?},{r_py:?})"
        );
        assert!(
            f_nx.abs() < 0.005 && f_ny.abs() < 0.005 && (f_px - 640.0).abs() <= 1.0 && (f_py - 360.0).abs() <= 1.0,
            "FrontSight must project coaxially within 1 px of (640, 360): ndc=({f_nx:?},{f_ny:?}) px=({f_px:?},{f_py:?})"
        );

        // 2. Unrelated synthetic `eye_socket_camera_pos_uu` MUST NOT inherit the cached coaxial rotation.
        let (_, unrelated_rot) = ads_rig_camera_offset_for_arms(
            WeaponFamily::Pistol,
            CombatViewmodelPose::new(1.0, 0.0, 0.0),
            None,
            Some([40.0, 10.0, -5.0]),
        );
        assert_eq!(unrelated_rot, [0.0; 3]);

        // 3. Mounted optic (`EyeSocket1`) takes priority over underlying iron sights with ZERO barrel tilt.
        let reflex_slot = synthetic_weapon_slot_with_sockets(
            "Synth Dahl Reflex",
            WeaponFamily::Pistol,
            vec![
                SkeletalSocket::new("RearSight", "Root", [0.0, -8.0, 12.0], Rotator::default(), [1.0; 3]),
                SkeletalSocket::new("FrontSight", "Root", [0.0, -32.0, 10.0], Rotator::default(), [1.0; 3]),
                SkeletalSocket::new("EyeSocket1", "Root", [0.0, -14.0, 16.5], Rotator::default(), [1.0; 3]),
            ],
            vec!["Pistol_Body_Dahl", "Pistol_Barrel_Dahl", "Pistol_Scope_Dahl"],
        );
        let reflex_al = compute_ads_sight_alignment(&weapon_ref, &reflex_slot).expect("reflex_al");
        assert_eq!(reflex_al.coaxial_rot_rad, [0.0; 3]);
        assert!((reflex_al.eye_cam_pos_uu[2] - (-1.5)).abs() < 1e-4);
    }

    #[test]
    fn scoped_vs_reflex_gestalt_classification_and_handoff_match_real_game_traces() {
        // Exact 40/40 live-confirmed `bScoped` classification across cooked `Startup.upk` `*_Scope_*` fragments
        // (`exact_scoped_pistol_trace.json`, `ads_and_use_ground_truth.json`).
        let expected_gestalt: [(WeaponFamily, &str, WeaponOpticKind); 34] = [
            // Pistol: 4 scoped, 4 reflex
            (WeaponFamily::Pistol, "Pistol_Scope_Bandit", WeaponOpticKind::MagnifyingScope),
            (WeaponFamily::Pistol, "Pistol_Scope_Hyperion", WeaponOpticKind::MagnifyingScope),
            (WeaponFamily::Pistol, "Pistol_Scope_Tediore", WeaponOpticKind::MagnifyingScope),
            (WeaponFamily::Pistol, "Pistol_Scope_Vladof", WeaponOpticKind::MagnifyingScope),
            (WeaponFamily::Pistol, "Pistol_Scope_Dahl", WeaponOpticKind::ReflexSight),
            (WeaponFamily::Pistol, "Pistol_Scope_Jakobs", WeaponOpticKind::ReflexSight),
            (WeaponFamily::Pistol, "Pistol_Scope_Maliwan", WeaponOpticKind::ReflexSight),
            (WeaponFamily::Pistol, "Pistol_Scope_Torgue", WeaponOpticKind::ReflexSight),
            // SMG: 2 scoped, 3 reflex
            (WeaponFamily::Smg, "SMG_Scope_Bandit", WeaponOpticKind::MagnifyingScope),
            (WeaponFamily::Smg, "SMG_Scope_Tediore", WeaponOpticKind::MagnifyingScope),
            (WeaponFamily::Smg, "SMG_Scope_Dahl", WeaponOpticKind::ReflexSight),
            (WeaponFamily::Smg, "SMG_Scope_Hyperion", WeaponOpticKind::ReflexSight),
            (WeaponFamily::Smg, "SMG_Scope_Maliwan", WeaponOpticKind::ReflexSight),
            // Shotgun: 4 scoped, 1 reflex
            (WeaponFamily::Shotgun, "SG_Scope_Bandit", WeaponOpticKind::MagnifyingScope),
            (WeaponFamily::Shotgun, "SG_Scope_Hyperion", WeaponOpticKind::MagnifyingScope),
            (WeaponFamily::Shotgun, "SG_Scope_Jakobs", WeaponOpticKind::MagnifyingScope),
            (WeaponFamily::Shotgun, "SG_Scope_Tediore", WeaponOpticKind::MagnifyingScope),
            (WeaponFamily::Shotgun, "SG_Scope_Torgue", WeaponOpticKind::ReflexSight),
            // Assault Rifle: 3 scoped, 2 reflex
            (WeaponFamily::AssaultRifle, "AR_Scope_Bandit", WeaponOpticKind::MagnifyingScope),
            (WeaponFamily::AssaultRifle, "AR_Scope_Dahl", WeaponOpticKind::MagnifyingScope),
            (WeaponFamily::AssaultRifle, "AR_Scope_Jakobs", WeaponOpticKind::MagnifyingScope),
            (WeaponFamily::AssaultRifle, "AR_Scope_Torgue", WeaponOpticKind::ReflexSight),
            (WeaponFamily::AssaultRifle, "AR_Scope_Vladof", WeaponOpticKind::ReflexSight),
            // Launcher: 4 scoped, 1 reflex
            (WeaponFamily::Launcher, "L_Scope_Bandit", WeaponOpticKind::MagnifyingScope),
            (WeaponFamily::Launcher, "L_Scope_Maliwan", WeaponOpticKind::MagnifyingScope),
            (WeaponFamily::Launcher, "L_Scope_Tediore", WeaponOpticKind::MagnifyingScope),
            (WeaponFamily::Launcher, "L_Scope_Vladof", WeaponOpticKind::MagnifyingScope),
            (WeaponFamily::Launcher, "L_Scope_Torgue", WeaponOpticKind::ReflexSight),
            // Sniper Rifle: 5 scoped + Fremington's Edge; Buffalo/Longbow iron
            (WeaponFamily::SniperRifle, "SR_Scope_Dahl", WeaponOpticKind::MagnifyingScope),
            (WeaponFamily::SniperRifle, "SR_Scope_Hyperion", WeaponOpticKind::MagnifyingScope),
            (WeaponFamily::SniperRifle, "SR_Scope_Jakobs", WeaponOpticKind::MagnifyingScope),
            (WeaponFamily::SniperRifle, "SR_Scope_Maliwan", WeaponOpticKind::MagnifyingScope),
            (WeaponFamily::SniperRifle, "SR_Scope_Vladof", WeaponOpticKind::MagnifyingScope),
            (WeaponFamily::SniperRifle, "Sniper_Sight_None_Buffalo", WeaponOpticKind::IronSights),
        ];
        for (family, frag, want) in expected_gestalt {
            assert_eq!(
                gestalt_sight_fragment_optic_kind(family, frag),
                want,
                "{family:?} {frag}"
            );
        }

        // Verify live-confirmed `ZoomTime = 0.20`, `ZoomedEndFOV`, `ZoomedFOVLerpPct`, and viewmodel hide handoff.
        let scoped_pistol = synthetic_weapon_slot_with_sockets(
            "Hyperion Scoped Pistol",
            WeaponFamily::Pistol,
            Vec::new(),
            vec!["Pistol_Body_Hyperion", "Pistol_Scope_Hyperion"],
        );
        let h_scoped = scoped_pistol.scoped_ads_handoff(Some("Hyperion"));
        assert!(h_scoped.is_scoped);
        assert_eq!(h_scoped.optic_kind, WeaponOpticKind::MagnifyingScope);
        assert!((h_scoped.zoom_time_s - 0.20).abs() < 1e-6);
        assert!((h_scoped.zoomed_fov_lerp_pct - 0.35).abs() < 1e-6);
        assert!((h_scoped.zoomed_end_fov_deg - 14.9701).abs() < 0.001);
        assert!(!h_scoped.should_hide_viewmodel(0.72));
        assert!(h_scoped.should_hide_viewmodel(0.83));
        assert_eq!(h_scoped.scope_overlay_alpha(0.72), 0.0);
        assert!((h_scoped.scope_overlay_alpha(0.92) - 1.0).abs() < 1e-6);

        let mut ads_state = h_scoped.configured_ads_state(WeaponFamily::Pistol);
        ads_state.blend = 0.83;
        assert_eq!(ads_state.should_hide_viewmodel(), h_scoped.should_hide_viewmodel(0.83));

        let reflex_pistol = synthetic_weapon_slot_with_sockets(
            "Dahl Reflex Pistol",
            WeaponFamily::Pistol,
            Vec::new(),
            vec!["Pistol_Body_Dahl", "Pistol_Scope_Dahl"],
        );
        let h_reflex = reflex_pistol.scoped_ads_handoff(Some("Dahl"));
        assert!(!h_reflex.is_scoped);
        assert_eq!(h_reflex.optic_kind, WeaponOpticKind::ReflexSight);
        assert!((h_reflex.zoomed_end_fov_deg - 26.1780).abs() < 0.001);
        assert_eq!(h_reflex.viewmodel_hide_blend, None);
        assert!(!h_reflex.should_hide_viewmodel(1.0));
        assert_eq!(h_reflex.scope_overlay_alpha(1.0), 0.0);

        let scoped_sg = synthetic_weapon_slot_with_sockets(
            "Hyperion Scoped Shotgun",
            WeaponFamily::Shotgun,
            Vec::new(),
            vec!["SG_Body_Hyperion", "SG_Scope_Hyperion"],
        );
        let h_sg = scoped_sg.scoped_ads_handoff(Some("Hyperion"));
        assert!(h_sg.is_scoped);
        assert!((h_sg.zoomed_end_fov_deg - 17.9641).abs() < 0.001);

        let scoped_ar = synthetic_weapon_slot_with_sockets(
            "Dahl Scoped AR",
            WeaponFamily::AssaultRifle,
            Vec::new(),
            vec!["AR_Body_Dahl", "AR_Scope_Dahl"],
        );
        let h_ar = scoped_ar.scoped_ads_handoff(Some("Dahl"));
        assert!(h_ar.is_scoped);
        assert_eq!(
            h_ar.zoomed_fov_lerp_pct, 0.0,
            "scoped AR sights use ZoomedFOVLerpPct = 0.0 in running BL2"
        );
    }

    #[test]
    fn running_and_sprinting_gun_posture_stays_straight_and_level() {
        // Native sprint feel delta applies subtle ORACLE-LIVE-2 pullback/settle ([-1.2, 0.0, -0.6] uu) with exact
        // zero pitch/yaw/roll so Hands_Siren.Sprint carries upright without lifting shoulders/clavicles onto screen.
        for sb in [0.25f32, 0.5, 1.0] {
            let (p, r) = native_arms_sprint_feel_delta(sb);
            assert!(
                p[0] <= 0.0 && p[0] >= -1.5,
                "sprint must not push shoulders forward into view (sb={sb}): {p:?}"
            );
            assert!(p[1].abs() < 1e-6, "sprint must not drag weapon sideways (sb={sb}): {p:?}");
            assert!(
                p[2] < 0.0 && p[2] >= -0.75,
                "sprint Z settle must stay subtle (no -3.4 uu over-drop) (sb={sb}): {p:?}"
            );
            assert!(r[0].abs() < 1e-6, "sprint feel must not inject weapon-pivot pitch (sb={sb}): {r:?}");
            assert!(r[1].abs() < 1e-6, "sprint must not yaw left crookedly (sb={sb}): {r:?}");
            assert!(r[2].abs() < 1e-6, "sprint must not roll crookedly (sb={sb}): {r:?}");
        }

        // Per-class sprint framing keeps zero yaw twist and <= 0.015 rad stride roll across all 6 classes.
        for class in WeaponViewmodelClass::ALL {
            for step in 0..12 {
                let phase = (step as f32) * (std::f32::consts::TAU / 12.0);
                let (pos, rot) = class_sprint_lower_offset(class, 1.0, phase);
                assert!(pos[2] < -3.5, "{class:?} phase={phase}: {pos:?}");
                assert!(rot[1].abs() < 1e-6, "{class:?} phase={phase} yaw must be 0: {rot:?}");
                assert!(
                    rot[2].abs() <= 0.015,
                    "{class:?} phase={phase} roll must stay <= 0.015 rad: {rot:?}"
                );
            }
        }
    }

    #[test]
    #[ignore = "requires local Borderlands 2 installation"]
    fn real_install_ads_projects_dahl_pistol_and_all_six_families_within_4px_of_center() {
        use std::path::PathBuf;
        use ow_core::ParityMode;
        use ow_defs::identity::IdentityPolicy;
        use crate::scene::SceneAssets;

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
        let scene = Scene::empty("Glacial_P", SceneAssets::new(cooked.clone()));
        let mut library = MaterialLibrary::default();
        let (mut arms_layer, _rep) =
            load_native_maya_arms(&cooked, &mut defs, &mut space, &scene, &mut library)
                .expect("load_native_maya_arms");
        let weapon_socket = arms_layer.weapon_socket().cloned().expect("weapon socket");
        let r_hand_idx = arms_layer
            .arms()
            .mesh
            .bone_index("R_Hand")
            .expect("R_Hand bone");

        let view = ViewPose {
            eye: [0.0; 3],
            rotation: Rotator::default(),
            fly: false,
        };
        let dist3 = |a: [f64; 3], b: [f64; 3]| -> f64 {
            let dx = a[0] - b[0];
            let dy = a[1] - b[1];
            let dz = a[2] - b[2];
            sqrt_f64(dx * dx + dy * dy + dz * dz)
        };
        let ypr = |w: &Affine| -> (f64, f64, f64) {
            let f = w.direction([0.0, -1.0, 0.0]);
            let r = w.direction([1.0, 0.0, 0.0]);
            let u = w.direction([0.0, 0.0, 1.0]);
            let h = sqrt_f64(f[0] * f[0] + f[1] * f[1]);
            (
                atan2_f64(f[1], f[0]).to_degrees(),
                atan2_f64(f[2], h).to_degrees(),
                atan2_f64(r[2], u[2]).to_degrees(),
            )
        };

        let mut verify_slot =
            |label: &str, family: WeaponFamily, mfr: &str, slot: &WeaponVisualSlot, want_optic: Option<WeaponOpticKind>| {
                if let Some(expected_optic) = want_optic {
                    assert_eq!(
                        slot.optic_kind(),
                        expected_optic,
                        "[{label}] optic_kind mismatch"
                    );
                }

                // 1. Hipfire & full-sprint posture sanity (straight barrel, minimal roll, rigid hand lock).
                arms_layer.set_unarmed(false);
                arms_layer.set_weapon_family(family);
                arms_layer.set_weapon_manufacturer(Some(mfr));
                let _ = arms_layer.trigger_action(ArmsAction::Idle);
                arms_layer.set_ads_blend(0.0);
                arms_layer.set_walk_blend(0.0);
                arms_layer.set_feel_offset(([0.0; 3], [0.0; 3]));
                let hip_pose = arms_layer.arms_mut().advance_steps(30, 1.0 / 60.0).expect("hip pose");
                let hip_place = arms_layer.compute_placement_for_pose(&hip_pose, &view).expect("hip place");
                let hip_w = socket_world_affine(
                    &arms_layer.arms().skeleton,
                    &hip_pose,
                    &hip_place,
                    &weapon_socket.bone_name,
                    &weapon_socket.placement(),
                )
                .expect("hip_w");
                let hip_hand_sep = dist3(
                    hip_pose.model[r_hand_idx].then(&hip_place).translation,
                    hip_w.translation,
                );
                let (hy, _hp, hr) = ypr(&hip_w);
                // Native hipfire preserves BL2's authentic cooked slight inward cant (no hipfire
                // R_Weapon_Bone-pivoted straightening that levers L_Upperarm into the viewport).
                assert!(
                    hy.abs() <= 6.0 && hr.abs() <= 5.0,
                    "[{label}] hipfire must stay within authentic cooked cant bounds: yaw={hy:?} roll={hr:?}"
                );

                // Sprint feel delta keeps gun steady without crooked sideways yaw/roll or shoulder-lifting pitch.
                arms_layer.set_feel_offset(native_arms_sprint_feel_delta(1.0));
                let spr_place = arms_layer.compute_placement_for_pose(&hip_pose, &view).expect("spr place");
                let spr_w = socket_world_affine(
                    &arms_layer.arms().skeleton,
                    &hip_pose,
                    &spr_place,
                    &weapon_socket.bone_name,
                    &weapon_socket.placement(),
                )
                .expect("spr_w");
                let (sy, _sp, sr) = ypr(&spr_w);
                assert!(
                    sy.abs() <= 6.0 && sr.abs() <= 5.0,
                    "[{label}] sprint feel must stay within authentic cooked cant bounds: yaw={sy:?} roll={sr:?}"
                );

                // 2. Full ADS through exact `drawer.rs` path (after 30 steps + 1 live frame advance).
                arms_layer.set_ads_blend(1.0);
                arms_layer.set_walk_blend(0.0);
                let _ = arms_layer.arms_mut().advance_steps(29, 1.0 / 60.0).expect("ads settle");
                let ref_aff = arms_layer
                    .ads_reference_weapon_in_camera_space()
                    .expect("ads_reference_weapon_in_camera_space");
                let eye_cam = compute_eye_socket_camera_pos_uu(&ref_aff, slot);
                let sight_delta = arms_layer.native_sight_idle_weapon_delta();
                let (dpos, drot) = ads_rig_camera_offset_for_arms(
                    family,
                    CombatViewmodelPose::new(1.0, 0.0, 0.0),
                    sight_delta,
                    eye_cam,
                );
                arms_layer.set_feel_offset((dpos, drot));
                let ads_pose = arms_layer.arms_mut().advance_steps(1, 1.0 / 60.0).expect("ads frame");
                let ads_place = arms_layer.compute_placement_for_pose(&ads_pose, &view).expect("ads place");
                let ads_w = socket_world_affine(
                    &arms_layer.arms().skeleton,
                    &ads_pose,
                    &ads_place,
                    &weapon_socket.bone_name,
                    &weapon_socket.placement(),
                )
                .expect("ads_w");
                let ads_hand_sep = dist3(
                    ads_pose.model[r_hand_idx].then(&ads_place).translation,
                    ads_w.translation,
                );
                assert!(
                    (ads_hand_sep - hip_hand_sep).abs() < 0.15,
                    "[{label}] R_Hand detached during ADS: hip={hip_hand_sep:?} ads={ads_hand_sep:?}"
                );

                let fov = f64::from(foreground_fov_for_stance(family, false));
                let vp = ArmsLayer::view_projection_with_fov(&view, (1280, 720), fov).expect("vp");

                let has_eye1 = weapon_sight_socket_local_pos_uu(slot, "EyeSocket1").is_some();
                let has_rear = weapon_sight_socket_local_pos_uu(slot, "RearSight").is_some();
                let has_front = weapon_sight_socket_local_pos_uu(slot, "FrontSight").is_some();

                let check_socket = |sname: &str| {
                    let (nx, ny, px, py) = project_weapon_socket_1280x720(&vp, &ads_w, slot, sname)
                        .unwrap_or_else(|| panic!("[{label}] failed to project {sname}"));
                    let err_x = px - 640.0;
                    let err_y = py - 360.0;
                    let dp_deg = f64::from(drot[0]).to_degrees();
                    let dy_deg = f64::from(drot[1]).to_degrees();
                    println!(
                        "AFTER [{label}] {sname}: ndc=({nx:?},{ny:?}) px=({px:?},{py:?}) err=({err_x:?},{err_y:?})px drot=({dp_deg:?},{dy_deg:?})deg"
                    );
                    assert!(
                        nx.abs() < 0.015
                            && ny.abs() < 0.015
                            && err_x.abs() <= 4.0
                            && err_y.abs() <= 4.0,
                        "[{label}] {sname} must project within <= 4 px (|ndc| < 0.015) of (640, 360), got px=({px:?},{py:?}) ndc=({nx:?},{ny:?})"
                    );
                };

                if has_eye1 {
                    check_socket("EyeSocket1");
                } else {
                    assert!(
                        has_rear || has_front,
                        "[{label}] iron-sight weapon must have RearSight or FrontSight"
                    );
                    if has_rear {
                        check_socket("RearSight");
                    }
                    if has_front {
                        check_socket("FrontSight");
                    }
                }
            };

        // 1. Starter Dahl Pistol (`roll_bl2_starter_pistol`) + rolled starter loadout.
        let mut base_cache: DetMap<String, NativeSkeletalMesh> = DetMap::new();
        let starter_pistol = crate::loadout::roll_bl2_starter_pistol(
            &cooked,
            1,
            crate::loadout::DEFAULT_LOADOUT_SEED,
        )
        .expect("roll_bl2_starter_pistol");
        let (sp_vis, _) = assemble_weapon_slot_visual(
            0,
            &starter_pistol,
            &mut defs,
            &mut space,
            &scene,
            &mut library,
            &mut base_cache,
        )
        .expect("assemble starter pistol");
        verify_slot(
            &format!("BL2_Starter:{}", starter_pistol.formatted_title()),
            starter_pistol.weapon_type,
            &starter_pistol.manufacturer,
            &sp_vis,
            Some(WeaponOpticKind::IronSights),
        );

        let rolled = crate::loadout::roll_starter_loadout(
            &cooked,
            crate::loadout::DEFAULT_LOADOUT_SEED,
            crate::loadout::DEFAULT_LOADOUT_LEVEL,
            None,
        );
        for (idx, s) in rolled.slots.iter().enumerate() {
            let (vis, _) = assemble_weapon_slot_visual(
                idx,
                s,
                &mut defs,
                &mut space,
                &scene,
                &mut library,
                &mut base_cache,
            )
            .expect("assemble rolled slot");
            verify_slot(
                &format!("Rolled[{idx}]:{}", s.formatted_title()),
                s.weapon_type,
                &s.manufacturer,
                &vis,
                None,
            );
        }

        // 2. Cooked iron-sight, reflex, and scoped Gestalt weapons across ALL 6 families & ALL 8 manufacturers.
        let gestalt_specs: [(WeaponFamily, &str, &[(&str, &[&str], Option<WeaponOpticKind>)]); 6] = [
            (
                WeaponFamily::Pistol,
                "Weap_Pistol.GestaltDef_Pistol",
                &[
                    ("Dahl+Dahl_Iron", &["Pistol_Body_Dahl", "Pistol_Barrel_Dahl"], Some(WeaponOpticKind::IronSights)),
                    ("Dahl+Tediore_Iron", &["Pistol_Body_Dahl", "Pistol_Barrel_Tediore"], Some(WeaponOpticKind::IronSights)),
                    ("Tediore+Tediore_Iron", &["Pistol_Body_Tediore", "Pistol_Barrel_Tediore"], Some(WeaponOpticKind::IronSights)),
                    ("Jakobs+Jakobs_Iron", &["Pistol_Body_Jakobs", "Pistol_Barrel_Jakobs"], Some(WeaponOpticKind::IronSights)),
                    ("Hyperion+Hyperion_Iron", &["Pistol_Body_Hyperion", "Pistol_Barrel_Hyperion"], Some(WeaponOpticKind::IronSights)),
                    ("Vladof+Vladof_Iron", &["Pistol_Body_Vladof", "Pistol_Barrel_Vladof"], Some(WeaponOpticKind::IronSights)),
                    ("Maliwan+Maliwan_Iron", &["Pistol_Body_Maliwan", "Pistol_Barrel_Maliwan"], Some(WeaponOpticKind::IronSights)),
                    ("Bandit+Bandit_Iron", &["Pistol_Body_Bandit", "Pistol_Barrel_Bandit"], Some(WeaponOpticKind::IronSights)),
                    ("Torgue+Torgue_Iron", &["Pistol_Body_Torgue", "Pistol_Barrel_Torgue"], Some(WeaponOpticKind::IronSights)),
                    ("Dahl+Dahl_Reflex", &["Pistol_Body_Dahl", "Pistol_Barrel_Dahl", "Pistol_Scope_Dahl"], Some(WeaponOpticKind::ReflexSight)),
                    ("Hyperion+Hyperion_Scope", &["Pistol_Body_Hyperion", "Pistol_Barrel_Hyperion", "Pistol_Scope_Hyperion"], Some(WeaponOpticKind::MagnifyingScope)),
                ],
            ),
            (
                WeaponFamily::Smg,
                "Weap_SMG.GestaltDef_SMG",
                &[
                    ("Dahl+Dahl_Iron", &["SMG_Body_Dahl", "SMG_Barrel_Dahl"], Some(WeaponOpticKind::IronSights)),
                    ("DahlVar1+Dahl_Iron", &["SMG_Body_Dahl_Var1", "SMG_Barrel_Dahl"], Some(WeaponOpticKind::IronSights)),
                    ("Tediore+Tediore_Iron", &["SMG_Body_Tediore", "SMG_Barrel_Tediore"], Some(WeaponOpticKind::IronSights)),
                    ("Hyperion+Hyperion_Iron", &["SMG_Body_Hyperion", "SMG_Barrel_Hyperion"], Some(WeaponOpticKind::IronSights)),
                    ("Maliwan+Maliwan_Iron", &["SMG_Body_Maliwan", "SMG_Barrel_Maliwan"], Some(WeaponOpticKind::IronSights)),
                    ("Bandit+Bandit_Iron", &["SMG_Body_Bandit", "SMG_Barrel_Bandit"], Some(WeaponOpticKind::IronSights)),
                    ("Hyperion+Hyperion_Reflex", &["SMG_Body_Hyperion", "SMG_Barrel_Hyperion", "SMG_Scope_Hyperion"], Some(WeaponOpticKind::ReflexSight)),
                ],
            ),
            (
                WeaponFamily::AssaultRifle,
                "Weap_AssaultRifles.GestaltDef_AssaultRifle",
                &[
                    ("Dahl+Dahl_Iron", &["AR_Body_Dahl", "AR_Barrel_Dahl"], Some(WeaponOpticKind::IronSights)),
                    ("Jakobs+Jakobs_Iron", &["AR_Body_Jakobs", "AR_Barrel_Jakobs"], Some(WeaponOpticKind::IronSights)),
                    ("Vladof+Vladof_Iron", &["AR_Body_Vladof", "AR_Barrel_Vladof"], Some(WeaponOpticKind::IronSights)),
                    ("Bandit+Bandit_Iron", &["AR_Body_Bandit", "AR_Barrel_Bandit"], Some(WeaponOpticKind::IronSights)),
                    ("Torgue+Torgue_Iron", &["AR_Body_Torgue", "AR_Barrel_Torgue"], Some(WeaponOpticKind::IronSights)),
                    ("Vladof+Vladof_Reflex", &["AR_Body_Vladof", "AR_Barrel_Vladof", "AR_Scope_Vladof"], Some(WeaponOpticKind::ReflexSight)),
                    ("Dahl+Dahl_Scope", &["AR_Body_Dahl", "AR_Barrel_Dahl", "AR_Scope_Dahl"], Some(WeaponOpticKind::MagnifyingScope)),
                ],
            ),
            (
                WeaponFamily::Shotgun,
                "Weap_Shotguns.GestaltDef_Shotgun",
                &[
                    ("Jakobs+Jakobs_Iron", &["SG_Body_Jakobs", "SG_Barrel_Jakobs"], Some(WeaponOpticKind::IronSights)),
                    ("Hyperion+Hyperion_Iron", &["SG_Body_Hyperion", "SG_Barrel_Hyperion"], Some(WeaponOpticKind::IronSights)),
                    ("Tediore+Tediore_Iron", &["SG_Body_Tediore", "SG_Barrel_Tediore"], Some(WeaponOpticKind::IronSights)),
                    ("Bandit+Bandit_Iron", &["SG_Body_Bandit", "SG_Barrel_Bandit"], Some(WeaponOpticKind::IronSights)),
                    ("Torgue+Torgue_Iron", &["SG_Body_Torgue", "SG_Barrel_Torgue"], Some(WeaponOpticKind::IronSights)),
                    ("Bandit+Jakobs_Iron", &["SG_Body_Bandit", "SG_Barrel_Jakobs"], Some(WeaponOpticKind::IronSights)),
                    ("Torgue+Torgue_Reflex", &["SG_Body_Torgue", "SG_Barrel_Torgue", "SG_Scope_Torgue"], Some(WeaponOpticKind::ReflexSight)),
                    ("Hyperion+Hyperion_Scope", &["SG_Body_Hyperion", "SG_Barrel_Hyperion", "SG_Scope_Hyperion"], Some(WeaponOpticKind::MagnifyingScope)),
                ],
            ),
            (
                WeaponFamily::SniperRifle,
                "Weap_SniperRifles.GestaltDef_SniperRifle",
                &[
                    ("Dahl+Dahl_Iron", &["SR_Body_Dahl", "SR_Barrel_Dahl"], None),
                    ("Hyperion+Hyperion_Iron", &["SR_Body_Hyperion", "SR_Barrel_Hyperion"], None),
                    ("Jakobs+Jakobs_Iron", &["SR_Body_Jakobs", "SR_Barrel_Jakobs"], None),
                    ("Vladof+Vladof_Iron", &["SR_Body_Vladof", "SR_Barrel_Vladof"], None),
                    ("Maliwan+Maliwan_Iron", &["SR_Body_Maliwan", "SR_Barrel_Maliwan"], None),
                    ("Dahl+Dahl_Scope", &["SR_Body_Dahl", "SR_Barrel_Dahl", "SR_Scope_Dahl"], Some(WeaponOpticKind::MagnifyingScope)),
                ],
            ),
            (
                WeaponFamily::Launcher,
                "Weap_Launchers.GestaltDef_Launcher",
                &[
                    ("Torgue+Torgue_Iron", &["L_Body_Torgue", "L_Barrel_Torgue"], None),
                    ("Bandit+Bandit_Iron", &["L_Body_Bandit", "L_Barrel_Bandit"], None),
                    ("Vladof+Vladof_Iron", &["L_Body_Vladof", "L_Barrel_Vladof"], None),
                    ("Maliwan+Maliwan_Iron", &["L_Body_Maliwan", "L_Barrel_Maliwan"], None),
                    ("Tediore+Tediore_Iron", &["L_Body_Tediore", "L_Barrel_Tediore"], None),
                    ("Torgue+Torgue_Reflex", &["L_Body_Torgue", "L_Barrel_Torgue", "L_Scope_Torgue"], Some(WeaponOpticKind::ReflexSight)),
                    ("Maliwan+Maliwan_Scope", &["L_Body_Maliwan", "L_Barrel_Maliwan", "L_Scope_Maliwan"], Some(WeaponOpticKind::MagnifyingScope)),
                ],
            ),
        ];

        for (family, gestalt_path, cases) in gestalt_specs {
            let def_parsed = ObjectPath::parse(gestalt_path).expect("parse gestalt path");
            let def_obj = defs
                .find(&mut space, &def_parsed)
                .expect("find gestalt def")
                .expect("gestalt def object");
            let Origin::Export { package: def_pkg_id, index: def_idx } =
                space.heap.get(def_obj).expect("heap get").origin
            else {
                panic!("gestalt def is not an export");
            };
            let def_pkg = defs.packages().get(def_pkg_id);
            let def = decode_gestalt_def(def_pkg, def_idx).expect("decode gestalt def");
            let native = lod0_to_skeletal_mesh(def_pkg, def.skeletal_mesh_ref).expect("lod0");
            for &(case_name, frags, want_optic) in cases {
                let assembled = filter_gestalt_mesh(&native, &def, frags).expect("filter gestalt");
                let mfr = case_name
                    .split('+')
                    .next()
                    .unwrap_or("Dahl")
                    .trim_end_matches("Var1");
                let visual =
                    WeaponVisualSlot::from_assembled(case_name, family, assembled, Vec::new())
                        .expect("slot");
                verify_slot(
                    &format!("{family:?}/{case_name}"),
                    family,
                    mfr,
                    &visual,
                    want_optic,
                );
            }
        }
    }

    #[test]
    fn synthetic_hands_siren_sprint_keeps_all_four_shoulder_joints_below_720px_at_45_deg_vfov() {
        use crate::anim::arms::{Arms, ArmsLayer, NativeHandsExtendedClips, NativeWeaponExtendedClips};
        use crate::anim::tree::{Kind, Node};
        use ow_assets::skeletal::{Bone, BoneTransform};
        use ow_core::OrderedMap;

        // Synthetic Hands_Siren skeleton positioned at ORACLE-LIVE-2 sprint_viewmodel_truth.json camera-local
        // coordinates (Jakobs Pistol PlayerViewOffset = [15.0, 4.0, 2.0], Camera bone = [9.42, -2.15, -0.36]).
        let id = [0.0, 0.0, 0.0, 1.0];
        let origin_off = [15.0 + 9.42, 4.0 - 2.15, 2.0 - 0.36];
        let to_local = |cam: [f32; 3]| -> [f32; 3] {
            [
                cam[0] - origin_off[0],
                cam[1] - origin_off[1],
                cam[2] - origin_off[2],
            ]
        };
        let joints: [(&str, [f32; 3]); 7] = [
            ("Camera", [0.0, 0.0, 0.0]),
            ("L_Clav", to_local([55.3554, -2.1630, -25.0315])),
            ("R_Clav", to_local([49.1235, 6.1221, -24.9945])),
            ("L_Upperarm", to_local([43.2435, -12.0092, -28.3327])),
            ("R_Upperarm", to_local([37.1581, 16.5426, -23.3243])),
            ("R_Hand", to_local([67.1122, 18.6350, -22.9426])),
            ("R_Weapon_Bone", to_local([72.4544, 15.3377, -5.9158])),
        ];
        let bones: Vec<Bone> = joints
            .iter()
            .enumerate()
            .map(|(i, &(name, pos))| {
                Bone::new(name, (i > 0).then_some(0), BoneTransform::new(id, pos))
            })
            .collect();
        let mesh = SkeletalMesh::new(bones, Vec::new(), Vec::new(), Vec::new(), Vec::new());
        let skeleton = Skeleton::new(&mesh).expect("skeleton");
        let mut nodes: OrderedMap<i32, Node> = OrderedMap::new();
        nodes.insert(1, Node::new("Syn.Root", "Engine.AnimTree", Kind::Root, Vec::new()));
        let tree = TreeDef::new("Syn.Tree", 1, nodes);

        let make_static_clip = |name: &str| -> BoundClip {
            let tracks = joints
                .iter()
                .map(|&(_, pos)| Some(vec![BoneTransform::new(id, pos); 4]))
                .collect();
            BoundClip::new(name, 30.0, 4, tracks)
        };
        let mut by_family = DetMap::new();
        by_family.insert(
            WeaponFamily::Pistol,
            NativeWeaponClips {
                idle: Some(make_static_clip("Idle")),
                fire: None,
                reload: None,
                equip: None,
            },
        );
        let mut ext_by_family = DetMap::new();
        ext_by_family.insert(
            WeaponFamily::Pistol,
            NativeWeaponExtendedClips {
                sprint: Some(make_static_clip("Sprint")),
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
        layer.set_weapon_manufacturer(Some("Jakobs"));
        layer.set_sprinting(true);
        layer.set_feel_offset(native_arms_sprint_feel_delta(1.0));

        let view = ViewPose {
            eye: [0.0; 3],
            rotation: Rotator::default(),
            fly: false,
        };
        let pose = layer.arms_mut().advance_steps(12, 1.0 / 60.0).expect("sprint pose");
        let place = layer.compute_placement_for_pose(&pose, &view).expect("sprint place");
        let fg_fov = foreground_viewmodel_vfov_deg(0.0, None);
        assert_eq!(fg_fov, FIRST_PERSON_MESH_VFOV_DEG);
        let proj = crate::anim::arms::viewmodel_projection_matrix_hfov((1280, 720), fg_fov)
            .expect("hfov proj");
        let vm_vp = proj.mul(&crate::frame::view_matrix(view.eye, view.rotation).expect("view"));
        let active_vp = layer.active_view_projection(&view, (1280, 720)).expect("active_vp");
        assert_eq!(vm_vp, active_vp);

        let project_px = |vp: &Mat4, p: [f64; 3]| -> (f64, f64) {
            let c = vp.apply([p[0] as f32, p[1] as f32, p[2] as f32, 1.0]);
            let nx = f64::from(c[0]) / f64::from(c[3]);
            let ny = f64::from(c[1]) / f64::from(c[3]);
            ((0.5 + nx * 0.5) * 1280.0, (0.5 - ny * 0.5) * 720.0)
        };

        // All four clavicle/upper-arm joints project strictly below y = 720.0 at 45 deg VFOV.
        for bone_name in ["L_Clav", "R_Clav", "L_Upperarm", "R_Upperarm"] {
            let idx = layer.arms().mesh.bone_index(bone_name).expect(bone_name);
            let world = pose.model[idx].then(&place).translation;
            let (px, py) = project_px(&active_vp, world);
            assert!(
                py > 720.0,
                "synthetic sprint {bone_name} must project strictly below y=720 at 45 deg VFOV, got px={px:?} py={py:?}"
            );
        }

        // Upright pistol carry FrontSight from ORACLE-LIVE-2 ([88.65, +18.80, +35.35]) extends
        // cleanly past the upper-right top edge (~967.7, -256.1) at locked 45 deg HFOV (26.2313 deg
        // 16:9 VFOV), matching the upright barrel clipping above y=0 in ref_pistol_sprint.png.
        let (fs_x, fs_y) = project_px(&active_vp, [88.6521, 18.8042, 35.3511]);
        assert!(
            fs_x > 900.0 && fs_x < 1050.0 && fs_y > -300.0 && fs_y < -200.0,
            "upright sprint pistol FrontSight must clip cleanly above the upper-right edge (~968, -256), got ({fs_x:?}, {fs_y:?})"
        );
    }

    #[test]
    #[ignore = "requires local Borderlands 2 installation"]
    fn real_install_hands_siren_sprint_keeps_all_four_shoulder_joints_offscreen() {
        use std::path::PathBuf;
        use ow_core::ParityMode;
        use ow_defs::identity::IdentityPolicy;
        use crate::scene::SceneAssets;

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

        // Verify real `Hands_Siren.Sprint` clip was bound for Pistol (and weapon families in GD_Siren_Streaming_SF).
        assert!(
            arms_layer
                .native_extended_clips()
                .sprint_for(WeaponFamily::Pistol)
                .is_some(),
            "1st_Person_Pistol.Sprint must be bound on Hands_Siren"
        );

        let view = ViewPose {
            eye: [0.0; 3],
            rotation: Rotator::default(),
            fly: false,
        };
        let fg_vfov = foreground_viewmodel_vfov_deg(0.0, None);
        assert_eq!(fg_vfov, 45.0);
        let vp_fg = arms_layer
            .active_view_projection(&view, (1280, 720))
            .expect("45 deg VFOV vp");
        let vp_world_sprint = ArmsLayer::view_projection_with_vfov(&view, (1280, 720), 76.783409)
            .expect("76.78 deg world sprint VFOV vp");

        let project_px = |vp: &Mat4, p: [f64; 3]| -> (f64, f64) {
            let c = vp.apply([p[0] as f32, p[1] as f32, p[2] as f32, 1.0]);
            let nx = f64::from(c[0]) / f64::from(c[3]);
            let ny = f64::from(c[1]) / f64::from(c[3]);
            ((0.5 + nx * 0.5) * 1280.0, (0.5 - ny * 0.5) * 720.0)
        };

        let shoulder_bones = ["L_Clav", "R_Clav", "L_Upperarm", "R_Upperarm"];
        let bone_indices: Vec<(&str, usize)> = shoulder_bones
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

        // Check both Jakobs Pistol (ORACLE-LIVE-2 PlayerViewOffset = [15, 4, 2]) and Dahl Pistol ([20, 4, 2]).
        for mfr in ["Jakobs", "Dahl"] {
            arms_layer.set_unarmed(false);
            arms_layer.set_weapon_family(WeaponFamily::Pistol);
            arms_layer.set_weapon_manufacturer(Some(mfr));
            arms_layer.set_ads_blend(0.0);
            arms_layer.set_sprinting(true);
            arms_layer.set_feel_offset(native_arms_sprint_feel_delta(1.0));
            // Let the 0.12 s sprint blend settle cleanly, then sample the entire 0.633 s Sprint loop.
            let _ = arms_layer.arms_mut().advance_steps(10, 1.0 / 60.0).expect("settle");
            let mut min_y_by_bone: [f64; 4] = [f64::INFINITY; 4];
            let mut max_world_y_by_bone: [f64; 4] = [f64::NEG_INFINITY; 4];
            for step in 0..40u32 {
                let pose = arms_layer
                    .arms_mut()
                    .advance_steps(1, 1.0 / 60.0)
                    .expect("sprint frame");
                let place = arms_layer
                    .compute_placement_for_pose(&pose, &view)
                    .expect("sprint placement");
                for (slot, &(bname, bidx)) in bone_indices.iter().enumerate() {
                    let world = pose.model[bidx].then(&place).translation;
                    let (px, py) = project_px(&vp_fg, world);
                    let (_wx, wy) = project_px(&vp_world_sprint, world);
                    min_y_by_bone[slot] = min_y_by_bone[slot].min(py);
                    max_world_y_by_bone[slot] = max_world_y_by_bone[slot].max(wy);
                    assert!(
                        py > 720.0,
                        "[{mfr} step={step}] {bname} projected onto screen at 45 deg VFOV: world={world:?} px=({px:?}, {py:?})"
                    );
                }
            }
            for (slot, &(bname, _)) in bone_indices.iter().enumerate() {
                let min_fg = min_y_by_bone[slot];
                let max_w = max_world_y_by_bone[slot];
                println!(
                    "SPRINT [{mfr}] {bname}: min_y@45deg={min_fg:?} (>720 PASS), max_y@76.78deg={max_w:?}"
                );
            }
        }
    }

    #[test]
    fn barrel_muzzle_socket_lookup_near_plane_clamp_and_ads_z_shoulder_guard() {
        use ow_assets::skeletal::{Bone, BoneTransform, Influence, SkinSection, SkinVertex};
        use ow_assets::skeletal_lods::{NativeSkeletalMesh, SkeletalSocket};

        let id = [0.0f32, 0.0, 0.0, 1.0];
        let mesh = SkeletalMesh::new(
            vec![Bone::new("Barrel", None, BoneTransform::new(id, [0.0; 3]))],
            vec![
                SkinVertex::new([0.0, 0.0, 0.0], [0.0, 0.0], 0, vec![Influence::new(0, 1.0)]),
                SkinVertex::new([1.0, 0.0, 0.0], [1.0, 0.0], 0, vec![Influence::new(0, 1.0)]),
                SkinVertex::new([0.0, 1.0, 0.0], [0.0, 1.0], 0, vec![Influence::new(0, 1.0)]),
            ],
            vec![0, 1, 2],
            vec![SkinSection::new(0, 0, 1)],
            vec!["Mat0".to_string()],
        );
        let native = NativeSkeletalMesh::new(
            mesh,
            vec![[0.0, 0.0, 1.0]; 3],
            vec!["Mat0".to_string()],
            vec![SkeletalSocket::new(
                "Pistol_Barrel_Torgue_Muzzle",
                "Barrel",
                [0.0, -2.0, 0.0],
                Rotator::default(),
                [1.0; 3],
            )],
            [0.0; 3],
            [10.0; 3],
        );
        let mut assembled = native_skeletal_weapon_to_assembled(&native).expect("assembled");
        // Remove the exact "Muzzle" alias so we explicitly test fallback lookup on "*_Muzzle".
        assembled.sockets.remove("Muzzle");
        let slot = WeaponVisualSlot::from_assembled(
            "Synth Torgue Pistol",
            WeaponFamily::Pistol,
            assembled,
            Vec::new(),
        )
        .expect("slot");
        assert!(
            slot.find_muzzle_socket().is_some(),
            "barrel socket Pistol_Barrel_Torgue_Muzzle must resolve via find_muzzle_socket"
        );

        // Near-plane clamp keeps muzzle >= 16 uu ahead of camera eye even if weapon origin is very close.
        let mut vis = LoadoutVisuals::new(vec![Some(slot)]);
        vis.last_weapon_world = Some(
            Placement::new([4.0, 0.0, 0.0], Rotator::new(0, 16384, 0), 1.0, [1.0; 3])
                .affine()
                .unwrap(),
        );
        let view = ViewPose {
            eye: [0.0; 3],
            rotation: Rotator::default(),
            fly: false,
        };
        let muzzle = vis.active_muzzle_world(&view);
        assert!(
            muzzle[0] >= 15.99,
            "active_muzzle_world must stay >= 16 uu ahead of camera near plane, got {muzzle:?}"
        );

        // ADS upward Z clamp caps extreme eye sockets at +14.0 uu so shoulders stay offscreen.
        let (ads_pos, _) = ads_rig_camera_offset_for_arms_coaxial(
            WeaponFamily::Pistol,
            CombatViewmodelPose::new(1.0, 0.0, 0.0),
            None,
            Some([30.0, 5.0, -30.0]),
            None,
        );
        assert!(
            ads_pos[2] <= 14.01,
            "ADS vertical shift must clamp <= 14.0 uu to prevent shoulder clipping, got {ads_pos:?}"
        );
    }
}
