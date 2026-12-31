//! Owner: lane H2-DRAW (extended by V1-WHITE-BOXES-AND-MATERIALS). What the renderer draws, built from a [`Scene`]
//! with no GPU: the meshes to upload (LOD 0 vertices and indices), the textures to decode, and the instance batches,
//! one per mesh section, material slot, lighting slot, sidedness and mirroring, each holding the world matrices of its
//! placements.
//!
//! AI-assisted (Claude Code; extended by Antigravity / Gemini 4 Neon). Decisions:
//! `docs/decisions/2026-11/2026-11-16-51-*`, `docs/decisions/2026-12/2026-12-07-15-*`.
//!
//! **Helper-mesh visual hiding** (`hidden_visual_mesh`, ported from `tools/prepare_level.py`; UNVERIFIED host visual
//! approximations). Collision in `ow-assets::scene` stays independent of visual hiding: `Blocking_Cube`, unassigned or
//! `Mat_Collision` `CollisionCube` placements, the three oversized `BoxLrg` blocking volumes, the three oversized
//! concrete-override `Sanctuary_P` `CollisionCube` helpers, unrecovered opaque `Cloud` and `WorldTransition` helper
//! planes, and placements whose effective materials are exclusively `Mat_Collision` / `EditorOnly` are excluded from
//! draw batches and counted in [`PlanStats::hidden_helpers`].
//!
//! **World transforms** come from the boundary module ([`crate::frame`], lane H3): an attached placement is
//! [`frame::component_to_world`] of its component pose and its actor pose; a collection placement is
//! [`frame::Affine::from_ue3_matrix`] of the tail matrix, scaled by the kept `Scale3D` times scale. A placement whose
//! transform the boundary refuses (a non-finite value) is counted, not drawn. A mirroring transform
//! ([`frame::Affine::mirrors`]) goes to its own batch, drawn with the other front face. Each instance carries its
//! normal matrix too ([`normal_matrix`]): the inverse transpose of the transform's 3x3, so that a non-uniform scale
//! (Sanctuary has many) turns a slanted face's normal correctly.
//!
//! **The diffuse texture** of a material is picked by parameter name with the rule of `tools/prepare_level.py`
//! (`material_parameters`, `CHANNELS` and `ALIASES`, `channel_for_parameter`, `parameter_priority`, and the
//! channel loop of `Scene.material`): the chain's named texture parameters, a child's replacing its parent's of
//! the same name and the base material's sample-parameter expressions giving the defaults; then, among those whose
//! name maps to the diffuse channel, the first one, replaced by a later one that is not a `Common_Textures.Stub`
//! texture where the current one is, or by one of higher priority. A candidate that does not decode is skipped, as
//! the tool's loop skips a texture whose decode raises: the plan keeps each material's candidates in the tool's order
//! ([`DiffuseCandidate`]) and the renderer takes the best one that decodes ([`pick_from`]), which is the tool's pick
//! among the decodable ones (the loop keeps the first of the best-ranked). The tool's inferences for materials with
//! no named diffuse (a sole unnamed `_Dif` sample, cooked texture resources, inspected fallbacks and recipes) are not
//! ported: such a material is drawn untextured, and [`PlanStats`] counts why. Two more differences: an explicit null override in a child does not hide
//! its parent's texture here (the scene records no null entries), and the tool also accepts the
//! `MaterialExpressionTextureSampleParameter2D_<n>` names, which only its unnamed inference uses.
//!
//! **Sidedness** is the base material's `TwoSided`; a material whose chain gives none (or a section with no material)
//! is drawn two-sided, so that nothing is hidden by a guess.
//!
//! **Material slots** (lane H8-MATERIALS). With a [`MaterialLibrary`] ([`DrawPlan::build_with`]), each section's
//! material becomes a [`MaterialSlot`]: its diffuse candidates (named, or the one texture the library's fallback
//! rules found), an unconnected-input constant colour, its blend mode, unlit or lit, its opacity mask clip value, and
//! the sky inputs of the sky dome's material. Without one ([`DrawPlan::build`]) a slot has only the named
//! candidates and draws opaque and lit, as stage 2 did. Blended instances (translucent, additive, modulate) are drawn
//! after the opaque ones in back-to-front order ([`back_to_front`]).
//!
//! **Baked lighting** (lane H9-LIGHTMAPS). With a [`SceneLighting`] ([`DrawPlan::build_lit`]), each vertex carries
//! its mesh's light-map UV set (`LightMapCoordinateIndex`), and each instance whose component has a light map carries
//! what the renderer needs for it ([`InstanceLight`]): a texture light map's atlas rectangle and coefficient scales,
//! or a per-vertex one's scales, and the dominant light's shadow map rectangle. Instances whose textures differ are
//! batched apart ([`LightingSlot`]); a per-vertex light map is a slot of its own, since its samples are per component.
//! A component whose light map cannot be applied (its mesh has no such UV set, or the per-vertex samples do not match
//! the vertex count) is drawn as before and counted.
//!
//! Status: UNVERIFIED as the game's look. This is the B2 benchmark's level of drawing: one diffuse texture, a sun and
//! ambient light, and the baked light maps where read.

use ow_assets::mesh::MeshLod;
use ow_core::num::{cos_f64, sin_f64, sqrt_f64};
use ow_core::{DetMap, DetSet, OrderedMap};

use crate::frame::{self, Affine, Mat4, ToEngine, Ue3Matrix};
use crate::lightmap::{COEFFICIENTS, LightMap, SAMPLE_BYTES, SceneLighting};
use crate::material::{
    Blend, DEFAULT_CLIP, DEFAULT_DIELECTRIC_SPECULAR_COLOR, DEFAULT_MAPPED_SPECULAR_COLOR,
    DEFAULT_SPECULAR_POWER, DiffuseSource, MaterialLibrary, SkyInputs,
};
use crate::scene::{ExportKey, MeshStatus, Pose, Scene, SceneMaterial};

/// A material channel the tool names (`prepare_level.py` `CHANNELS` values).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Channel {
    Diffuse,
    Normal,
    Specular,
    Emissive,
}

/// `prepare_level.py` `CHANNELS`, then `ALIASES`, plus narrow diffuse/normal/specular/emissive aliases by folded
/// parameter name. Masks, noise, and cubemaps stay excluded so FX/sky planes do not become opaque white geometry.
const CHANNEL_NAMES: &[(&str, Channel)] = &[
    // `prepare_level.py` CHANNELS
    ("p_diffuse", Channel::Diffuse),
    ("diffuse", Channel::Diffuse),
    ("p_normal", Channel::Normal),
    ("normal", Channel::Normal),
    ("p_specular", Channel::Specular),
    ("specular", Channel::Specular),
    ("p_emissive", Channel::Emissive),
    ("emissive", Channel::Emissive),
    // `prepare_level.py` ALIASES
    ("p_dif", Channel::Diffuse),
    ("dif", Channel::Diffuse),
    ("ad_diff", Channel::Diffuse),
    ("tex_diff", Channel::Diffuse),
    ("diff_texture", Channel::Diffuse),
    ("p_snowdiffuse", Channel::Diffuse),
    ("diffuse_a", Channel::Diffuse),
    ("diffuse_b", Channel::Diffuse),
    ("diffuse_c", Channel::Diffuse),
    ("p_nrm", Channel::Normal),
    ("nrm", Channel::Normal),
    ("normalmap", Channel::Normal),
    ("tex_spec", Channel::Specular),
    ("emissive_gp", Channel::Emissive),
    ("emissiveopacityinput", Channel::Emissive),
    // Additional narrow UE3/BL2 channel parameter aliases (UNVERIFIED host approximations)
    ("p_diff", Channel::Diffuse),
    ("diff", Channel::Diffuse),
    ("p_diffuse_a", Channel::Diffuse),
    ("p_diffuse_b", Channel::Diffuse),
    ("p_diffuse_c", Channel::Diffuse),
    ("diffusemap", Channel::Diffuse),
    ("diffuse_map", Channel::Diffuse),
    ("p_basecolor", Channel::Diffuse),
    ("basecolor", Channel::Diffuse),
    ("p_albedo", Channel::Diffuse),
    ("albedo", Channel::Diffuse),
    ("p_norm", Channel::Normal),
    ("norm", Channel::Normal),
    ("p_normalmap", Channel::Normal),
    ("normal_map", Channel::Normal),
    ("tex_nrm", Channel::Normal),
    ("tex_norm", Channel::Normal),
    ("normal_a", Channel::Normal),
    ("normal_b", Channel::Normal),
    ("p_normal_a", Channel::Normal),
    ("p_normal_b", Channel::Normal),
    ("nrm_texture", Channel::Normal),
    ("normal_texture", Channel::Normal),
    ("p_spec", Channel::Specular),
    ("spec", Channel::Specular),
    ("p_specularmap", Channel::Specular),
    ("specularmap", Channel::Specular),
    ("specular_map", Channel::Specular),
    ("p_specular_map", Channel::Specular),
    ("p_emis", Channel::Emissive),
    ("emis", Channel::Emissive),
    ("emissivemap", Channel::Emissive),
    ("emissive_map", Channel::Emissive),
    ("p_emissivemap", Channel::Emissive),
    ("emissive_texture", Channel::Emissive),
    ("p_emissive_texture", Channel::Emissive),
    ("tex_emissive", Channel::Emissive),
    ("tex_emis", Channel::Emissive),
    ("p_glow", Channel::Emissive),
    ("glow_texture", Channel::Emissive),
];

/// Ported from `tools/prepare_level.py` helper-mesh visual exclusion constants (UNVERIFIED host visual policy;
/// collision stays independent in `ow-assets::scene`).
pub const HIDDEN_VISUAL_MESH: &str = "Common_Meshes.Blocking.Blocking_Cube";
pub const HIDDEN_COLLISION_MESH: &str = "Common_Meshes.CollisionCube";
pub const HIDDEN_COLLISION_MATERIAL: &str = "Common_Meshes.Collision.Mat_Collision";
pub const HIDDEN_CLOUD_MESH: &str = "Common_Meshes.Blocking.Blocking_Plane";
pub const HIDDEN_CLOUD_MATERIALS: [&str; 2] = [
    "Env_Ice.Materials.Mat_CloudLayer_Light",
    "Env_Ice.Materials.Mat_CloudLayer_01",
];
pub const HIDDEN_TRANSITION_MESH: &str = "Common_Meshes.BasePlane_256x128";
pub const HIDDEN_TRANSITION_MATERIAL: &str = "Common_Materials.Environment.WorldTransition";
pub const HIDDEN_BOX_LRG_MESH: &str = "Prop_Garbage.Meshes.BoxLrg";
pub const HIDDEN_BOX_LRG_SOURCES: [&str; 3] = [
    "TheWorld.PersistentLevel.InterpActor_26.StaticMeshComponent_20",
    "TheWorld.PersistentLevel.InterpActor_33.StaticMeshComponent_20",
    "TheWorld.PersistentLevel.InterpActor_34.StaticMeshComponent_20",
];
pub const HIDDEN_COLLISION_SOURCES: [&str; 3] = [
    "TheWorld.PersistentLevel.StaticMeshActor_372.StaticMeshComponent_2968",
    "TheWorld.PersistentLevel.StaticMeshActor_690.StaticMeshComponent_2968",
    "TheWorld.PersistentLevel.StaticMeshCollectionActor_27.StaticMeshActor_SMC_544",
];
/// Stray Scaleform menu background mesh placed in world packages (`UNVERIFIED` host visual policy).
pub const HIDDEN_FLASH_MENU_BACKGROUND_MESH: &str = "FX_Shared_Mesh.Meshes.FlashMenuBackground";

/// Legacy decal allowlist retained for API compatibility (`is_allowlisted_decal_material` now delegates
/// to [`is_supported_decal_material`], accepting all valid BL2 `BLEND_Modulate` / `BLEND_Translucent` /
/// `BLEND_Additive` / `BLEND_Masked` decals while still rejecting collision, editor, and `NoDraw` helpers).
pub const ALLOWLISTED_DECAL_MATERIALS: &[&str] = &[crate::material::DMAT_GRAFITTO_BURRITO_PATH];

/// Channel extraction and colour transform applied by a compiled BL2 decal material
/// (`basepass_fog_sky_spec.md` §3.2; proved against compiled SM3 shaders, live-frame parity `UNVERIFIED`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum DecalChannelMode {
    /// Full RGB sample: `C_mod = tex.rgb` (`DMat_WallConcrete_02`, `DMat_StainedWall_03`,
    /// `DMat_WallMetal_*`, `DMat_SkagStyle_02`, `Dmat_CrackedAOE`, blood modulate decals).
    Rgb,
    /// Blue channel replicated across RGB: `C_mod = (tex.b, tex.b, tex.b)` (`DMat_StainedFloor`).
    BlueChannel,
    /// Green channel replicated and lerped toward `(1, 1, 1)` by `neutral_lerp`:
    /// `C_mod = lerp((tex.g, tex.g, tex.g), (1, 1, 1), neutral_lerp)` (`DMat_Grunge_03`: `(0.3, 0.2, 0.1)`).
    GreenChannelNeutralLerp { neutral_lerp: [f32; 3] },
    /// Full RGB plus additive brightness offset: `C_mod = tex.rgb + brightness`
    /// (`DMat_GrafittoBurrito`: default `brightness = 0.2`).
    RgbPlusBrightness { brightness: f32 },
    /// Translucent lit decal with RGB scale and red-channel opacity scale:
    /// `C_diff = tex.rgb * diffuse_scale`, `alpha = tex.r * alpha_scale * atten`
    /// (`DMat_ParkingLine`: `diffuse_scale = [0.75; 3]`, `alpha_scale = 0.25`;
    /// `Decal_Parent_Lit_Translucent`: `Color_Multiplier`, `Opacity`).
    TranslucentRedAlpha {
        diffuse_scale: [f32; 3],
        alpha_scale: f32,
    },
    /// Translucent lit constant-albedo decal with red-channel opacity scale:
    /// `C_diff = constant_diffuse`, `alpha = tex.r * alpha_scale * atten`
    /// (`DMat_TireMarks`: `constant_diffuse = [0.01; 3]`, `alpha_scale = 0.50`).
    TranslucentConstantRedAlpha {
        constant_diffuse: [f32; 3],
        alpha_scale: f32,
    },
}

/// Exact compiled blend mode, lighting model, and channel/tint metadata for a BL2 decal material
/// (`basepass_fog_sky_spec.md` §3.2; live-frame parity `UNVERIFIED`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DecalMaterialSpec {
    pub blend: Blend,
    pub unlit: bool,
    pub channel_mode: DecalChannelMode,
}

impl DecalMaterialSpec {
    /// Evaluates the compiled `BLEND_Modulate` pixel shader factor for one sampled `tex_rgb`:
    /// `out_rgb = 1.0 + T_fog^2 * atten * min(C_mod - 1.0, 3.0)` (`basepass_fog_sky_spec.md` §3.2).
    pub fn evaluate_modulate(
        &self,
        tex_rgb: [f32; 3],
        atten: f32,
        fog_transmittance: f32,
    ) -> [f32; 3] {
        let fin = |v: f32| if v.is_finite() { v } else { 0.0 };
        let tex_rgb = [fin(tex_rgb[0]), fin(tex_rgb[1]), fin(tex_rgb[2])];
        let c_mod = match self.channel_mode {
            DecalChannelMode::Rgb => tex_rgb,
            DecalChannelMode::BlueChannel => [tex_rgb[2]; 3],
            DecalChannelMode::GreenChannelNeutralLerp { neutral_lerp } => {
                let g = tex_rgb[1];
                [
                    g + (1.0 - g) * fin(neutral_lerp[0]),
                    g + (1.0 - g) * fin(neutral_lerp[1]),
                    g + (1.0 - g) * fin(neutral_lerp[2]),
                ]
            }
            DecalChannelMode::RgbPlusBrightness { brightness } => {
                let b = fin(brightness);
                [tex_rgb[0] + b, tex_rgb[1] + b, tex_rgb[2] + b]
            }
            DecalChannelMode::TranslucentRedAlpha { diffuse_scale, .. } => [
                tex_rgb[0] * fin(diffuse_scale[0]),
                tex_rgb[1] * fin(diffuse_scale[1]),
                tex_rgb[2] * fin(diffuse_scale[2]),
            ],
            DecalChannelMode::TranslucentConstantRedAlpha {
                constant_diffuse, ..
            } => [
                fin(constant_diffuse[0]),
                fin(constant_diffuse[1]),
                fin(constant_diffuse[2]),
            ],
        };
        let t_fog = fin(fog_transmittance).clamp(0.0, 1.0);
        let scale = t_fog * t_fog * fin(atten).clamp(0.0, 1.0);
        [
            fin(1.0 + scale * (fin(c_mod[0]) - 1.0).min(3.0)),
            fin(1.0 + scale * (fin(c_mod[1]) - 1.0).min(3.0)),
            fin(1.0 + scale * (fin(c_mod[2]) - 1.0).min(3.0)),
        ]
    }

    /// Evaluates the compiled `BLEND_Translucent` decal diffuse colour and alpha for one sampled
    /// `tex_rgba` and decal depth/angle attenuation `atten` (`basepass_fog_sky_spec.md` §3.2).
    pub fn evaluate_translucent(&self, tex_rgba: [f32; 4], atten: f32) -> ([f32; 3], f32) {
        let fin = |v: f32| if v.is_finite() { v } else { 0.0 };
        let tex_rgba = [
            fin(tex_rgba[0]),
            fin(tex_rgba[1]),
            fin(tex_rgba[2]),
            fin(tex_rgba[3]),
        ];
        let a = fin(atten).clamp(0.0, 1.0);
        match self.channel_mode {
            DecalChannelMode::TranslucentRedAlpha {
                diffuse_scale,
                alpha_scale,
            } => (
                [
                    fin(tex_rgba[0] * fin(diffuse_scale[0])),
                    fin(tex_rgba[1] * fin(diffuse_scale[1])),
                    fin(tex_rgba[2] * fin(diffuse_scale[2])),
                ],
                fin(tex_rgba[0] * fin(alpha_scale) * a).clamp(0.0, 1.0),
            ),
            DecalChannelMode::TranslucentConstantRedAlpha {
                constant_diffuse,
                alpha_scale,
            } => (
                [
                    fin(constant_diffuse[0]),
                    fin(constant_diffuse[1]),
                    fin(constant_diffuse[2]),
                ],
                fin(tex_rgba[0] * fin(alpha_scale) * a).clamp(0.0, 1.0),
            ),
            _ => (
                [tex_rgba[0], tex_rgba[1], tex_rgba[2]],
                fin(tex_rgba[3] * a).clamp(0.0, 1.0),
            ),
        }
    }

    /// Linear RGB tint placed onto [`MaterialSlot::diffuse_tint`] for this decal material.
    pub fn slot_diffuse_tint(&self) -> [f32; 3] {
        match self.channel_mode {
            DecalChannelMode::TranslucentRedAlpha { diffuse_scale, .. } => diffuse_scale,
            DecalChannelMode::TranslucentConstantRedAlpha {
                constant_diffuse, ..
            } => constant_diffuse,
            _ => [1.0, 1.0, 1.0],
        }
    }
}

/// Resolves exact compiled BL2 blend mode, lighting model, and channel/tint metadata for decal
/// `material` (`basepass_fog_sky_spec.md` §3.2; live-frame parity `UNVERIFIED`).
pub fn decal_material_spec(
    material: &str,
    blend_override: Option<Blend>,
    unlit_override: Option<bool>,
    brightness_override: Option<f32>,
    color_multiplier_override: Option<[f32; 3]>,
    opacity_override: Option<f32>,
) -> DecalMaterialSpec {
    let short = strip_package_prefix(material);
    let leaf = short.rsplit('.').next().unwrap_or(short);

    if leaf.eq_ignore_ascii_case("DMat_StainedFloor") {
        return DecalMaterialSpec {
            blend: blend_override.unwrap_or(Blend::Modulate),
            unlit: unlit_override.unwrap_or(true),
            channel_mode: DecalChannelMode::BlueChannel,
        };
    }
    if leaf.eq_ignore_ascii_case("DMat_Grunge_03") {
        return DecalMaterialSpec {
            blend: blend_override.unwrap_or(Blend::Modulate),
            unlit: unlit_override.unwrap_or(true),
            channel_mode: DecalChannelMode::GreenChannelNeutralLerp {
                neutral_lerp: [0.3, 0.2, 0.1],
            },
        };
    }
    if leaf.eq_ignore_ascii_case("DMat_GrafittoBurrito") {
        let brightness = brightness_override
            .filter(|v| v.is_finite())
            .unwrap_or(0.2);
        return DecalMaterialSpec {
            blend: blend_override.unwrap_or(Blend::Modulate),
            unlit: unlit_override.unwrap_or(true),
            channel_mode: DecalChannelMode::RgbPlusBrightness { brightness },
        };
    }
    if leaf.eq_ignore_ascii_case("DMat_ParkingLine") {
        return DecalMaterialSpec {
            blend: blend_override.unwrap_or(Blend::Translucent),
            unlit: unlit_override.unwrap_or(false),
            channel_mode: DecalChannelMode::TranslucentRedAlpha {
                diffuse_scale: [0.75, 0.75, 0.75],
                alpha_scale: 0.25,
            },
        };
    }
    if leaf.eq_ignore_ascii_case("DMat_TireMarks") {
        return DecalMaterialSpec {
            blend: blend_override.unwrap_or(Blend::Translucent),
            unlit: unlit_override.unwrap_or(false),
            channel_mode: DecalChannelMode::TranslucentConstantRedAlpha {
                constant_diffuse: [0.01, 0.01, 0.01],
                alpha_scale: 0.50,
            },
        };
    }
    if leaf.eq_ignore_ascii_case("Decal_Parent_Lit_Translucent") {
        let diffuse_scale = color_multiplier_override
            .filter(|c| c.iter().all(|v| v.is_finite() && *v >= 0.0))
            .unwrap_or([1.0, 1.0, 1.0]);
        let alpha_scale = opacity_override
            .filter(|v| v.is_finite() && *v >= 0.0)
            .unwrap_or(1.0);
        return DecalMaterialSpec {
            blend: blend_override.unwrap_or(Blend::Translucent),
            unlit: unlit_override.unwrap_or(false),
            channel_mode: DecalChannelMode::TranslucentRedAlpha {
                diffuse_scale,
                alpha_scale,
            },
        };
    }
    if leaf.eq_ignore_ascii_case("Mat_DecalSnow") {
        let diffuse_scale = color_multiplier_override
            .filter(|c| c.iter().all(|v| v.is_finite() && *v >= 0.0))
            .unwrap_or([1.0, 1.0, 1.0]);
        let alpha_scale = opacity_override
            .filter(|v| v.is_finite() && *v >= 0.0)
            .unwrap_or(1.0);
        return DecalMaterialSpec {
            blend: blend_override.unwrap_or(Blend::Translucent),
            unlit: unlit_override.unwrap_or(false),
            channel_mode: DecalChannelMode::TranslucentRedAlpha {
                diffuse_scale,
                alpha_scale,
            },
        };
    }
    if leaf.eq_ignore_ascii_case("SlaughterArena_Posters") {
        return DecalMaterialSpec {
            blend: blend_override.unwrap_or(Blend::Masked),
            unlit: unlit_override.unwrap_or(false),
            channel_mode: DecalChannelMode::Rgb,
        };
    }
    if leaf.eq_ignore_ascii_case("Decal_Glass_2") {
        return DecalMaterialSpec {
            blend: blend_override.unwrap_or(Blend::Additive),
            unlit: unlit_override.unwrap_or(true),
            channel_mode: DecalChannelMode::Rgb,
        };
    }
    let blend = blend_override.unwrap_or(Blend::Modulate);
    let unlit = unlit_override.unwrap_or(matches!(blend, Blend::Modulate | Blend::Additive));
    let channel_mode = if blend == Blend::Translucent {
        DecalChannelMode::TranslucentRedAlpha {
            diffuse_scale: color_multiplier_override
                .filter(|c| c.iter().all(|v| v.is_finite() && *v >= 0.0))
                .unwrap_or([1.0, 1.0, 1.0]),
            alpha_scale: opacity_override
                .filter(|v| v.is_finite() && *v >= 0.0)
                .unwrap_or(1.0),
        }
    } else {
        DecalChannelMode::Rgb
    };
    DecalMaterialSpec {
        blend,
        unlit,
        channel_mode,
    }
}

/// Whether `material` is a valid non-empty, non-collision/editor/NoDraw decal material accepted for
/// `DecalActor` / `DecalComponent` projection (unlocks Sanctuary's `BLEND_Modulate`, `BLEND_Translucent`,
/// `BLEND_Additive`, and `BLEND_Masked` decals while rejecting degenerate/helper materials).
pub fn is_supported_decal_material(material: &str) -> bool {
    let short = strip_package_prefix(material).trim();
    if short.is_empty() {
        return false;
    }
    if is_collision_or_editor_material(short) {
        return false;
    }
    if short.eq_ignore_ascii_case(crate::material::NO_DRAW_MASTER) {
        return false;
    }
    true
}

/// Small forward surface bias along `HitNormal` (UE3 uu) preventing z-fighting between projected decal quads
/// and underlying reverse-Z wall meshes (`UNVERIFIED` host visual approximation).
pub const DECAL_SURFACE_BIAS_UU: f32 = 1.5;

/// Sanity upper bound on a projected decal's width/height in UE3 uu (`UNVERIFIED` host guard).
pub const DECAL_MAX_DIMENSION_UU: f32 = 4_096.0;

/// Near-hit projection depth behind `HitLocation` along `-HitNormal` (UE3 uu) checked first so decals
/// already sitting on a facade wall clip tightly without bleeding onto interior back walls (`UNVERIFIED`).
const DECAL_CLIP_DEPTH_BACK_UU: f64 = 36.0;

/// Near-hit projection depth in front of `HitLocation` along `+HitNormal` (UE3 uu) checked first
/// against proud wall trim and slightly recessed `HitLocation` origins (`UNVERIFIED` host rule).
const DECAL_CLIP_DEPTH_FRONT_UU: f64 = 28.0;

/// Extended UE3 projector search depth behind `HitLocation` along `-HitNormal` (UE3 uu, matching the
/// 128 uu depth cap in `SANCTUARY_SCENE_IMPORT_GAPS.md` / `tools/prepare_level.py`; `UNVERIFIED`). Used
/// when an off-wall `DecalActor` projector has no receiver in the near-hit slab so it snaps onto its
/// real backing wall instead of hovering in mid-air.
const DECAL_CLIP_SEARCH_BACK_UU: f64 = 128.0;

/// Extended projector search depth in front of `HitLocation` along `+HitNormal` (UE3 uu; `UNVERIFIED`).
const DECAL_CLIP_SEARCH_FRONT_UU: f64 = 32.0;

/// Tight depth slab behind and in front of an extended-search wall anchor depth so snapped projections
/// stay locked to the frontmost backing facade without bleeding into interior rooms (`UNVERIFIED`).
const DECAL_SLAB_BACK_UU: f64 = 28.0;
const DECAL_SLAB_FRONT_UU: f64 = 24.0;

/// Minimum normal alignment `dot(n_surface, hit_normal)` required for a scene triangle to receive a
/// projected decal so 90-degree corner side walls, floors, and back faces never smear (`UNVERIFIED`).
const DECAL_CLIP_MIN_NORMAL_DOT: f64 = 0.55;

/// Per-decal upper bound on clipped receiver triangles (`UNVERIFIED` host safety guard).
const DECAL_MAX_CLIPPED_TRIS: usize = 512;

/// Per-decal upper bound on candidate receiver polygons collected during depth-slab search (`UNVERIFIED`).
const DECAL_MAX_CANDIDATE_POLYS: usize = 2_048;

/// Minimum clipped UV-space coverage fraction (`0..=1`) required to validate a backing opaque surface
/// for a decal in a populated scene; decals below this threshold are skipped instead of floating in
/// mid-air or overhanging wildly into empty air (`UNVERIFIED` host heuristic).
const DECAL_CLIP_MIN_COVERAGE: f64 = 0.15;

/// Minimum instance count in a non-dynamic opaque/masked batch before spatial clustering splits it
/// into coarse 3D spatial cells for tighter frustum culling (`UNVERIFIED` host render-batching policy).
pub const SPATIAL_CLUSTER_MIN_INSTANCES: usize = 8;

/// World AABB diagonal threshold (UE3 uu) above which a wide opaque/masked instanced batch triggers
/// spatial clustering (`UNVERIFIED` host render-batching policy).
pub const SPATIAL_CLUSTER_MIN_DIAGONAL_UU: f64 = 4_096.0;

/// Base 3D spatial grid cell edge length (UE3 uu) for partitioning map-wide opaque/masked batches
/// (`UNVERIFIED` host render-batching policy).
pub const SPATIAL_CLUSTER_CELL_SIZE_UU: f64 = 4_096.0;

/// Upper bound on spatially split sub-batches emitted per render-state `BatchKey` so sparse map-wide
/// props tighten frustum AABBs without blowing up GPU draw call counts (`UNVERIFIED` host policy).
pub const SPATIAL_CLUSTER_MAX_SUB_BATCHES: usize = 16;

/// Hard per-batch instance cap preventing unbounded GPU instance buffer growth on corrupt or
/// pathological instanced foliage scenes (`UNVERIFIED` host safety cap).
pub const MAX_INSTANCES_PER_BATCH: usize = 16_384;

/// Hard per-plan total instance cap across all draw batches (`UNVERIFIED` host safety cap).
pub const MAX_TOTAL_PLAN_INSTANCES: usize = 262_144;

/// Whether `material` is accepted for `DecalActor` quad projection (delegates to [`is_supported_decal_material`],
/// unlocking all valid `BLEND_Modulate` / `BLEND_Translucent` / `BLEND_Additive` / `BLEND_Masked` decals).
pub fn is_allowlisted_decal_material(material: &str) -> bool {
    is_supported_decal_material(material)
}

/// Decoded UE3 `DecalActor` / `DecalComponent` projection quad input (`UNVERIFIED` host approximation).
#[derive(Debug, Clone, PartialEq)]
pub struct DecalProjection {
    pub level: String,
    pub material: String,
    pub texture: String,
    pub hit_location: [f32; 3],
    pub hit_normal: [f32; 3],
    pub hit_tangent: [f32; 3],
    pub hit_binormal: [f32; 3],
    pub width: f32,
    pub height: f32,
    pub tile_x: f32,
    pub tile_y: f32,
    pub offset_x: f32,
    pub offset_y: f32,
    pub decal_rotation_deg: f32,
}

fn strip_package_prefix(path: &str) -> &str {
    path.rsplit_once(':').map_or(path, |(_, tail)| tail)
}

/// Whether `material` is a collision-only or editor-only helper material (e.g. `Mat_Collision`, `EditorOnly`) that
/// should never render as an opaque grey/white box in the host (UNVERIFIED host visual policy).
pub fn is_collision_or_editor_material(material: &str) -> bool {
    let lower = strip_package_prefix(material).to_ascii_lowercase();
    let short = lower.rsplit('.').next().unwrap_or(&lower);
    lower == "common_meshes.collision.mat_collision"
        || lower == "common_materials.collision.mat_collision"
        || short == "mat_collision"
        || short.starts_with("mat_collision_")
        || lower.contains("editoronly")
        || lower.contains("editor_only")
        || lower.contains("collisiononly")
        || lower.contains("collision_only")
}

/// Whether an observed helper placement has no recoverable host-side visual (`tools/prepare_level.py`
/// `hidden_visual_mesh`, extended to catch collision/editor-only material helpers; UNVERIFIED host visual policy).
/// Collision in `ow-assets::scene` stays independent of this visual exclusion.
pub fn hidden_visual_mesh(
    mesh_identity: &str,
    effective_materials: &[Option<String>],
    source: &str,
    level_name: Option<&str>,
    source_hidden: bool,
) -> bool {
    let mesh = strip_package_prefix(mesh_identity);
    if mesh.eq_ignore_ascii_case(HIDDEN_BOX_LRG_MESH)
        && HIDDEN_BOX_LRG_SOURCES.contains(&source)
    {
        return true;
    }
    if mesh.eq_ignore_ascii_case(HIDDEN_COLLISION_MESH)
        && HIDDEN_COLLISION_SOURCES.contains(&source)
        && level_name.is_none_or(|l| l.eq_ignore_ascii_case("Sanctuary_P"))
    {
        return true;
    }
    if source_hidden && !source.contains(".InterpActor_") {
        return true;
    }
    if mesh.eq_ignore_ascii_case(HIDDEN_COLLISION_MESH) {
        if source_hidden {
            return true;
        }
        return !effective_materials
            .iter()
            .flatten()
            .any(|m| !is_collision_or_editor_material(m));
    }
    if mesh.eq_ignore_ascii_case(HIDDEN_VISUAL_MESH)
        || mesh.eq_ignore_ascii_case(HIDDEN_FLASH_MENU_BACKGROUND_MESH)
    {
        return true;
    }
    if mesh.eq_ignore_ascii_case(HIDDEN_CLOUD_MESH)
        && !effective_materials.is_empty()
        && effective_materials.iter().all(|slot| {
            slot.as_deref().is_some_and(|m| {
                let s = strip_package_prefix(m);
                HIDDEN_CLOUD_MATERIALS
                    .iter()
                    .any(|c| s.eq_ignore_ascii_case(c))
            })
        })
    {
        return true;
    }
    if mesh.eq_ignore_ascii_case(HIDDEN_TRANSITION_MESH)
        && !effective_materials.is_empty()
        && effective_materials.iter().all(|slot| {
            slot.as_deref().is_some_and(|m| {
                strip_package_prefix(m).eq_ignore_ascii_case(HIDDEN_TRANSITION_MATERIAL)
            })
        })
    {
        return true;
    }
    // Catch any remaining placement surfaced exclusively with Mat_Collision / EditorOnly helper materials.
    let mut assigned = effective_materials.iter().flatten().peekable();
    if assigned.peek().is_some() && assigned.all(|m| is_collision_or_editor_material(m)) {
        return true;
    }
    false
}

/// Sanctuary unassigned-section companion/same-mesh material approximations (`tools/prepare_level.py`
/// `apply_section_material_policies`; UNVERIFIED host visual approximations).
fn fallback_unassigned_section_material<'a>(
    scene: &'a Scene,
    mesh: &str,
    slot: usize,
    effective: &'a [Option<String>],
) -> Option<&'a str> {
    let short = strip_package_prefix(mesh);
    if short.eq_ignore_ascii_case("Env_Sanctuary.Meshes.SancBuild1_Trim") && slot == 1 {
        let slot0 = effective.first().and_then(|m| m.as_deref())?;
        if strip_package_prefix(slot0)
            .eq_ignore_ascii_case("Prop_SancBuildings.Material.Mati_SancBuild1a_04")
            && scene.materials.contains_key(slot0)
        {
            return Some(slot0);
        }
    }
    if short.eq_ignore_ascii_case("Prop_RolandsResistance.Mesh.ResistanceBanner_03") && slot == 1 {
        let companion = "Prop_RolandsResistance.Materials.Mati_ResistanceBanners_Static";
        if let Some((key, _)) = scene
            .materials
            .iter()
            .find(|(k, _)| strip_package_prefix(k).eq_ignore_ascii_case(companion))
        {
            return Some(key.as_str());
        }
    }
    None
}

/// The channel a texture parameter feeds (`prepare_level.py` `channel_for_parameter`): its name folded, looked up in
/// `CHANNELS`, then `ALIASES`.
pub fn channel_for_parameter(name: &str) -> Option<Channel> {
    let folded = name.to_lowercase();
    CHANNEL_NAMES
        .iter()
        .find(|(n, _)| *n == folded)
        .map(|&(_, c)| c)
}

/// `prepare_level.py` `parameter_priority`: a direct channel override over a shared master default.
pub fn parameter_priority(name: &str) -> i32 {
    match name.to_lowercase().as_str() {
        "p_diffuse" | "diffuse" | "p_normal" | "normal" | "p_emissive" | "emissive"
        | "p_specular" | "specular" => 100,
        "diffuse_a" | "diffuse_b" | "diffuse_c" | "p_diffuse_a" | "p_diffuse_b"
        | "p_diffuse_c" | "p_dif" | "dif" | "p_diff" | "diff" | "ad_diff" | "tex_diff"
        | "p_nrm" | "nrm" | "p_norm" | "norm" | "normalmap" | "p_normalmap" | "normal_map"
        | "normal_a" | "normal_b" | "p_normal_a" | "p_normal_b" | "tex_nrm" | "tex_norm"
        | "p_emis" | "emis" | "emissive_gp" | "emissivemap" | "p_emissivemap"
        | "emissive_map" | "tex_emissive" | "tex_emis" | "tex_spec" | "p_spec" | "spec"
        | "p_specularmap" | "specularmap" | "specular_map" | "p_specular_map" => 90,
        "p_snowdiffuse" => 50,
        _ => 80,
    }
}

/// A placeholder texture the tool never prefers over a real one (`prepare_level.py`, `'common_textures.stub.'`).
fn is_stub(texture: &str) -> bool {
    texture.to_lowercase().contains("common_textures.stub.")
}

/// A texture a material names under a channel parameter, with what the tool ranks it by.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DiffuseCandidate {
    /// The texture's object path (a key of [`Scene::textures`]).
    pub path: String,
    /// [`parameter_priority`] of its parameter.
    pub priority: i32,
    /// A `Common_Textures.Stub` texture.
    pub stub: bool,
}

/// The candidates of `material` for `channel` in the tool's order (module documentation): its named texture
/// parameters as the tool's dict holds them, the deepest parent first and a nearer level replacing a name in place,
/// then those whose name maps to `channel`.
pub fn channel_candidates(material: &SceneMaterial, channel: Channel) -> Vec<DiffuseCandidate> {
    let mut entries: Vec<_> = material
        .textures
        .iter()
        .filter(|t| t.parameter.is_some())
        .collect();
    entries.sort_by_key(|t| std::cmp::Reverse(t.depth));
    let mut parameters: Vec<(String, &str)> = Vec::new();
    for t in entries {
        let Some(name) = t.parameter.as_deref() else {
            continue;
        };
        if channel_for_parameter(name).is_none() {
            continue;
        }
        let folded = name.to_lowercase();
        match parameters.iter_mut().find(|(n, _)| *n == folded) {
            Some(slot) => slot.1 = t.path.as_str(),
            None => parameters.push((folded, t.path.as_str())),
        }
    }
    parameters
        .into_iter()
        .filter(|(name, _)| channel_for_parameter(name) == Some(channel))
        .map(|(name, texture)| DiffuseCandidate {
            path: texture.to_string(),
            priority: parameter_priority(&name),
            stub: is_stub(texture),
        })
        .collect()
}

/// The diffuse candidates of `material` in the tool's order.
pub fn diffuse_candidates(material: &SceneMaterial) -> Vec<DiffuseCandidate> {
    channel_candidates(material, Channel::Diffuse)
}

/// The normal-map candidates of `material` in the tool's order.
pub fn normal_candidates(material: &SceneMaterial) -> Vec<DiffuseCandidate> {
    channel_candidates(material, Channel::Normal)
}

/// The emissive-map candidates of `material` in the tool's order.
pub fn emissive_candidates(material: &SceneMaterial) -> Vec<DiffuseCandidate> {
    channel_candidates(material, Channel::Emissive)
}

/// The specular-map candidates of `material` in the tool's order.
pub fn specular_candidates(material: &SceneMaterial) -> Vec<DiffuseCandidate> {
    channel_candidates(material, Channel::Specular)
}

/// The tool's channel loop over `candidates`, skipping those `usable` refuses (a texture that does not decode): the
/// first candidate, replaced by a later one that is not a stub where the current one is, or by one of the same
/// stubness and higher priority.
pub fn pick_from<'a>(
    candidates: &'a [DiffuseCandidate],
    usable: &dyn Fn(&str) -> bool,
) -> Option<&'a DiffuseCandidate> {
    let mut picked: Option<&DiffuseCandidate> = None;
    for c in candidates.iter().filter(|c| usable(&c.path)) {
        let replace = match picked {
            None => true,
            Some(current) => {
                (current.stub && !c.stub)
                    || (current.stub == c.stub && c.priority > current.priority)
            }
        };
        if replace {
            picked = Some(c);
        }
    }
    picked
}

/// The diffuse texture of `material` by the tool's parameter rule, every candidate taken as decodable, or `None`.
pub fn pick_diffuse(material: &SceneMaterial) -> Option<String> {
    pick_from(&diffuse_candidates(material), &|_| true).map(|c| c.path.clone())
}

/// One vertex as the renderer uploads it: position in uu, the packed normal unpacked, the first UV set, and the
/// light-map UV set (the first set too when the mesh is built without one).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Vertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    pub uv: [f32; 2],
    pub lightmap_uv: [f32; 2],
}

/// Bytes per uploaded vertex: 14 floats (`position[3]`, `normal[3]`, `uv[2]`, `lightmap_uv[2]`,
/// `tangent[4]` where `.xyz` is unit local-space UV-aligned `TangentX` and `.w` is binormal
/// handedness `+1.0` / `-1.0`).
pub const VERTEX_BYTES: usize = 56;

/// Smooth branchless Duff/Frisvad orthonormal tangent for unit normal `n` (zero discontinuity at
/// `abs(n.z) > 0.99`, guaranteed perpendicular to `n`).
pub fn smooth_fallback_tangent(normal: [f32; 3]) -> [f32; 4] {
    let nx = f64::from(if normal[0].is_finite() { normal[0] } else { 0.0 });
    let ny = f64::from(if normal[1].is_finite() { normal[1] } else { 0.0 });
    let nz = f64::from(if normal[2].is_finite() { normal[2] } else { 1.0 });
    let len = sqrt_f64(nx * nx + ny * ny + nz * nz);
    let (ux, uy, uz) = if len > 1e-8 {
        (nx / len, ny / len, nz / len)
    } else {
        (0.0, 0.0, 1.0)
    };
    let sign = if uz >= 0.0 { 1.0 } else { -1.0 };
    let a = -1.0 / (sign + uz);
    let b = ux * uy * a;
    let tx = 1.0 + sign * ux * ux * a;
    let ty = sign * b;
    let tz = -sign * ux;
    let tlen = sqrt_f64(tx * tx + ty * ty + tz * tz);
    if tlen > 1e-8 {
        [(tx / tlen) as f32, (ty / tlen) as f32, (tz / tlen) as f32, 1.0]
    } else {
        [1.0, 0.0, 0.0, 1.0]
    }
}

/// Computes true UV-aligned per-vertex local-space tangents (`[tx, ty, tz, handedness]`) from
/// indexed triangles `(vertices, indices)` via area-weighted UV gradients and Gram-Schmidt
/// orthogonalization against each vertex normal, falling back smoothly via
/// [`smooth_fallback_tangent`] on degenerate/unmapped UVs.
pub fn compute_mesh_vertex_tangents(vertices: &[Vertex], indices: &[u32]) -> Vec<[f32; 4]> {
    let n_verts = vertices.len();
    let mut t_acc = vec![[0.0f64; 3]; n_verts];
    let mut b_acc = vec![[0.0f64; 3]; n_verts];

    for tri in indices.chunks_exact(3) {
        let (i0, i1, i2) = (tri[0] as usize, tri[1] as usize, tri[2] as usize);
        if i0 >= n_verts || i1 >= n_verts || i2 >= n_verts {
            continue;
        }
        let v0 = &vertices[i0];
        let v1 = &vertices[i1];
        let v2 = &vertices[i2];
        let dp1 = [
            f64::from(v1.position[0]) - f64::from(v0.position[0]),
            f64::from(v1.position[1]) - f64::from(v0.position[1]),
            f64::from(v1.position[2]) - f64::from(v0.position[2]),
        ];
        let dp2 = [
            f64::from(v2.position[0]) - f64::from(v0.position[0]),
            f64::from(v2.position[1]) - f64::from(v0.position[1]),
            f64::from(v2.position[2]) - f64::from(v0.position[2]),
        ];
        let du1 = f64::from(v1.uv[0]) - f64::from(v0.uv[0]);
        let dv1 = f64::from(v1.uv[1]) - f64::from(v0.uv[1]);
        let du2 = f64::from(v2.uv[0]) - f64::from(v0.uv[0]);
        let dv2 = f64::from(v2.uv[1]) - f64::from(v0.uv[1]);
        let det = du1 * dv2 - du2 * dv1;
        if !det.is_finite() || det.abs() <= 1e-12 {
            continue;
        }
        let s = if det > 0.0 { 1.0 } else { -1.0 };
        let tf = [
            (dp1[0] * dv2 - dp2[0] * dv1) * s,
            (dp1[1] * dv2 - dp2[1] * dv1) * s,
            (dp1[2] * dv2 - dp2[2] * dv1) * s,
        ];
        let bf = [
            (dp2[0] * du1 - dp1[0] * du2) * s,
            (dp2[1] * du1 - dp1[1] * du2) * s,
            (dp2[2] * du1 - dp1[2] * du2) * s,
        ];
        if !tf.iter().chain(&bf).all(|v| v.is_finite()) {
            continue;
        }
        for idx in [i0, i1, i2] {
            for k in 0..3 {
                t_acc[idx][k] += tf[k];
                b_acc[idx][k] += bf[k];
            }
        }
    }

    let mut out = Vec::with_capacity(n_verts);
    for (i, v) in vertices.iter().enumerate() {
        let nx = f64::from(if v.normal[0].is_finite() { v.normal[0] } else { 0.0 });
        let ny = f64::from(if v.normal[1].is_finite() { v.normal[1] } else { 0.0 });
        let nz = f64::from(if v.normal[2].is_finite() { v.normal[2] } else { 1.0 });
        let nlen = sqrt_f64(nx * nx + ny * ny + nz * nz);
        let (ux, uy, uz) = if nlen > 1e-8 {
            (nx / nlen, ny / nlen, nz / nlen)
        } else {
            (0.0, 0.0, 1.0)
        };
        let ta = t_acc[i];
        let dot_nt = ux * ta[0] + uy * ta[1] + uz * ta[2];
        let ox = ta[0] - ux * dot_nt;
        let oy = ta[1] - uy * dot_nt;
        let oz = ta[2] - uz * dot_nt;
        let olen = sqrt_f64(ox * ox + oy * oy + oz * oz);
        if olen > 1e-8 && olen.is_finite() {
            let tx = ox / olen;
            let ty = oy / olen;
            let tz = oz / olen;
            let cx = uy * tz - uz * ty;
            let cy = uz * tx - ux * tz;
            let cz = ux * ty - uy * tx;
            let ba = b_acc[i];
            let w = if (cx * ba[0] + cy * ba[1] + cz * ba[2]) < 0.0 {
                -1.0f32
            } else {
                1.0f32
            };
            out.push([tx as f32, ty as f32, tz as f32, w]);
        } else {
            out.push(smooth_fallback_tangent(v.normal));
        }
    }
    out
}

/// A section's index range in its mesh's index buffer.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SectionRange {
    pub first_index: u32,
    pub index_count: u32,
}

/// A mesh's LOD 0 as the renderer uploads it.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct MeshData {
    /// The mesh's object path (a key of [`Scene::meshes`]).
    pub path: String,
    pub vertices: Vec<Vertex>,
    pub indices: Vec<u32>,
    /// By section slot.
    pub sections: Vec<SectionRange>,
    /// Every vertex has the light-map UV set asked for ([`MeshData::from_lod_with`]).
    pub lightmap_uvs: bool,
}

impl MeshData {
    /// LOD 0 of a decoded mesh. `None` for an LOD with no vertex, an index past the vertices, or a section's range
    /// past the index buffer (`ow-assets` checks these already; this keeps the renderer from trusting it blindly).
    pub fn from_lod(path: &str, lod: &MeshLod) -> Option<MeshData> {
        Self::from_lod_with(path, lod, 0)
    }

    /// [`MeshData::from_lod`] with UV set `lightmap_set` as the light-map UVs (the first set where a vertex lacks it,
    /// and then [`MeshData::lightmap_uvs`] is false).
    pub fn from_lod_with(path: &str, lod: &MeshLod, lightmap_set: usize) -> Option<MeshData> {
        if lod.vertices.is_empty()
            || lod
                .indices
                .iter()
                .any(|&i| i as usize >= lod.vertices.len())
        {
            return None;
        }
        let vertices = lod
            .vertices
            .iter()
            .map(|v| {
                let uv = v.uvs.first().copied().unwrap_or([0.0, 0.0]);
                Vertex {
                    position: v.position,
                    normal: v.normal,
                    uv,
                    lightmap_uv: v.uvs.get(lightmap_set).copied().unwrap_or(uv),
                }
            })
            .collect();
        let lightmap_uvs = lod.vertices.iter().all(|v| v.uvs.len() > lightmap_set);
        let mut sections = Vec::with_capacity(lod.sections.len());
        for s in &lod.sections {
            let count = s.face_count.checked_mul(3)?;
            let end = s.first_index.checked_add(count)?;
            if end as usize > lod.indices.len() {
                return None;
            }
            sections.push(SectionRange {
                first_index: s.first_index,
                index_count: count,
            });
        }
        Some(MeshData {
            path: path.to_string(),
            vertices,
            indices: lod.indices.clone(),
            sections,
            lightmap_uvs,
        })
    }

    /// The vertices as the vertex buffer holds them: position, normal, UV, light-map UV, and
    /// UV-aligned tangent (`[tx, ty, tz, handedness]`), little-endian `f32`s.
    pub fn vertex_bytes(&self) -> Vec<u8> {
        let tangents = compute_mesh_vertex_tangents(&self.vertices, &self.indices);
        let mut out = Vec::with_capacity(self.vertices.len() * VERTEX_BYTES);
        for (v, t) in self.vertices.iter().zip(&tangents) {
            for f in v
                .position
                .iter()
                .chain(&v.normal)
                .chain(&v.uv)
                .chain(&v.lightmap_uv)
                .chain(t.iter())
            {
                out.extend_from_slice(&f.to_le_bytes());
            }
        }
        out
    }

    /// The indices as the index buffer holds them: little-endian `u32`s.
    pub fn index_bytes(&self) -> Vec<u8> {
        self.indices.iter().flat_map(|i| i.to_le_bytes()).collect()
    }

    /// Local-space axis-aligned bounding box `(min, max)` over all finite vertex positions, ignoring non-finite
    /// vertices, or `None` if empty or no vertex position is finite.
    pub fn local_bounds(&self) -> Option<([f32; 3], [f32; 3])> {
        let mut min = [f32::INFINITY; 3];
        let mut max = [f32::NEG_INFINITY; 3];
        let mut any = false;
        for v in &self.vertices {
            if !v.position.iter().all(|c| c.is_finite()) {
                continue;
            }
            any = true;
            for k in 0..3 {
                min[k] = min[k].min(v.position[k]);
                max[k] = max[k].max(v.position[k]);
            }
        }
        if any && min.iter().all(|c| c.is_finite()) && max.iter().all(|c| c.is_finite()) {
            Some((min, max))
        } else {
            None
        }
    }
}

/// Transforms a local-space AABB `(min, max)` through a 4x4 affine engine matrix `world` by transforming all 8
/// corners and returning their enclosing world-space AABB, or `None` if any input or transformed coordinate is
/// non-finite.
pub fn transform_aabb(
    local: ([f32; 3], [f32; 3]),
    world: &Mat4,
) -> Option<([f32; 3], [f32; 3])> {
    if !is_valid_aabb(local) || !world.is_finite() {
        return None;
    }
    let (lmin, lmax) = local;
    let mut wmin = [f32::INFINITY; 3];
    let mut wmax = [f32::NEG_INFINITY; 3];
    for &x in &[lmin[0], lmax[0]] {
        for &y in &[lmin[1], lmax[1]] {
            for &z in &[lmin[2], lmax[2]] {
                let p = world.apply([x, y, z, 1.0]);
                if !p[0].is_finite() || !p[1].is_finite() || !p[2].is_finite() {
                    return None;
                }
                for k in 0..3 {
                    wmin[k] = wmin[k].min(p[k]);
                    wmax[k] = wmax[k].max(p[k]);
                }
            }
        }
    }
    if wmin.iter().all(|c| c.is_finite()) && wmax.iter().all(|c| c.is_finite()) {
        Some((wmin, wmax))
    } else {
        None
    }
}

/// Returns the component-wise union of two finite AABBs.
pub fn union_aabb(a: ([f32; 3], [f32; 3]), b: ([f32; 3], [f32; 3])) -> ([f32; 3], [f32; 3]) {
    (
        [a.0[0].min(b.0[0]), a.0[1].min(b.0[1]), a.0[2].min(b.0[2])],
        [a.1[0].max(b.1[0]), a.1[1].max(b.1[1]), a.1[2].max(b.1[2])],
    )
}

/// Returns `true` when an AABB `(min, max)` has strictly finite coordinates with `min[k] <= max[k]`
/// on every axis (`UNVERIFIED` host bounds guard).
pub fn is_valid_aabb(bounds: ([f32; 3], [f32; 3])) -> bool {
    let (lo, hi) = bounds;
    (0..3).all(|k| lo[k].is_finite() && hi[k].is_finite() && lo[k] <= hi[k])
}

/// Component-wise union of two AABBs that returns `None` if either input is non-finite or inverted
/// (`UNVERIFIED` host bounds guard).
pub fn union_aabb_finite(
    a: ([f32; 3], [f32; 3]),
    b: ([f32; 3], [f32; 3]),
) -> Option<([f32; 3], [f32; 3])> {
    if !is_valid_aabb(a) || !is_valid_aabb(b) {
        return None;
    }
    let u = union_aabb(a, b);
    is_valid_aabb(u).then_some(u)
}

/// Axis-aligned-derived bounding sphere for distance/frustum culling checks with strict finiteness
/// guards (`UNVERIFIED` host culling helper).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BoundingSphere {
    pub center: [f32; 3],
    pub radius: f32,
}

impl BoundingSphere {
    /// Builds a finite bounding sphere enclosing `bounds`, or `None` if `bounds` is non-finite,
    /// inverted (`min > max`), or overflows `f32` (`UNVERIFIED` host culling helper).
    pub fn from_aabb(bounds: ([f32; 3], [f32; 3])) -> Option<Self> {
        if !is_valid_aabb(bounds) {
            return None;
        }
        let (lo, hi) = bounds;
        let cx = (f64::from(lo[0]) + f64::from(hi[0])) * 0.5;
        let cy = (f64::from(lo[1]) + f64::from(hi[1])) * 0.5;
        let cz = (f64::from(lo[2]) + f64::from(hi[2])) * 0.5;
        let hx = (f64::from(hi[0]) - f64::from(lo[0])) * 0.5;
        let hy = (f64::from(hi[1]) - f64::from(lo[1])) * 0.5;
        let hz = (f64::from(hi[2]) - f64::from(lo[2])) * 0.5;
        let r = sqrt_f64(hx * hx + hy * hy + hz * hz);
        let sphere = Self {
            center: [cx as f32, cy as f32, cz as f32],
            radius: r as f32,
        };
        sphere.is_valid().then_some(sphere)
    }

    /// Returns `true` when `center` is strictly finite and `radius` is finite and `>= 0.0`.
    pub fn is_valid(&self) -> bool {
        self.center.iter().all(|c| c.is_finite()) && self.radius.is_finite() && self.radius >= 0.0
    }

    /// Euclidean center distance from `point` in `f64`, rounded to `f32`, or `None` if invalid.
    pub fn distance_to_point(&self, point: [f32; 3]) -> Option<f32> {
        if !self.is_valid() || !point.iter().all(|c| c.is_finite()) {
            return None;
        }
        let dx = f64::from(self.center[0]) - f64::from(point[0]);
        let dy = f64::from(self.center[1]) - f64::from(point[1]);
        let dz = f64::from(self.center[2]) - f64::from(point[2]);
        let d = sqrt_f64(dx * dx + dy * dy + dz * dz) as f32;
        d.is_finite().then_some(d)
    }

    /// Returns `true` when the sphere surface lies within `max_distance` of `point`. Non-finite
    /// spheres, points, or distances (and negative `max_distance`) return `false` conservatively.
    pub fn is_within_distance(&self, point: [f32; 3], max_distance: f32) -> bool {
        if !max_distance.is_finite() || max_distance < 0.0 {
            return false;
        }
        let Some(dist) = self.distance_to_point(point) else {
            return false;
        };
        (dist - self.radius) <= max_distance
    }
}

/// Computes the enclosing world-space AABB for a slice of `instances` of a mesh with `local` bounds, or `None`
/// if `local` is `None`, `instances` is empty, or any instance transform produces a non-finite corner.
pub fn instances_world_bounds(
    local: Option<([f32; 3], [f32; 3])>,
    instances: &[Instance],
) -> Option<([f32; 3], [f32; 3])> {
    let local = local?;
    let mut acc: Option<([f32; 3], [f32; 3])> = None;
    for inst in instances {
        let b = transform_aabb(local, &inst.world)?;
        acc = Some(match acc {
            Some(prev) => union_aabb(prev, b),
            None => b,
        });
    }
    acc
}

/// What one instanced draw shares.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BatchKey {
    /// Index into [`DrawPlan::meshes`].
    pub mesh: u32,
    /// The section slot.
    pub section: u32,
    /// Index into [`DrawPlan::slots`] (the section's material); `None` draws untextured, opaque and lit.
    pub material: Option<u32>,
    /// Index into [`DrawPlan::lightings`]; `None` for instances with no light map or shadow map applied.
    pub lighting: Option<u32>,
    pub two_sided: bool,
    /// Drawn with the other front face ([`Affine::mirrors`]).
    pub mirrored: bool,
}

/// The normal matrix of a transform, for column vectors: the inverse transpose of its 3x3, in the engine's
/// column-major order, as three columns. With the transform's rows (the engine matrix's columns) `a`, `b`, `c`, the
/// inverse transpose is `[b x c, c x a, a x b] / det`; dividing by the determinant's sign only keeps the direction
/// (the shader normalises), and a flattened transform (determinant 0) keeps its cross products. Computed in `f64` and
/// rounded to `f32` once.
pub fn normal_matrix(affine: &Affine) -> [[f32; 3]; 3] {
    if !affine.rows.iter().flatten().all(|v| v.is_finite()) {
        return [[0.0; 3]; 3];
    }
    let cross = |u: [f64; 3], v: [f64; 3]| {
        [
            u[1] * v[2] - u[2] * v[1],
            u[2] * v[0] - u[0] * v[2],
            u[0] * v[1] - u[1] * v[0],
        ]
    };
    let [a, b, c] = affine.rows;
    let sign = if affine.determinant() < 0.0 {
        -1.0
    } else {
        1.0
    };
    [cross(b, c), cross(c, a), cross(a, b)].map(|col| {
        col.map(|v| {
            let out = (v * sign) as f32;
            if out.is_finite() { out } else { 0.0 }
        })
    })
}

/// Returns `true` when the upper-left 3x3 scale/basis block of a column-major engine matrix is
/// non-finite, has any near-zero axis column (`len^2 <= 1e-12`), or has near-zero determinant
/// (`|det| <= 1e-12`; `UNVERIFIED` host transform guard).
pub fn is_scale_matrix_degenerate(cols: &[[f32; 4]; 4]) -> bool {
    for c in 0..3 {
        if !(0..3).all(|r| cols[c][r].is_finite()) {
            return true;
        }
        let len_sq = f64::from(cols[c][0]) * f64::from(cols[c][0])
            + f64::from(cols[c][1]) * f64::from(cols[c][1])
            + f64::from(cols[c][2]) * f64::from(cols[c][2]);
        if !len_sq.is_finite() || len_sq <= 1e-12 {
            return true;
        }
    }
    let a = [
        f64::from(cols[0][0]),
        f64::from(cols[0][1]),
        f64::from(cols[0][2]),
    ];
    let b = [
        f64::from(cols[1][0]),
        f64::from(cols[1][1]),
        f64::from(cols[1][2]),
    ];
    let c = [
        f64::from(cols[2][0]),
        f64::from(cols[2][1]),
        f64::from(cols[2][2]),
    ];
    let det = a[0] * (b[1] * c[2] - b[2] * c[1])
        - a[1] * (b[0] * c[2] - b[2] * c[0])
        + a[2] * (b[0] * c[1] - b[1] * c[0]);
    !det.is_finite() || det.abs() <= 1e-12
}

/// Finite-guarded variant of [`normal_matrix`] that falls back to the 3x3 identity matrix when
/// `affine` is non-finite or all three cofactor columns collapse to zero (`UNVERIFIED` host guard).
pub fn sanitize_normal_matrix(affine: &Affine) -> [[f32; 3]; 3] {
    if !affine.rows.iter().flatten().all(|v| v.is_finite()) {
        return [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    }
    let m = normal_matrix(affine);
    let all_finite = m.iter().flatten().all(|v| v.is_finite());
    let any_nonzero = m.iter().flatten().any(|&v| v.abs() > 1e-12);
    if all_finite && any_nonzero {
        m
    } else {
        [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]
    }
}

/// How an instance's light map is applied ([`InstanceLight::mode`]).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LightMode {
    /// No light map: the scene's sky term.
    #[default]
    None,
    /// The batch's per-vertex samples.
    Vertex,
    /// The batch's atlas textures.
    Texture,
}

/// How an instance's shadow map is read ([`InstanceLight::shadow`]).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ShadowMode {
    /// None: the sun is unshadowed.
    #[default]
    None,
    /// The texel is the light's visibility.
    Factor,
    /// The texel is a distance field, thresholded at one half (UNVERIFIED reading).
    DistanceField,
    /// Dominant directional sun/moon light is fully occluded (`visible = 0.0`, from `IrrelevantLights`).
    Occluded,
    /// Per-vertex dominant-sun `ShadowMap1D` visibility samples (`FShadowVertexBufferPolicy`).
    Vertex,
}

/// An instance's baked lighting (module documentation).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct InstanceLight {
    pub mode: LightMode,
    /// The light map's atlas rectangle: UV scale then bias.
    pub lightmap_rect: [f32; 4],
    /// The scales of coefficients 0 and 1.
    pub scales: [[f32; 3]; 2],
    pub shadow: ShadowMode,
    /// The shadow map's atlas rectangle: UV scale then bias.
    pub shadow_rect: [f32; 4],
}

/// One drawn placement of a batch: its world matrix and its normal matrix ([`normal_matrix`]), and its baked
/// lighting.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Instance {
    pub world: Mat4,
    pub normal: [[f32; 3]; 3],
    pub light: InstanceLight,
}

impl Instance {
    pub fn new(affine: &Affine) -> Instance {
        Instance {
            world: affine.to_engine(),
            normal: normal_matrix(affine),
            light: InstanceLight::default(),
        }
    }
}

/// What identifies a texture lighting slot: its coefficient 0 and 1 atlases and its shadow atlas.
type LightingKey = (Option<String>, Option<String>, Option<String>);

/// The lighting textures, samples, or per-instance override vertex colours a batch binds: coefficient 0 and 1
/// atlases (keys of [`SceneLighting::textures`]), the shadow atlas, a per-vertex light map's samples, and optional
/// per-instance `[B, G, R, A]` override vertex colours.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Default)]
pub struct LightingSlot {
    pub textures: [Option<String>; 2],
    pub shadow: Option<String>,
    /// One sample per LOD 0 vertex of the batch's mesh.
    pub samples: Option<Vec<[u8; SAMPLE_BYTES]>>,
    /// Per-instance artist-painted vertex colours (`[B, G, R, A]`), one per LOD 0 vertex of the batch's mesh
    /// (UNVERIFIED rendering combine).
    pub override_colors: Option<Vec<[u8; 4]>>,
    /// Per-vertex dominant-sun `ShadowMap1D` visibility samples (`0.0..=1.0`), one per LOD 0 vertex of the
    /// batch's mesh (`FShadowVertexBufferPolicy`; `basepass_fog_sky_spec.md` §1.5).
    pub shadow_1d: Option<Vec<f32>>,
}

/// One instanced draw: a mesh section and its placements, in placement order.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct Batch {
    pub key: BatchKey,
    pub instances: Vec<Instance>,
    /// World-space AABB `(min, max)` enclosing all transformed instances of this batch's mesh, or `None` when
    /// uncullable (sky batches, batches containing dynamic placements, empty meshes, or non-finite coordinates).
    pub bounds: Option<([f32; 3], [f32; 3])>,
}

impl Batch {
    /// Creates a batch with explicit `bounds` (`None` marks it uncullable).
    pub fn new(
        key: BatchKey,
        instances: Vec<Instance>,
        bounds: Option<([f32; 3], [f32; 3])>,
    ) -> Batch {
        Batch {
            key,
            instances,
            bounds,
        }
    }
}

/// What [`DrawPlan::build`] counted.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PlanStats {
    pub placements: usize,
    /// Skipped because their owning sublevel was listed in `excluded_levels` (e.g. `Sanctuary_Outer` for landed
    /// Sanctuary; `docs/decisions/2026-09/2026-09-25-01-landed-walk-excludes-sanctuary-outer.md`).
    pub excluded_level: usize,
    /// Hidden by their serialized flags.
    pub hidden: usize,
    /// Not hidden by serialized flags, but excluded as a visual helper (`hidden_visual_mesh`: `Blocking_Cube`,
    /// `CollisionCube`, `BoxLrg` blocking volumes, cloud/transition helper planes, and collision/editor-only material
    /// placements; collision stays independent in `ow-assets::scene`).
    pub hidden_helpers: usize,
    /// Not hidden, but their mesh did not decode.
    pub no_mesh: usize,
    /// Not hidden, but the boundary refused their transform.
    pub bad_transform: usize,
    /// Drawn.
    pub drawn: usize,
    /// Drawn with a mirroring transform.
    pub mirrored: usize,
    /// Section instances over all batches.
    pub instances: usize,
    /// Sections with no triangles, skipped.
    pub empty_sections: usize,
    /// Section instances drawn untextured because the section has no material (no override, no section material).
    pub untextured_no_material: usize,
    /// Untextured because the section's material is not in [`Scene::materials`].
    pub untextured_unknown_material: usize,
    /// Untextured because the material has no diffuse: by parameter, and (with a library) by the fallback rules, as
    /// a constant colour or as the sky.
    pub untextured_no_diffuse: usize,
    /// Textured by a fallback rule of the library (unnamed sample, cooked `_Dif`, sole cooked texture).
    pub fallback_textured: usize,
    /// Drawn with an unconnected input's constant colour.
    pub constant_coloured: usize,
    /// Section instances by blend mode (the sky dome counted under `sky_instances` instead).
    pub by_blend: [usize; 5],
    /// Section instances of the sky dome's material.
    pub sky_instances: usize,
    /// Section instances of a blended material (translucent, additive or modulate) with neither a diffuse nor a
    /// constant, not batched: what they blend is the stripped graph's, and drawn with grey a translucent one covered
    /// Sanctuary's water decals in white, an additive one would lay a grey veil and a modulate one darken by about
    /// half. Counted under `untextured_no_diffuse` and `by_blend` too.
    pub blended_skipped: usize,
    /// Drawn placements lit by a texture light map, by a per-vertex one, and with a shadow map (lane H9).
    pub lit_texture: usize,
    pub lit_vertex: usize,
    pub shadowed: usize,
    /// Drawn placements whose light map was not applied: the mesh lacks the light-map UV set (or its set was not
    /// read: `LightingCensus::uv_set_unread`), or the per-vertex samples do not match the mesh's vertex count.
    pub lightmap_no_uvs: usize,
    pub lightmap_vertex_mismatch: usize,
    /// Texture light maps with a third coefficient texture, which the renderer does not bind (none on Sanctuary).
    pub third_coefficient: usize,
    /// Drawn placements whose shadow map was not applied because the mesh lacks the light-map UV set (review r1 of
    /// PR #365).
    pub shadow_no_uvs: usize,
    /// Drawn placements whose dominant directional sun/moon light is fully occluded via `IrrelevantLights`.
    pub sun_occluded: usize,
    /// Allowlisted decals skipped in populated scenes because no valid opaque backing surface existed
    /// within projection tolerance (prevents floating mid-air quads; `UNVERIFIED` host policy).
    pub decals_skipped_unbacked: usize,
    /// Map-wide opaque/masked instanced batches split into multiple spatial sub-batches for tighter
    /// frustum culling (`UNVERIFIED` host policy).
    pub spatial_split_batches: usize,
    /// Section instances dropped because either [`MAX_INSTANCES_PER_BATCH`] or
    /// [`MAX_TOTAL_PLAN_INSTANCES`] was reached (`UNVERIFIED` host safety cap).
    pub capped_instances: usize,
}

impl PlanStats {
    /// The section instances of `blend`.
    pub fn blend_count(&self, blend: Blend) -> usize {
        self.by_blend[blend_index(blend)]
    }
}

/// The place of `blend` in [`PlanStats::by_blend`].
fn blend_index(blend: Blend) -> usize {
    match blend {
        Blend::Opaque => 0,
        Blend::Masked => 1,
        Blend::Translucent => 2,
        Blend::Additive => 3,
        Blend::Modulate => 4,
    }
}

/// Extended compiled BL2 material parameters carried on [`MaterialSlot::extra`] for
/// Cooked `Texture2D` sampling flags propagated into [`Sm3MaterialData`] so the SM3 runtime uses
/// real `Texture2D.{SRGB, AddressX, AddressY}` instead of guessing from parameter substrings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Sm3TextureFlags {
    pub srgb: bool,
    pub address_u: crate::material::TexAddressMode,
    pub address_v: crate::material::TexAddressMode,
}

impl Default for Sm3TextureFlags {
    fn default() -> Self {
        Self {
            srgb: true,
            address_u: crate::material::TexAddressMode::Wrap,
            address_v: crate::material::TexAddressMode::Wrap,
        }
    }
}

/// Cooked material GUIDs, texture/scalar/vector parameter overrides, and static permutation metadata
/// exported from [`MaterialLibrary`] onto [`MaterialSlot`] for runtime SM3->WGSL shader binding
/// (Lane SM3-LIVE-1; `UNVERIFIED` against live `Borderlands2.exe`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Sm3MaterialData {
    pub material_id: Option<[u8; 16]>,
    pub base_material_id: Option<[u8; 16]>,
    pub base_path: Option<String>,
    pub cooked_textures: Vec<Option<String>>,
    pub named_textures: Vec<(String, String)>,
    pub scalars: Vec<(String, f32)>,
    pub vectors: Vec<(String, [f32; 4])>,
    pub static_switches: Vec<(String, bool)>,
    pub static_component_masks: Vec<(String, crate::material::StaticComponentMask)>,
    /// Cooked `Texture2D.{SRGB, AddressX, AddressY}` flags keyed by texture path.
    pub texture_flags: Vec<(String, Sm3TextureFlags)>,
    /// Cooked `Engine.TextureCube` resolved face paths (`[PosX, NegX, PosY, NegY, PosZ, NegZ]`)
    /// and `SRGB` flag keyed by cube texture path.
    pub cube_faces: Vec<(String, ([String; 6], bool))>,
}

/// Optional extended compiled BL2 master-material and decal shader metadata carried on
/// [`MaterialSlot`] only for slots that need it (`Master_World` 3-zone `sw_Colorize`,
/// `Master_Rocks`, `Master_IglooWalls`, `DecalMaterialSpec`, and `Sm3MaterialData`;
/// live-frame parity `UNVERIFIED`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct MaterialSlotExtra {
    pub master_world_colorize: Option<crate::material::MasterWorldColorizeParams>,
    pub master_rocks: Option<crate::material::MasterRocksParams>,
    pub master_igloo_walls: Option<crate::material::MasterIglooWallsParams>,
    pub decal_spec: Option<DecalMaterialSpec>,
    pub is_decal: bool,
    pub sm3: Option<Box<Sm3MaterialData>>,
}

/// How a section's material is drawn (module documentation).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct MaterialSlot {
    /// The material's object path.
    pub path: String,
    /// The diffuse candidates in the tool's order; empty draws untextured.
    pub diffuse: Vec<DiffuseCandidate>,
    /// An unconnected input's constant or vector-parameter colour, drawn instead of a texture when `diffuse` is empty.
    pub constant: Option<[f32; 3]>,
    pub blend: Blend,
    pub unlit: bool,
    /// The opacity mask clip value of a masked material.
    pub clip: f32,
    /// The sky dome's inputs: drawn first, unlit, behind everything.
    pub sky: Option<SkyInputs>,
    /// Normal-map candidates (`Channel::Normal` parameters, inspected fallback, and cooked `_Nrm`/`_Norm` fallbacks).
    pub normal_candidates: Vec<DiffuseCandidate>,
    /// Emissive-map candidates (`Channel::Emissive` parameters, inspected fallback, and cooked `_Emis`/`_Emi` fallbacks).
    pub emissive_candidates: Vec<DiffuseCandidate>,
    /// Specular-map candidates (`Channel::Specular` parameters and cooked `_Spec`/`_SPC`/`_S` fallbacks; UNVERIFIED).
    pub specular_candidates: Vec<DiffuseCandidate>,
    /// Linear RGB diffuse tint multiplier (default `[1.0, 1.0, 1.0]`; UNVERIFIED host approximation).
    pub diffuse_tint: [f32; 3],
    /// Linear RGB emissive colour / multiplier (default `[0.0, 0.0, 0.0]`; UNVERIFIED host approximation).
    pub emissive_color: [f32; 3],
    /// Linear RGB specular colour (from `p_SpecColor_SpecPow` / `SpecularColor`, or dielectric default; UNVERIFIED).
    pub specular_color: [f32; 3],
    /// Blinn-Phong specular exponent clamped to `[4.0, 128.0]` (default `24.0`; UNVERIFIED).
    pub specular_power: f32,
    /// World-up snow top-coating `[linear_r, linear_g, linear_b, coverage]` (`coverage == 0.0` disables; UNVERIFIED).
    pub snow_overlay: [f32; 4],
    /// Optional extended compiled BL2 master-material / decal shader metadata (`None` for ordinary slots).
    pub extra: Option<Box<MaterialSlotExtra>>,
}

impl MaterialSlot {
    /// The slot of `material` at `path`, read with `library` when given.
    fn new(
        path: &str,
        material: &SceneMaterial,
        library: Option<&MaterialLibrary>,
    ) -> MaterialSlot {
        let named = diffuse_candidates(material);
        let named_normal = normal_candidates(material);
        let named_emissive = emissive_candidates(material);
        let named_specular = specular_candidates(material);
        let has_named_spec = named_specular.iter().any(|c| !c.stub);
        let info = library.and_then(|l| l.materials.get(path));
        let mut slot = MaterialSlot {
            path: path.to_string(),
            diffuse: named,
            constant: None,
            blend: Blend::Opaque,
            unlit: false,
            clip: DEFAULT_CLIP,
            sky: None,
            normal_candidates: named_normal,
            emissive_candidates: named_emissive,
            specular_candidates: named_specular,
            diffuse_tint: [1.0, 1.0, 1.0],
            emissive_color: [0.0, 0.0, 0.0],
            specular_color: if has_named_spec {
                DEFAULT_MAPPED_SPECULAR_COLOR
            } else {
                DEFAULT_DIELECTRIC_SPECULAR_COLOR
            },
            specular_power: DEFAULT_SPECULAR_POWER,
            snow_overlay: [0.0, 0.0, 0.0, 0.0],
            extra: None,
        };
        if let Some(info) = info {
            let is_cutout_foliage = crate::material::is_cutout_foliage_material(path, info);
            slot.blend = if is_cutout_foliage {
                Blend::Masked
            } else {
                info.blend
            };
            slot.unlit = info.unlit();
            slot.clip = crate::material::sanitize_opacity_mask_clip(info.opacity_mask_clip);
            slot.sky = info.sky.clone();
            slot.diffuse_tint = info.diffuse_tint;
            slot.emissive_color = info.emissive_color;
            slot.specular_color = info.specular_color;
            let sm3_data = (info.sm3_material_id.is_some() || info.sm3_base_material_id.is_some())
                .then(|| {
                    Box::new(Sm3MaterialData {
                        material_id: info.sm3_material_id,
                        base_material_id: info.sm3_base_material_id,
                        base_path: info.base.clone(),
                        cooked_textures: if !info.sm3_cooked_textures.is_empty() {
                            info.sm3_cooked_textures.clone()
                        } else {
                            info.cooked_textures.iter().cloned().map(Some).collect()
                        },
                        named_textures: info.named_textures.clone(),
                        scalars: info.scalars.clone(),
                        vectors: info.vectors.clone(),
                        static_switches: info.static_switches.clone(),
                        static_component_masks: info.static_component_masks.clone(),
                        texture_flags: info.sm3_texture_flags.clone(),
                        cube_faces: info.sm3_cube_faces.clone(),
                    })
                });
            if info.master_world_colorize.is_some()
                || info.master_rocks.is_some()
                || info.master_igloo_walls.is_some()
                || sm3_data.is_some()
            {
                slot.extra = Some(Box::new(MaterialSlotExtra {
                    master_world_colorize: info.master_world_colorize.clone(),
                    master_rocks: info.master_rocks.clone(),
                    master_igloo_walls: info.master_igloo_walls.clone(),
                    decal_spec: None,
                    is_decal: false,
                    sm3: sm3_data,
                }));
            }
            slot.specular_power = if info.is_master_world_vertex_paint_enabled()
                && !info.unlit()
                && matches!(info.blend, Blend::Opaque | Blend::Masked)
            {
                crate::material::pack_master_world_vcolor_specular_power(info.specular_power)
            } else {
                info.specular_power
            };
            slot.snow_overlay = info.snow_overlay;
            for nrm in &info.normal_candidates {
                if !slot.normal_candidates.iter().any(|c| c.path == *nrm) {
                    slot.normal_candidates.push(DiffuseCandidate {
                        path: nrm.clone(),
                        priority: 0,
                        stub: is_stub(nrm),
                    });
                }
            }
            for emis in &info.emissive_candidates {
                if !slot.emissive_candidates.iter().any(|c| c.path == *emis) {
                    slot.emissive_candidates.push(DiffuseCandidate {
                        path: emis.clone(),
                        priority: 0,
                        stub: is_stub(emis),
                    });
                }
            }
            for spec in &info.specular_candidates {
                if !slot.specular_candidates.iter().any(|c| c.path == *spec) {
                    slot.specular_candidates.push(DiffuseCandidate {
                        path: spec.clone(),
                        priority: 0,
                        stub: is_stub(spec),
                    });
                }
            }
            if crate::material::is_disabled_aurora(info) {
                slot.diffuse.clear();
                slot.constant = None;
            } else if let DiffuseSource::RegularFallback(t) = &info.diffuse {
                slot.diffuse = vec![DiffuseCandidate {
                    path: t.clone(),
                    priority: 100,
                    stub: is_stub(t),
                }];
            } else if slot.diffuse.is_empty() {
                if let Some(t) = info.diffuse.texture() {
                    slot.diffuse.push(DiffuseCandidate {
                        path: t.to_string(),
                        priority: 0,
                        stub: is_stub(t),
                    });
                } else if let Some(c) = info.diffuse.constant_color() {
                    slot.constant = Some(c);
                } else if matches!(info.blend, Blend::Opaque | Blend::Masked)
                    && info.diffuse_tint != [1.0, 1.0, 1.0]
                {
                    slot.constant = Some(info.diffuse_tint);
                }
            }
            // Keep `SkyboxMountainSnow_Dif` attached as a secondary diffuse candidate on `Mat_MountainDistant`
            // so `render.rs` can bind both rock (`SkyboxMountain_Dif`) and snow (`SkyboxMountainSnow_Dif`) layers.
            if crate::material::is_mountain_distant_slot(path)
                && let Some(snow_tex) = info.cooked_textures.iter().find(|t| {
                    strip_package_prefix(t)
                        .eq_ignore_ascii_case(crate::material::MAT_MOUNTAIN_SNOW_TEXTURE)
                })
                && !slot.diffuse.iter().any(|c| c.path == *snow_tex)
            {
                slot.diffuse.push(DiffuseCandidate {
                    path: snow_tex.clone(),
                    priority: -10,
                    stub: is_stub(snow_tex),
                });
            }
        }
        slot
    }
}

/// Returns `true` when `slot` is an untextured `BLEND_Translucent` `Mat_Fogsheet` instance
/// carrying a real compiled SM3 shader (`sm3_material_id` or `sm3_base_material_id`) and
/// positive `Opacity` (e.g. `Common_Meshes.FogSheets.Mati_FogsheetShadowThick` inside `Glacial_P`
/// Bullymong dens). These stay alive into `SceneRenderer` via `untextured_twa` ->
/// `TwaBatchAction::KeepSm3Only` so BL2's compiled depth-biased fogsheet shader renders them with
/// `ALPHA_BLENDING` (and prunes cleanly if SM3 fails to bind; **UNVERIFIED** host visual policy).
pub(crate) fn is_sm3_translucent_fogsheet_slot(slot: &MaterialSlot) -> bool {
    if slot.blend != Blend::Translucent {
        return false;
    }
    let Some(sm3) = slot.extra.as_deref().and_then(|e| e.sm3.as_deref()) else {
        return false;
    };
    if sm3.material_id.is_none() && sm3.base_material_id.is_none() {
        return false;
    }
    let is_fogsheet = sm3
        .base_path
        .as_deref()
        .map(strip_package_prefix)
        .is_some_and(|b| b.eq_ignore_ascii_case(crate::material::FOGSHEET_MASTER))
        || strip_package_prefix(&slot.path)
            .eq_ignore_ascii_case(crate::material::FOGSHEET_MASTER);
    if !is_fogsheet {
        return false;
    }
    sm3.scalars
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("Opacity"))
        .is_none_or(|(_, v)| v.is_finite() && *v > 0.0)
}

/// Sorts blended instances `(batch, instance, origin)` back-to-front (farthest from `eye` first, ties in
/// `(batch, instance)` order) into caller-owned `scratch` with zero per-frame heap allocation (`UNVERIFIED`
/// host hot-path optimization).
pub fn back_to_front_into(
    items: &[(usize, u32, [f32; 3])],
    eye: [f32; 3],
    scratch: &mut Vec<(f64, usize, u32)>,
) {
    scratch.clear();
    scratch.reserve(items.len().saturating_sub(scratch.capacity()));
    let eye_finite = eye.iter().all(|c| c.is_finite());
    for &(b, i, o) in items {
        let dist_sq = if eye_finite && o.iter().all(|c| c.is_finite()) {
            let d = [0, 1, 2].map(|k| f64::from(o[k]) - f64::from(eye[k]));
            let s = d[0] * d[0] + d[1] * d[1] + d[2] * d[2];
            if s.is_finite() { s } else { -1.0 }
        } else {
            -1.0
        };
        scratch.push((dist_sq, b, i));
    }
    scratch.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)).then(a.2.cmp(&b.2)));
}

/// The order blended instances are drawn in: farthest from `eye` first (by each instance's origin), ties in
/// `(batch, instance)` order. `items` are `(batch, instance, origin)`; the result keeps `(batch, instance)`.
pub fn back_to_front(items: &[(usize, u32, [f32; 3])], eye: [f32; 3]) -> Vec<(usize, u32)> {
    let mut keyed: Vec<(f64, usize, u32)> = Vec::with_capacity(items.len());
    back_to_front_into(items, eye, &mut keyed);
    keyed.into_iter().map(|(_, b, i)| (b, i)).collect()
}

/// Owner classes whose rendered instance transforms may be updated dynamically at runtime without reallocating
/// GPU buffers (doors/movers and interactive objects; **UNVERIFIED** host policy).
pub fn is_dynamic_owner_class(owner_class: &str) -> bool {
    matches!(
        owner_class,
        "Engine.InterpActor" | "WillowGame.WillowInteractiveObject"
    )
}

/// The normal matrix of a transform from its column-major 4x4 engine matrix (`Mat4::cols`), delegating to
/// [`normal_matrix`] so dynamic transform updates match initial uploads bit-for-bit.
pub fn normal_matrix_from_cols(cols: &[[f32; 4]; 4]) -> [[f32; 3]; 3] {
    let affine = Affine {
        rows: [
            [f64::from(cols[0][0]), f64::from(cols[0][1]), f64::from(cols[0][2])],
            [f64::from(cols[1][0]), f64::from(cols[1][1]), f64::from(cols[1][2])],
            [f64::from(cols[2][0]), f64::from(cols[2][1]), f64::from(cols[2][2])],
        ],
        translation: [
            f64::from(cols[3][0]),
            f64::from(cols[3][1]),
            f64::from(cols[3][2]),
        ],
    };
    normal_matrix(&affine)
}

/// One section-instance slot inside [`DrawPlan::batches`] belonging to a dynamic-capable placement.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DynamicInstanceRef {
    /// Index into [`DrawPlan::batches`].
    pub batch: usize,
    /// Instance index inside `batches[batch].instances`.
    pub instance: usize,
}

/// Everything the renderer needs from a scene.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct DrawPlan {
    pub meshes: Vec<MeshData>,
    /// The materials the batches use, first-use order.
    pub slots: Vec<MaterialSlot>,
    /// The lighting the batches bind, first-use order.
    pub lightings: Vec<LightingSlot>,
    /// Sorted by render-state order `(two_sided, mirrored, blend, material, lighting, mesh, section)`.
    pub batches: Vec<Batch>,
    /// Instance locations for dynamic-capable placements (`Engine.InterpActor` and
    /// `WillowGame.WillowInteractiveObject`), keyed by placement [`ExportKey`].
    pub dynamic_placements: DetMap<ExportKey, Vec<DynamicInstanceRef>>,
    pub stats: PlanStats,
}

/// The world transform of a placement pose (module documentation), or `None` where the boundary refuses it.
pub fn world_affine(pose: &Pose) -> Option<Affine> {
    match *pose {
        Pose::Attached { actor, component } => {
            let c = frame::Placement::new(
                component.translation,
                component.rotation,
                component.scale,
                component.scale3d,
            );
            let a = frame::Placement::new(
                actor.location,
                actor.rotation,
                actor.draw_scale,
                actor.draw_scale3d,
            );
            frame::component_to_world(&c, &a)
        }
        Pose::Collection {
            matrix,
            scale3d,
            scale,
            ..
        } => {
            let plane = |i: usize| [matrix[i], matrix[i + 1], matrix[i + 2], matrix[i + 3]];
            let m = Ue3Matrix {
                x_plane: plane(0),
                y_plane: plane(4),
                z_plane: plane(8),
                w_plane: plane(12),
            };
            // The boundary multiplies each row by an f32 scale; the product of Scale3D and scale is kept in f64 here,
            // as the tool keeps it, and applied to the unscaled rows.
            let mut affine = Affine::from_ue3_matrix(&m, [1.0, 1.0, 1.0])?;
            for (row, s) in affine.rows.iter_mut().zip(scale3d) {
                let k = f64::from(s) * f64::from(scale);
                for cell in row.iter_mut() {
                    *cell *= k;
                }
            }
            affine.is_finite().then_some(affine)
        }
    }
}

/// Deterministic draw-batch health, bounds, transform, and budget telemetry summary computed from a
/// [`DrawPlan`] without mutating it or panicking on malformed indices/floats (`UNVERIFIED` host
/// diagnostic helper).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DrawBatchBudgetSummary {
    pub total_batches: usize,
    pub total_instances: usize,
    pub bounded_batches: usize,
    pub uncullable_batches: usize,
    pub non_finite_bound_batches: usize,
    pub invalid_sphere_batches: usize,
    pub degenerate_scale_instances: usize,
    pub non_finite_transform_instances: usize,
    pub invalid_mesh_ref_batches: usize,
    pub invalid_material_ref_batches: usize,
    pub invalid_lighting_ref_batches: usize,
    pub max_instances_per_batch: usize,
    pub spatial_split_cap_violations: usize,
    pub opaque_batches: usize,
    pub masked_batches: usize,
    pub translucent_batches: usize,
    pub additive_batches: usize,
    pub modulate_batches: usize,
    pub sky_batches: usize,
    pub total_triangles: u64,
}

impl DrawBatchBudgetSummary {
    /// Returns `true` when all batch bounds, bounding spheres, transforms, resource indices, and
    /// spatial split sub-batch counts are valid and free of NaN/Inf/degenerate-scale anomalies.
    pub fn is_healthy(&self) -> bool {
        self.non_finite_bound_batches == 0
            && self.invalid_sphere_batches == 0
            && self.degenerate_scale_instances == 0
            && self.non_finite_transform_instances == 0
            && self.invalid_mesh_ref_batches == 0
            && self.invalid_material_ref_batches == 0
            && self.invalid_lighting_ref_batches == 0
            && self.spatial_split_cap_violations == 0
    }
}

/// Computes a deterministic [`DrawBatchBudgetSummary`] across all batches in `plan` using strictly
/// checked lookups and finite bounding-sphere / scale-matrix validation (`UNVERIFIED`).
pub fn summarize_draw_batch_budget(plan: &DrawPlan) -> DrawBatchBudgetSummary {
    let mut summary = DrawBatchBudgetSummary::default();
    let mut key_sub_batch_counts: DetMap<BatchKey, usize> = DetMap::new();

    for batch in &plan.batches {
        summary.total_batches += 1;
        let inst_count = batch.instances.len();
        summary.total_instances = summary.total_instances.saturating_add(inst_count);
        summary.max_instances_per_batch = summary.max_instances_per_batch.max(inst_count);
        *key_sub_batch_counts.entry(batch.key).or_insert(0) += 1;

        match batch.bounds {
            Some(bounds) => {
                summary.bounded_batches += 1;
                if !is_valid_aabb(bounds) {
                    summary.non_finite_bound_batches += 1;
                    summary.invalid_sphere_batches += 1;
                } else if BoundingSphere::from_aabb(bounds).is_none() {
                    summary.invalid_sphere_batches += 1;
                }
            }
            None => summary.uncullable_batches += 1,
        }

        let mesh_opt = plan.meshes.get(batch.key.mesh as usize);
        let section_opt = mesh_opt.and_then(|m| m.sections.get(batch.key.section as usize));
        if section_opt.is_none() {
            summary.invalid_mesh_ref_batches += 1;
        } else if let Some(sec) = section_opt {
            let tris_per_inst = u64::from(sec.index_count / 3);
            summary.total_triangles = summary
                .total_triangles
                .saturating_add(tris_per_inst.saturating_mul(inst_count as u64));
        }

        let slot_opt = match batch.key.material {
            Some(mat_idx) => match plan.slots.get(mat_idx as usize) {
                Some(s) => Some(s),
                None => {
                    summary.invalid_material_ref_batches += 1;
                    None
                }
            },
            None => None,
        };
        if let Some(light_idx) = batch.key.lighting
            && plan.lightings.get(light_idx as usize).is_none()
        {
            summary.invalid_lighting_ref_batches += 1;
        }

        match slot_opt {
            Some(s) if s.sky.is_some() => summary.sky_batches += 1,
            Some(s) => match s.blend {
                Blend::Opaque => summary.opaque_batches += 1,
                Blend::Masked => summary.masked_batches += 1,
                Blend::Translucent => summary.translucent_batches += 1,
                Blend::Additive => summary.additive_batches += 1,
                Blend::Modulate => summary.modulate_batches += 1,
            },
            None => summary.opaque_batches += 1,
        }

        for inst in &batch.instances {
            if !inst.world.is_finite() || !inst.normal.iter().flatten().all(|v| v.is_finite()) {
                summary.non_finite_transform_instances += 1;
            }
            if is_scale_matrix_degenerate(&inst.world.cols) {
                summary.degenerate_scale_instances += 1;
            }
        }
    }

    for count in key_sub_batch_counts.into_values() {
        if count > SPATIAL_CLUSTER_MAX_SUB_BATCHES {
            summary.spatial_split_cap_violations += 1;
        }
    }
    summary
}

impl DrawPlan {
    /// Returns a deterministic [`DrawBatchBudgetSummary`] for this plan (`UNVERIFIED`).
    pub fn batch_budget_summary(&self) -> DrawBatchBudgetSummary {
        summarize_draw_batch_budget(self)
    }

    /// The plan for every placement of `scene` that is not hidden, its materials by named diffuse only (stage 2).
    pub fn build(scene: &Scene) -> DrawPlan {
        Self::build_with(scene, None)
    }

    /// The plan with each material read through `library` when given (module documentation).
    pub fn build_with(scene: &Scene, library: Option<&MaterialLibrary>) -> DrawPlan {
        Self::build_lit(scene, library, None)
    }

    /// [`DrawPlan::build_with`], with the baked lighting of `lighting` when given (module documentation).
    pub fn build_lit(
        scene: &Scene,
        library: Option<&MaterialLibrary>,
        lighting: Option<&SceneLighting>,
    ) -> DrawPlan {
        Self::build_lit_excluding(scene, library, lighting, &[])
    }

    /// [`DrawPlan::build_lit`], skipping any placement whose owning sublevel matches an entry in `excluded_levels`
    /// (ASCII case-insensitive, e.g. `Sanctuary_Outer` for landed Sanctuary rendering).
    pub fn build_lit_excluding(
        scene: &Scene,
        library: Option<&MaterialLibrary>,
        lighting: Option<&SceneLighting>,
        excluded_levels: &[String],
    ) -> DrawPlan {
        let mut stats = PlanStats::default();
        let mut lightings: Vec<LightingSlot> = Vec::new();
        let mut lighting_ids: DetMap<LightingKey, u32> = DetMap::new();
        let mut base_vc_lighting_ids: DetMap<(LightingKey, u32), u32> = DetMap::new();
        let mut meshes: Vec<MeshData> = Vec::new();
        let mut mesh_base_colors: Vec<Option<Vec<[u8; 4]>>> = Vec::new();
        let mut mesh_ids: DetMap<String, Option<u32>> = DetMap::new();
        let mut slots: Vec<MaterialSlot> = Vec::new();
        let mut slot_ids: DetMap<String, u32> = DetMap::new();
        let mut batches: DetMap<BatchKey, Vec<Instance>> = DetMap::new();
        let mut dynamic_entries: DetMap<ExportKey, Vec<(BatchKey, usize)>> = DetMap::new();
        let mut dynamic_batch_keys: DetSet<BatchKey> = DetSet::new();
        let door_attachment_keys = crate::doors::door_attachment_keys(scene);
        for (key, p) in scene.placements.iter() {
            stats.placements += 1;
            let level_name = scene.levels.get(key.level as usize).map(|l| l.name.as_str());
            if level_name.is_some_and(|name| {
                excluded_levels
                    .iter()
                    .any(|ex| ex.eq_ignore_ascii_case(name))
            }) {
                stats.excluded_level += 1;
                continue;
            }
            // Dynamic `Engine.InterpActor` placements hidden only by actor-level `bHidden = true` (not component
            // `HiddenGame` and not excluded by `hidden_visual_mesh`) retain a zero-scaled dynamic slot so Matinee
            // `Visibility` tracks can unhide them in place without reallocating GPU buffers (UNVERIFIED).
            let retain_hidden_interp = p.is_hidden()
                && p.owner_class == "Engine.InterpActor"
                && !p.hidden.hidden_game;
            if p.is_hidden() && !retain_hidden_interp {
                stats.hidden += 1;
                continue;
            }
            let effective = scene.effective_materials(p);
            if hidden_visual_mesh(&p.mesh, &effective, &p.path, level_name, p.is_hidden()) {
                if retain_hidden_interp {
                    stats.hidden += 1;
                } else {
                    stats.hidden_helpers += 1;
                }
                continue;
            }
            let mesh_id = match mesh_ids.get(&p.mesh) {
                Some(id) => *id,
                None => {
                    let id = match scene.meshes.get(p.mesh.as_str()).map(|m| &m.status) {
                        Some(MeshStatus::Decoded(asset)) => asset
                            .lods
                            .first()
                            .and_then(|lod| {
                                // A mesh whose light-map UV set was not read has none to apply.
                                let set = lighting.map(|l| l.uv_sets.get(p.mesh.as_str()).copied());
                                let mut data = MeshData::from_lod_with(
                                    &p.mesh,
                                    lod,
                                    set.flatten().unwrap_or(0),
                                )?;
                                if set == Some(None) {
                                    data.lightmap_uvs = false;
                                }
                                let base_vc = lod
                                    .vertices
                                    .iter()
                                    .any(|v| v.has_color && v.color != [255, 255, 255, 255])
                                    .then(|| {
                                        lod.vertices
                                            .iter()
                                            .map(|v| {
                                                if v.has_color {
                                                    v.color
                                                } else {
                                                    [255, 255, 255, 255]
                                                }
                                            })
                                            .collect::<Vec<[u8; 4]>>()
                                    });
                                Some((data, base_vc))
                            })
                            .map(|(data, base_vc)| {
                                meshes.push(data);
                                mesh_base_colors.push(base_vc);
                                u32::try_from(meshes.len() - 1).unwrap_or(u32::MAX)
                            }),
                        _ => None,
                    };
                    mesh_ids.insert(p.mesh.clone(), id);
                    id
                }
            };
            let Some(mesh_id) = mesh_id else {
                stats.no_mesh += 1;
                continue;
            };
            let Some(affine) = world_affine(&p.pose) else {
                stats.bad_transform += 1;
                continue;
            };
            stats.drawn += 1;
            let mirrored = affine.mirrors();
            stats.mirrored += usize::from(mirrored);
            let mut instance = Instance::new(&affine);
            if retain_hidden_interp {
                let o = instance.world.cols[3];
                instance.world = Mat4 {
                    cols: [
                        [0.0, 0.0, 0.0, 0.0],
                        [0.0, 0.0, 0.0, 0.0],
                        [0.0, 0.0, 0.0, 0.0],
                        [o[0], o[1], o[2], 1.0],
                    ],
                };
            }
            let Some(mesh) = meshes.get(mesh_id as usize) else {
                stats.no_mesh += 1;
                continue;
            };
            let sm1d_opt = lighting
                .and_then(|l| l.shadow_1d_for(key))
                .filter(|s| s.samples.len() == mesh.vertices.len());
            let lighting_id = match lighting.and_then(|l| l.components.get(key)) {
                Some(light) => {
                    let mut slot = LightingSlot::default();
                    match &light.light_map {
                        Some(LightMap::Texture {
                            textures,
                            scales,
                            uv_scale,
                            uv_bias,
                        }) if mesh.lightmap_uvs => {
                            slot.textures = [textures[0].clone(), textures[1].clone()];
                            stats.third_coefficient +=
                                usize::from(textures[COEFFICIENTS - 1].is_some());
                            instance.light.mode = LightMode::Texture;
                            instance.light.lightmap_rect =
                                [uv_scale[0], uv_scale[1], uv_bias[0], uv_bias[1]];
                            instance.light.scales = [scales[0], scales[1]];
                            stats.lit_texture += 1;
                        }
                        Some(LightMap::Vertex { samples, scales })
                            if samples.len() == mesh.vertices.len() =>
                        {
                            slot.samples = Some(samples.clone());
                            instance.light.mode = LightMode::Vertex;
                            instance.light.scales = [scales[0], scales[1]];
                            stats.lit_vertex += 1;
                        }
                        Some(LightMap::Texture { .. }) => stats.lightmap_no_uvs += 1,
                        Some(LightMap::Vertex { .. }) => stats.lightmap_vertex_mismatch += 1,
                        None => {}
                    }
                    if let Some(shadow) = light.shadow.as_ref().filter(|_| mesh.lightmap_uvs) {
                        slot.shadow = Some(shadow.texture.clone());
                        instance.light.shadow = if shadow.shadow_factor {
                            ShadowMode::Factor
                        } else {
                            ShadowMode::DistanceField
                        };
                        instance.light.shadow_rect = [
                            shadow.uv_scale[0],
                            shadow.uv_scale[1],
                            shadow.uv_bias[0],
                            shadow.uv_bias[1],
                        ];
                        stats.shadowed += 1;
                    } else if let Some(sm1d) = sm1d_opt {
                        slot.shadow_1d = Some(sm1d.samples.clone());
                        instance.light.shadow = ShadowMode::Vertex;
                        stats.shadowed += 1;
                    } else if light.shadow.is_some() {
                        stats.shadow_no_uvs += 1;
                    }
                    let mut has_component_override_colors = false;
                    let mut uses_mesh_base_colors = false;
                    let base_vc_opt = mesh_base_colors
                        .get(mesh_id as usize)
                        .and_then(Option::as_ref)
                        .filter(|c| c.len() == mesh.vertices.len());
                    if let Some(colors) = &light.override_colors
                        && colors.len() == mesh.vertices.len()
                    {
                        // Identity all-white override vertex colors are bit-identical to no vertex
                        // color override when the mesh has no non-white base colors; skipping them
                        // lets static placements share instanced draw batches (UNVERIFIED).
                        if base_vc_opt.is_none()
                            && colors.iter().all(|&c| c == [255, 255, 255, 255])
                        {
                            // Identity white — leave `slot.override_colors = None`.
                        } else if base_vc_opt.is_some_and(|bc| bc.as_slice() == colors.as_slice()) {
                            slot.override_colors = Some(colors.clone());
                            uses_mesh_base_colors = true;
                        } else {
                            slot.override_colors = Some(colors.clone());
                            has_component_override_colors = true;
                        }
                    } else if let Some(base_colors) = base_vc_opt {
                        slot.override_colors = Some(base_colors.clone());
                        uses_mesh_base_colors = true;
                    }
                    if slot == LightingSlot::default() {
                        None
                    } else if slot.samples.is_some()
                        || has_component_override_colors
                        || slot.shadow_1d.is_some()
                    {
                        // Per-vertex samples, ShadowMap1D, and per-instance override vertex colours belong
                        // to this component alone; keep any texture light map and shadow map on the same slot intact.
                        lightings.push(slot);
                        Some(u32::try_from(lightings.len() - 1).unwrap_or(u32::MAX))
                    } else {
                        let id = (
                            slot.textures[0].clone(),
                            slot.textures[1].clone(),
                            slot.shadow.clone(),
                        );
                        if uses_mesh_base_colors {
                            Some(*base_vc_lighting_ids.entry((id, mesh_id)).or_insert_with(|| {
                                lightings.push(slot);
                                u32::try_from(lightings.len() - 1).unwrap_or(u32::MAX)
                            }))
                        } else {
                            Some(*lighting_ids.entry(id).or_insert_with(|| {
                                lightings.push(slot);
                                u32::try_from(lightings.len() - 1).unwrap_or(u32::MAX)
                            }))
                        }
                    }
                }
                None => {
                    let base_colors = mesh_base_colors
                        .get(mesh_id as usize)
                        .and_then(Option::as_ref)
                        .filter(|c| c.len() == mesh.vertices.len());
                    if let Some(sm1d) = sm1d_opt {
                        let slot = LightingSlot {
                            shadow_1d: Some(sm1d.samples.clone()),
                            override_colors: base_colors.cloned(),
                            ..Default::default()
                        };
                        instance.light.shadow = ShadowMode::Vertex;
                        stats.shadowed += 1;
                        lightings.push(slot);
                        Some(u32::try_from(lightings.len() - 1).unwrap_or(u32::MAX))
                    } else if let Some(colors) = base_colors {
                        let id = ((None, None, None), mesh_id);
                        Some(*base_vc_lighting_ids.entry(id).or_insert_with(|| {
                            lightings.push(LightingSlot {
                                override_colors: Some(colors.clone()),
                                ..Default::default()
                            });
                            u32::try_from(lightings.len() - 1).unwrap_or(u32::MAX)
                        }))
                    } else {
                        None
                    }
                }
            };
            if matches!(instance.light.shadow, ShadowMode::None)
                && lighting.is_some_and(|l| l.is_sun_occluded(key))
            {
                instance.light.shadow = ShadowMode::Occluded;
                stats.sun_occluded += 1;
            }
            for (slot, range) in mesh.sections.iter().enumerate() {
                if range.index_count == 0 {
                    stats.empty_sections += 1;
                    continue;
                }
                let path = effective
                    .get(slot)
                    .and_then(|m| m.as_deref())
                    .or_else(|| {
                        fallback_unassigned_section_material(scene, &p.mesh, slot, &effective)
                    });
                let material = path.and_then(|m| scene.materials.get(m).map(|sm| (m, sm)));
                let index = material.map(|(m, sm)| {
                    *slot_ids.entry(m.to_string()).or_insert_with(|| {
                        slots.push(MaterialSlot::new(m, sm, library));
                        u32::try_from(slots.len() - 1).unwrap_or(u32::MAX)
                    })
                });
                let made = index.and_then(|i| slots.get(i as usize));
                match (path, made) {
                    (None, _) => stats.untextured_no_material += 1,
                    (Some(_), None) => stats.untextured_unknown_material += 1,
                    (Some(_), Some(m)) if m.sky.is_some() => {}
                    (Some(_), Some(m)) if m.constant.is_some() => stats.constant_coloured += 1,
                    (Some(_), Some(m)) if m.diffuse.is_empty() => stats.untextured_no_diffuse += 1,
                    (Some(p_mat), Some(m)) => {
                        let named =
                            material.is_some_and(|(_, sm)| !diffuse_candidates(sm).is_empty());
                        let replaced_regular = library
                            .and_then(|l| l.materials.get(p_mat))
                            .is_some_and(|i| matches!(i.diffuse, DiffuseSource::RegularFallback(_)));
                        if (replaced_regular || !named) && !m.diffuse.is_empty() {
                            stats.fallback_textured += 1;
                        }
                    }
                }
                match made {
                    Some(m) if m.sky.is_some() => stats.sky_instances += 1,
                    Some(m) => stats.by_blend[blend_index(m.blend)] += 1,
                    None => stats.by_blend[blend_index(Blend::Opaque)] += 1,
                }
                if made.is_some_and(|m| {
                    matches!(
                        m.blend,
                        Blend::Translucent | Blend::Additive | Blend::Modulate
                    ) && m.sky.is_none()
                        && m.constant.is_none()
                        && m.diffuse.is_empty()
                        && !is_sm3_translucent_fogsheet_slot(m)
                }) {
                    stats.blended_skipped += 1;
                    continue;
                }
                let two_sided = library
                    .and_then(|l| path.and_then(|m| l.materials.get(m).map(|i| (m, i))))
                    .and_then(|(m, i)| {
                        if crate::material::is_cutout_foliage_material(m, i) {
                            Some(true)
                        } else {
                            i.two_sided
                        }
                    })
                    .or_else(|| material.and_then(|(_, sm)| sm.two_sided))
                    .unwrap_or(true);
                let batch = BatchKey {
                    mesh: mesh_id,
                    section: u32::try_from(slot).unwrap_or(u32::MAX),
                    material: index,
                    lighting: lighting_id,
                    two_sided,
                    mirrored,
                };
                if stats.instances >= MAX_TOTAL_PLAN_INSTANCES {
                    stats.capped_instances += 1;
                    continue;
                }
                let list = batches.entry(batch).or_default();
                if list.len() >= MAX_INSTANCES_PER_BATCH {
                    stats.capped_instances += 1;
                    continue;
                }
                let instance_index = list.len();
                list.push(instance);
                if is_dynamic_owner_class(&p.owner_class) || door_attachment_keys.contains(key) {
                    dynamic_batch_keys.insert(batch);
                    dynamic_entries
                        .entry(*key)
                        .or_default()
                        .push((batch, instance_index));
                }
                stats.instances += 1;
            }
        }
        let mesh_bounds: Vec<Option<([f32; 3], [f32; 3])>> =
            meshes.iter().map(MeshData::local_bounds).collect();
        let mut batch_vec: Vec<Batch> = Vec::with_capacity(batches.len());
        for (key, instances) in batches {
            let slot = key.material.and_then(|m| slots.get(m as usize));
            let is_sky = slot.is_some_and(|s| s.sky.is_some());
            let is_dynamic = dynamic_batch_keys.contains(&key);
            let is_opaque_or_masked =
                slot.map_or(true, |s| matches!(s.blend, Blend::Opaque | Blend::Masked));
            if is_sky || is_dynamic {
                batch_vec.push(Batch {
                    key,
                    instances,
                    bounds: None,
                });
                continue;
            }
            let local = mesh_bounds.get(key.mesh as usize).copied().flatten();
            let bounds = instances_world_bounds(local, &instances);
            if is_opaque_or_masked
                && let (Some(local_aabb), Some(full_bounds)) = (local, bounds)
            {
                let clustered = split_wide_opaque_batch(key, instances, local_aabb, full_bounds);
                if clustered.len() > 1 {
                    stats.spatial_split_batches += 1;
                }
                batch_vec.extend(clustered);
            } else {
                batch_vec.push(Batch {
                    key,
                    instances,
                    bounds,
                });
            }
        }
        // Group batches by render-state hierarchy (pipeline sidedness/mirroring, blend mode, material slot,
        // lighting slot, mesh buffers, section) to minimize GPU state switches in the render pass. Rust's
        // stable sort preserves deterministic spatial cell order among sub-batches sharing a `BatchKey`.
        batch_vec.sort_by_key(|b| {
            let blend_rank = b
                .key
                .material
                .and_then(|m| slots.get(m as usize))
                .map_or(0usize, |s| blend_index(s.blend));
            (
                b.key.two_sided,
                b.key.mirrored,
                blend_rank,
                b.key.material,
                b.key.lighting,
                b.key.mesh,
                b.key.section,
            )
        });
        let mut batch_indices: DetMap<BatchKey, usize> = DetMap::new();
        for (idx, b) in batch_vec.iter().enumerate() {
            if dynamic_batch_keys.contains(&b.key) {
                batch_indices.insert(b.key, idx);
            }
        }
        let mut dynamic_placements: DetMap<ExportKey, Vec<DynamicInstanceRef>> = DetMap::new();
        for (export_key, refs) in dynamic_entries {
            let mapped: Vec<DynamicInstanceRef> = refs
                .into_iter()
                .filter_map(|(bk, instance)| {
                    batch_indices
                        .get(&bk)
                        .copied()
                        .map(|batch| DynamicInstanceRef { batch, instance })
                })
                .collect();
            if !mapped.is_empty() {
                dynamic_placements.insert(export_key, mapped);
            }
        }
        let mut plan = DrawPlan {
            meshes,
            slots,
            lightings,
            batches: batch_vec,
            dynamic_placements,
            stats,
        };
        if let Some(lib) = library
            && !lib.decals.is_empty()
        {
            append_decal_quads_with_specs(
                &mut plan,
                &lib.decals,
                Some(&lib.decal_specs),
                excluded_levels,
            );
        }
        plan
    }
}

/// Sanitizes decal UV tiling/offset parameters (`UNVERIFIED` host guard).
fn sanitize_decal_uv_params(tile_x: f32, tile_y: f32, offset_x: f32, offset_y: f32) -> (f32, f32, f32, f32) {
    let tx = if tile_x.is_finite() && tile_x.abs() > 1e-4 {
        tile_x
    } else {
        1.0
    };
    let ty = if tile_y.is_finite() && tile_y.abs() > 1e-4 {
        tile_y
    } else {
        1.0
    };
    let ox = if offset_x.is_finite() { offset_x } else { 0.0 };
    let oy = if offset_y.is_finite() { offset_y } else { 0.0 };
    (tx, ty, ox, oy)
}

/// Builds a unit decal quad mesh in local XY (`[-0.5, +0.5]^2`, normal `+Z`) with UV tiling/offset.
///
/// Local `+X` maps to screen-right (`+U`, left-to-right when viewed from outside the wall along `+Z`),
/// local `+Y` maps to screen-down (`+V`, top-to-bottom), and indices use CCW outward-facing winding
/// matching `FRONT_FACE = FrontFace::Ccw` (`UNVERIFIED` host projection rule).
fn build_decal_quad_mesh(
    name: &str,
    tile_x: f32,
    tile_y: f32,
    offset_x: f32,
    offset_y: f32,
) -> MeshData {
    let (tx, ty, ox, oy) = sanitize_decal_uv_params(tile_x, tile_y, offset_x, offset_y);
    let corners = [
        ([-0.5, -0.5, 0.0], [ox, oy]),
        ([0.5, -0.5, 0.0], [ox + tx, oy]),
        ([0.5, 0.5, 0.0], [ox + tx, oy + ty]),
        ([-0.5, 0.5, 0.0], [ox, oy + ty]),
    ];
    let vertices = corners
        .map(|(position, uv)| Vertex {
            position,
            normal: [0.0, 0.0, 1.0],
            uv,
            lightmap_uv: uv,
        })
        .to_vec();
    MeshData {
        path: name.to_string(),
        vertices,
        // CCW in screen space (local +X right, local +Y down -> NDC +x right, +y up) when viewed from +Z.
        indices: vec![0, 3, 2, 0, 2, 1],
        sections: vec![SectionRange {
            first_index: 0,
            index_count: 6,
        }],
        lightmap_uvs: false,
    }
}

/// Orthonormal world-space decal projector frame (`UNVERIFIED` host projection basis).
///
/// `n` points outward from the wall toward the viewer (`HitNormal`), `u` points screen-right
/// (`+U`, left-to-right), and `v` points screen-down (`+V`, top-to-bottom), so `(u × v) · n == +1`
/// (proper non-mirrored basis matching `mirrored: false`).
struct DecalBasis {
    center_raw: [f64; 3],
    u: [f64; 3],
    v: [f64; 3],
    n: [f64; 3],
    w: f64,
    h: f64,
}

fn dot3_f64(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross3_f64(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn norm3_f64(v: [f64; 3]) -> Option<[f64; 3]> {
    let l2 = dot3_f64(v, v);
    if !(l2.is_finite() && l2 > 1e-10) {
        return None;
    }
    let inv = 1.0 / sqrt_f64(l2);
    Some([v[0] * inv, v[1] * inv, v[2] * inv])
}

/// Resolves an un-mirrored, upright world-space [`DecalBasis`] from UE3 `DecalComponent` hit vectors
/// (`HitNormal` outward, `HitBinormal` up, `HitTangent = HitBinormal × HitNormal` screen-left in UE3's
/// left-handed Z-up frame; `UNVERIFIED` host projection rule).
fn build_decal_basis(decal: &DecalProjection) -> Option<DecalBasis> {
    if !is_allowlisted_decal_material(&decal.material) {
        return None;
    }
    if !(decal.width.is_finite()
        && decal.height.is_finite()
        && decal.width > 1e-2
        && decal.height > 1e-2
        && decal.width <= DECAL_MAX_DIMENSION_UU
        && decal.height <= DECAL_MAX_DIMENSION_UU)
    {
        return None;
    }
    if !decal.hit_location.iter().all(|v| v.is_finite())
        || !decal.hit_normal.iter().all(|v| v.is_finite())
        || !decal.hit_tangent.iter().all(|v| v.is_finite())
        || !decal.hit_binormal.iter().all(|v| v.is_finite())
    {
        return None;
    }

    let n = norm3_f64(decal.hit_normal.map(f64::from))?;
    // Project `HitBinormal` (wall-up in UE3) orthogonal to `HitNormal`; if missing/degenerate, derive
    // wall-up from `HitNormal × HitTangent` (matching UE3 `det(T, B, N) = +1`) or world +Z.
    let raw_b = decal.hit_binormal.map(f64::from);
    let b_dot_n = dot3_f64(raw_b, n);
    let b_proj = [
        raw_b[0] - n[0] * b_dot_n,
        raw_b[1] - n[1] * b_dot_n,
        raw_b[2] - n[2] * b_dot_n,
    ];
    let b_up = norm3_f64(b_proj)
        .or_else(|| {
            let raw_t = decal.hit_tangent.map(f64::from);
            let t_dot_n = dot3_f64(raw_t, n);
            let t_proj = [
                raw_t[0] - n[0] * t_dot_n,
                raw_t[1] - n[1] * t_dot_n,
                raw_t[2] - n[2] * t_dot_n,
            ];
            let t_unit = norm3_f64(t_proj)?;
            norm3_f64(cross3_f64(n, t_unit))
        })
        .or_else(|| {
            let world_up = if n[2].abs() > 0.9 {
                [1.0, 0.0, 0.0]
            } else {
                [0.0, 0.0, 1.0]
            };
            let d = dot3_f64(world_up, n);
            norm3_f64([
                world_up[0] - n[0] * d,
                world_up[1] - n[1] * d,
                world_up[2] - n[2] * d,
            ])
        })?;

    // In UE3's left-handed Z-up frame, standing outside the wall looking along `-n` with `b_up` up:
    //   screen-right (+U) = `n × b_up` (which equals `-HitTangent` for standard UE3 `HitTangent = B × N`),
    //   screen-down  (+V) = `-b_up`.
    // This guarantees `(u × v) · n = +1` (non-mirrored, upright left-to-right text).
    let mut u = norm3_f64(cross3_f64(n, b_up))?;
    let mut v = [-b_up[0], -b_up[1], -b_up[2]];

    if decal.decal_rotation_deg.is_finite() && decal.decal_rotation_deg.abs() > 1e-4 {
        // Positive `DecalRotation` rolls clockwise around the viewer's line of sight (`-n`),
        // tilting screen-right (+u) toward screen-down (+v) while keeping `(u × v) · n = +1`.
        let rad = f64::from(decal.decal_rotation_deg) * (std::f64::consts::PI / 180.0);
        let c = cos_f64(rad);
        let s = sin_f64(rad);
        let u_rot = [
            u[0] * c + v[0] * s,
            u[1] * c + v[1] * s,
            u[2] * c + v[2] * s,
        ];
        let v_rot = [
            -u[0] * s + v[0] * c,
            -u[1] * s + v[1] * c,
            -u[2] * s + v[2] * c,
        ];
        u = u_rot;
        v = v_rot;
    }

    Some(DecalBasis {
        center_raw: decal.hit_location.map(f64::from),
        u,
        v,
        n,
        w: f64::from(decal.width),
        h: f64::from(decal.height),
    })
}

/// Builds an orthonormal world-space [`Instance`] projecting `decal` onto its hit surface, shifted
/// forward by [`DECAL_SURFACE_BIAS_UU`] along `hit_normal` to prevent reverse-Z fighting (`UNVERIFIED`).
///
/// Refuses non-allowlisted decal materials (default-deny), non-finite coordinates, degenerate normals,
/// or out-of-bounds dimensions.
pub fn build_decal_quad_instance(decal: &DecalProjection) -> Option<Instance> {
    let basis = build_decal_basis(decal)?;
    let bias = f64::from(DECAL_SURFACE_BIAS_UU);
    let center = [
        basis.center_raw[0] + basis.n[0] * bias,
        basis.center_raw[1] + basis.n[1] * bias,
        basis.center_raw[2] + basis.n[2] * bias,
    ];
    let affine = Affine {
        rows: [
            [basis.u[0] * basis.w, basis.u[1] * basis.w, basis.u[2] * basis.w],
            [basis.v[0] * basis.h, basis.v[1] * basis.h, basis.v[2] * basis.h],
            basis.n,
        ],
        translation: center,
    };
    if !affine.is_finite() {
        return None;
    }
    Some(Instance::new(&affine))
}

fn aabb_overlaps(a: ([f32; 3], [f32; 3]), b: ([f32; 3], [f32; 3])) -> bool {
    a.0[0] <= b.1[0]
        && b.0[0] <= a.1[0]
        && a.0[1] <= b.1[1]
        && b.0[1] <= a.1[1]
        && a.0[2] <= b.1[2]
        && b.0[2] <= a.1[2]
}

/// Euclidean diagonal length of a world-space AABB `(min, max)` in `f64` using `ow_core::num::sqrt_f64`.
pub fn aabb_diagonal_f64(bounds: ([f32; 3], [f32; 3])) -> f64 {
    if !is_valid_aabb(bounds) {
        return 0.0;
    }
    let dx = f64::from(bounds.1[0]) - f64::from(bounds.0[0]);
    let dy = f64::from(bounds.1[1]) - f64::from(bounds.0[1]);
    let dz = f64::from(bounds.1[2]) - f64::from(bounds.0[2]);
    let d = sqrt_f64(dx * dx + dy * dy + dz * dz);
    if d.is_finite() { d } else { 0.0 }
}

fn spatial_cell_coord(v: f64, cell_size: f64) -> i32 {
    let q = (v / cell_size).floor();
    if !q.is_finite() {
        0
    } else if q <= -1_000_000.0 {
        -1_000_000
    } else if q >= 1_000_000.0 {
        1_000_000
    } else {
        q as i32
    }
}

/// Partitions a wide non-dynamic opaque/masked instanced batch (`instances.len() >= 8` and world AABB
/// diagonal `> 4096.0 uu`) into deterministic 3D coarse-grid spatial sub-batches so map-wide props
/// tighten their frustum-culling AABBs (`UNVERIFIED` host render-batching policy).
///
/// Uses a `BTreeMap<(i32, i32, i32), Vec<usize>>` for deterministic cell order, coalesces singleton
/// orphan cells into their closest 26-adjacent populated neighbor cell, and steps cell size up by
/// `1.5x` if needed to stay within `min(SPATIAL_CLUSTER_MAX_SUB_BATCHES, instances.len() / 2)`
/// sub-batches. Every instance's transform, normal matrix, and `InstanceLight` metadata is preserved
/// bit-for-bit, and every resulting sub-batch receives its exact recomputed world `Aabb`.
pub fn split_wide_opaque_batch(
    key: BatchKey,
    instances: Vec<Instance>,
    local_bounds: ([f32; 3], [f32; 3]),
    full_bounds: ([f32; 3], [f32; 3]),
) -> Vec<Batch> {
    if instances.is_empty() {
        return vec![Batch {
            key,
            instances,
            bounds: None,
        }];
    }
    if !is_valid_aabb(local_bounds) || !is_valid_aabb(full_bounds) {
        return vec![Batch {
            key,
            instances,
            bounds: is_valid_aabb(full_bounds).then_some(full_bounds),
        }];
    }
    if instances.len() < SPATIAL_CLUSTER_MIN_INSTANCES {
        return vec![Batch {
            key,
            instances,
            bounds: Some(full_bounds),
        }];
    }
    let diag = aabb_diagonal_f64(full_bounds);
    if !diag.is_finite() || diag <= SPATIAL_CLUSTER_MIN_DIAGONAL_UU {
        return vec![Batch {
            key,
            instances,
            bounds: Some(full_bounds),
        }];
    }

    let mut items: Vec<(Instance, ([f32; 3], [f32; 3]), [f64; 3])> =
        Vec::with_capacity(instances.len());
    for inst in &instances {
        let Some(ib) = transform_aabb(local_bounds, &inst.world) else {
            return vec![Batch {
                key,
                instances,
                bounds: Some(full_bounds),
            }];
        };
        let center = [
            (f64::from(ib.0[0]) + f64::from(ib.1[0])) * 0.5,
            (f64::from(ib.0[1]) + f64::from(ib.1[1])) * 0.5,
            (f64::from(ib.0[2]) + f64::from(ib.1[2])) * 0.5,
        ];
        items.push((*inst, ib, center));
    }

    let max_sub_batches = SPATIAL_CLUSTER_MAX_SUB_BATCHES
        .min(instances.len() / 2)
        .max(2);
    let mut cell_size = SPATIAL_CLUSTER_CELL_SIZE_UU;
    let mut chosen_cells: std::collections::BTreeMap<(i32, i32, i32), Vec<usize>> =
        std::collections::BTreeMap::new();

    for step in 0..8usize {
        let mut cells: std::collections::BTreeMap<(i32, i32, i32), Vec<usize>> =
            std::collections::BTreeMap::new();
        for (idx, &(_, _, center)) in items.iter().enumerate() {
            let cell = (
                spatial_cell_coord(center[0], cell_size),
                spatial_cell_coord(center[1], cell_size),
                spatial_cell_coord(center[2], cell_size),
            );
            cells.entry(cell).or_default().push(idx);
        }
        if cells.len() <= 1 {
            return vec![Batch {
                key,
                instances,
                bounds: Some(full_bounds),
            }];
        }

        // Coalesce singleton orphan cells into their closest 26-adjacent populated neighbor cell so
        // tiny edge stragglers do not spend an extra draw call while truly isolated distant instances
        // stay separated instead of stretching another cluster's AABB across the map.
        let singletons: Vec<(i32, i32, i32)> = cells
            .iter()
            .filter_map(|(&k, v)| (v.len() == 1).then_some(k))
            .collect();
        for sk in singletons {
            let Some(only_idx) = cells.get(&sk).and_then(|v| (v.len() == 1).then_some(v[0])) else {
                continue;
            };
            let Some(&(_, _, sc)) = items.get(only_idx) else {
                continue;
            };
            let mut best_neighbor: Option<(f64, (i32, i32, i32))> = None;
            for dx in -1..=1 {
                for dy in -1..=1 {
                    for dz in -1..=1 {
                        if dx == 0 && dy == 0 && dz == 0 {
                            continue;
                        }
                        let nk = (
                            sk.0.saturating_add(dx),
                            sk.1.saturating_add(dy),
                            sk.2.saturating_add(dz),
                        );
                        let Some(nlist) = cells.get(&nk) else {
                            continue;
                        };
                        if nlist.is_empty() {
                            continue;
                        }
                        let mut nc = [0.0f64; 3];
                        let mut valid_n = 0usize;
                        for &ni in nlist {
                            let Some(&(_, _, c)) = items.get(ni) else {
                                continue;
                            };
                            nc[0] += c[0];
                            nc[1] += c[1];
                            nc[2] += c[2];
                            valid_n += 1;
                        }
                        if valid_n == 0 {
                            continue;
                        }
                        let inv = 1.0 / (valid_n as f64);
                        nc[0] *= inv;
                        nc[1] *= inv;
                        nc[2] *= inv;
                        let d2 = (nc[0] - sc[0]) * (nc[0] - sc[0])
                            + (nc[1] - sc[1]) * (nc[1] - sc[1])
                            + (nc[2] - sc[2]) * (nc[2] - sc[2]);
                        let better = match best_neighbor {
                            None => true,
                            Some((best_d2, best_k)) => {
                                d2 < best_d2 - 1e-6
                                    || ((d2 - best_d2).abs() <= 1e-6 && nk < best_k)
                            }
                        };
                        if better {
                            best_neighbor = Some((d2, nk));
                        }
                    }
                }
            }
            if let Some((_, nk)) = best_neighbor {
                cells.remove(&sk);
                if let Some(target) = cells.get_mut(&nk) {
                    target.push(only_idx);
                }
            }
        }

        if cells.len() <= max_sub_batches || step == 7 {
            chosen_cells = cells;
            break;
        }
        cell_size *= 1.5;
    }

    // Strictly enforce `SPATIAL_CLUSTER_MAX_SUB_BATCHES` even on extreme world-span distributions:
    // deterministically merge the smallest excess cell into its nearest remaining cell centroid.
    while chosen_cells.len() > max_sub_batches {
        let Some((&merge_key, _)) = chosen_cells
            .iter()
            .min_by_key(|&(&k, v)| (v.len(), k))
        else {
            break;
        };
        let Some(merge_idxs) = chosen_cells.remove(&merge_key) else {
            break;
        };
        if merge_idxs.is_empty() {
            continue;
        }
        let centroid = |idxs: &[usize]| -> [f64; 3] {
            let mut sum = [0.0f64; 3];
            let mut n = 0usize;
            for &i in idxs {
                let Some(&(_, _, c)) = items.get(i) else {
                    continue;
                };
                sum[0] += c[0];
                sum[1] += c[1];
                sum[2] += c[2];
                n += 1;
            }
            if n == 0 {
                sum
            } else {
                let inv = 1.0 / (n as f64);
                [sum[0] * inv, sum[1] * inv, sum[2] * inv]
            }
        };
        let mc = centroid(&merge_idxs);
        let mut best_target: Option<(f64, (i32, i32, i32))> = None;
        for (&tk, tlist) in &chosen_cells {
            if tlist.is_empty() {
                continue;
            }
            let tc = centroid(tlist);
            let d2 = (tc[0] - mc[0]) * (tc[0] - mc[0])
                + (tc[1] - mc[1]) * (tc[1] - mc[1])
                + (tc[2] - mc[2]) * (tc[2] - mc[2]);
            let better = match best_target {
                None => true,
                Some((best_d2, best_k)) => {
                    d2 < best_d2 - 1e-6 || ((d2 - best_d2).abs() <= 1e-6 && tk < best_k)
                }
            };
            if better {
                best_target = Some((d2, tk));
            }
        }
        if let Some((_, tk)) = best_target
            && let Some(target) = chosen_cells.get_mut(&tk)
        {
            target.extend(merge_idxs);
        }
    }

    if chosen_cells.len() <= 1 {
        return vec![Batch {
            key,
            instances,
            bounds: Some(full_bounds),
        }];
    }

    let mut out = Vec::with_capacity(chosen_cells.len());
    for mut idxs in chosen_cells.into_values() {
        if idxs.is_empty() {
            continue;
        }
        idxs.sort_unstable();
        let mut sub_instances = Vec::with_capacity(idxs.len());
        let mut sub_bounds: Option<([f32; 3], [f32; 3])> = None;
        for idx in idxs {
            let Some(&(inst, ib, _)) = items.get(idx) else {
                continue;
            };
            sub_instances.push(inst);
            sub_bounds = Some(match sub_bounds {
                Some(prev) => union_aabb(prev, ib),
                None => ib,
            });
        }
        out.push(Batch {
            key,
            instances: sub_instances,
            bounds: sub_bounds,
        });
    }
    if out.is_empty() {
        vec![Batch {
            key,
            instances,
            bounds: Some(full_bounds),
        }]
    } else {
        out
    }
}

fn clip_poly_plane(
    src: &[[f64; 3]],
    dst: &mut Vec<[f64; 3]>,
    axis: usize,
    bound: f64,
    keep_ge: bool,
) {
    dst.clear();
    if src.len() < 3 || axis >= 3 || !bound.is_finite() {
        return;
    }
    let Some(mut prev) = src.last().copied() else {
        return;
    };
    let inside = |p: [f64; 3]| if keep_ge { p[axis] >= bound } else { p[axis] <= bound };
    let mut prev_in = inside(prev);
    for &curr in src {
        if !curr.iter().all(|v| v.is_finite()) {
            dst.clear();
            return;
        }
        let curr_in = inside(curr);
        if curr_in != prev_in {
            let denom = curr[axis] - prev[axis];
            if denom.is_finite() && denom.abs() > 1e-12 {
                let raw_t = (bound - prev[axis]) / denom;
                if raw_t.is_finite() {
                    let t = raw_t.clamp(0.0, 1.0);
                    let mut hit = [
                        prev[0] + (curr[0] - prev[0]) * t,
                        prev[1] + (curr[1] - prev[1]) * t,
                        prev[2] + (curr[2] - prev[2]) * t,
                    ];
                    hit[axis] = bound;
                    if hit.iter().all(|v| v.is_finite()) {
                        dst.push(hit);
                    }
                }
            }
        }
        if curr_in {
            dst.push(curr);
        }
        prev = curr;
        prev_in = curr_in;
    }
}

fn clip_poly_2d_halfspace(
    src: &[[f64; 2]],
    dst: &mut Vec<[f64; 2]>,
    a: f64,
    b: f64,
    c: f64,
) {
    dst.clear();
    if src.len() < 3 || !a.is_finite() || !b.is_finite() || !c.is_finite() {
        return;
    }
    let Some(mut prev) = src.last().copied() else {
        return;
    };
    let eval = |p: [f64; 2]| a * p[0] + b * p[1] + c;
    let mut prev_val = eval(prev);
    if !prev_val.is_finite() {
        return;
    }
    let mut prev_in = prev_val >= 0.0;
    for &curr in src {
        let curr_val = eval(curr);
        if !curr_val.is_finite() {
            dst.clear();
            return;
        }
        let curr_in = curr_val >= 0.0;
        if curr_in != prev_in {
            let denom = prev_val - curr_val;
            if denom.is_finite() && denom.abs() > 1e-12 {
                let raw_t = prev_val / denom;
                if raw_t.is_finite() {
                    let t = raw_t.clamp(0.0, 1.0);
                    let hit = [
                        prev[0] + (curr[0] - prev[0]) * t,
                        prev[1] + (curr[1] - prev[1]) * t,
                    ];
                    if hit[0].is_finite() && hit[1].is_finite() {
                        dst.push(hit);
                    }
                }
            }
        }
        if curr_in {
            dst.push(curr);
        }
        prev = curr;
        prev_val = curr_val;
        prev_in = curr_in;
    }
}

/// Validates that `backing_aabb` lies within the decal's normal projection tolerance (`[-128, +32] uu`
/// along `HitNormal`) and clips the decal quad corners strictly against `backing_aabb`, preserving
/// exact proportional UVs without stretching (`UNVERIFIED` host projection rule).
///
/// Returns `None` when `decal` is rejected/degenerate, `backing_aabb` is non-finite or inverted,
/// the decal floats outside the backing AABB's normal tolerance, or the clipped overlap is empty.
pub fn clip_decal_quad_to_aabb(
    decal: &DecalProjection,
    backing_aabb: ([f32; 3], [f32; 3]),
) -> Option<MeshData> {
    let basis = build_decal_basis(decal)?;
    let (bmin, bmax) = backing_aabb;
    if !bmin.iter().all(|v| v.is_finite())
        || !bmax.iter().all(|v| v.is_finite())
        || (0..3).any(|k| bmin[k] > bmax[k])
    {
        return None;
    }

    // Project all 8 AABB corners onto `basis.n` relative to `center_raw` to validate backing depth.
    let mut n_min = f64::INFINITY;
    let mut n_max = f64::NEG_INFINITY;
    for &x in &[f64::from(bmin[0]), f64::from(bmax[0])] {
        for &y in &[f64::from(bmin[1]), f64::from(bmax[1])] {
            for &z in &[f64::from(bmin[2]), f64::from(bmax[2])] {
                let d = dot3_f64(
                    [
                        x - basis.center_raw[0],
                        y - basis.center_raw[1],
                        z - basis.center_raw[2],
                    ],
                    basis.n,
                );
                n_min = n_min.min(d);
                n_max = n_max.max(d);
            }
        }
    }
    let overlap_min = n_min.max(-DECAL_CLIP_SEARCH_BACK_UU);
    let overlap_max = n_max.min(DECAL_CLIP_SEARCH_FRONT_UU);
    if !overlap_min.is_finite() || !overlap_max.is_finite() || overlap_min > overlap_max {
        return None;
    }
    let anchor_d = 0.0_f64.clamp(overlap_min, overlap_max);

    let mut poly_a: Vec<[f64; 2]> = vec![[-0.5, -0.5], [0.5, -0.5], [0.5, 0.5], [-0.5, 0.5]];
    let mut poly_b: Vec<[f64; 2]> = Vec::with_capacity(12);
    let eps = 1e-3;
    for k in 0..3 {
        let origin_k = basis.center_raw[k] + basis.n[k] * anchor_d;
        let du_k = basis.u[k] * basis.w;
        let dv_k = basis.v[k] * basis.h;
        // origin_k + du_k * lx + dv_k * ly >= bmin[k] - eps
        clip_poly_2d_halfspace(
            &poly_a,
            &mut poly_b,
            du_k,
            dv_k,
            origin_k - (f64::from(bmin[k]) - eps),
        );
        // origin_k + du_k * lx + dv_k * ly <= bmax[k] + eps
        clip_poly_2d_halfspace(
            &poly_b,
            &mut poly_a,
            -du_k,
            -dv_k,
            (f64::from(bmax[k]) + eps) - origin_k,
        );
        if poly_a.len() < 3 {
            return None;
        }
    }

    let mut area2 = 0.0f64;
    for i in 0..poly_a.len() {
        let a = poly_a[i];
        let b = poly_a[(i + 1) % poly_a.len()];
        area2 += a[0] * b[1] - b[0] * a[1];
    }
    if !area2.is_finite() || 0.5 * area2.abs() < 1e-4 {
        return None;
    }
    if area2 > 0.0 {
        poly_a.reverse();
    }

    let (tx, ty, ox, oy) =
        sanitize_decal_uv_params(decal.tile_x, decal.tile_y, decal.offset_x, decal.offset_y);
    let bias = f64::from(DECAL_SURFACE_BIAS_UU);
    let out_normal = [basis.n[0] as f32, basis.n[1] as f32, basis.n[2] as f32];
    let mut vertices = Vec::with_capacity(poly_a.len());
    for &[lx, ly] in &poly_a {
        let wx = basis.center_raw[0]
            + basis.u[0] * (lx * basis.w)
            + basis.v[0] * (ly * basis.h)
            + basis.n[0] * (anchor_d + bias);
        let wy = basis.center_raw[1]
            + basis.u[1] * (lx * basis.w)
            + basis.v[1] * (ly * basis.h)
            + basis.n[1] * (anchor_d + bias);
        let wz = basis.center_raw[2]
            + basis.u[2] * (lx * basis.w)
            + basis.v[2] * (ly * basis.h)
            + basis.n[2] * (anchor_d + bias);
        let uv = [ox + (lx as f32 + 0.5) * tx, oy + (ly as f32 + 0.5) * ty];
        if !wx.is_finite()
            || !wy.is_finite()
            || !wz.is_finite()
            || !uv[0].is_finite()
            || !uv[1].is_finite()
        {
            return None;
        }
        vertices.push(Vertex {
            position: [wx as f32, wy as f32, wz as f32],
            normal: out_normal,
            uv,
            lightmap_uv: uv,
        });
    }
    let m = vertices.len();
    let mut indices = Vec::with_capacity((m - 2) * 3);
    for i in 1..(m - 1) {
        indices.push(0);
        indices.push(u32::try_from(i).ok()?);
        indices.push(u32::try_from(i + 1).ok()?);
    }
    let index_count = u32::try_from(indices.len()).ok()?;
    Some(MeshData {
        path: "OpenWillow.DecalQuad.ClippedAabb".to_string(),
        vertices,
        indices,
        sections: vec![SectionRange {
            first_index: 0,
            index_count,
        }],
        lightmap_uvs: false,
    })
}

fn is_opaque_decal_receiver_batch(plan: &DrawPlan, batch: &Batch) -> bool {
    if batch.instances.is_empty() {
        return false;
    }
    if let Some(slot_id) = batch.key.material
        && let Some(slot) = plan.slots.get(slot_id as usize)
        && (slot.sky.is_some() || slot.blend != Blend::Opaque)
    {
        return false;
    }
    true
}

struct ClippedDecalCandidate {
    poly: Vec<[f64; 3]>,
    area: f64,
    avg_d: f64,
    min_d: f64,
    max_d: f64,
}

fn poly_2d_signed_area2(poly: &[[f64; 3]]) -> f64 {
    let mut area2 = 0.0f64;
    for i in 0..poly.len() {
        let a = poly[i];
        let b = poly[(i + 1) % poly.len()];
        area2 += a[0] * b[1] - b[0] * a[1];
    }
    area2
}

fn candidate_slab_coverage(
    candidates: &[ClippedDecalCandidate],
    slab_min: f64,
    slab_max: f64,
    tmp_a: &mut Vec<[f64; 3]>,
    tmp_b: &mut Vec<[f64; 3]>,
) -> f64 {
    let mut covered = 0.0f64;
    for cand in candidates {
        if cand.max_d < slab_min || cand.min_d > slab_max {
            continue;
        }
        if cand.min_d >= slab_min && cand.max_d <= slab_max {
            covered += cand.area;
            continue;
        }
        clip_poly_plane(&cand.poly, tmp_a, 2, slab_min, true);
        clip_poly_plane(tmp_a, tmp_b, 2, slab_max, false);
        if tmp_b.len() >= 3 {
            let area2 = poly_2d_signed_area2(tmp_b);
            if area2.is_finite() && area2.abs() >= 1e-7 {
                covered += 0.5 * area2.abs();
            }
        }
    }
    covered
}

/// Clips a decal frustum against opaque front-facing wall triangles already in `plan` using
/// two-stage depth anchoring so wide decals terminate cleanly at wall corners, off-wall UE3
/// `DecalActor` projectors within `[-128, +32] uu` snap onto their frontmost backing wall without
/// bleeding onto interior rooms behind it, and floating mid-air decals with no backing surface
/// return `None` (`UNVERIFIED` host projection rule).
fn clip_decal_to_scene_walls(
    plan: &DrawPlan,
    base_batches_len: usize,
    basis: &DecalBasis,
    tile_x: f32,
    tile_y: f32,
    offset_x: f32,
    offset_y: f32,
) -> Option<MeshData> {
    let (tx, ty, ox, oy) = sanitize_decal_uv_params(tile_x, tile_y, offset_x, offset_y);
    let half_w = basis.w * 0.5;
    let half_h = basis.h * 0.5;
    let depth_mid = (DECAL_CLIP_SEARCH_FRONT_UU - DECAL_CLIP_SEARCH_BACK_UU) * 0.5;
    let depth_half = (DECAL_CLIP_SEARCH_FRONT_UU + DECAL_CLIP_SEARCH_BACK_UU) * 0.5;
    let mut d_min = [0.0f32; 3];
    let mut d_max = [0.0f32; 3];
    for k in 0..3 {
        let mid_k = basis.center_raw[k] + basis.n[k] * depth_mid;
        let ext = basis.u[k].abs() * half_w
            + basis.v[k].abs() * half_h
            + basis.n[k].abs() * depth_half;
        d_min[k] = (mid_k - ext) as f32;
        d_max[k] = (mid_k + ext) as f32;
    }
    let decal_aabb = (d_min, d_max);
    if !is_valid_aabb(decal_aabb) {
        return None;
    }

    let mut candidates: Vec<ClippedDecalCandidate> = Vec::new();
    let mut poly_a: Vec<[f64; 3]> = Vec::with_capacity(12);
    let mut poly_b: Vec<[f64; 3]> = Vec::with_capacity(12);

    let to_local = |p: [f64; 3]| -> [f64; 3] {
        let rel = [
            p[0] - basis.center_raw[0],
            p[1] - basis.center_raw[1],
            p[2] - basis.center_raw[2],
        ];
        [
            dot3_f64(rel, basis.u) / basis.w,
            dot3_f64(rel, basis.v) / basis.h,
            dot3_f64(rel, basis.n),
        ]
    };

    let capped_batches_len = base_batches_len.min(plan.batches.len());
    'collect: for batch in &plan.batches[..capped_batches_len] {
        if !is_opaque_decal_receiver_batch(plan, batch) {
            continue;
        }
        if let Some(batch_bounds) = batch.bounds
            && (!is_valid_aabb(batch_bounds) || !aabb_overlaps(batch_bounds, decal_aabb))
        {
            continue;
        }
        let Some(mesh) = plan.meshes.get(batch.key.mesh as usize) else {
            continue;
        };
        let Some(section) = mesh.sections.get(batch.key.section as usize) else {
            continue;
        };
        let Some(local_bounds) = mesh.local_bounds() else {
            continue;
        };
        let start = section.first_index as usize;
        let end = start
            .saturating_add(section.index_count as usize)
            .min(mesh.indices.len());
        let Some(sec_indices) = mesh.indices.get(start..end) else {
            continue;
        };

        for inst in &batch.instances {
            let Some(inst_bounds) = transform_aabb(local_bounds, &inst.world) else {
                continue;
            };
            if !aabb_overlaps(inst_bounds, decal_aabb) {
                continue;
            }
            let nmat = inst.normal;
            let xf_normal = |vn: [f32; 3]| -> [f64; 3] {
                [
                    f64::from(nmat[0][0] * vn[0] + nmat[1][0] * vn[1] + nmat[2][0] * vn[2]),
                    f64::from(nmat[0][1] * vn[0] + nmat[1][1] * vn[1] + nmat[2][1] * vn[2]),
                    f64::from(nmat[0][2] * vn[0] + nmat[1][2] * vn[1] + nmat[2][2] * vn[2]),
                ]
            };

            for tri in sec_indices.chunks_exact(3) {
                let (Some(v0), Some(v1), Some(v2)) = (
                    mesh.vertices.get(tri[0] as usize),
                    mesh.vertices.get(tri[1] as usize),
                    mesh.vertices.get(tri[2] as usize),
                ) else {
                    continue;
                };
                let w0 = inst.world.apply([v0.position[0], v0.position[1], v0.position[2], 1.0]);
                let w1 = inst.world.apply([v1.position[0], v1.position[1], v1.position[2], 1.0]);
                let w2 = inst.world.apply([v2.position[0], v2.position[1], v2.position[2], 1.0]);
                if !w0[..3].iter().all(|v| v.is_finite())
                    || !w1[..3].iter().all(|v| v.is_finite())
                    || !w2[..3].iter().all(|v| v.is_finite())
                {
                    continue;
                }
                let p0 = [f64::from(w0[0]), f64::from(w0[1]), f64::from(w0[2])];
                let p1 = [f64::from(w1[0]), f64::from(w1[1]), f64::from(w1[2])];
                let p2 = [f64::from(w2[0]), f64::from(w2[1]), f64::from(w2[2])];

                let e1 = [p1[0] - p0[0], p1[1] - p0[1], p1[2] - p0[2]];
                let e2 = [p2[0] - p0[0], p2[1] - p0[1], p2[2] - p0[2]];
                let Some(g_unit) = norm3_f64(cross3_f64(e1, e2)) else {
                    continue;
                };
                // Reject perpendicular walls, floors, ceilings, and steep bevels.
                if dot3_f64(g_unit, basis.n).abs() < DECAL_CLIP_MIN_NORMAL_DOT {
                    continue;
                }
                // On one-sided walls, also require the outward vertex normal to face `+HitNormal`
                // so interior back-faces of thin walls never receive the exterior decal.
                if !batch.key.two_sided {
                    let n0 = xf_normal(v0.normal);
                    let n1 = xf_normal(v1.normal);
                    let n2 = xf_normal(v2.normal);
                    let avg = [n0[0] + n1[0] + n2[0], n0[1] + n1[1] + n2[1], n0[2] + n1[2] + n2[2]];
                    if let Some(vn_unit) = norm3_f64(avg) {
                        if dot3_f64(vn_unit, basis.n) < DECAL_CLIP_MIN_NORMAL_DOT {
                            continue;
                        }
                    } else {
                        let face_out = if batch.key.mirrored {
                            g_unit
                        } else {
                            [-g_unit[0], -g_unit[1], -g_unit[2]]
                        };
                        if dot3_f64(face_out, basis.n) < DECAL_CLIP_MIN_NORMAL_DOT {
                            continue;
                        }
                    }
                }

                poly_a.clear();
                poly_a.push(to_local(p0));
                poly_a.push(to_local(p1));
                poly_a.push(to_local(p2));

                clip_poly_plane(&poly_a, &mut poly_b, 0, -0.5, true);
                clip_poly_plane(&poly_b, &mut poly_a, 0, 0.5, false);
                clip_poly_plane(&poly_a, &mut poly_b, 1, -0.5, true);
                clip_poly_plane(&poly_b, &mut poly_a, 1, 0.5, false);
                clip_poly_plane(&poly_a, &mut poly_b, 2, -DECAL_CLIP_SEARCH_BACK_UU, true);
                clip_poly_plane(&poly_b, &mut poly_a, 2, DECAL_CLIP_SEARCH_FRONT_UU, false);

                if poly_a.len() < 3 {
                    continue;
                }
                let area2 = poly_2d_signed_area2(&poly_a);
                if !area2.is_finite() || area2.abs() < 1e-7 {
                    continue;
                }
                let mut min_d = f64::INFINITY;
                let mut max_d = f64::NEG_INFINITY;
                let mut sum_d = 0.0f64;
                for p in &poly_a {
                    min_d = min_d.min(p[2]);
                    max_d = max_d.max(p[2]);
                    sum_d += p[2];
                }
                let avg_d = sum_d / (poly_a.len() as f64);
                candidates.push(ClippedDecalCandidate {
                    poly: poly_a.clone(),
                    area: 0.5 * area2.abs(),
                    avg_d,
                    min_d,
                    max_d,
                });
                if candidates.len() >= DECAL_MAX_CANDIDATE_POLYS {
                    break 'collect;
                }
            }
        }
    }

    if candidates.is_empty() {
        return None;
    }

    // Stage 1: prefer the tight near-hit slab around `HitLocation` so decals already flush on a wall
    // never bleed onto interior rooms behind the facade.
    let near_slab = (-DECAL_CLIP_DEPTH_BACK_UU, DECAL_CLIP_DEPTH_FRONT_UU);
    let chosen_slab = if candidate_slab_coverage(
        &candidates,
        near_slab.0,
        near_slab.1,
        &mut poly_a,
        &mut poly_b,
    ) >= DECAL_CLIP_MIN_COVERAGE
    {
        Some(near_slab)
    } else {
        // Stage 2: for UE3 DecalActor projectors positioned off the wall along `+HitNormal`, snap to
        // the frontmost receiver surface (closest to `0`, preferring `d <= 0` behind the projector on
        // ties) whose tight slab meets minimum backing coverage.
        let mut anchors: Vec<f64> = candidates.iter().map(|c| c.avg_d).collect();
        anchors.sort_by(|&a, &b| {
            a.abs()
                .total_cmp(&b.abs())
                .then_with(|| (a > 0.0).cmp(&(b > 0.0)))
                .then_with(|| a.total_cmp(&b))
        });
        let mut last_tested: Option<f64> = None;
        let mut found = None;
        for anchor_d in anchors {
            if last_tested.is_some_and(|prev| (anchor_d - prev).abs() < 1.0) {
                continue;
            }
            last_tested = Some(anchor_d);
            let smin = (anchor_d - DECAL_SLAB_BACK_UU).max(-DECAL_CLIP_SEARCH_BACK_UU);
            let smax = (anchor_d + DECAL_SLAB_FRONT_UU).min(DECAL_CLIP_SEARCH_FRONT_UU);
            if candidate_slab_coverage(&candidates, smin, smax, &mut poly_a, &mut poly_b)
                >= DECAL_CLIP_MIN_COVERAGE
            {
                found = Some((smin, smax));
                break;
            }
        }
        found
    };

    let (slab_min, slab_max) = chosen_slab?;

    let bias = f64::from(DECAL_SURFACE_BIAS_UU);
    let out_normal = [basis.n[0] as f32, basis.n[1] as f32, basis.n[2] as f32];
    let mut vertices: Vec<Vertex> = Vec::new();
    let mut indices: Vec<u32> = Vec::new();
    let mut emitted_tris = 0usize;

    'emit: for cand in &candidates {
        if cand.max_d < slab_min || cand.min_d > slab_max {
            continue;
        }
        if cand.min_d >= slab_min && cand.max_d <= slab_max {
            poly_a.clear();
            poly_a.extend_from_slice(&cand.poly);
        } else {
            clip_poly_plane(&cand.poly, &mut poly_b, 2, slab_min, true);
            clip_poly_plane(&poly_b, &mut poly_a, 2, slab_max, false);
        }
        if poly_a.len() < 3 {
            continue;
        }
        // Enforce CCW screen-space winding when viewed from `+n`: since local +X is
        // screen-right and local +Y is screen-down, CCW in NDC has negative 2D signed area.
        let area2 = poly_2d_signed_area2(&poly_a);
        if !area2.is_finite() || area2.abs() < 1e-7 {
            continue;
        }
        if area2 > 0.0 {
            poly_a.reverse();
        }
        let Ok(base) = u32::try_from(vertices.len()) else {
            break 'emit;
        };
        let mut poly_verts: Vec<Vertex> = Vec::with_capacity(poly_a.len());
        let mut poly_ok = true;
        for &[lx, ly, ld] in &poly_a {
            let wx = (basis.center_raw[0]
                + basis.u[0] * (lx * basis.w)
                + basis.v[0] * (ly * basis.h)
                + basis.n[0] * (ld + bias)) as f32;
            let wy = (basis.center_raw[1]
                + basis.u[1] * (lx * basis.w)
                + basis.v[1] * (ly * basis.h)
                + basis.n[1] * (ld + bias)) as f32;
            let wz = (basis.center_raw[2]
                + basis.u[2] * (lx * basis.w)
                + basis.v[2] * (ly * basis.h)
                + basis.n[2] * (ld + bias)) as f32;
            let uv = [ox + (lx as f32 + 0.5) * tx, oy + (ly as f32 + 0.5) * ty];
            if !wx.is_finite()
                || !wy.is_finite()
                || !wz.is_finite()
                || !uv[0].is_finite()
                || !uv[1].is_finite()
            {
                poly_ok = false;
                break;
            }
            poly_verts.push(Vertex {
                position: [wx, wy, wz],
                normal: out_normal,
                uv,
                lightmap_uv: uv,
            });
        }
        if !poly_ok || poly_verts.len() < 3 {
            continue;
        }
        let m = poly_verts.len();
        vertices.extend(poly_verts);
        for i in 1..(m - 1) {
            let (Ok(i1), Ok(i2)) = (u32::try_from(i), u32::try_from(i + 1)) else {
                break 'emit;
            };
            let (Some(v1), Some(v2)) = (base.checked_add(i1), base.checked_add(i2)) else {
                break 'emit;
            };
            indices.push(base);
            indices.push(v1);
            indices.push(v2);
            emitted_tris += 1;
            if emitted_tris >= DECAL_MAX_CLIPPED_TRIS {
                break 'emit;
            }
        }
    }

    if indices.is_empty() {
        return None;
    }
    let index_count = u32::try_from(indices.len()).ok()?;
    Some(MeshData {
        path: "OpenWillow.DecalQuad.Clipped".to_string(),
        vertices,
        indices,
        sections: vec![SectionRange {
            first_index: 0,
            index_count,
        }],
        lightmap_uvs: false,
    })
}

/// Appends all valid `DecalActor` projection meshes to `plan` using each decal material's exact
/// [`DecalMaterialSpec`] (`BLEND_Modulate` vs `BLEND_Translucent` vs `BLEND_Additive` vs `BLEND_Masked`
/// and per-material channel/tint parameters), skipping broken/degenerate decals and any decal whose
/// owning sublevel matches `excluded_levels` (`basepass_fog_sky_spec.md` §3; live-frame parity `UNVERIFIED`).
///
/// Backwards-compatible wrapper over [`append_decal_quads_with_specs`].
pub fn append_allowlisted_decal_quads(
    plan: &mut DrawPlan,
    decals: &[DecalProjection],
    excluded_levels: &[String],
) -> usize {
    append_decal_quads_with_specs(plan, decals, None, excluded_levels)
}

/// Appends all valid `DecalActor` / `DecalComponent` projection meshes to `plan`, resolving each
/// decal's exact [`DecalMaterialSpec`] from `specs` (when extracted from packages by `MaterialLibrary`)
/// or [`decal_material_spec`] fallback.
///
/// When `plan` already contains opaque scene geometry, every decal must validate and clip against
/// front-facing opaque receiver triangles (with two-stage depth anchoring up to 128 uu behind
/// `HitLocation`); floating mid-air decals with no backing surface are skipped and counted in
/// [`PlanStats::decals_skipped_unbacked`]. When `plan` has no opaque geometry at all (isolated basis
/// tests), falls back to the outward-facing unit/tiled quad. Returns the number of decal instances
/// appended.
pub fn append_decal_quads_with_specs(
    plan: &mut DrawPlan,
    decals: &[DecalProjection],
    specs: Option<&OrderedMap<String, DecalMaterialSpec>>,
    excluded_levels: &[String],
) -> usize {
    if decals.is_empty() {
        return 0;
    }
    let base_batches_len = plan.batches.len();
    let has_opaque_scene = plan.batches[..base_batches_len]
        .iter()
        .any(|b| is_opaque_decal_receiver_batch(plan, b));
    let mut unit_mesh_id: Option<u32> = None;
    let mut slot_by_key: DetMap<(String, String), u32> = DetMap::new();
    let mut grouped: DetMap<(u32, u32), Vec<Instance>> = DetMap::new();
    let mut appended = 0usize;

    for decal in decals {
        if excluded_levels
            .iter()
            .any(|ex| ex.eq_ignore_ascii_case(&decal.level))
        {
            continue;
        }
        if decal.texture.is_empty() {
            continue;
        }
        let Some(basis) = build_decal_basis(decal) else {
            continue;
        };
        let Some(fallback_inst) = build_decal_quad_instance(decal) else {
            continue;
        };
        let (mesh_id, inst) = if has_opaque_scene {
            let Some(clipped) = clip_decal_to_scene_walls(
                plan,
                base_batches_len,
                &basis,
                decal.tile_x,
                decal.tile_y,
                decal.offset_x,
                decal.offset_y,
            ) else {
                plan.stats.decals_skipped_unbacked += 1;
                continue;
            };
            plan.meshes.push(clipped);
            let id = u32::try_from(plan.meshes.len() - 1).unwrap_or(u32::MAX);
            (id, Instance::new(&Affine::IDENTITY))
        } else {
            let default_uv = (decal.tile_x - 1.0).abs() < 1e-4
                && (decal.tile_y - 1.0).abs() < 1e-4
                && decal.offset_x.abs() < 1e-4
                && decal.offset_y.abs() < 1e-4;
            let id = if default_uv {
                *unit_mesh_id.get_or_insert_with(|| {
                    plan.meshes.push(build_decal_quad_mesh(
                        "OpenWillow.DecalQuad.Unit",
                        1.0,
                        1.0,
                        0.0,
                        0.0,
                    ));
                    u32::try_from(plan.meshes.len() - 1).unwrap_or(u32::MAX)
                })
            } else {
                plan.meshes.push(build_decal_quad_mesh(
                    "OpenWillow.DecalQuad.Tiled",
                    decal.tile_x,
                    decal.tile_y,
                    decal.offset_x,
                    decal.offset_y,
                ));
                u32::try_from(plan.meshes.len() - 1).unwrap_or(u32::MAX)
            };
            (id, fallback_inst)
        };
        let mat_lower = decal.material.to_ascii_lowercase();
        let spec = specs
            .and_then(|map| map.get(mat_lower.as_str()).copied())
            .unwrap_or_else(|| decal_material_spec(&decal.material, None, None, None, None, None));
        let mat_key = (mat_lower, decal.texture.to_ascii_lowercase());
        let slot_id = *slot_by_key.entry(mat_key).or_insert_with(|| {
            plan.slots.push(MaterialSlot {
                path: decal.material.clone(),
                diffuse: vec![DiffuseCandidate {
                    path: decal.texture.clone(),
                    priority: 100,
                    stub: is_stub(&decal.texture),
                }],
                constant: None,
                blend: spec.blend,
                unlit: spec.unlit,
                clip: DEFAULT_CLIP,
                sky: None,
                normal_candidates: Vec::new(),
                emissive_candidates: Vec::new(),
                specular_candidates: Vec::new(),
                diffuse_tint: spec.slot_diffuse_tint(),
                emissive_color: [0.0, 0.0, 0.0],
                specular_color: [0.0, 0.0, 0.0],
                specular_power: DEFAULT_SPECULAR_POWER,
                snow_overlay: [0.0, 0.0, 0.0, 0.0],
                extra: Some(Box::new(MaterialSlotExtra {
                    master_world_colorize: None,
                    master_rocks: None,
                    master_igloo_walls: None,
                    decal_spec: Some(spec),
                    is_decal: true,
                    sm3: None,
                })),
            });
            u32::try_from(plan.slots.len() - 1).unwrap_or(u32::MAX)
        });
        grouped.entry((mesh_id, slot_id)).or_default().push(inst);
        appended += 1;
    }

    for ((mesh_id, slot_id), instances) in grouped {
        let local = plan
            .meshes
            .get(mesh_id as usize)
            .and_then(MeshData::local_bounds);
        let bounds = instances_world_bounds(local, &instances);
        plan.batches.push(Batch {
            key: BatchKey {
                mesh: mesh_id,
                section: 0,
                material: Some(slot_id),
                lighting: None,
                two_sided: false,
                mirrored: false,
            },
            instances,
            bounds,
        });
    }
    appended
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod l6_7_tests {
    use super::*;
    use crate::lightmap::{ComponentLight, LightMap, SceneLighting, ShadowMap};
    use crate::scene::{
        ActorPose, ComponentPose, HiddenFlags, MaterialStatus, MeshStatus, Placement, Scene,
        SceneAssets, SceneMaterial, SceneMesh,
    };
    use ow_assets::mesh::{MeshAsset, MeshLod, MeshSection, MeshVertex};
    use ow_core::units::Rotator;

    fn synth_scene_with_three_placements() -> (Scene, ExportKey, ExportKey, ExportKey) {
        let mut s = Scene::empty("Synth_P", SceneAssets::new(std::path::PathBuf::new()));
        let mut lod = MeshLod::default();
        for (pos, uv) in [
            ([0.0, 0.0, 0.0], [0.0, 0.0]),
            ([10.0, 0.0, 0.0], [1.0, 0.0]),
            ([0.0, 10.0, 0.0], [0.0, 1.0]),
        ] {
            let mut v = MeshVertex::default();
            v.position = pos;
            v.normal = [0.0, 0.0, 1.0];
            v.uvs = vec![uv, uv];
            lod.vertices.push(v);
        }
        lod.indices = vec![0, 1, 2];
        let mut sec = MeshSection::default();
        sec.face_count = 1;
        sec.max_vertex = 2;
        lod.sections.push(sec);
        let mut asset = MeshAsset::default();
        asset.lods.push(lod);
        s.meshes.insert("Meshes.IcePlate".into(), SceneMesh {
            status: MeshStatus::Decoded(asset),
            holder: None,
            section_materials: vec![Some("Mats.Ice".into())],
        });
        s.materials.insert("Mats.Ice".into(), SceneMaterial {
            class: "Engine.MaterialInstanceConstant".into(),
            parent: None,
            textures: Vec::new(),
            two_sided: Some(false),
            status: MaterialStatus::Read,
        });
        let pose = |x: f32| Pose::Attached {
            actor: ActorPose {
                location: [x, 0.0, 0.0],
                rotation: Rotator::new(0, 0, 0),
                draw_scale: 1.0,
                draw_scale3d: [1.0; 3],
            },
            component: ComponentPose {
                translation: [0.0; 3],
                rotation: Rotator::new(0, 0, 0),
                scale: 1.0,
                scale3d: [1.0; 3],
            },
        };
        let mk_p = |x: f32| Placement {
            path: format!("TheWorld.PersistentLevel.StaticMeshActor_{x}.StaticMeshComponent_0"),
            owner_class: "Engine.StaticMeshActor".into(),
            mesh: "Meshes.IcePlate".into(),
            pose: pose(x),
            hidden: HiddenFlags { hidden_game: false, owner_hidden: false },
            materials: Vec::new(),
        };
        let k1 = ExportKey { level: 0, export: 1 };
        let k2 = ExportKey { level: 0, export: 2 };
        let k3 = ExportKey { level: 0, export: 3 };
        s.placements.insert(k1, mk_p(0.0));
        s.placements.insert(k2, mk_p(100.0));
        s.placements.insert(k3, mk_p(200.0));
        (s, k1, k2, k3)
    }

    #[test]
    fn lighting_slot_preserves_override_colors_alongside_texture_lightmap_and_shadow() {
        let (s, k1, k2, k3) = synth_scene_with_three_placements();
        let mut l = SceneLighting::default();
        l.uv_sets.insert("Meshes.IcePlate".into(), 1);
        let tex_lm = || LightMap::Texture {
            textures: [Some("lightmap:Synth_P.Env".into()), Some("lightmap:Synth_P.Bounce".into()), None],
            scales: [[1.0; 3], [2.0; 3], [0.0; 3]],
            uv_scale: [0.5, 0.5],
            uv_bias: [0.0, 0.0],
        };
        let shad = || ShadowMap {
            texture: "lightmap:Synth_P.Shadow".into(),
            uv_scale: [1.0, 1.0],
            uv_bias: [0.0, 0.0],
            shadow_factor: false,
        };
        let bgra = vec![[10, 20, 30, 255], [40, 50, 60, 200], [70, 80, 90, 100]];
        // k1: texture lightmap + shadow + matching-length override_colors -> dedicated slot preserving all three!
        l.components.insert(k1, ComponentLight {
            light_map: Some(tex_lm()),
            shadow: Some(shad()),
            override_colors: Some(bgra.clone()),
        });
        // k2: same texture lightmap + shadow, NO override_colors -> separate shared slot with override_colors == None!
        l.components.insert(k2, ComponentLight {
            light_map: Some(tex_lm()),
            shadow: Some(shad()),
            override_colors: None,
        });
        // k3: override_colors ONLY (no lightmap/shadow) with wrong length (2 != 3) -> dropped cleanly (no slot).
        l.components.insert(k3, ComponentLight {
            light_map: None,
            shadow: None,
            override_colors: Some(vec![[1, 2, 3, 4]; 2]),
        });

        let plan = DrawPlan::build_lit(&s, None, Some(&l));
        assert_eq!(plan.lightings.len(), 2);
        let with_ov = plan.lightings.iter().find(|slot| slot.override_colors.is_some()).unwrap();
        assert_eq!(with_ov.override_colors.as_ref(), Some(&bgra));
        assert_eq!(with_ov.textures, [Some("lightmap:Synth_P.Env".into()), Some("lightmap:Synth_P.Bounce".into())]);
        assert_eq!(with_ov.shadow.as_deref(), Some("lightmap:Synth_P.Shadow"));

        let without_ov = plan.lightings.iter().find(|slot| slot.override_colors.is_none()).unwrap();
        assert_eq!(without_ov.textures, with_ov.textures);
        assert_eq!(without_ov.shadow, with_ov.shadow);
    }

    #[test]
    fn lighting_slot_retained_for_override_colors_without_lightmap() {
        let (s, k1, _, _) = synth_scene_with_three_placements();
        let mut l = SceneLighting::default();
        let bgra = vec![[255, 128, 64, 255], [10, 20, 30, 255], [0, 0, 0, 255]];
        l.components.insert(k1, ComponentLight {
            light_map: None,
            shadow: None,
            override_colors: Some(bgra.clone()),
        });
        let plan = DrawPlan::build_lit(&s, None, Some(&l));
        assert_eq!(plan.lightings.len(), 1);
        assert_eq!(plan.lightings[0].override_colors, Some(bgra));
        assert_eq!(plan.lightings[0].textures, [None, None]);
        assert_eq!(plan.lightings[0].shadow, None);
    }

    #[test]
    fn b_hidden_dynamic_interp_actor_retains_zero_scaled_dynamic_slot() {
        let (mut s, k1, k2, _) = synth_scene_with_three_placements();
        let interp = s.placements.get_mut(&k1).unwrap();
        interp.path = "TheWorld.PersistentLevel.InterpActor_7.StaticMeshComponent_0".into();
        interp.owner_class = "Engine.InterpActor".into();
        interp.hidden = HiddenFlags { hidden_game: false, owner_hidden: true };

        let hidden_static = s.placements.get_mut(&k2).unwrap();
        hidden_static.hidden = HiddenFlags { hidden_game: false, owner_hidden: true };

        let plan = DrawPlan::build(&s);
        assert!(plan.dynamic_placements.contains_key(&k1), "bHidden InterpActor must retain dynamic slot");
        assert!(!plan.dynamic_placements.contains_key(&k2));
        assert_eq!(plan.stats.hidden, 1, "only static hidden placement is skipped");
        let r = plan.dynamic_placements[&k1][0];
        let inst = plan.batches[r.batch].instances[r.instance];
        assert_eq!(inst.world.cols[0], [0.0; 4]);
        assert_eq!(inst.world.cols[1], [0.0; 4]);
        assert_eq!(inst.world.cols[2], [0.0; 4]);
    }

    #[test]
    fn sun_occluded_sets_shadow_mode_occluded_without_overriding_shadow_map() {
        let (s, k1, k2, k3) = synth_scene_with_three_placements();
        let mut l = SceneLighting::default();
        l.uv_sets.insert("Meshes.IcePlate".into(), 1);
        // k1: FLightMap1D indoor wall, no shadow map, sun_occluded -> ShadowMode::Occluded.
        l.components.insert(
            k1,
            ComponentLight {
                light_map: Some(LightMap::Vertex {
                    samples: vec![[20, 90, 220, 0, 0, 0, 0, 0]; 3],
                    scales: [[1.0; 3], [0.0; 3], [0.0; 3]],
                }),
                shadow: None,
                override_colors: None,
            },
        );
        l.sun_occluded.insert(k1);
        // k2: has an explicit sun ShadowMap2D -> ShadowMode::DistanceField wins even if marked.
        l.components.insert(
            k2,
            ComponentLight {
                light_map: None,
                shadow: Some(ShadowMap {
                    texture: "lightmap:Synth_P.Shadow".into(),
                    uv_scale: [1.0, 1.0],
                    uv_bias: [0.0, 0.0],
                    shadow_factor: false,
                }),
                override_colors: None,
            },
        );
        l.sun_occluded.insert(k2);
        // k3: outdoor placement, no shadow map, NOT sun_occluded -> ShadowMode::None.
        l.components.insert(
            k3,
            ComponentLight {
                light_map: None,
                shadow: None,
                override_colors: None,
            },
        );

        let plan = DrawPlan::build_lit(&s, None, Some(&l));
        assert_eq!(plan.stats.sun_occluded, 1);
        assert_eq!(plan.stats.shadowed, 1);
        assert_eq!(plan.stats.lit_vertex, 1);

        let mut occluded_count = 0usize;
        let mut df_count = 0usize;
        let mut none_count = 0usize;
        for b in &plan.batches {
            for inst in &b.instances {
                match inst.light.shadow {
                    ShadowMode::Occluded => {
                        assert_eq!(inst.light.mode, LightMode::Vertex);
                        occluded_count += 1;
                    }
                    ShadowMode::DistanceField => df_count += 1,
                    ShadowMode::None => none_count += 1,
                    other => panic!("unexpected shadow mode {other:?}"),
                }
            }
        }
        assert_eq!((occluded_count, df_count, none_count), (1, 1, 1));
    }

    #[test]
    fn flash_menu_background_mesh_is_hidden_cleanly() {
        assert!(hidden_visual_mesh(
            HIDDEN_FLASH_MENU_BACKGROUND_MESH,
            &[Some("FX_Shared_Mesh.Materials.Mat_FlashMenuBaseBackground".into())],
            "TheWorld.PersistentLevel.StaticMeshActor_1.StaticMeshComponent_1",
            Some("Sanctuary_P"),
            false,
        ));
        assert!(hidden_visual_mesh(
            "Sanctuary_P:FX_Shared_Mesh.Meshes.FlashMenuBackground",
            &[],
            "TheWorld.PersistentLevel.StaticMeshActor_2.StaticMeshComponent_2",
            None,
            false,
        ));
        // Unrelated regular mesh is unaffected.
        assert!(!hidden_visual_mesh(
            "Prop_SancBuildings.Meshes.SancWall_01",
            &[Some("Prop_SancBuildings.Material.Mati_SancBuild1a".into())],
            "TheWorld.PersistentLevel.StaticMeshActor_3.StaticMeshComponent_3",
            Some("Sanctuary_P"),
            false,
        ));
    }

    #[test]
    fn master_world_slot_packs_vcolor_flag_and_mountain_distant_attaches_snow_tex() {
        use crate::material::{
            MAT_MOUNTAIN_DISTANT_PATH, MAT_MOUNTAIN_ROCK_TEXTURE, MAT_MOUNTAIN_SNOW_TEXTURE,
            MASTER_WORLD_PATH, MaterialInfo, MaterialLibrary,
            unpack_specular_power_and_master_world,
        };

        let (mut s, _, _, _) = synth_scene_with_three_placements();
        s.materials.insert(
            "Prop_SancBuildings_02.Material.Mati_Wall".into(),
            SceneMaterial {
                class: "Engine.MaterialInstanceConstant".into(),
                parent: Some(MASTER_WORLD_PATH.into()),
                textures: Vec::new(),
                two_sided: Some(false),
                status: MaterialStatus::Read,
            },
        );
        s.materials.insert(
            MAT_MOUNTAIN_DISTANT_PATH.into(),
            SceneMaterial {
                class: "Engine.Material".into(),
                parent: None,
                textures: Vec::new(),
                two_sided: Some(true),
                status: MaterialStatus::Read,
            },
        );

        let mut lib = MaterialLibrary::default();
        let mut mw_info = MaterialInfo::empty();
        mw_info.base = Some(MASTER_WORLD_PATH.into());
        mw_info.blend = Blend::Opaque;
        mw_info.specular_power = 32.0;
        lib.materials
            .insert("Prop_SancBuildings_02.Material.Mati_Wall".into(), mw_info.clone());

        let mut md_info = MaterialInfo::empty();
        md_info.base = Some(MAT_MOUNTAIN_DISTANT_PATH.into());
        md_info.blend = Blend::Opaque;
        md_info.diffuse = DiffuseSource::InspectedFallback(MAT_MOUNTAIN_ROCK_TEXTURE.into());
        md_info.cooked_textures = vec![
            MAT_MOUNTAIN_SNOW_TEXTURE.into(),
            MAT_MOUNTAIN_ROCK_TEXTURE.into(),
        ];
        lib.materials
            .insert(MAT_MOUNTAIN_DISTANT_PATH.into(), md_info);

        // Without `sw_VertexPaint = true`, Master_World must NOT enable OverrideVertexColors.
        let mw_slot_no_vp = MaterialSlot::new(
            "Prop_SancBuildings_02.Material.Mati_Wall",
            s.materials
                .get("Prop_SancBuildings_02.Material.Mati_Wall")
                .unwrap(),
            Some(&lib),
        );
        assert_eq!(
            unpack_specular_power_and_master_world(mw_slot_no_vp.specular_power),
            (32.0, false)
        );

        // With `sw_VertexPaint = true`, Master_World packs the OverrideVertexColors flag cleanly.
        mw_info.static_switches.push(("sw_VertexPaint".into(), true));
        lib.materials
            .insert("Prop_SancBuildings_02.Material.Mati_Wall".into(), mw_info);
        let mw_slot = MaterialSlot::new(
            "Prop_SancBuildings_02.Material.Mati_Wall",
            s.materials
                .get("Prop_SancBuildings_02.Material.Mati_Wall")
                .unwrap(),
            Some(&lib),
        );
        assert_eq!(
            unpack_specular_power_and_master_world(mw_slot.specular_power),
            (32.0, true)
        );

        let md_slot = MaterialSlot::new(
            MAT_MOUNTAIN_DISTANT_PATH,
            s.materials.get(MAT_MOUNTAIN_DISTANT_PATH).unwrap(),
            Some(&lib),
        );
        assert_eq!(md_slot.diffuse.len(), 2);
        assert_eq!(md_slot.diffuse[0].path, MAT_MOUNTAIN_ROCK_TEXTURE);
        assert_eq!(md_slot.diffuse[1].path, MAT_MOUNTAIN_SNOW_TEXTURE);
        assert_eq!(
            pick_from(&md_slot.diffuse, &|_| true).map(|c| c.path.as_str()),
            Some(MAT_MOUNTAIN_ROCK_TEXTURE)
        );
    }

    #[test]
    fn allowlisted_decal_projection_accepts_grafitto_and_default_denies_unverified() {
        let mut plan = DrawPlan {
            meshes: Vec::new(),
            slots: Vec::new(),
            lightings: Vec::new(),
            batches: Vec::new(),
            dynamic_placements: DetMap::new(),
            stats: PlanStats::default(),
        };
        let base_batches = plan.batches.len();

        let allowlisted = DecalProjection {
            level: "Synth_P".into(),
            material: crate::material::DMAT_GRAFITTO_BURRITO_PATH.into(),
            texture: "Prop_Decals.GraffitoBurrito_Dif".into(),
            hit_location: [100.0, 200.0, 50.0],
            hit_normal: [-1.0, 0.0, 0.0],
            hit_tangent: [0.0, 1.0, 0.0],
            hit_binormal: [0.0, 0.0, 1.0],
            width: 320.0,
            height: 180.0,
            tile_x: 1.0,
            tile_y: 1.0,
            offset_x: 0.0,
            offset_y: 0.0,
            decal_rotation_deg: 0.0,
        };
        let concrete_modulate = DecalProjection {
            material: "Prop_Decals.DMat_WallConcrete_02".into(),
            texture: "Prop_Decals.WallConcrete_02_Dif".into(),
            ..allowlisted.clone()
        };
        let collision_denied = DecalProjection {
            material: "Common_Meshes.Collision.Mat_Collision".into(),
            ..allowlisted.clone()
        };
        let degenerate = DecalProjection {
            hit_normal: [0.0, 0.0, 0.0],
            ..allowlisted.clone()
        };
        let excluded_level = DecalProjection {
            level: "Synth_Outer".into(),
            ..allowlisted.clone()
        };

        assert!(is_allowlisted_decal_material(
            "Sanctuary_P:Prop_Decals.DMat_GrafittoBurrito"
        ));
        assert!(is_allowlisted_decal_material("Prop_Decals.DMat_WallConcrete_02"));
        assert!(!is_allowlisted_decal_material("Common_Meshes.Collision.Mat_Collision"));

        let added = append_allowlisted_decal_quads(
            &mut plan,
            &[
                allowlisted.clone(),
                concrete_modulate,
                collision_denied,
                degenerate,
                excluded_level,
            ],
            &["Synth_Outer".into()],
        );
        assert_eq!(added, 2, "both valid decals must be appended while collision/degenerate/excluded are skipped");
        assert_eq!(plan.batches.len(), base_batches + 2);

        let batch = plan
            .batches
            .iter()
            .find(|b| {
                b.key
                    .material
                    .is_some_and(|i| plan.slots[i as usize].path == crate::material::DMAT_GRAFITTO_BURRITO_PATH)
            })
            .expect("Grafitto decal batch");
        assert_eq!(batch.instances.len(), 1);
        let inst = &batch.instances[0];
        // Center shifted forward along hit_normal (-X) by DECAL_SURFACE_BIAS_UU.
        let center = inst.world.apply([0.0, 0.0, 0.0, 1.0]);
        assert!((center[0] - (100.0 - DECAL_SURFACE_BIAS_UU)).abs() < 1e-4);
        assert!((center[1] - 200.0).abs() < 1e-4);
        assert!((center[2] - 50.0).abs() < 1e-4);
        // Local (-0.5, -0.5, 0) = UV (0, 0) top-left -> screen-left (-Y) and screen-up (+Z).
        let tl = inst.world.apply([-0.5, -0.5, 0.0, 1.0]);
        assert!((tl[1] - 40.0).abs() < 1e-3, "top-left Y={:?}", tl[1]);
        assert!((tl[2] - 140.0).abs() < 1e-3, "top-left Z={:?}", tl[2]);
        // Local (+0.5, +0.5, 0) = UV (1, 1) bottom-right -> screen-right (+Y) and screen-down (-Z).
        let br = inst.world.apply([0.5, 0.5, 0.0, 1.0]);
        assert!((br[1] - 360.0).abs() < 1e-3, "bottom-right Y={:?}", br[1]);
        assert!((br[2] - (-40.0)).abs() < 1e-3, "bottom-right Z={:?}", br[2]);
        assert!(!batch.key.two_sided, "wall decals must cull back faces");
        assert!(!batch.key.mirrored, "wall decals must have positive determinant");
        let slot = &plan.slots[batch.key.material.unwrap() as usize];
        assert_eq!(slot.blend, Blend::Modulate);
        assert!(slot.unlit);

        // On a populated opaque scene with no wall near `[100, 200, 50]`, the same floating decal
        // must be rejected cleanly instead of hovering in mid-air.
        let (s, _, _, _) = synth_scene_with_three_placements();
        let mut populated = DrawPlan::build(&s);
        let before = populated.batches.len();
        let floating_added = append_allowlisted_decal_quads(&mut populated, &[allowlisted], &[]);
        assert_eq!(floating_added, 0, "floating mid-air decal must be skipped on opaque scene");
        assert_eq!(populated.stats.decals_skipped_unbacked, 1);
        assert_eq!(populated.batches.len(), before);
    }

    #[test]
    fn decal_ue3_basis_produces_upright_unmirrored_uvs_and_ccw_winding_on_minus_y_and_minus_x_walls() {
        let cases = [
            // Wall facing -Y: UE3 HitTangent = B × N = [+1, 0, 0] (screen-left), HitBinormal = +Z (up).
            // Camera stands outside at -Y looking along +Y (yaw = +90 deg = 16384).
            (
                "wall_minus_y",
                [0.0, 0.0, 0.0],
                [0.0, -1.0, 0.0],
                [1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0],
                [0.0, -500.0, 0.0],
                Rotator::new(0, 16384, 0),
            ),
            // Wall facing -X: UE3 HitTangent = B × N = [0, -1, 0] (screen-left), HitBinormal = +Z (up).
            // Camera stands outside at -X looking along +X (yaw = 0).
            (
                "wall_minus_x",
                [0.0, 0.0, 0.0],
                [-1.0, 0.0, 0.0],
                [0.0, -1.0, 0.0],
                [0.0, 0.0, 1.0],
                [-500.0, 0.0, 0.0],
                Rotator::new(0, 0, 0),
            ),
        ];

        for (label, hit_location, hit_normal, hit_tangent, hit_binormal, eye, cam_rot) in cases {
            let mut plan = DrawPlan {
                meshes: Vec::new(),
                slots: Vec::new(),
                lightings: Vec::new(),
                batches: Vec::new(),
                dynamic_placements: DetMap::new(),
                stats: PlanStats::default(),
            };
            let decal = DecalProjection {
                level: "Synth_P".into(),
                material: crate::material::DMAT_GRAFITTO_BURRITO_PATH.into(),
                texture: "Prop_Decals.GraffitoBurrito_Dif".into(),
                hit_location,
                hit_normal,
                hit_tangent,
                hit_binormal,
                width: 240.0,
                height: 120.0,
                tile_x: 1.0,
                tile_y: 1.0,
                offset_x: 0.0,
                offset_y: 0.0,
                decal_rotation_deg: 0.0,
            };
            let added = append_allowlisted_decal_quads(&mut plan, &[decal], &[]);
            assert_eq!(added, 1, "{label}");
            let batch = &plan.batches[0];
            assert!(!batch.key.two_sided && !batch.key.mirrored, "{label}");
            let mesh = &plan.meshes[batch.key.mesh as usize];
            let inst = &batch.instances[0];
            let view = frame::view_matrix(eye, cam_rot).expect("valid view matrix");

            let view_pos = |idx: usize| -> ([f32; 3], [f32; 2]) {
                let v = &mesh.vertices[idx];
                let w = inst.world.apply([v.position[0], v.position[1], v.position[2], 1.0]);
                let vp = view.apply(w);
                ([vp[0], vp[1], vp[2]], v.uv)
            };

            let (tl, uv_tl) = view_pos(0);
            let (tr, uv_tr) = view_pos(1);
            let (br, uv_br) = view_pos(2);
            let (bl, uv_bl) = view_pos(3);
            assert_eq!(uv_tl, [0.0, 0.0], "{label} v0 must be top-left UV");
            assert_eq!(uv_tr, [1.0, 0.0], "{label} v1 must be top-right UV");
            assert_eq!(uv_br, [1.0, 1.0], "{label} v2 must be bottom-right UV");
            assert_eq!(uv_bl, [0.0, 1.0], "{label} v3 must be bottom-left UV");

            // Un-mirrored, upright placement in screen space (+x right, +y up, +z depth > 0).
            assert!(tl[0] < -100.0 && tl[1] > 50.0 && tl[2] > 0.0, "{label} TL={tl:?}");
            assert!(tr[0] > 100.0 && tr[1] > 50.0 && tr[2] > 0.0, "{label} TR={tr:?}");
            assert!(br[0] > 100.0 && br[1] < -50.0 && br[2] > 0.0, "{label} BR={br:?}");
            assert!(bl[0] < -100.0 && bl[1] < -50.0 && bl[2] > 0.0, "{label} BL={bl:?}");

            // Every triangle must be CCW in screen space (positive 2D cross product -> front-facing).
            for tri in mesh.indices.chunks_exact(3) {
                let (a, _) = view_pos(tri[0] as usize);
                let (b, _) = view_pos(tri[1] as usize);
                let (c, _) = view_pos(tri[2] as usize);
                let cross2 = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
                assert!(cross2 > 0.0, "{label} triangle {tri:?} must be CCW front-facing, cross2={cross2}");
            }
        }
    }

    #[test]
    fn decal_clips_cleanly_at_wall_corner_without_overhang_or_side_wall_smear() {
        // Synthetic L-corner building:
        // - Front wall facing -Y at y = 0 spanning x in [0, 300], z in [-150, +150].
        // - Side wall facing -X at x = 0 spanning y in [0, 300], z in [-150, +150].
        let front_wall = MeshData {
            path: "Synth.FrontWall".into(),
            vertices: vec![
                Vertex { position: [300.0, 0.0, 150.0], normal: [0.0, -1.0, 0.0], uv: [0.0, 0.0], lightmap_uv: [0.0, 0.0] },
                Vertex { position: [0.0, 0.0, 150.0], normal: [0.0, -1.0, 0.0], uv: [1.0, 0.0], lightmap_uv: [1.0, 0.0] },
                Vertex { position: [0.0, 0.0, -150.0], normal: [0.0, -1.0, 0.0], uv: [1.0, 1.0], lightmap_uv: [1.0, 1.0] },
                Vertex { position: [300.0, 0.0, -150.0], normal: [0.0, -1.0, 0.0], uv: [0.0, 1.0], lightmap_uv: [0.0, 1.0] },
            ],
            indices: vec![0, 3, 2, 0, 2, 1],
            sections: vec![SectionRange { first_index: 0, index_count: 6 }],
            lightmap_uvs: false,
        };
        let side_wall = MeshData {
            path: "Synth.SideWall".into(),
            vertices: vec![
                Vertex { position: [0.0, 0.0, 150.0], normal: [-1.0, 0.0, 0.0], uv: [0.0, 0.0], lightmap_uv: [0.0, 0.0] },
                Vertex { position: [0.0, 300.0, 150.0], normal: [-1.0, 0.0, 0.0], uv: [1.0, 0.0], lightmap_uv: [1.0, 0.0] },
                Vertex { position: [0.0, 300.0, -150.0], normal: [-1.0, 0.0, 0.0], uv: [1.0, 1.0], lightmap_uv: [1.0, 1.0] },
                Vertex { position: [0.0, 0.0, -150.0], normal: [-1.0, 0.0, 0.0], uv: [0.0, 1.0], lightmap_uv: [0.0, 1.0] },
            ],
            indices: vec![0, 3, 2, 0, 2, 1],
            sections: vec![SectionRange { first_index: 0, index_count: 6 }],
            lightmap_uvs: false,
        };
        let wall_slot = MaterialSlot {
            path: "Synth.WallMat".into(),
            diffuse: Vec::new(),
            constant: Some([0.5, 0.5, 0.5]),
            blend: Blend::Opaque,
            unlit: false,
            clip: DEFAULT_CLIP,
            sky: None,
            normal_candidates: Vec::new(),
            emissive_candidates: Vec::new(),
            specular_candidates: Vec::new(),
            diffuse_tint: [1.0; 3],
            emissive_color: [0.0; 3],
            specular_color: DEFAULT_DIELECTRIC_SPECULAR_COLOR,
            specular_power: DEFAULT_SPECULAR_POWER,
            snow_overlay: [0.0; 4],
            extra: None,
        };
        let id = Instance::new(&Affine::IDENTITY);
        let front_bounds = instances_world_bounds(front_wall.local_bounds(), std::slice::from_ref(&id));
        let side_bounds = instances_world_bounds(side_wall.local_bounds(), std::slice::from_ref(&id));
        let mut plan = DrawPlan {
            meshes: vec![front_wall, side_wall],
            slots: vec![wall_slot],
            lightings: Vec::new(),
            batches: vec![
                Batch {
                    key: BatchKey { mesh: 0, section: 0, material: Some(0), lighting: None, two_sided: false, mirrored: false },
                    instances: vec![id],
                    bounds: front_bounds,
                },
                Batch {
                    key: BatchKey { mesh: 1, section: 0, material: Some(0), lighting: None, two_sided: false, mirrored: false },
                    instances: vec![id],
                    bounds: side_bounds,
                },
            ],
            dynamic_placements: DetMap::new(),
            stats: PlanStats::default(),
        };

        // Wide 600 uu decal centered at x = 100 on the -Y front wall: unclipped it would run from
        // x = +400 (left) to x = -200 (right), overhanging 200 uu past the corner at x = 0!
        let decal = DecalProjection {
            level: "Synth_P".into(),
            material: crate::material::DMAT_GRAFITTO_BURRITO_PATH.into(),
            texture: "Prop_Decals.GraffitoBurrito_Dif".into(),
            hit_location: [100.0, 0.0, 0.0],
            hit_normal: [0.0, -1.0, 0.0],
            hit_tangent: [1.0, 0.0, 0.0],
            hit_binormal: [0.0, 0.0, 1.0],
            width: 600.0,
            height: 200.0,
            tile_x: 1.0,
            tile_y: 1.0,
            offset_x: 0.0,
            offset_y: 0.0,
            decal_rotation_deg: 0.0,
        };
        let added = append_allowlisted_decal_quads(&mut plan, &[decal], &[]);
        assert_eq!(added, 1);
        let batch = plan.batches.last().unwrap();
        let mesh = &plan.meshes[batch.key.mesh as usize];
        assert_eq!(mesh.path, "OpenWillow.DecalQuad.Clipped");
        assert!(!mesh.vertices.is_empty() && !mesh.indices.is_empty());

        let mut min_x = f32::INFINITY;
        let mut max_x = f32::NEG_INFINITY;
        let mut max_u = f32::NEG_INFINITY;
        let mut min_u = f32::INFINITY;
        for v in &mesh.vertices {
            min_x = min_x.min(v.position[0]);
            max_x = max_x.max(v.position[0]);
            min_u = min_u.min(v.uv[0]);
            max_u = max_u.max(v.uv[0]);
            // Clipped vertices stay strictly on the biased front wall plane (y = -1.5), never on the side wall!
            assert!(
                (v.position[1] - (-DECAL_SURFACE_BIAS_UU)).abs() < 1e-3,
                "decal vertex must stay on biased front wall plane, got {:?}",
                v.position
            );
            assert!(
                v.position[0] >= -1e-3 && v.position[0] <= 300.0 + 1e-3,
                "decal must never overhang past wall corners [0, 300], got x={}",
                v.position[0]
            );
            assert!(
                v.position[2] >= -100.0 - 1e-3 && v.position[2] <= 100.0 + 1e-3,
                "decal must stay inside height [-100, +100], got z={}",
                v.position[2]
            );
        }
        assert!((min_x - 0.0).abs() < 1e-3, "right edge clipped at corner x=0, got {min_x}");
        assert!((max_x - 300.0).abs() < 1e-3, "left edge clipped at x=300, got {max_x}");
        // Proportional un-stretched UVs: x=300 -> lx = -200/600 = -1/3 -> u = 1/6; x=0 -> lx = +100/600 = +1/6 -> u = 2/3.
        assert!((min_u - (1.0 / 6.0)).abs() < 1e-3, "expected left clipped u=1/6, got {min_u}");
        assert!((max_u - (2.0 / 3.0)).abs() < 1e-3, "expected right clipped u=2/3, got {max_u}");

        // Verify CCW outward-facing winding in screen space from outside the -Y wall.
        let view = frame::view_matrix([150.0, -500.0, 0.0], Rotator::new(0, 16384, 0)).unwrap();
        for tri in mesh.indices.chunks_exact(3) {
            let p = |i: u32| {
                let v = &mesh.vertices[i as usize];
                view.apply([v.position[0], v.position[1], v.position[2], 1.0])
            };
            let (a, b, c) = (p(tri[0]), p(tri[1]), p(tri[2]));
            let cross2 = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
            assert!(cross2 > 0.0, "clipped decal triangle must be CCW front-facing, cross2={cross2}");
        }
    }

    #[test]
    fn decal_rotation_turns_clockwise_around_view_axis_without_mirroring() {
        let base = DecalProjection {
            level: "Synth_P".into(),
            material: crate::material::DMAT_GRAFITTO_BURRITO_PATH.into(),
            texture: "Prop_Decals.GraffitoBurrito_Dif".into(),
            hit_location: [0.0, 0.0, 0.0],
            hit_normal: [-1.0, 0.0, 0.0],
            hit_tangent: [0.0, -1.0, 0.0],
            hit_binormal: [0.0, 0.0, 1.0],
            width: 200.0,
            height: 100.0,
            tile_x: 1.0,
            tile_y: 1.0,
            offset_x: 0.0,
            offset_y: 0.0,
            decal_rotation_deg: 90.0,
        };
        let inst = build_decal_quad_instance(&base).expect("valid rotated decal");
        // At +90 deg clockwise when looking along +X: local +X (right -> down = -Z) and local +Y (down -> left = -Y).
        let plus_x = inst.world.apply([0.5, 0.0, 0.0, 1.0]);
        let plus_y = inst.world.apply([0.0, 0.5, 0.0, 1.0]);
        assert!((plus_x[2] - (-100.0)).abs() < 1e-3, "rotated +U should point -Z: {plus_x:?}");
        assert!((plus_y[1] - (-50.0)).abs() < 1e-3, "rotated +V should point -Y: {plus_y:?}");
    }

    #[test]
    fn w8_4_decal_material_specs_and_master_world_vertex_paint_gating() {
        // 1. Exact compiled BL2 decal channel modes & blend modes (basepass_fog_sky_spec.md §3.2).
        let floor = decal_material_spec("Prop_Decals.DMat_StainedFloor", None, None, None, None, None);
        assert_eq!(floor.blend, Blend::Modulate);
        assert!(floor.unlit);
        assert_eq!(floor.channel_mode, DecalChannelMode::BlueChannel);
        // Blue channel only: tex_rgb = [0.9, 0.8, 0.2] -> C_mod = [0.2, 0.2, 0.2].
        let floor_out = floor.evaluate_modulate([0.9, 0.8, 0.2], 1.0, 1.0);
        assert!((floor_out[0] - 0.2).abs() < 1e-5 && (floor_out[2] - 0.2).abs() < 1e-5);

        let grunge = decal_material_spec("Prop_Decals.DMat_Grunge_03", None, None, None, None, None);
        assert_eq!(grunge.blend, Blend::Modulate);
        assert_eq!(
            grunge.channel_mode,
            DecalChannelMode::GreenChannelNeutralLerp {
                neutral_lerp: [0.3, 0.2, 0.1]
            }
        );
        // Green channel = 0.0 -> lerp(0.0, 1.0, (0.3, 0.2, 0.1)) = (0.3, 0.2, 0.1).
        let grunge_out = grunge.evaluate_modulate([0.9, 0.0, 0.9], 1.0, 1.0);
        assert!((grunge_out[0] - 0.3).abs() < 1e-5);
        assert!((grunge_out[1] - 0.2).abs() < 1e-5);
        assert!((grunge_out[2] - 0.1).abs() < 1e-5);

        let graf = decal_material_spec("Prop_Decals.DMat_GrafittoBurrito", None, None, None, None, None);
        assert_eq!(graf.blend, Blend::Modulate);
        assert_eq!(graf.channel_mode, DecalChannelMode::RgbPlusBrightness { brightness: 0.2 });
        let graf_out = graf.evaluate_modulate([0.1, 0.2, 0.3], 1.0, 1.0);
        assert!((graf_out[0] - 0.3).abs() < 1e-5 && (graf_out[1] - 0.4).abs() < 1e-5 && (graf_out[2] - 0.5).abs() < 1e-5);

        let parking = decal_material_spec("Prop_Decals.Materials.DMat_ParkingLine", None, None, None, None, None);
        assert_eq!(parking.blend, Blend::Translucent);
        assert!(!parking.unlit);
        let (p_rgb, p_a) = parking.evaluate_translucent([0.8, 0.8, 0.8, 1.0], 1.0);
        assert!((p_rgb[0] - 0.6).abs() < 1e-5 && (p_a - 0.2).abs() < 1e-5);

        let tire = decal_material_spec("Prop_Decals.Materials.DMat_TireMarks", None, None, None, None, None);
        assert_eq!(tire.blend, Blend::Translucent);
        let (t_rgb, t_a) = tire.evaluate_translucent([0.6, 0.2, 0.2, 1.0], 1.0);
        assert_eq!(t_rgb, [0.01, 0.01, 0.01]);
        assert!((t_a - 0.3).abs() < 1e-5);

        // 2. Master_World OverrideVertexColors is enabled ONLY when sw_VertexPaint == true.
        let mut lib = MaterialLibrary::default();
        let mut mw_off = crate::material::MaterialInfo::empty();
        mw_off.base = Some(crate::material::MASTER_WORLD_PATH.into());
        mw_off.static_switches = vec![("sw_VertexPaint".into(), false)];
        lib.materials.insert("Synth.MW_NoVP".into(), mw_off);

        let mut mw_on = crate::material::MaterialInfo::empty();
        mw_on.base = Some(crate::material::MASTER_WORLD_PATH.into());
        mw_on.static_switches = vec![("sw_VertexPaint".into(), true)];
        lib.materials.insert("Synth.MW_WithVP".into(), mw_on);

        let empty_sm = SceneMaterial {
            class: "Engine.MaterialInstanceConstant".into(),
            parent: Some(crate::material::MASTER_WORLD_PATH.into()),
            textures: Vec::new(),
            two_sided: None,
            status: MaterialStatus::Read,
        };
        let slot_off = MaterialSlot::new("Synth.MW_NoVP", &empty_sm, Some(&lib));
        let slot_on = MaterialSlot::new("Synth.MW_WithVP", &empty_sm, Some(&lib));
        assert!(
            !crate::material::unpack_specular_power_and_master_world(slot_off.specular_power).1,
            "Master_World with sw_VertexPaint=false must NOT pack OverrideVertexColors flag"
        );
        assert!(
            crate::material::unpack_specular_power_and_master_world(slot_on.specular_power).1,
            "Master_World with sw_VertexPaint=true MUST pack OverrideVertexColors flag"
        );
    }

    #[test]
    #[ignore = "reads the installed game (OW_BL2_ROOT)"]
    fn w8_4_real_install_sanctuary_decals_audit() {
        use ow_defs::DefStore;
        use ow_defs::identity::IdentityPolicy;
        use ow_object::heap::ObjectSpace;
        use std::path::PathBuf;

        let root = std::env::var_os("OW_BL2_ROOT")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2")
            });
        let install = crate::find_install(&root).expect("BL2 install");
        let mut defs = DefStore::open(
            install.cooked.clone(),
            IdentityPolicy::FirstInScanOrder,
            ow_core::ParityMode::Off,
        )
        .expect("DefStore");
        let mut space = ObjectSpace::new();
        let pkg = ow_core::PackageName::parse("Sanctuary_P").unwrap();
        let scene = Scene::load(&mut defs, &mut space, &SceneAssets::new(install.cooked.clone()), &pkg)
            .expect("Scene::load");
        let library = MaterialLibrary::read(&mut defs, &mut space, &scene);
        let total_extracted = library.decals.len();
        let modulate_extracted = library
            .decals
            .iter()
            .filter(|d| {
                library
                    .decal_specs
                    .get(d.material.to_ascii_lowercase().as_str())
                    .is_some_and(|s| s.blend == Blend::Modulate)
            })
            .count();
        let translucent_extracted = library
            .decals
            .iter()
            .filter(|d| {
                library
                    .decal_specs
                    .get(d.material.to_ascii_lowercase().as_str())
                    .is_some_and(|s| s.blend == Blend::Translucent)
            })
            .count();
        let plan = DrawPlan::build_with(&scene, Some(&library));
        let clipped_decal_instances: usize = plan
            .batches
            .iter()
            .filter(|b| {
                plan.meshes
                    .get(b.key.mesh as usize)
                    .is_some_and(|m| m.path.starts_with("OpenWillow.DecalQuad."))
            })
            .map(|b| b.instances.len())
            .sum();
        eprintln!(
            "W8-4 SANCTUARY DECALS AUDIT: extracted={total_extracted} modulate={modulate_extracted} \
             translucent={translucent_extracted} distinct_specs={} clipped_in_plan={clipped_decal_instances} \
             unbacked_skipped={}",
            library.decal_specs.len(),
            plan.stats.decals_skipped_unbacked
        );
        assert!(
            total_extracted >= 250,
            "expected >= 250/293 valid Sanctuary decals extracted (up from 33/293), got {total_extracted}"
        );
        assert!(
            modulate_extracted >= 200,
            "expected >= 200 BLEND_Modulate Sanctuary decals, got {modulate_extracted}"
        );
        assert!(
            clipped_decal_instances > 100,
            "expected > 100 clipped decal instances in Sanctuary DrawPlan, got {clipped_decal_instances}"
        );
    }

    #[test]
    fn back_to_front_into_reuses_scratch_and_matches_back_to_front() {
        let items = [
            (0usize, 0u32, [10.0, 0.0, 0.0]),
            (1, 2, [100.0, 0.0, 0.0]),
            (0, 1, [50.0, 0.0, 0.0]),
            (2, 0, [100.0, 0.0, 0.0]),
        ];
        let eye = [0.0, 0.0, 0.0];
        let expected = back_to_front(&items, eye);
        let mut scratch = Vec::with_capacity(8);
        back_to_front_into(&items, eye, &mut scratch);
        let cap_after_first = scratch.capacity();
        let got: Vec<(usize, u32)> = scratch.iter().map(|&(_, b, i)| (b, i)).collect();
        assert_eq!(got, expected);

        back_to_front_into(&items, eye, &mut scratch);
        assert_eq!(scratch.capacity(), cap_after_first);
        let got2: Vec<(usize, u32)> = scratch.iter().map(|&(_, b, i)| (b, i)).collect();
        assert_eq!(got2, expected);
    }

    #[test]
    fn identity_white_override_colors_merge_batches_while_tinted_overrides_stay_split() {
        let (s, k1, k2, k3) = synth_scene_with_three_placements();
        let mut lighting = SceneLighting::default();
        lighting.components.insert(
            k1,
            ComponentLight {
                light_map: None,
                shadow: None,
                override_colors: Some(vec![[255, 255, 255, 255]; 3]),
            },
        );
        lighting.components.insert(
            k2,
            ComponentLight {
                light_map: None,
                shadow: None,
                override_colors: Some(vec![[255, 255, 255, 255]; 3]),
            },
        );
        lighting.components.insert(
            k3,
            ComponentLight {
                light_map: None,
                shadow: None,
                override_colors: Some(vec![[200, 150, 100, 255]; 3]),
            },
        );

        let plan = DrawPlan::build_lit(&s, None, Some(&lighting));
        // k1 & k2 merge into ONE 2-instance batch (identity all-white override on uncolored mesh);
        // k3 stays in its own 1-instance batch (non-white override vertex colors).
        assert_eq!(plan.batches.len(), 2, "expected 2 batches, got {}", plan.batches.len());
        let merged = plan.batches.iter().filter(|b| b.instances.len() == 2).count();
        assert_eq!(merged, 1);
        assert_eq!(plan.lightings.len(), 1);
    }

    #[test]
    fn sm3_translucent_shadow_fogsheet_is_retained_while_uncompiled_or_zero_opacity_stays_skipped() {
        use crate::material::{DiffuseSource, FOGSHEET_MASTER, MaterialInfo, MaterialLibrary};

        let build_plan_for = |sm3_guid: Option<[u8; 16]>, opacity: f32| {
            let (s, _, _, _) = synth_scene_with_three_placements();
            let mut info = MaterialInfo::empty();
            info.blend = Blend::Translucent;
            info.base = Some(FOGSHEET_MASTER.into());
            info.diffuse = DiffuseSource::None;
            info.sm3_material_id = sm3_guid;
            info.scalars = vec![("Opacity".into(), opacity)];
            info.vectors = vec![("Color".into(), [0.0, 0.0, 0.0, 1.0])];
            let mut lib = MaterialLibrary::default();
            lib.materials.insert("Mats.Ice".into(), info);
            DrawPlan::build_with(&s, Some(&lib))
        };

        // 1. SM3-compiled black shadow fogsheet with Opacity > 0 is retained for Sm3RuntimeScene
        //    (`untextured_twa` -> `TwaBatchAction::KeepSm3Only`).
        let kept = build_plan_for(Some([7u8; 16]), 1.0);
        assert_eq!(kept.stats.blended_skipped, 0);
        assert_eq!(kept.batches.len(), 1);
        assert!(is_sm3_translucent_fogsheet_slot(&kept.slots[0]));

        // 2. Without a compiled SM3 shader GUID, black shadow fogsheet stays skipped.
        let uncompiled = build_plan_for(None, 1.0);
        assert_eq!(uncompiled.stats.blended_skipped, 3);
        assert!(uncompiled.batches.is_empty());

        // 3. Zero-opacity fogsheet stays skipped even with an SM3 GUID.
        let zero_op = build_plan_for(Some([7u8; 16]), 0.0);
        assert_eq!(zero_op.stats.blended_skipped, 3);
        assert!(zero_op.batches.is_empty());
    }
}
