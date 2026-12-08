//! Owner: lane H8-MATERIALS (extended by V1-WHITE-BOXES-AND-MATERIALS). What a scene's materials say about how to draw
//! them, read from the packages after [`Scene::load`]: the base material's blend mode, lighting model, two-sidedness
//! and opacity mask clip value, the textures its cooked resource lists, its expression classes, the chain's named
//! scalars and vectors, the diffuse/normal/emissive candidates and tint/emissive colours, and the sky dome's inputs.
//!
//! AI-assisted (Claude Code; extended by Antigravity / Gemini 4 Neon). Decisions:
//! `docs/decisions/2026-11/2026-11-16-58-*`, `docs/decisions/2026-12/2026-12-07-15-*`.
//!
//! **Where the rules come from.** Every rule is ported from `tools/prepare_level.py`, cited at its use, and stays
//! **UNVERIFIED** in the running game:
//! - blend mode, lighting model and `TwoSided` (`Scene.material_metadata`), read here from the base `Material` of
//!   the chain;
//! - the cooked texture list (`cooked_texture_references`, the recovered 832/46 material resource prefix: two empty
//!   arrays, a resource int, a GUID, a resource int, then the texture-reference array, refused unless the arrays are
//!   empty and the count fits), read from the base material's untagged tail ([`DefStore::raw_tail`]);
//! - `REGULAR_DIFFUSE_FALLBACKS` (replacing the Sanctuary HLS walkway master's luminosity atlas with its same-package
//!   regular diffuse atlas), `INSPECTED_COLOR_FALLBACKS` (including the glacier primary-layer approximation), and
//!   `INSPECTED_SCENE_MATERIAL_RECIPES` (host visual approximations, UNVERIFIED);
//! - the diffuse of a material whose chain names no diffuse by parameter, in order: an inspected fallback or scene
//!   recipe, else a sole unnamed `MaterialExpressionTextureSampleParameter2D_<n>` sample whose texture ends in `_Dif`
//!   (`unnamed_diffuse_candidate`), else from the cooked list a sole `_Dif`/`_Diff` `Texture2D`, else (for opaque or
//!   masked materials only) a deterministic primary `_Dif`/`_Diff` when multiple `_Dif` textures exist (preferring
//!   non-overlay/non-detail/non-stub textures), else a non-auxiliary `Texture2D`, else for an opaque material with an
//!   empty cooked list the constant of an unconnected `DiffuseColor` input (`unconnected_diffuse_constant`), else for
//!   an untextured opaque/masked/unlit material a colour vector parameter (`VectorParameterValues`);
//! - normal-map candidates (`Channel::Normal`, inspected fallbacks, and cooked `_Nrm`/`_Norm`/`_NM`/`_N` `Texture2D`
//!   fallbacks), emissive-map candidates (`Channel::Emissive`, inspected fallbacks/recipes, and cooked `_Emis`/`_Emi`
//!   `Texture2D` fallbacks), linear `diffuse_tint` (`INSPECTED_DIFFUSE_TINTS`, `INSPECTED_UNLIT_COLOR_MULTIPLIERS`, or
//!   non-zero diffuse tint vector parameters), and linear `emissive_color` (`INSPECTED_EMISSIVE_MULTIPLIERS`,
//!   `INSPECTED_UNLIT_CONSTANT_COLORS`, inspected recipes, or emissive vector/scalar parameters);
//! - the sky dome's inputs (`Scene.native_sky_approximation`, `docs/verification/NATIVE_SKY_APPROXIMATION.md`): for a
//!   chain whose base is [`SKY_MASTER`], the `Transition_Track` strip and the `clouds` texture, and the scalars
//!   `Time_of_Day`, `sky_brightness`, `p_CouldBrightness` and `cloud_cap_opacity`.
//!
//! **Where a node-graph evaluator would fit.** Cooked materials keep only their parameter expressions (their graphs
//! are stripped); [`MaterialInfo::expression_classes`] counts what survives. An evaluator of the surviving graph, or of
//! a hand-authored replacement graph, would replace [`DiffuseSource`] and the sky inputs with a compiled shader per
//! material; the renderer's material slot (`draw::MaterialSlot`) is the seam it would plug into.
//!
//! Status: UNVERIFIED as the game's look; the rules are host visual approximations ported from `tools/prepare_level.py`,
//! not confirmed against the running game.

use ow_core::{DetMap, ObjectPath, OrderedMap};
use ow_defs::DefStore;
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{ClassId, ObjRef};
use ow_object::layout::PropKind;
use ow_object::value::Value;
use ow_package::PackageId;

use crate::draw::{
    Channel, DiffuseCandidate, channel_for_parameter, diffuse_candidates, emissive_candidates,
    normal_candidates,
};
use crate::scene::{
    self, Holder, Scene, SceneMaterial, SceneTexture, read, read_bool, read_float, read_object,
    read_objects, struct_field,
};

/// The stripped master graph the tool approximates as a time-of-day sky (`prepare_level.py` `NATIVE_SKY_MASTER`).
pub const SKY_MASTER: &str = "Common_Materials.Sky.Mat_SkyTimeOfDay_Master";
/// The strip's width: `Time_of_Day / 256` is the column (`prepare_level.py` `SKY_TIME_AXIS`; UNVERIFIED as the
/// graph's mapping, which is stripped).
pub const SKY_TIME_AXIS: f32 = 256.0;
/// The strip row the clouds take their colour from (`prepare_level.py` `SKY_HORIZON_ROW`).
pub const SKY_HORIZON_ROW: f32 = 0.95;
/// The opacity mask clip value of a base material that declares none (UE3's `Material` default, 1/3).
pub const DEFAULT_CLIP: f32 = 0.3333;
/// How many parents a chain may have.
const MAX_CHAIN: usize = 32;
/// Upper bound on linear RGB tint/colour vector components accepted from cooked `VectorParameterValues`
/// (`prepare_level.py` uses `0 <= value[c] <= 64`).
const MAX_COLOR_COMPONENT: f32 = 64.0;

/// Strips an optional `<Package>:` prefix from a material or texture identity.
fn strip_package_prefix(path: &str) -> &str {
    path.rsplit_once(':').map_or(path, |(_, tail)| tail)
}

/// Same-package regular diffuse replacement for an inspected HLS master instance whose luminosity atlas would
/// otherwise paint walkways neon green/magenta (`prepare_level.py` `REGULAR_DIFFUSE_FALLBACKS`; UNVERIFIED host
/// approximation).
#[derive(Debug, Clone, Copy)]
pub struct RegularDiffuseFallback {
    pub material: &'static str,
    pub parent: &'static str,
    pub regular_material: &'static str,
    pub diffuse_texture: &'static str,
}

/// Ported from `tools/prepare_level.py` `REGULAR_DIFFUSE_FALLBACKS` (UNVERIFIED host approximation).
pub const REGULAR_DIFFUSE_FALLBACKS: &[RegularDiffuseFallback] = &[RegularDiffuseFallback {
    material: "Prop_SancBuildings.Optimization.Mati_SancBuild4a",
    parent: "Prop_SancBuildings.Optimization.Sanc_HLS_Master",
    regular_material: "Prop_SancBuildings.Material.Mati_SancBuild4a",
    diffuse_texture: "Prop_SancBuildings.Textures.SancBuild4a_Dif",
}];

/// Inspected opaque material whose stripped cooked graph carries multiple `_Dif` textures (`prepare_level.py`
/// `INSPECTED_COLOR_FALLBACKS` and `glacier_primary_surface`; UNVERIFIED host approximation).
#[derive(Debug, Clone, Copy)]
pub struct InspectedColorFallback {
    pub material: &'static str,
    /// When `Some`, the chain's base material must match this path; when `None`, the base must be `material` itself.
    pub base: Option<&'static str>,
    pub color: &'static str,
    pub normal: Option<&'static str>,
    pub emissive: Option<&'static str>,
}

/// Ported from `tools/prepare_level.py` `INSPECTED_COLOR_FALLBACKS` and `glacier_primary_surface` (UNVERIFIED host
/// visual approximations; layered blend graphs and UV modulation are not reconstructed).
pub const INSPECTED_COLOR_FALLBACKS: &[InspectedColorFallback] = &[
    InspectedColorFallback {
        material: "Prop_Glacier.Materials.Mat_FrozenLake",
        base: None,
        color: "Prop_Glacier.Textures.FrozenLake",
        normal: Some("Prop_Skybox.MoveMe.Ice_Nrm"),
        emissive: None,
    },
    InspectedColorFallback {
        material: "Env_Sanctuary.Materials.Mat_IceRoadSanctuary",
        base: None,
        color: "Env_Ice.Textures.BrokenRoad_Dif",
        normal: None,
        emissive: None,
    },
    InspectedColorFallback {
        material: "Prop_MoonBase.Materials.Mati_MoonBase_02a",
        base: Some("Prop_MoonBase.Materials.Mat_MoonBase_02a"),
        color: "Prop_MoonBase.Textures.MoonBase02a_Dif",
        normal: Some("Prop_MoonBase.Textures.MoonBase02a_Nrm"),
        emissive: Some("Prop_MoonBase.Textures.MoonBase02a_Emis"),
    },
    InspectedColorFallback {
        material: "Env_Ice.Materials.Mat_PatchySnow",
        base: None,
        color: "Prop_Terrain.Textures.DirtySnow_Dif",
        normal: Some("Prop_Rocks_02.Textures.WasteLandRock_Nrm"),
        emissive: None,
    },
    InspectedColorFallback {
        material: "Prop_Skybox.MoveMe.Mat_SolidSnow",
        base: None,
        color: "Prop_Aliens.Textures.SnowDrift_01_Dif",
        normal: Some("Prop_Rocks_02.Textures.WasteLandRock_Nrm"),
        emissive: None,
    },
    InspectedColorFallback {
        material: "Prop_Terrain.Materials.Mat_InterludeSandTracks",
        base: None,
        color: "Prop_Terrain.Textures.InterludeSandTracks_Dif",
        normal: Some("Prop_Terrain.Textures.InterludeSandTracks_Nrm"),
        emissive: None,
    },
    InspectedColorFallback {
        material: "Env_Ice.Materials.Mat_ColdGrass",
        base: None,
        color: "Prop_Terrain.Textures.LichenTerrian_Dif",
        normal: None,
        emissive: None,
    },
    InspectedColorFallback {
        material: "Env_Ice.Materials.Mat_DirtySnow",
        base: None,
        color: "Prop_Terrain.Textures.DirtySnow_Dif",
        normal: Some("Prop_Rocks_02.Textures.WasteLandRock_Nrm"),
        emissive: None,
    },
    InspectedColorFallback {
        material: "Prop_Icicles.Materials.Mat_Icicles",
        base: None,
        color: "Prop_Aliens.Textures.SnowDrift_01_Dif",
        normal: Some("Prop_Icicles.Textures.IcicleMultiple_Nrm"),
        emissive: None,
    },
    InspectedColorFallback {
        material: "Env_TundraExpress.Materials.Mat_PatchySnow_Skybox01",
        base: None,
        color: "Prop_Terrain.Textures.DirtySnow_Dif",
        normal: Some("Prop_Rocks_02.Textures.WasteLandRock_Nrm"),
        emissive: None,
    },
    InspectedColorFallback {
        material: "Env_Ice.Materials.Mat_DirtySnowDistant",
        base: None,
        color: "Prop_Terrain.Textures.DirtySnow_Dif",
        normal: Some("Prop_Rocks_02.Textures.WasteLandRock_Nrm"),
        emissive: None,
    },
    InspectedColorFallback {
        material: "Prop_Glacier.Materials.Mat_MountainDistant",
        base: None,
        color: "Prop_Skybox.Textures.SkyboxMountainSnow_Dif",
        normal: None,
        emissive: None,
    },
    InspectedColorFallback {
        material: "Prop_Tanks.Materials.Mat_ChemTank02",
        base: None,
        color: "Prop_Tanks.Textures.ChemTank02_Dif",
        normal: None,
        emissive: None,
    },
    // `glacier_primary_surface` (prepare_level.py): Mat_Glacier and Mati_Glacier2x (33 Sanctuary sections).
    InspectedColorFallback {
        material: "Prop_Glacier.Materials.Mat_Glacier",
        base: Some("Prop_Glacier.Materials.Mat_Glacier"),
        color: "Prop_Glacier.Textures.GlacierFront_Dif",
        normal: Some("Prop_Glacier.Textures.GlacierFront_Nrm"),
        emissive: None,
    },
    InspectedColorFallback {
        material: "Prop_Glacier.Materials.Mati_Glacier2x",
        base: Some("Prop_Glacier.Materials.Mat_Glacier"),
        color: "Prop_Glacier.Textures.GlacierFront_Dif",
        normal: Some("Prop_Glacier.Textures.GlacierFront_Nrm"),
        emissive: None,
    },
];

/// Ported from `tools/prepare_level.py` `INSPECTED_SCENE_MATERIAL_RECIPES` (UNVERIFIED host visual approximations).
#[derive(Debug, Clone, Copy)]
struct InspectedSceneRecipe {
    material: &'static str,
    base: &'static str,
    diffuse: Option<&'static str>,
    emissive: Option<&'static str>,
    diffuse_tint: Option<[f32; 3]>,
    emissive_color: Option<[f32; 3]>,
}

const INSPECTED_SCENE_RECIPES: &[InspectedSceneRecipe] = &[
    InspectedSceneRecipe {
        material: "Prop_CustomizationMachine.Materials.Master_CharacterCustomization",
        base: "Prop_CustomizationMachine.Materials.Master_CharacterCustomization",
        diffuse: Some("Prop_CustomizationMachine.Textures.CM_MachineBanner"),
        emissive: Some("FX_Shared_Energy.Textures.EnergySwirls_Dif_Tex"),
        diffuse_tint: None,
        emissive_color: Some([0.24, 2.16, 3.0]),
    },
    InspectedSceneRecipe {
        material: "Prop_Signs_02.Materials.Mat_SanctuaryMoxxis",
        base: "Prop_Signs_02.Materials.Mat_SanctuaryMoxxis",
        diffuse: None,
        emissive: Some("Prop_Signs_02.Textures.SanctuaryMoxxis_Mask"),
        diffuse_tint: None,
        emissive_color: Some([2.2, 0.25, 0.45]),
    },
    InspectedSceneRecipe {
        material: "Prop_Carnival.Materials.Mati_LightStrips_01",
        base: "Prop_Carnival.Materials.Mat_LightStrips_01",
        diffuse: Some("Prop_Carnival.LightStrip_Comp"),
        emissive: Some("Prop_Carnival.LightStrip_Comp"),
        diffuse_tint: None,
        emissive_color: Some([2.0, 2.0, 2.0]),
    },
    InspectedSceneRecipe {
        material: "Prop_Wiretech.MAT_WireXMasWhite",
        base: "Prop_Wiretech.MAT_WireXMasWhite",
        diffuse: Some("Prop_Wiretech.XmasLightBulbs_Dif"),
        emissive: Some("Prop_Wiretech.XmasLightBulbs_Dif"),
        diffuse_tint: None,
        // Warm amber bulb prominence calibrated to match Mati_LightStrips_01 without washing out (UNVERIFIED).
        emissive_color: Some([2.0, 1.24, 0.56]),
    },
    InspectedSceneRecipe {
        material: "Prop_Electronics.Materials.Mat_WorldMap",
        base: "Prop_Electronics.Materials.Mat_WorldMap",
        diffuse: Some("Prop_Electronics.Textures.WorldMap_Comp"),
        emissive: Some("Prop_Electronics.Textures.WorldMap_Comp"),
        diffuse_tint: Some([0.30, 0.72, 0.82]),
        emissive_color: Some([0.30, 0.72, 0.82]),
    },
];

/// Ported from `tools/prepare_level.py` `INSPECTED_DIFFUSE_TINTS` (UNVERIFIED host approximation).
const INSPECTED_DIFFUSE_TINTS: &[(&str, &str, &str)] = &[(
    "Common_Materials.Environment.Master_World",
    "p_diffmod",
    "Prop_SancBuildings.",
)];

/// Ported from `tools/prepare_level.py` `INSPECTED_UNLIT_CONSTANT_COLORS` (UNVERIFIED host approximation).
const INSPECTED_UNLIT_CONSTANT_COLORS: &[(&str, &str, &str)] = &[
    (
        "Common_Materials.Hyperion.Master_HyperionEye_INST",
        "Common_Materials.Hyperion.Master_HyperionEye",
        "p_EyeColorA",
    ),
    (
        "Char_ClapTrap.Materials.Mati_ClapTrapLensTeal",
        "Common_Materials.Hyperion.Master_HyperionEye",
        "p_EyeColorA",
    ),
];

/// Ported from `tools/prepare_level.py` `INSPECTED_UNLIT_COLOR_MULTIPLIERS` (UNVERIFIED host approximation).
const INSPECTED_UNLIT_COLOR_MULTIPLIERS: &[(&str, &str, &str)] = &[(
    "Prop_MoonBase.Materials.Mati_Moon",
    "Prop_MoonBase.Materials.Mat_Moon",
    "p_moonColor",
)];

/// Ported from `tools/prepare_level.py` `INSPECTED_EMISSIVE_MULTIPLIERS` (UNVERIFIED host approximation).
const INSPECTED_EMISSIVE_MULTIPLIERS: &[(&str, &str, &str)] = &[(
    "Prop_CustomizationMachine.Materials.CM_Mat",
    "Common_Materials.Environment.Master_World",
    "p_EmissiveScale",
)];

/// Priority-ordered vector parameter names treated as a diffuse tint multiplier (UNVERIFIED host approximation).
/// Deliberately restricted to explicit diffuse-tint names so generic shader parameters (`p_Color`, `p_Tint`) that
/// drive masked overlays or secondary layers do not darken or blow out unrelated meshes.
const DIFFUSE_TINT_PARAMS: &[&str] = &[
    "p_diffmod",
    "p_diffusetint",
    "diffusetint",
    "diffuse_tint",
];

/// Priority-ordered vector parameter names treated as a constant colour fallback when a material has no diffuse
/// texture at all (UNVERIFIED host approximation).
const UNTEXTURED_COLOR_PARAMS: &[&str] = &[
    "p_diffusecolor",
    "diffusecolor",
    "diffuse_color",
    "p_basecolor",
    "basecolor",
    "p_color",
    "color",
    "p_tint",
    "tint",
    "p_diffmod",
    "p_eyecolora",
];

/// Priority-ordered vector parameter names treated as an emissive colour/multiplier (UNVERIFIED host approximation).
const EMISSIVE_COLOR_PARAMS: &[&str] = &[
    "p_emissivecolor",
    "emissivecolor",
    "emissive_color",
    "p_emissive_color",
    "p_emissivetint",
    "emissivetint",
    "p_emissivescale",
    "emissivescale",
    "p_glowcolor",
    "glowcolor",
    "glow_color",
    "p_glow_color",
];

/// Priority-ordered scalar parameter names treated as an emissive intensity multiplier (UNVERIFIED host approximation).
const EMISSIVE_SCALAR_PARAMS: &[&str] = &[
    "p_emissiveintensity",
    "emissiveintensity",
    "emissive_intensity",
    "p_emissivemult",
    "emissivemult",
    "emissive_mult",
    "p_emissivepower",
    "emissivepower",
    "p_glowintensity",
    "glowintensity",
    "p_emissivebrightness",
    "emissivebrightness",
];

/// A material's blend mode, by its `EBlendMode` name.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum Blend {
    #[default]
    Opaque,
    Masked,
    Translucent,
    Additive,
    Modulate,
}

impl Blend {
    /// The blend of an `EBlendMode` value name; `None` for a name this renderer has no rule for.
    pub fn from_name(name: &str) -> Option<Blend> {
        Some(match name {
            "BLEND_Opaque" => Blend::Opaque,
            "BLEND_Masked" => Blend::Masked,
            "BLEND_Translucent" => Blend::Translucent,
            "BLEND_Additive" => Blend::Additive,
            "BLEND_Modulate" => Blend::Modulate,
            _ => return None,
        })
    }

    /// Drawn with depth writes (opaque and masked) or after them, sorted (the others).
    pub fn writes_depth(self) -> bool {
        matches!(self, Blend::Opaque | Blend::Masked)
    }
}

/// Where a material's diffuse comes from.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub enum DiffuseSource {
    /// Named by a diffuse parameter: the candidates of `draw::diffuse_candidates`.
    Named,
    /// Replaced by a same-package regular diffuse (`REGULAR_DIFFUSE_FALLBACKS`; UNVERIFIED host approximation).
    RegularFallback(String),
    /// Selected by an inspected colour fallback, glacier primary surface, or scene recipe (`INSPECTED_COLOR_FALLBACKS`;
    /// UNVERIFIED host approximation).
    InspectedFallback(String),
    /// A sole unnamed sample parameter whose texture ends in `_Dif`.
    Unnamed(String),
    /// The sole `_Dif`/`_Diff` `Texture2D` of the cooked list.
    CookedDif(String),
    /// Deterministic primary `_Dif`/`_Diff` `Texture2D` from a cooked list with multiple `_Dif` textures (opaque or
    /// masked materials only; UNVERIFIED host approximation).
    CookedPrimaryDif(String),
    /// A non-auxiliary `Texture2D` of the cooked list (opaque or masked materials only).
    CookedSole(String),
    /// An unconnected `DiffuseColor` input's constant, as linear colour: its `Color` bytes through
    /// [`crate::lighting::linear_color`], as UE3's `FLinearColor` converts an `FColor` (UNVERIFIED for BL2; the tool
    /// takes the bytes over 255).
    Constant([f32; 3]),
    /// A linear RGB colour read from `VectorParameterValues` (or `INSPECTED_UNLIT_CONSTANT_COLORS`) on an untextured
    /// material (UNVERIFIED host approximation).
    VectorColor([f32; 3]),
    /// None of the rules applies.
    None,
}

impl DiffuseSource {
    /// The texture this source names, if any.
    pub fn texture(&self) -> Option<&str> {
        match self {
            DiffuseSource::RegularFallback(t)
            | DiffuseSource::InspectedFallback(t)
            | DiffuseSource::Unnamed(t)
            | DiffuseSource::CookedDif(t)
            | DiffuseSource::CookedPrimaryDif(t)
            | DiffuseSource::CookedSole(t) => Some(t),
            _ => None,
        }
    }

    /// The linear RGB constant colour this source names, if any.
    pub fn constant_color(&self) -> Option<[f32; 3]> {
        match self {
            DiffuseSource::Constant(c) | DiffuseSource::VectorColor(c) => Some(*c),
            _ => None,
        }
    }

    /// The label the report counts by.
    pub fn label(&self) -> &'static str {
        match self {
            DiffuseSource::Named => "named",
            DiffuseSource::RegularFallback(_) => "regular diffuse fallback",
            DiffuseSource::InspectedFallback(_) => "inspected colour fallback",
            DiffuseSource::Unnamed(_) => "unnamed sample parameter",
            DiffuseSource::CookedDif(_) => "sole cooked _Dif texture",
            DiffuseSource::CookedPrimaryDif(_) => "primary cooked _Dif texture",
            DiffuseSource::CookedSole(_) => "sole cooked texture",
            DiffuseSource::Constant(_) => "unconnected DiffuseColor constant",
            DiffuseSource::VectorColor(_) => "vector parameter constant colour",
            DiffuseSource::None => "none",
        }
    }
}

/// The sky dome's inputs (module documentation).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct SkyInputs {
    /// The time-of-day strip (`Transition_Track`).
    pub strip: String,
    /// The cloud texture (`clouds`), sampled as data.
    pub clouds: String,
    pub time_of_day: f32,
    pub sky_brightness: f32,
    pub cloud_brightness: f32,
    pub cloud_cap_opacity: f32,
}

impl SkyInputs {
    /// The strip column the time of day selects (`Time_of_Day / 256`).
    pub fn column(&self) -> f32 {
        self.time_of_day / SKY_TIME_AXIS
    }
}

/// What the packages say about one material.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct MaterialInfo {
    /// The chain's base `Material`, if it was reached.
    pub base: Option<String>,
    /// The base's `BlendMode` value name, and the blend it maps to (an unmapped name draws opaque).
    pub blend_name: Option<String>,
    pub blend: Blend,
    /// The base's `LightingModel` value name.
    pub lighting_model: Option<String>,
    pub two_sided: Option<bool>,
    pub opacity_mask_clip: f32,
    /// The base's cooked texture list, by object path.
    pub cooked_textures: Vec<String>,
    /// The class paths of the base's surviving expressions.
    pub expression_classes: Vec<String>,
    /// The chain's named scalars, base defaults first, each nearer level replacing a name in place.
    pub scalars: Vec<(String, f32)>,
    /// The chain's named RGBA vectors (`VectorParameterValues` / `MaterialExpressionVectorParameter`), base defaults
    /// first, each nearer level replacing a name in place.
    pub vectors: Vec<(String, [f32; 4])>,
    pub diffuse: DiffuseSource,
    /// Normal-map texture paths (`Channel::Normal` parameters, inspected fallbacks, and cooked `_Nrm`/`_Norm` fallbacks).
    pub normal_candidates: Vec<String>,
    /// Emissive-map texture paths (`Channel::Emissive` parameters, inspected fallbacks, and cooked `_Emis`/`_Emi` fallbacks).
    pub emissive_candidates: Vec<String>,
    /// Linear RGB diffuse tint multiplier (default `[1.0, 1.0, 1.0]`; UNVERIFIED host approximation).
    pub diffuse_tint: [f32; 3],
    /// Linear RGB emissive colour / multiplier (default `[0.0, 0.0, 0.0]`; UNVERIFIED host approximation).
    pub emissive_color: [f32; 3],
    pub sky: Option<SkyInputs>,
    /// Why part of the material could not be read; the rest keeps what was read.
    pub error: Option<String>,
}

impl MaterialInfo {
    /// An empty opaque, lit `MaterialInfo` with default tint `[1.0, 1.0, 1.0]` and emissive `[0.0, 0.0, 0.0]`.
    pub fn empty() -> MaterialInfo {
        MaterialInfo {
            base: None,
            blend_name: None,
            blend: Blend::Opaque,
            lighting_model: None,
            two_sided: None,
            opacity_mask_clip: DEFAULT_CLIP,
            cooked_textures: Vec::new(),
            expression_classes: Vec::new(),
            scalars: Vec::new(),
            vectors: Vec::new(),
            diffuse: DiffuseSource::None,
            normal_candidates: Vec::new(),
            emissive_candidates: Vec::new(),
            diffuse_tint: [1.0, 1.0, 1.0],
            emissive_color: [0.0, 0.0, 0.0],
            sky: None,
            error: None,
        }
    }

    /// `MLM_Unlit`: drawn with its colour as is, no light.
    pub fn unlit(&self) -> bool {
        self.lighting_model.as_deref() == Some("MLM_Unlit")
    }

    /// A named scalar of the chain.
    pub fn scalar(&self, name: &str) -> Option<f32> {
        let folded = name.to_lowercase();
        self.scalars
            .iter()
            .find(|(n, _)| n.to_lowercase() == folded)
            .map(|&(_, v)| v)
    }

    /// A named RGBA vector of the chain.
    pub fn vector(&self, name: &str) -> Option<[f32; 4]> {
        let folded = name.to_lowercase();
        self.vectors
            .iter()
            .find(|(n, _)| n.to_lowercase() == folded)
            .map(|&(_, v)| v)
    }
}

/// Every scene material's [`MaterialInfo`], and the textures the fallback rules name that the scene does not hold.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Default)]
pub struct MaterialLibrary {
    pub materials: OrderedMap<String, MaterialInfo>,
    /// Textures named only by a cooked list, by object path.
    pub textures: OrderedMap<String, SceneTexture>,
}

impl MaterialLibrary {
    /// Reads every material of `scene` through `defs` and `space` (the store and space the scene was loaded with).
    pub fn read(defs: &mut DefStore, space: &mut ObjectSpace, scene: &Scene) -> MaterialLibrary {
        let mut library = MaterialLibrary::default();
        let classes = (
            defs.class_id(space, "Engine.MaterialInstance"),
            defs.class_id(space, "Engine.Material"),
        );
        let mut resolved_refs: ResolvedRefCache = DetMap::new();
        let mut level_paths: LevelPathCache = DetMap::new();
        for (path, material) in scene.materials.iter() {
            let info = match &classes {
                (Ok(instance), Ok(base)) => {
                    let mut reader = Reader {
                        defs,
                        space,
                        scene,
                        instance: *instance,
                        base: *base,
                        extra: &mut library.textures,
                        resolved_refs: &mut resolved_refs,
                        level_paths: &mut level_paths,
                    };
                    reader.material(path, material)
                }
                (Err(e), _) | (_, Err(e)) => MaterialInfo {
                    error: Some(e.to_string()),
                    ..MaterialInfo::empty()
                },
            };
            library.materials.insert(path.clone(), info);
        }
        library
    }

    /// Registers every extra cooked-only texture held by this library into `scene.textures` so
    /// [`Scene::decode_texture`] can decode them directly without going through the library.
    pub fn register_textures_into(&self, scene: &mut Scene) {
        for (path, texture) in self.textures.iter() {
            scene.register_texture(path.clone(), texture.clone());
        }
    }

    /// The class and holder of texture `path`: the scene's, or one a cooked list named.
    pub fn texture(&self, scene: &Scene, path: &str) -> Option<SceneTexture> {
        scene
            .textures
            .get(path)
            .or_else(|| self.textures.get(path))
            .cloned()
    }

    /// Ensures every terrain layer's diffuse texture path is registered in `scene.textures` or `self.textures`
    /// so [`decode_texture`] can decode it on demand during GPU upload (lane V4 wiring; UNVERIFIED).
    ///
    /// When a layer's `diffuse_texture_path` is absent, also checks `layer.material_path` against this library's
    /// material rules (including inspected fallbacks and cooked `_Dif` discovery).
    pub fn prepare_terrain_textures(
        &mut self,
        defs: &mut DefStore,
        space: &mut ObjectSpace,
        scene: &Scene,
        meshes: &mut [ow_assets::terrain::TerrainMesh],
    ) {
        if meshes.is_empty() {
            return;
        }
        let mut level_tex_index: Option<DetMap<String, (PackageId, i32, String)>> = None;
        for mesh in meshes.iter_mut() {
            for layer in &mut mesh.layers {
                if layer.diffuse_texture_path.is_none()
                    && let Some(mat_path) = layer.material_path.clone()
                {
                    let resolved = self.resolve_material_paths(defs, space, scene, &mat_path);
                    if let Some(best) = crate::draw::pick_from(&resolved.diffuse, &|_| true) {
                        layer.diffuse_texture_path = Some(best.path.clone());
                    }
                }
                if let Some(raw_path) = layer.diffuse_texture_path.clone()
                    && let Some(canonical) = self.ensure_texture_registered(
                        defs,
                        space,
                        scene,
                        &raw_path,
                        &mut level_tex_index,
                    )
                {
                    layer.diffuse_texture_path = Some(canonical);
                }
            }
        }
    }

    /// Resolves diffuse candidates, optional normal-map candidates, and linear tint for every unique material path
    /// referenced by `batches`, registering any newly discovered textures in `self.textures` so [`decode_texture`]
    /// can decode them during `BspRenderer::from_batches` (lane V4 wiring; UNVERIFIED).
    pub fn prepare_bsp_materials(
        &mut self,
        defs: &mut DefStore,
        space: &mut ObjectSpace,
        scene: &Scene,
        batches: &[ow_assets::bsp::BspSurfaceBatch],
    ) -> DetMap<String, BspMaterialPaths> {
        let mut out: DetMap<String, BspMaterialPaths> = DetMap::new();
        if batches.is_empty() {
            return out;
        }
        let mut level_tex_index: Option<DetMap<String, (PackageId, i32, String)>> = None;
        for batch in batches {
            let Some(mat_path) = batch.material_path.as_deref() else {
                continue;
            };
            if out.contains_key(mat_path) {
                continue;
            }
            let mut paths = self.resolve_material_paths(defs, space, scene, mat_path);
            for cand in &mut paths.diffuse {
                if let Some(canonical) = self.ensure_texture_registered(
                    defs,
                    space,
                    scene,
                    &cand.path,
                    &mut level_tex_index,
                ) {
                    cand.path = canonical;
                }
            }
            for cand in &mut paths.normal {
                if let Some(canonical) = self.ensure_texture_registered(
                    defs,
                    space,
                    scene,
                    &cand.path,
                    &mut level_tex_index,
                ) {
                    cand.path = canonical;
                }
            }
            out.insert(mat_path.to_string(), paths);
        }
        out
    }

    /// Finds `raw_path` in `scene.textures` / `self.textures` (exact or case-insensitive / stripped-prefix), else
    /// locates it across `scene.levels` exports or `defs.find` and registers it in `self.textures`.
    fn ensure_texture_registered(
        &mut self,
        defs: &mut DefStore,
        space: &mut ObjectSpace,
        scene: &Scene,
        raw_path: &str,
        level_tex_index: &mut Option<DetMap<String, (PackageId, i32, String)>>,
    ) -> Option<String> {
        if scene.textures.contains_key(raw_path) || self.textures.contains_key(raw_path) {
            return Some(raw_path.to_string());
        }
        let want_short = strip_package_prefix(raw_path);
        if let Some((k, _)) = scene
            .textures
            .iter()
            .find(|(k, _)| strip_package_prefix(k).eq_ignore_ascii_case(want_short))
        {
            return Some(k.clone());
        }
        if let Some((k, _)) = self
            .textures
            .iter()
            .find(|(k, _)| strip_package_prefix(k).eq_ignore_ascii_case(want_short))
        {
            return Some(k.clone());
        }
        let index = level_tex_index.get_or_insert_with(|| {
            let mut map = DetMap::new();
            for level in &scene.levels {
                let pkg = defs.packages().get(level.package);
                let count = i32::try_from(pkg.exports.len()).unwrap_or(i32::MAX);
                for exp in 1..=count {
                    let Ok(obj) = pkg.object(exp) else { continue };
                    if obj.class == 0 {
                        continue;
                    }
                    let Ok(cls) = pkg.path_of(obj.class) else {
                        continue;
                    };
                    if !scene::TEXTURE_CLASSES.contains(&cls.as_str()) {
                        continue;
                    }
                    if let Ok(rel) = pkg.path_of(exp) {
                        map.entry(rel.to_ascii_lowercase())
                            .or_insert((level.package, exp, cls.clone()));
                    }
                    if let Ok(full) = scene::full_path(pkg, exp) {
                        map.entry(full.to_ascii_lowercase())
                            .or_insert((level.package, exp, cls));
                    }
                }
            }
            map
        });
        let folded = want_short.to_ascii_lowercase();
        let found = index.get(&folded).cloned().or_else(|| {
            folded
                .split_once('.')
                .and_then(|(_, rest)| index.get(rest))
                .cloned()
        });
        if let Some((package, export, class)) = found {
            let pkg = defs.packages().get(package);
            let canonical = scene::full_path(pkg, export).unwrap_or_else(|_| raw_path.to_string());
            let holder = Some(Holder {
                package,
                file: pkg.name.clone(),
                export,
            });
            if !scene.textures.contains_key(canonical.as_str())
                && !self.textures.contains_key(canonical.as_str())
            {
                self.textures
                    .insert(canonical.clone(), SceneTexture { class, holder });
            }
            return Some(canonical);
        }
        // Fallback: resolve via DefStore across cooked packages.
        let obj_path = ObjectPath::parse(want_short).ok()?;
        let found = defs.find(space, &obj_path).ok()??;
        let obj = space.heap.get(found).ok()?;
        let class = space
            .classes
            .get_layout(obj.class)
            .map(|l| l.path().as_str().to_string())
            .unwrap_or_default();
        if !scene::TEXTURE_CLASSES.contains(&class.as_str()) {
            return None;
        }
        let (package, export) = match obj.origin {
            Origin::Export { package, index } | Origin::Resource { package, index } if index > 0 => {
                (package, index)
            }
            _ => return None,
        };
        let pkg = defs.packages().get(package);
        let canonical = scene::full_path(pkg, export).ok()?;
        let holder = Some(Holder {
            package,
            file: pkg.name.clone(),
            export,
        });
        if !scene.textures.contains_key(canonical.as_str())
            && !self.textures.contains_key(canonical.as_str())
        {
            self.textures
                .insert(canonical.clone(), SceneTexture { class, holder });
        }
        Some(canonical)
    }

    /// Resolves diffuse candidates, normal candidates, and linear tint for a material path (used by BSP and
    /// terrain material lookup; reads extra materials through `defs`/`space` when not present in `scene.materials`).
    fn resolve_material_paths(
        &mut self,
        defs: &mut DefStore,
        space: &mut ObjectSpace,
        scene: &Scene,
        mat_path: &str,
    ) -> BspMaterialPaths {
        let want_short = strip_package_prefix(mat_path);
        // 1. Check already-read scene/library materials (exact, then stripped-prefix case-insensitive).
        let existing_key = if scene.materials.contains_key(mat_path) {
            Some(mat_path.to_string())
        } else {
            scene
                .materials
                .iter()
                .find(|(k, _)| strip_package_prefix(k).eq_ignore_ascii_case(want_short))
                .map(|(k, _)| k.clone())
        };
        if let Some(key) = existing_key
            && let Some(scene_mat) = scene.materials.get(key.as_str())
        {
            let info = self.materials.get(key.as_str());
            return bsp_paths_from_material(scene_mat, info);
        }

        // 2. Not in scene.materials (e.g. a BSP-only or terrain-only material): read on demand via Reader.
        let mut temp_mat = SceneMaterial {
            class: String::new(),
            parent: None,
            textures: Vec::new(),
            two_sided: None,
            status: scene::MaterialStatus::Read,
        };
        let info = if let (Ok(instance), Ok(base)) = (
            defs.class_id(space, "Engine.MaterialInstance"),
            defs.class_id(space, "Engine.Material"),
        ) {
            // Collect TextureParameterValues from the instance chain and Expressions from the base Material so
            // named diffuse/normal params resolve on BSP-only / terrain-only materials too.
            collect_chain_textures(
                defs,
                space,
                scene,
                instance,
                base,
                want_short,
                &mut temp_mat,
                &mut self.textures,
            );
            let mut resolved_refs: ResolvedRefCache = DetMap::new();
            let mut level_paths: LevelPathCache = DetMap::new();
            let mut reader = Reader {
                defs,
                space,
                scene,
                instance,
                base,
                extra: &mut self.textures,
                resolved_refs: &mut resolved_refs,
                level_paths: &mut level_paths,
            };
            reader.material(want_short, &temp_mat)
        } else {
            MaterialInfo::empty()
        };
        bsp_paths_from_material(&temp_mat, Some(&info))
    }

    /// Resolves a character or weapon material chain (`MaterialInstance` -> base `Material`) through `defs`/`space`,
    /// registering any discovered `Texture2D` holders in `self.textures` so [`decode_texture`] can decode them.
    ///
    /// Strictly excludes `Common_Textures.Stub.*` from normal and emissive candidates and zeroes `emissive_color`
    /// unless a non-stub emissive candidate exists so viewmodel materials never blow out to white (**UNVERIFIED**
    /// host material resolution).
    pub fn resolve_skinned_material(
        &mut self,
        defs: &mut DefStore,
        space: &mut ObjectSpace,
        scene: &Scene,
        mat_path: &str,
    ) -> SkinnedMaterialResolved {
        let want_short = strip_package_prefix(mat_path);
        let mut temp_mat = SceneMaterial {
            class: String::new(),
            parent: None,
            textures: Vec::new(),
            two_sided: None,
            status: scene::MaterialStatus::Read,
        };
        let info = if let (Ok(instance), Ok(base)) = (
            defs.class_id(space, "Engine.MaterialInstance"),
            defs.class_id(space, "Engine.Material"),
        ) {
            collect_chain_textures(
                defs,
                space,
                scene,
                instance,
                base,
                want_short,
                &mut temp_mat,
                &mut self.textures,
            );
            let mut resolved_refs: ResolvedRefCache = DetMap::new();
            let mut level_paths: LevelPathCache = DetMap::new();
            let mut reader = Reader {
                defs,
                space,
                scene,
                instance,
                base,
                extra: &mut self.textures,
                resolved_refs: &mut resolved_refs,
                level_paths: &mut level_paths,
            };
            reader.material(want_short, &temp_mat)
        } else {
            MaterialInfo::empty()
        };

        let mut level_tex_index: Option<DetMap<String, (PackageId, i32, String)>> = None;
        let mut register = |path: &str| -> String {
            self.ensure_texture_registered(defs, space, scene, path, &mut level_tex_index)
                .unwrap_or_else(|| path.to_string())
        };

        let mut diffuse: Vec<DiffuseCandidate> = diffuse_candidates(&temp_mat)
            .into_iter()
            .filter(|c| !c.stub)
            .collect();
        if diffuse.is_empty()
            && let Some(t) = info.diffuse.texture()
            && !is_stub_texture(t)
        {
            diffuse.push(DiffuseCandidate {
                path: t.to_string(),
                priority: 0,
                stub: false,
            });
        }
        for c in &mut diffuse {
            c.path = register(&c.path);
        }

        let mut normal: Vec<DiffuseCandidate> = normal_candidates(&temp_mat)
            .into_iter()
            .filter(|c| !c.stub)
            .collect();
        for nrm in &info.normal_candidates {
            if !is_stub_texture(nrm) && !normal.iter().any(|c| c.path == *nrm) {
                normal.push(DiffuseCandidate {
                    path: nrm.clone(),
                    priority: 0,
                    stub: false,
                });
            }
        }
        for c in &mut normal {
            c.path = register(&c.path);
        }

        let mut emissive: Vec<DiffuseCandidate> = emissive_candidates(&temp_mat)
            .into_iter()
            .filter(|c| !c.stub)
            .collect();
        for emis in &info.emissive_candidates {
            if !is_stub_texture(emis) && !emissive.iter().any(|c| c.path == *emis) {
                emissive.push(DiffuseCandidate {
                    path: emis.clone(),
                    priority: 0,
                    stub: false,
                });
            }
        }
        for c in &mut emissive {
            c.path = register(&c.path);
        }

        // Collect all non-stub named texture parameters (e.g. `p_Masks`, `p_Pattern`, `p_Diffuse`, `p_Normal`)
        // for Master_Gun paint and normal-map resolution.
        let mut named_textures: DetMap<String, String> = DetMap::new();
        for tex in &temp_mat.textures {
            if let Some(param) = &tex.parameter
                && !is_stub_texture(&tex.path)
            {
                let key = param.to_ascii_lowercase();
                let canonical = register(&tex.path);
                named_textures.entry(key).or_insert(canonical);
            }
        }

        // Ensure standard normal parameter names (`p_Normal`, `Normal`, `NormalMap`, `Normal_Map`, etc.) appear in
        // `normal` candidates even if a cooked instance didn't match earlier alias passes.
        for key in SKINNED_NORMAL_PARAMS {
            if let Some(path) = named_textures.get(*key)
                && !is_stub_texture(path)
                && !normal.iter().any(|c| c.path == *path)
            {
                normal.push(DiffuseCandidate {
                    path: path.clone(),
                    priority: 95,
                    stub: false,
                });
            }
        }

        // Decode primary non-stub normal, `p_Masks`, and `p_Pattern`/`p_Camo` textures when present and decodable.
        let normal_texture = normal
            .iter()
            .filter(|c| !c.stub && !is_stub_texture(&c.path))
            .find_map(|c| decode_texture(defs, scene, self, &c.path).ok());
        let masks_texture = SKINNED_MASKS_PARAMS
            .iter()
            .find_map(|key| named_textures.get(*key))
            .filter(|p| !is_stub_texture(p))
            .and_then(|p| decode_texture(defs, scene, self, p).ok());
        let pattern_texture = SKINNED_PATTERN_PARAMS
            .iter()
            .find_map(|key| named_textures.get(*key))
            .filter(|p| !is_stub_texture(p))
            .and_then(|p| decode_texture(defs, scene, self, p).ok());

        // Keep emissive strictly zeroed unless an actual non-stub emissive texture exists (prevents white blowout).
        let emissive_color = if !emissive.is_empty()
            && info.emissive_color.iter().all(|c| c.is_finite() && *c >= 0.0)
            && info.emissive_color.iter().any(|&c| c > 0.0)
        {
            info.emissive_color
        } else {
            [0.0, 0.0, 0.0]
        };

        let master_gun_params = extract_master_gun_params(
            info.base.as_deref(),
            &named_textures,
            &info.scalars,
            &info.vectors,
            emissive_color,
        );

        let alpha_clip = (info.blend == Blend::Masked).then_some(info.opacity_mask_clip.clamp(0.0, 1.0));
        let constant_color = info.diffuse.constant_color();

        SkinnedMaterialResolved {
            base: info.base.clone(),
            diffuse,
            normal,
            emissive,
            diffuse_tint: info.diffuse_tint,
            emissive_color,
            constant_color,
            alpha_clip,
            named_textures,
            scalars: info.scalars,
            vectors: info.vectors,
            normal_texture,
            masks_texture,
            pattern_texture,
            master_gun_params,
        }
    }
}

/// Priority-ordered lowercase parameter names for skinned normal maps (**UNVERIFIED** host approximation).
const SKINNED_NORMAL_PARAMS: &[&str] = &[
    "p_normal",
    "normal",
    "normalmap",
    "normal_map",
    "p_normalmap",
    "p_nrm",
    "p_detailnormal",
];

/// Priority-ordered lowercase parameter names for `Master_Gun` stacked mask textures (**UNVERIFIED**).
const SKINNED_MASKS_PARAMS: &[&str] = &["p_masks", "masks", "p_mask", "mask_map"];

/// Priority-ordered lowercase parameter names for `Master_Gun` pattern/camo textures (**UNVERIFIED**).
const SKINNED_PATTERN_PARAMS: &[&str] = &["p_pattern", "p_camo", "p_patterntex", "pattern", "camo"];

/// Clean-room GPU uniform inputs for Borderlands 2 `Master_Gun` weapon shading, extracted from
/// `MaterialInstanceConstant` chains following our clean-room notes in `tools/weapon_paint_model.py` and
/// `docs/TOOLING.md`.
///
/// **Status: UNVERIFIED** in the running game (AGENTS.md rule 7); every parameter mapping, default, and shading
/// coefficient is a clean-room host approximation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MasterGunGpuParams {
    /// Whether live GPU `Master_Gun` paint evaluation is active for this section.
    pub enabled: bool,
    /// Base weapon colour (`p_DColor`, linear RGB).
    pub d_color: [f32; 3],
    /// Zone A (`p_Masks` lower-half red) midtone, highlight, and shadow linear RGB colours.
    pub midtone_a: [f32; 3],
    pub hilight_a: [f32; 3],
    pub shadow_a: [f32; 3],
    /// Zone B (`p_Masks` lower-half green) midtone, highlight, and shadow linear RGB colours.
    pub midtone_b: [f32; 3],
    pub hilight_b: [f32; 3],
    pub shadow_b: [f32; 3],
    /// Zone C (`p_Masks` lower-half blue) midtone, highlight, and shadow linear RGB colours.
    pub midtone_c: [f32; 3],
    pub hilight_c: [f32; 3],
    pub shadow_c: [f32; 3],
    /// Upper-half red highlight map scalar (`p_HighlightsIntensity`).
    pub highlights_intensity: f32,
    /// Upper-half green shadow map scalar (`p_ShadowsIntensity`).
    pub shadows_intensity: f32,
    /// Pattern/camo tint (`p_PatternColor`, linear RGB).
    pub pattern_color: [f32; 3],
    /// Per-zone squared mask weights for the pattern layer (`p_PatternChannelScale`).
    pub pattern_channel_scale: [f32; 3],
    /// Pattern UV `[scale_u, scale_v, offset_u, offset_v]` (`p_PatternScalePosition` / `p_PatternUV` / `p_PatternScale`).
    pub pattern_scale_offset: [f32; 4],
    /// `0.0` multiplies paint by pattern; `1.0` replaces paint with pattern (`p_ReplacePattern`).
    pub replace_pattern: f32,
    /// Metallic/specular reflection tint (`p_ReflectColor`, linear RGB).
    pub reflect_color: [f32; 3],
    /// Per-zone reflection weights (`p_ReflectionChannelScale`).
    pub reflect_channel_scale: [f32; 3],
    /// `0.0` additive reflection tint, `1.0` colour-tinted metallic reflection (`p_ReflectColorScale`).
    pub reflect_color_scale: f32,
    /// Edge-wear metallic boost (`p_Wear`, `UNVERIFIED` clean-room approximation).
    pub wear: f32,
    /// Blinn-Phong specular exponent (`p_SpecPower` / `p_SpecularPower`, `UNVERIFIED`).
    pub spec_power: f32,
    /// `p_Diffuse` detail atlas channel (`0` = R, `1` = G, `2` = B, `3` = luminance / full RGB).
    pub detail_channel: u32,
    /// Compiled `Master_Gun` albedo scale (`0.4` in `tools/weapon_paint_model.py`, default `0.45`; `UNVERIFIED`).
    pub diffuse_scale: f32,
    /// Optional linear RGB emissive colour if an emissive source is present (zeroed by default).
    pub emissive_color: [f32; 3],
}

impl Default for MasterGunGpuParams {
    fn default() -> Self {
        let base = [0.22, 0.24, 0.27];
        Self {
            enabled: false,
            d_color: base,
            midtone_a: base,
            hilight_a: base,
            shadow_a: base,
            midtone_b: base,
            hilight_b: base,
            shadow_b: base,
            midtone_c: base,
            hilight_c: base,
            shadow_c: base,
            highlights_intensity: 1.0,
            shadows_intensity: 1.0,
            pattern_color: [1.0, 1.0, 1.0],
            pattern_channel_scale: [0.0, 0.0, 0.0],
            pattern_scale_offset: [1.0, 1.0, 0.0, 0.0],
            replace_pattern: 0.0,
            reflect_color: [0.35, 0.38, 0.42],
            reflect_channel_scale: [0.6, 0.6, 0.6],
            reflect_color_scale: 0.5,
            wear: 0.35,
            spec_power: 24.0,
            detail_channel: 3,
            diffuse_scale: 0.45,
            emissive_color: [0.0, 0.0, 0.0],
        }
    }
}

impl MasterGunGpuParams {
    /// Returns a copy with all floats finite and clamped to safe GPU shading ranges.
    pub fn sanitized(self) -> Self {
        let clean_rgb = |c: [f32; 3], fallback: [f32; 3]| -> [f32; 3] {
            if c.iter().all(|v| v.is_finite() && *v >= 0.0) {
                [c[0].min(8.0), c[1].min(8.0), c[2].min(8.0)]
            } else {
                fallback
            }
        };
        let clean_f = |v: f32, lo: f32, hi: f32, fallback: f32| -> f32 {
            if v.is_finite() { v.clamp(lo, hi) } else { fallback }
        };
        let d_color = clean_rgb(self.d_color, [0.22, 0.24, 0.27]);
        let midtone_a = clean_rgb(self.midtone_a, d_color);
        let midtone_b = clean_rgb(self.midtone_b, d_color);
        let midtone_c = clean_rgb(self.midtone_c, d_color);
        let pat_uv = if self.pattern_scale_offset.iter().all(|v| v.is_finite()) {
            [
                self.pattern_scale_offset[0].clamp(-64.0, 64.0),
                self.pattern_scale_offset[1].clamp(-64.0, 64.0),
                self.pattern_scale_offset[2].clamp(-64.0, 64.0),
                self.pattern_scale_offset[3].clamp(-64.0, 64.0),
            ]
        } else {
            [1.0, 1.0, 0.0, 0.0]
        };
        Self {
            enabled: self.enabled,
            d_color,
            midtone_a,
            hilight_a: clean_rgb(self.hilight_a, midtone_a),
            shadow_a: clean_rgb(self.shadow_a, midtone_a),
            midtone_b,
            hilight_b: clean_rgb(self.hilight_b, midtone_b),
            shadow_b: clean_rgb(self.shadow_b, midtone_b),
            midtone_c,
            hilight_c: clean_rgb(self.hilight_c, midtone_c),
            shadow_c: clean_rgb(self.shadow_c, midtone_c),
            highlights_intensity: clean_f(self.highlights_intensity, 0.0, 4.0, 1.0),
            shadows_intensity: clean_f(self.shadows_intensity, 0.0, 4.0, 1.0),
            pattern_color: clean_rgb(self.pattern_color, [1.0, 1.0, 1.0]),
            pattern_channel_scale: clean_rgb(self.pattern_channel_scale, [0.0, 0.0, 0.0]),
            pattern_scale_offset: pat_uv,
            replace_pattern: clean_f(self.replace_pattern, 0.0, 1.0, 0.0),
            reflect_color: clean_rgb(self.reflect_color, [0.35, 0.38, 0.42]),
            reflect_channel_scale: clean_rgb(self.reflect_channel_scale, [0.6, 0.6, 0.6]),
            reflect_color_scale: clean_f(self.reflect_color_scale, 0.0, 1.0, 0.5),
            wear: clean_f(self.wear, 0.0, 2.0, 0.35),
            spec_power: clean_f(self.spec_power, 2.0, 128.0, 24.0),
            detail_channel: self.detail_channel.min(3),
            diffuse_scale: clean_f(self.diffuse_scale, 0.05, 2.0, 0.45),
            emissive_color: clean_rgb(self.emissive_color, [0.0, 0.0, 0.0]),
        }
    }
}

/// Extracts [`MasterGunGpuParams`] from a resolved material chain's base path, named textures, scalars, and vectors.
///
/// Accepts both the compiled BL2 parameter names from `tools/weapon_paint_model.py` (`p_AColorMidtone`,
/// `p_PatternScalePosition`, etc.) and common shorthand aliases (`p_MidtoneA`, `p_PatternScale`, `p_PatternUV`,
/// `p_Wear`, `p_SpecPower`, `p_SpecularPower`). Returns `None` when the chain shows no `Master_Gun` indicators.
///
/// **Status: UNVERIFIED** clean-room extraction (AGENTS.md rule 7).
pub fn extract_master_gun_params(
    base: Option<&str>,
    named_textures: &DetMap<String, String>,
    scalars: &[(String, f32)],
    vectors: &[(String, [f32; 4])],
    emissive_color: [f32; 3],
) -> Option<MasterGunGpuParams> {
    let find_scalar = |names: &[&str]| -> Option<f32> {
        for &name in names {
            if let Some(&(_, v)) = scalars
                .iter()
                .find(|(n, _)| n.eq_ignore_ascii_case(name))
                && v.is_finite()
            {
                return Some(v);
            }
        }
        None
    };
    let find_vec4 = |names: &[&str]| -> Option<[f32; 4]> {
        for &name in names {
            if let Some(&(_, v)) = vectors
                .iter()
                .find(|(n, _)| n.eq_ignore_ascii_case(name))
                && v.iter().all(|c| c.is_finite())
            {
                return Some(v);
            }
        }
        None
    };
    let find_rgb = |names: &[&str], default: [f32; 3]| -> [f32; 3] {
        find_vec4(names)
            .and_then(valid_rgb)
            .unwrap_or(default)
    };

    let has_base = base.is_some_and(|b| b.to_ascii_lowercase().contains("master_gun"));
    let has_masks = SKINNED_MASKS_PARAMS
        .iter()
        .any(|k| named_textures.contains_key(*k));
    let has_pattern = SKINNED_PATTERN_PARAMS
        .iter()
        .any(|k| named_textures.contains_key(*k));
    let has_paint_vec = find_vec4(&[
        "p_dcolor",
        "p_acolormidtone",
        "p_midtonea",
        "p_bcolormidtone",
        "p_midtoneb",
        "p_ccolormidtone",
        "p_midtonec",
    ])
    .is_some();

    if !(has_base || has_masks || has_paint_vec) {
        return None;
    }

    let d_color = find_rgb(&["p_dcolor"], [0.22, 0.24, 0.27]);

    let midtone_a = find_rgb(&["p_acolormidtone", "p_midtonea"], d_color);
    let hilight_a = find_rgb(&["p_acolorhilight", "p_hilighta", "p_highlighta"], midtone_a);
    let shadow_a = find_rgb(&["p_acolorshadow", "p_shadowa"], midtone_a);

    let midtone_b = find_rgb(&["p_bcolormidtone", "p_midtoneb"], d_color);
    let hilight_b = find_rgb(&["p_bcolorhilight", "p_hilightb", "p_highlightb"], midtone_b);
    let shadow_b = find_rgb(&["p_bcolorshadow", "p_shadowb"], midtone_b);

    let midtone_c = find_rgb(&["p_ccolormidtone", "p_midtonec"], d_color);
    let hilight_c = find_rgb(&["p_ccolorhilight", "p_hilightc", "p_highlightc"], midtone_c);
    let shadow_c = find_rgb(&["p_ccolorshadow", "p_shadowc"], midtone_c);

    let highlights_intensity =
        find_scalar(&["p_highlightsintensity", "p_highlightintensity"]).unwrap_or(1.0);
    let shadows_intensity =
        find_scalar(&["p_shadowsintensity", "p_shadowintensity"]).unwrap_or(1.0);

    let pattern_color = find_rgb(&["p_patterncolor"], [1.0, 1.0, 1.0]);
    let default_pat_scale = if has_pattern {
        [0.7, 0.7, 0.7]
    } else {
        [0.0, 0.0, 0.0]
    };
    let pattern_channel_scale =
        find_rgb(&["p_patternchannelscale", "p_patternchannel"], default_pat_scale);
    let pattern_scale_offset =
        if let Some(v) = find_vec4(&["p_patternscaleposition", "p_patternuv", "p_patternscale"]) {
            let sx = if v[0].abs() > 1e-4 { v[0] } else { 1.0 };
            let sy = if v[1].abs() > 1e-4 { v[1] } else { 1.0 };
            [sx, sy, v[2], v[3]]
        } else if let Some(s) = find_scalar(&["p_patternscale", "p_patternuv"]) {
            let s = if s.abs() > 1e-4 { s } else { 1.0 };
            [s, s, 0.0, 0.0]
        } else {
            [1.0, 1.0, 0.0, 0.0]
        };
    let replace_pattern = find_scalar(&["p_replacepattern"]).unwrap_or(0.0);

    let reflect_color = find_rgb(&["p_reflectcolor"], [0.35, 0.38, 0.42]);
    let reflect_channel_scale =
        find_rgb(&["p_reflectionchannelscale", "p_reflectchannelscale"], [0.6, 0.6, 0.6]);
    let reflect_color_scale = find_scalar(&["p_reflectcolorscale"]).unwrap_or(0.5);

    let wear = find_scalar(&["p_wear", "p_edgewear", "p_wearamount"]).unwrap_or(0.35);
    let spec_power =
        find_scalar(&["p_specpower", "p_specularpower", "p_gloss"]).unwrap_or(24.0);

    Some(
        MasterGunGpuParams {
            enabled: true,
            d_color,
            midtone_a,
            hilight_a,
            shadow_a,
            midtone_b,
            hilight_b,
            shadow_b,
            midtone_c,
            hilight_c,
            shadow_c,
            highlights_intensity,
            shadows_intensity,
            pattern_color,
            pattern_channel_scale,
            pattern_scale_offset,
            replace_pattern,
            reflect_color,
            reflect_channel_scale,
            reflect_color_scale,
            wear,
            spec_power,
            detail_channel: 3,
            diffuse_scale: 0.45,
            emissive_color,
        }
        .sanitized(),
    )
}

/// Resolved texture candidates, parameters, and safe shading values for a skinned character or weapon material
/// (**UNVERIFIED** host approximation).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct SkinnedMaterialResolved {
    pub base: Option<String>,
    pub diffuse: Vec<DiffuseCandidate>,
    pub normal: Vec<DiffuseCandidate>,
    pub emissive: Vec<DiffuseCandidate>,
    pub diffuse_tint: [f32; 3],
    pub emissive_color: [f32; 3],
    pub constant_color: Option<[f32; 3]>,
    pub alpha_clip: Option<f32>,
    /// Lowercase parameter name -> registered texture path (non-stub entries, child-overrides-parent order).
    pub named_textures: DetMap<String, String>,
    pub scalars: Vec<(String, f32)>,
    pub vectors: Vec<(String, [f32; 4])>,
    /// Decoded tangent-space normal map (`p_Normal`, `Normal`, `NormalMap`, `Normal_Map`, or cooked `_Nrm`).
    pub normal_texture: Option<ow_assets::texture::TextureAsset>,
    /// Decoded `Master_Gun` stacked light/zone mask texture (`p_Masks`).
    pub masks_texture: Option<ow_assets::texture::TextureAsset>,
    /// Decoded `Master_Gun` pattern/camo texture (`p_Pattern`, `p_Camo`).
    pub pattern_texture: Option<ow_assets::texture::TextureAsset>,
    /// Extracted GPU `Master_Gun` paint/wear/specular parameters (`UNVERIFIED`).
    pub master_gun_params: Option<MasterGunGpuParams>,
}

impl SkinnedMaterialResolved {
    pub fn scalar(&self, name: &str) -> Option<f32> {
        let folded = name.to_ascii_lowercase();
        self.scalars
            .iter()
            .find(|(n, _)| n.to_ascii_lowercase() == folded)
            .map(|&(_, v)| v)
    }

    pub fn vector(&self, name: &str) -> Option<[f32; 4]> {
        let folded = name.to_ascii_lowercase();
        self.vectors
            .iter()
            .find(|(n, _)| n.to_ascii_lowercase() == folded)
            .map(|&(_, v)| v)
    }

    pub fn named_texture(&self, name: &str) -> Option<&str> {
        self.named_textures
            .get(&name.to_ascii_lowercase())
            .map(String::as_str)
    }
}

/// Resolved texture candidates and linear tint for one BSP (or terrain) material (UNVERIFIED host approximation).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct BspMaterialPaths {
    pub diffuse: Vec<DiffuseCandidate>,
    pub normal: Vec<DiffuseCandidate>,
    pub tint: [f32; 3],
}

impl Default for BspMaterialPaths {
    fn default() -> Self {
        Self {
            diffuse: Vec::new(),
            normal: Vec::new(),
            tint: [1.0, 1.0, 1.0],
        }
    }
}

fn is_stub_texture(path: &str) -> bool {
    path.to_ascii_lowercase().contains("common_textures.stub.")
}

fn bsp_paths_from_material(
    scene_mat: &SceneMaterial,
    info: Option<&MaterialInfo>,
) -> BspMaterialPaths {
    let mut diffuse = diffuse_candidates(scene_mat);
    let mut normal = normal_candidates(scene_mat);
    let mut tint = [1.0, 1.0, 1.0];
    if let Some(info) = info {
        tint = info.diffuse_tint;
        if let DiffuseSource::RegularFallback(t) = &info.diffuse {
            diffuse = vec![DiffuseCandidate {
                path: t.clone(),
                priority: 100,
                stub: is_stub_texture(t),
            }];
        } else if diffuse.is_empty()
            && let Some(t) = info.diffuse.texture()
        {
            diffuse.push(DiffuseCandidate {
                path: t.to_string(),
                priority: 0,
                stub: is_stub_texture(t),
            });
        }
        for nrm in &info.normal_candidates {
            if !normal.iter().any(|c| c.path == *nrm) {
                normal.push(DiffuseCandidate {
                    path: nrm.clone(),
                    priority: 0,
                    stub: is_stub_texture(nrm),
                });
            }
        }
    }
    BspMaterialPaths {
        diffuse,
        normal,
        tint,
    }
}

/// Registers one `Texture2D`/`TextureCube` object reference into `extra` (if absent from `scene.textures`) and
/// appends a [`scene::MaterialTexture`] entry onto `out_mat`.
#[allow(clippy::too_many_arguments)]
fn record_chain_texture(
    defs: &DefStore,
    space: &ObjectSpace,
    scene: &Scene,
    extra: &mut OrderedMap<String, SceneTexture>,
    out_mat: &mut SceneMaterial,
    tex_ref: ObjRef,
    parameter: Option<String>,
    from: scene::TextureSource,
    depth: u32,
) {
    if let Ok(tex_obj) = space.heap.get(tex_ref)
        && let Origin::Export { package, index } | Origin::Resource { package, index } =
            tex_obj.origin
        && index > 0
    {
        let pkg = defs.packages().get(package);
        if let Ok(tex_path) = scene::full_path(pkg, index) {
            let class = space
                .classes
                .get_layout(tex_obj.class)
                .map(|l| l.path().as_str().to_string())
                .unwrap_or_default();
            if !scene.textures.contains_key(tex_path.as_str())
                && !extra.contains_key(tex_path.as_str())
            {
                extra.insert(
                    tex_path.clone(),
                    SceneTexture {
                        class,
                        holder: Some(Holder {
                            package,
                            file: pkg.name.clone(),
                            export: index,
                        }),
                    },
                );
            }
            out_mat.textures.push(scene::MaterialTexture {
                path: tex_path,
                parameter,
                from,
                depth,
            });
        }
    }
}

/// Walks a `MaterialInstance` parent chain and its base `Material` for a BSP/terrain-only material, recording both
/// `TextureParameterValues` (`TextureSource::Instance`) and base `Material.Expressions` (`TextureSource::Expression`)
/// onto `out_mat` while registering referenced texture holders into `extra`.
#[allow(clippy::too_many_arguments)]
fn collect_chain_textures(
    defs: &mut DefStore,
    space: &mut ObjectSpace,
    scene: &Scene,
    instance_class: ClassId,
    base_class: ClassId,
    mat_path: &str,
    out_mat: &mut SceneMaterial,
    extra: &mut OrderedMap<String, SceneTexture>,
) {
    let Ok(object) = ObjectPath::parse(mat_path) else {
        return;
    };
    let Ok(mut cursor) = defs.find(space, &object) else {
        return;
    };
    for depth in 0..MAX_CHAIN {
        let Some(m) = cursor else { break };
        if defs.ensure_loaded(space, m).is_err() {
            break;
        }
        let Ok(obj_class) = space.heap.get(m).map(|obj| obj.class) else {
            break;
        };
        if space.classes.is_child_of(obj_class, instance_class) {
            if let Ok(Some(Value::Array(items))) = read(space, m, "TextureParameterValues") {
                let mut entries: Vec<(Option<String>, ObjRef)> = Vec::new();
                for item in items.iter() {
                    let param = match struct_field(space, item, "ParameterName") {
                        Some(Value::Name(n)) => {
                            let s = space.names.text(*n);
                            (s != "None").then(|| s.to_string())
                        }
                        _ => None,
                    };
                    if let Some(Value::Object(Some(tex_ref))) =
                        struct_field(space, item, "ParameterValue")
                    {
                        entries.push((param, *tex_ref));
                    }
                }
                for (param, tex_ref) in entries {
                    record_chain_texture(
                        defs,
                        space,
                        scene,
                        extra,
                        out_mat,
                        tex_ref,
                        param,
                        scene::TextureSource::Instance,
                        depth as u32,
                    );
                }
            }
            cursor = read_object(space, m, "Parent").ok().flatten();
            continue;
        }
        if space.classes.is_child_of(obj_class, base_class) {
            let expr_refs: Vec<ObjRef> =
                if let Ok(Some(Value::Array(items))) = read(space, m, "Expressions") {
                    items
                        .iter()
                        .filter_map(|v| match v {
                            Value::Object(Some(r)) => Some(*r),
                            _ => None,
                        })
                        .collect()
                } else {
                    Vec::new()
                };
            for expr_ref in expr_refs {
                if defs.ensure_loaded(space, expr_ref).is_err() {
                    continue;
                }
                if let Ok(Some(tex_ref)) = read_object(space, expr_ref, "Texture") {
                    let param = match read(space, expr_ref, "ParameterName") {
                        Ok(Some(Value::Name(n))) => {
                            let s = space.names.text(*n);
                            (s != "None").then(|| s.to_string())
                        }
                        _ => None,
                    };
                    record_chain_texture(
                        defs,
                        space,
                        scene,
                        extra,
                        out_mat,
                        tex_ref,
                        param,
                        scene::TextureSource::Expression,
                        depth as u32,
                    );
                }
            }
        }
        break;
    }
}

type ResolvedRefCache = DetMap<(PackageId, i32), Result<Option<(PackageId, i32)>, String>>;
type LevelPathCache = DetMap<PackageId, DetMap<String, Vec<i32>>>;

/// The reads of one library.
struct Reader<'a> {
    defs: &'a mut DefStore,
    space: &'a mut ObjectSpace,
    scene: &'a Scene,
    instance: ClassId,
    base: ClassId,
    extra: &'a mut OrderedMap<String, SceneTexture>,
    resolved_refs: &'a mut ResolvedRefCache,
    level_paths: &'a mut LevelPathCache,
}

impl Reader<'_> {
    fn material(&mut self, path: &str, material: &SceneMaterial) -> MaterialInfo {
        let mut info = MaterialInfo::empty();
        let (base, immediate_parent) = match self.chain(path, &mut info) {
            Ok((base, parent)) => (base, parent),
            Err(e) => {
                info.error = Some(e);
                (None, None)
            }
        };
        if let Some(regular_tex) = self.regular_diffuse_fallback(path, immediate_parent.as_deref())
        {
            info.diffuse = DiffuseSource::RegularFallback(regular_tex);
        } else {
            info.diffuse = diffuse_source_for(path, material, &info, &|t| self.texture_class(t));
        }
        // `unconnected_diffuse_constant`: an opaque material with no diffuse and an empty cooked list.
        if info.diffuse == DiffuseSource::None
            && info.blend == Blend::Opaque
            && info.cooked_textures.is_empty()
            && info.error.is_none()
            && let Some(constant) = base.and_then(|b| unconnected_constant(self.space, b))
        {
            info.diffuse = DiffuseSource::Constant(constant);
        }
        // Untextured vector-parameter colour fallback (opaque/masked only so blended decals stay skipped).
        if info.diffuse == DiffuseSource::None
            && matches!(info.blend, Blend::Opaque | Blend::Masked)
            && let Some(rgb) = untextured_vector_color(path, &info)
        {
            info.diffuse = DiffuseSource::VectorColor(rgb);
        }
        info.normal_candidates = resolve_normal_candidates(path, material, &info, &|t| {
            self.texture_class(t)
        });
        info.emissive_candidates = resolve_emissive_candidates(path, material, &info, &|t| {
            self.texture_class(t)
        });
        info.diffuse_tint = resolve_diffuse_tint(path, &info);
        info.emissive_color = resolve_emissive_color(path, &info);
        if info.base.as_deref() == Some(SKY_MASTER) {
            info.sky = sky_inputs(material, &info);
        }
        info
    }

    /// Checks `REGULAR_DIFFUSE_FALLBACKS` (`prepare_level.py`) and ensures the replacement texture is registered in
    /// `scene.textures` or `self.extra` so it can be decoded.
    fn regular_diffuse_fallback(
        &mut self,
        path: &str,
        immediate_parent: Option<&str>,
    ) -> Option<String> {
        let short = strip_package_prefix(path);
        let entry = REGULAR_DIFFUSE_FALLBACKS
            .iter()
            .find(|e| e.material.eq_ignore_ascii_case(short))?;
        let parent = immediate_parent.map(strip_package_prefix)?;
        if !parent.eq_ignore_ascii_case(entry.parent) {
            return None;
        }
        let tex_path = entry.diffuse_texture;
        if self.texture_class(tex_path).as_deref() == Some("Engine.Texture2D") {
            return Some(tex_path.to_string());
        }
        let object = ObjectPath::parse(tex_path).ok()?;
        let found = self.defs.find(self.space, &object).ok()??;
        let (located_path, class, holder) = self.locate(found).ok()?;
        if class != "Engine.Texture2D" {
            return None;
        }
        if !self.scene.textures.contains_key(located_path.as_str())
            && !self.extra.contains_key(located_path.as_str())
        {
            self.extra
                .insert(located_path.clone(), SceneTexture { class, holder });
        }
        Some(located_path)
    }

    /// The chain from `path` to its base material: the instances' scalars and vectors, then the base's properties,
    /// expressions and cooked texture list. Returns `(base_obj, immediate_parent_path)`.
    fn chain(
        &mut self,
        path: &str,
        info: &mut MaterialInfo,
    ) -> Result<(Option<ObjRef>, Option<String>), String> {
        let object = ObjectPath::parse(path).map_err(|e| e.to_string())?;
        let mut cursor = self
            .defs
            .find(self.space, &object)
            .map_err(|e| e.to_string())?;
        let mut immediate_parent: Option<String> = None;
        // The instances' scalar and vector levels, nearest first.
        let mut scalar_levels: Vec<Vec<(String, f32)>> = Vec::new();
        let mut vector_levels: Vec<Vec<(String, [f32; 4])>> = Vec::new();
        for depth in 0..MAX_CHAIN {
            let Some(m) = cursor else {
                return Ok((None, immediate_parent));
            };
            self.defs
                .ensure_loaded(self.space, m)
                .map_err(|e| e.to_string())?;
            let class = self.space.heap.get(m).map_err(|e| e.to_string())?.class;
            if self.space.classes.is_child_of(class, self.instance) {
                scalar_levels.push(self.named_floats(m, "ScalarParameterValues", "ParameterValue")?);
                vector_levels
                    .push(self.named_vectors(m, "VectorParameterValues", "ParameterValue")?);
                cursor = read_object(self.space, m, "Parent")?;
                if depth == 0
                    && let Some(parent) = cursor
                {
                    immediate_parent = self.path_of(parent).ok();
                }
            } else if self.space.classes.is_child_of(class, self.base) {
                // Read whole before the error is reported: a refused cooked list must not cost the instances'
                // scalars/vectors (the sky's inputs and tints among them).
                let read = self.base_material(m, info);
                // Base defaults first, then each instance from the nearest the base to the material asked for.
                let mut scalars = std::mem::take(&mut info.scalars);
                for level in scalar_levels.iter().rev() {
                    for (name, value) in level {
                        let folded = name.to_lowercase();
                        match scalars.iter_mut().find(|(n, _)| n.to_lowercase() == folded) {
                            Some(slot) => slot.1 = *value,
                            None => scalars.push((name.clone(), *value)),
                        }
                    }
                }
                info.scalars = scalars;
                let mut vectors = std::mem::take(&mut info.vectors);
                for level in vector_levels.iter().rev() {
                    for (name, value) in level {
                        let folded = name.to_lowercase();
                        match vectors.iter_mut().find(|(n, _)| n.to_lowercase() == folded) {
                            Some(slot) => slot.1 = *value,
                            None => vectors.push((name.clone(), *value)),
                        }
                    }
                }
                info.vectors = vectors;
                read?;
                return Ok((Some(m), immediate_parent));
            } else {
                return Err("a material class outside Material and MaterialInstance".into());
            }
        }
        Err(format!("a chain longer than {MAX_CHAIN} parents"))
    }

    fn base_material(&mut self, m: ObjRef, info: &mut MaterialInfo) -> Result<(), String> {
        info.base = Some(self.path_of(m)?);
        info.blend_name = enum_name(self.space, m, "BlendMode")?;
        info.blend = info
            .blend_name
            .as_deref()
            .and_then(Blend::from_name)
            .unwrap_or(Blend::Opaque);
        info.lighting_model = enum_name(self.space, m, "LightingModel")?;
        info.two_sided = read_bool(self.space, m, "TwoSided").ok();
        info.opacity_mask_clip = read_float(self.space, m, "OpacityMaskClipValue")
            .ok()
            .filter(|v| v.is_finite())
            .unwrap_or(DEFAULT_CLIP);
        for e in read_objects(self.space, m, "Expressions")?
            .into_iter()
            .flatten()
        {
            let class = self.space.heap.get(e).map_err(|e| e.to_string())?.class;
            info.expression_classes.push(self.class_path(class));
            self.defs
                .ensure_loaded(self.space, e)
                .map_err(|e| e.to_string())?;
            let name = match read(self.space, e, "ParameterName")? {
                Some(Value::Name(n)) => scene::parameter_name(&self.space.names.text(*n)),
                _ => None,
            };
            if let Some(name) = name {
                match read(self.space, e, "DefaultValue") {
                    Ok(Some(Value::Float(v))) if v.is_finite() => {
                        info.scalars.push((name, *v));
                    }
                    Ok(Some(v)) => {
                        if let Some(rgba) = read_linear_color(self.space, v) {
                            info.vectors.push((name, rgba));
                        }
                    }
                    _ => {}
                }
            }
        }
        let Some(tail) = self.defs.raw_tail(m) else {
            return Err("the base material has no untagged tail".into());
        };
        let tail_package = tail.package;
        let refs = cooked_texture_references(tail.bytes())?;
        for r in refs {
            if r == 0 {
                continue;
            }
            // Resolved as a package reference (`in_levels` first, then `PackageStore::resolve`, cached per library),
            // not through the store's identity by path: a texture may share its path with a material (Sanctuary's
            // `HangingWires_1A`), and the store would answer the material.
            let Some((package, index)) = self.resolve_cooked_ref(tail_package, r)? else {
                continue;
            };
            let pkg = self.defs.packages().get(package);
            let entry = pkg.object(index).map_err(|e| e.to_string())?;
            // As `Package.Class` (the store's `full_class`): an imported class's path, or `<file>.<path>` for a class
            // the file exports itself (a texture resolved into `Engine.upk`).
            let class = match entry.class {
                0 => String::from("Core.Class"),
                c if c < 0 => pkg.path_of(c).map_err(|e| e.to_string())?,
                c => format!(
                    "{}.{}",
                    pkg.name,
                    pkg.path_of(c).map_err(|e| e.to_string())?
                ),
            };
            let path = scene::full_path(pkg, index).map_err(|e| e.to_string())?;
            let holder = Some(Holder {
                package,
                file: pkg.name.clone(),
                export: index,
            });
            if class != "Engine.Texture2D" && class != "Engine.TextureCube" {
                // The tool refuses the whole list here ("not a supported texture").
                info.cooked_textures.clear();
                return Err(format!("cooked texture {path} is a {class}"));
            }
            if !self.scene.textures.contains_key(path.as_str())
                && !self.extra.contains_key(path.as_str())
            {
                self.extra
                    .insert(path.clone(), SceneTexture { class, holder });
            }
            info.cooked_textures.push(path);
        }
        Ok(())
    }

    fn resolve_cooked_ref(
        &mut self,
        package: PackageId,
        reference: i32,
    ) -> Result<Option<(PackageId, i32)>, String> {
        if let Some(cached) = self.resolved_refs.get(&(package, reference)) {
            return cached.clone();
        }
        let result = match self.in_levels(package, reference)? {
            Some(found) => Ok(Some(found)),
            None => self
                .defs
                .code_mut()
                .1
                .resolve(package, reference)
                .map_err(|e| e.to_string()),
        };
        self.resolved_refs
            .insert((package, reference), result.clone());
        result
    }

    fn in_levels(
        &mut self,
        package: PackageId,
        reference: i32,
    ) -> Result<Option<(PackageId, i32)>, String> {
        if reference >= 0 {
            return Ok(None);
        }
        let from = self.defs.packages().get(package);
        let path = from
            .path_of(reference)
            .map_err(|e| e.to_string())?
            .to_ascii_lowercase();
        let class = from
            .object(reference)
            .map_err(|e| e.to_string())?
            .class_name
            .clone();
        for level in &self.scene.levels {
            let id = level.package;
            if !self.level_paths.contains_key(&id) {
                let pkg = self.defs.packages().get(id);
                let mut index: DetMap<String, Vec<i32>> = DetMap::new();
                for export in 1..=i32::try_from(pkg.exports.len()).unwrap_or(i32::MAX) {
                    let at = pkg
                        .path_of(export)
                        .map_err(|e| e.to_string())?
                        .to_ascii_lowercase();
                    index.entry(at).or_default().push(export);
                }
                self.level_paths.insert(id, index);
            }
            let candidates = self
                .level_paths
                .get(&id)
                .and_then(|index| index.get(&path))
                .cloned()
                .unwrap_or_default();
            let pkg = self.defs.packages().get(id);
            for export in candidates {
                let object = pkg.object(export).map_err(|e| e.to_string())?;
                let found = if object.class == 0 {
                    "Class"
                } else {
                    pkg.object(object.class)
                        .map_err(|e| e.to_string())?
                        .name
                        .as_str()
                };
                if found == class {
                    return Ok(Some((id, export)));
                }
            }
        }
        Ok(None)
    }

    /// `(name, value)` of each entry of array-of-struct property `property`: its `ParameterName` and float `field`.
    fn named_floats(
        &self,
        m: ObjRef,
        property: &str,
        field: &str,
    ) -> Result<Vec<(String, f32)>, String> {
        let items = match read(self.space, m, property)? {
            Some(Value::Array(items)) => items.clone(),
            Some(_) => return Err(format!("{property} is not an array")),
            None => return Ok(Vec::new()),
        };
        let mut out = Vec::new();
        for item in items.iter() {
            let name = match struct_field(self.space, item, "ParameterName") {
                Some(Value::Name(n)) => scene::parameter_name(&self.space.names.text(*n)),
                _ => None,
            };
            if let (Some(name), Some(Value::Float(v))) =
                (name, struct_field(self.space, item, field))
                && v.is_finite()
            {
                out.push((name, *v));
            }
        }
        Ok(out)
    }

    /// `(name, rgba)` of each entry of array-of-struct property `property`: its `ParameterName` and colour `field`.
    fn named_vectors(
        &self,
        m: ObjRef,
        property: &str,
        field: &str,
    ) -> Result<Vec<(String, [f32; 4])>, String> {
        let items = match read(self.space, m, property)? {
            Some(Value::Array(items)) => items.clone(),
            Some(_) => return Err(format!("{property} is not an array")),
            None => return Ok(Vec::new()),
        };
        let mut out = Vec::new();
        for item in items.iter() {
            let name = match struct_field(self.space, item, "ParameterName") {
                Some(Value::Name(n)) => scene::parameter_name(&self.space.names.text(*n)),
                _ => None,
            };
            if let (Some(name), Some(value)) = (name, struct_field(self.space, item, field))
                && let Some(rgba) = read_linear_color(self.space, value)
            {
                out.push((name, rgba));
            }
        }
        Ok(out)
    }

    /// A texture's class path by object path, from the scene or this library (`None` when neither holds it).
    fn texture_class(&self, path: &str) -> Option<String> {
        self.scene
            .textures
            .get(path)
            .or_else(|| self.extra.get(path))
            .map(|t| t.class.clone())
    }

    fn path_of(&self, o: ObjRef) -> Result<String, String> {
        self.locate(o).map(|(path, _, _)| path)
    }

    /// The object path, class path and holder of store object `o` (as `scene`'s loader locates its handles).
    fn locate(&self, o: ObjRef) -> Result<(String, String, Option<Holder>), String> {
        let object = self.space.heap.get(o).map_err(|e| e.to_string())?;
        let class = self.class_path(object.class);
        let (package, index): (PackageId, i32) = match object.origin {
            Origin::Export { package, index } | Origin::Resource { package, index } => {
                (package, index)
            }
            other => return Err(format!("not a package object: {other:?}")),
        };
        let pkg = self.defs.packages().get(package);
        let path = scene::full_path(pkg, index).map_err(|e| e.to_string())?;
        let holder = (index > 0).then(|| Holder {
            package,
            file: pkg.name.clone(),
            export: index,
        });
        Ok((path, class, holder))
    }

    fn class_path(&self, class: ClassId) -> String {
        self.space
            .classes
            .get_layout(class)
            .map(|l| l.path().as_str().to_string())
            .unwrap_or_default()
    }
}

/// Decodes texture `path` for the renderer: through [`Scene::decode_texture`] when the scene holds it, else through
/// the holder a cooked list gave ([`MaterialLibrary::textures`]) with the same reader and checks.
pub fn decode_texture(
    defs: &DefStore,
    scene: &Scene,
    library: &MaterialLibrary,
    path: &str,
) -> Result<ow_assets::texture::TextureAsset, String> {
    if scene.textures.contains_key(path) {
        return scene.decode_texture(defs, path).map_err(|e| e.to_string());
    }
    let texture = library
        .textures
        .get(path)
        .ok_or_else(|| format!("texture {path} is in neither the scene nor the library"))?;
    if !scene::TEXTURE_CLASSES.contains(&texture.class.as_str()) {
        return Err(format!(
            "{path} is a {}, which ow-assets does not read",
            texture.class
        ));
    }
    let holder = texture
        .holder
        .as_ref()
        .ok_or_else(|| format!("no installed package holds {path}"))?;
    ow_assets::texture::read_texture(
        defs.packages().get(holder.package),
        holder.export,
        ow_object::prefix::PropertyPrefix::Ordinary.bytes(),
        &ow_package::props::NoArrayTypes,
        &scene.assets.tfc_root,
    )
    .map_err(|e| e.to_string())
}

/// The name of enum property `name` of `o` (the value's name in the enum the property is declared with); `None`
/// where the class declares no such property.
fn enum_name(space: &ObjectSpace, o: ObjRef, name: &str) -> Result<Option<String>, String> {
    let class = space.heap.get(o).map_err(|e| e.to_string())?.class;
    let Some(p) = space.prop(class, name) else {
        return Ok(None);
    };
    let Some(Value::Byte(n)) = read(space, o, name)? else {
        return Err(format!("{name} is not a byte"));
    };
    let Some(PropKind::Byte { enum_: Some(e) }) = space.classes.decl(p).map(|d| &d.kind) else {
        return Err(format!("{name} is not declared as an enum"));
    };
    let values = space
        .classes
        .enum_layout(*e)
        .ok_or_else(|| format!("{name}'s enum has no layout"))?
        .values();
    let value = values
        .get(usize::from(*n))
        .ok_or_else(|| format!("{name} value {n} is past its enum"))?;
    Ok(Some(space.names.text(*value).to_string()))
}

/// Reads a `LinearColor` (float `R`/`G`/`B`, optional `A`) or `Color` (byte `R`/`G`/`B`, optional `A`) struct value
/// into finite `[r, g, b, a]`.
fn read_linear_color(space: &ObjectSpace, value: &Value) -> Option<[f32; 4]> {
    match (
        struct_field(space, value, "R"),
        struct_field(space, value, "G"),
        struct_field(space, value, "B"),
    ) {
        (Some(Value::Float(r)), Some(Value::Float(g)), Some(Value::Float(b))) => {
            let a = match struct_field(space, value, "A") {
                Some(Value::Float(a)) => *a,
                None => 1.0,
                Some(_) => return None,
            };
            if r.is_finite() && g.is_finite() && b.is_finite() && a.is_finite() {
                Some([*r, *g, *b, a])
            } else {
                None
            }
        }
        (Some(Value::Byte(r)), Some(Value::Byte(g)), Some(Value::Byte(b))) => {
            let a = match struct_field(space, value, "A") {
                Some(Value::Byte(a)) => f32::from(*a) / 255.0,
                None => 1.0,
                Some(_) => return None,
            };
            let [lr, lg, lb] = crate::lighting::linear_color([*r, *g, *b]);
            Some([lr, lg, lb, a])
        }
        _ => None,
    }
}

/// The texture references of a cooked material's untagged tail (`prepare_level.py` `cooked_texture_references`).
pub fn cooked_texture_references(tail: &[u8]) -> Result<Vec<i32>, String> {
    scene::cooked_texture_references(tail)
}

/// Whether `name` ends with one of `suffixes`, optionally followed by `_<digits>` (the tools' `(?:_\d+)?$`), ASCII
/// case folded.
fn ends_with_suffix(name: &str, suffixes: &[&str]) -> bool {
    let lower = name.to_ascii_lowercase();
    let mut forms = vec![lower.as_str()];
    if let Some(at) = lower.rfind('_') {
        let digits = &lower[at + 1..];
        if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) {
            forms.push(&lower[..at]);
        }
    }
    forms
        .iter()
        .any(|form| suffixes.iter().any(|s| form.ends_with(s)))
}

/// `prepare_level.py` `DIFFUSE_SUFFIX`: `_dif` or `_diff`, then an optional `_<digits>`.
pub fn is_diffuse_name(path: &str) -> bool {
    ends_with_suffix(path, &["_dif", "_diff"])
}

/// Cooked normal-map naming suffix (`_nrm`, `_norm`, `_nm`, `_n`, `normal`, optional `_<digits>`).
pub fn is_normal_name(path: &str) -> bool {
    ends_with_suffix(path, &["_nrm", "_norm", "_nm", "_n", "_normal", "normal"])
}

/// Cooked emissive-map naming suffix (`_emis`, `_emi`, `_emissive`, `_glow`, `_illum`, optional `_<digits>`).
pub fn is_emissive_name(path: &str) -> bool {
    ends_with_suffix(path, &["_emis", "_emi", "_emissive", "_glow", "_illum"])
}

/// Secondary overlay/FX/detail/stub texture names that should not beat a surface's own primary texture when a
/// cooked material lists several `_Dif` or plain textures (UNVERIFIED host heuristic).
fn is_secondary_overlay_name(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    if lower.contains("common_textures.stub.") || lower.contains("fx_shared") {
        return true;
    }
    let short = lower.rsplit('.').next().unwrap_or(&lower);
    [
        "smoke", "panner", "detail", "mask", "noise", "macro", "overlay", "splatter", "decal",
        "grime", "dust", "cloud", "fog", "tiling_",
    ]
    .iter()
    .any(|tok| short.contains(tok))
}

/// Extracts a lowercase comparison stem from a material or texture path (stripping `Mat_`/`Mati_`/`M_` prefixes and
/// channel suffixes like `_Dif`/`_Nrm`).
fn asset_stem(path: &str) -> String {
    let short = strip_package_prefix(path)
        .rsplit('.')
        .next()
        .unwrap_or(path)
        .to_ascii_lowercase();
    let trimmed = short
        .strip_prefix("mati_")
        .or_else(|| short.strip_prefix("mat_"))
        .or_else(|| short.strip_prefix("mi_"))
        .or_else(|| short.strip_prefix("m_"))
        .unwrap_or(&short);
    let mut stem = trimmed.to_string();
    for suffix in ["_diff", "_dif", "_nrm", "_norm", "_emis", "_emi", "_comp"] {
        if let Some(s) = stem.strip_suffix(suffix) {
            stem = s.to_string();
            break;
        }
    }
    stem
}

/// Picks one deterministic primary texture from a non-empty deduplicated list: prefers non-secondary textures, then
/// a stem match against `material_path`, then the first entry in cooked-list order.
fn pick_primary_cooked<'a>(material_path: &str, candidates: &[&'a str]) -> Option<&'a str> {
    if candidates.is_empty() {
        return None;
    }
    let preferred: Vec<&str> = candidates
        .iter()
        .copied()
        .filter(|t| !is_secondary_overlay_name(t))
        .collect();
    let pool = if preferred.is_empty() {
        candidates
    } else {
        preferred.as_slice()
    };
    if !material_path.is_empty() {
        let mat_stem = asset_stem(material_path);
        if mat_stem.len() >= 3
            && let Some(&matched) = pool.iter().find(|t| {
                let tex_stem = asset_stem(t);
                !tex_stem.is_empty()
                    && (tex_stem == mat_stem
                        || tex_stem.contains(&mat_stem)
                        || mat_stem.contains(&tex_stem))
            })
        {
            return Some(matched);
        }
    }
    pool.first().copied()
}

/// Deduplicates `items` while preserving their cooked-list order.
fn dedup_preserve_order<'a>(items: impl IntoIterator<Item = &'a str>) -> Vec<&'a str> {
    let mut out: Vec<&'a str> = Vec::new();
    for item in items {
        if !out.contains(&item) {
            out.push(item);
        }
    }
    out
}

/// Looks up a texture in `info.cooked_textures` matching `expected` (ignoring optional `<Pkg>:` prefix) whose class
/// is `Engine.Texture2D`.
fn find_cooked_texture<'a>(
    info: &'a MaterialInfo,
    expected: &str,
    class_of: &dyn Fn(&str) -> Option<String>,
) -> Option<&'a str> {
    let want = strip_package_prefix(expected);
    info.cooked_textures
        .iter()
        .map(String::as_str)
        .find(|t| {
            strip_package_prefix(t).eq_ignore_ascii_case(want)
                && class_of(t).as_deref() == Some("Engine.Texture2D")
        })
}

/// Matches `INSPECTED_COLOR_FALLBACKS` for `path` (opaque materials only, matching `prepare_level.py`).
fn inspected_color_fallback(path: &str, info: &MaterialInfo) -> Option<&'static InspectedColorFallback> {
    if info.blend != Blend::Opaque {
        return None;
    }
    let short = strip_package_prefix(path);
    let entry = INSPECTED_COLOR_FALLBACKS
        .iter()
        .find(|e| e.material.eq_ignore_ascii_case(short))?;
    let expected_base = entry.base.unwrap_or(entry.material);
    let actual_base = info.base.as_deref().map(strip_package_prefix)?;
    if !actual_base.eq_ignore_ascii_case(expected_base) {
        return None;
    }
    Some(entry)
}

/// Matches `INSPECTED_SCENE_RECIPES` for `path`.
fn inspected_scene_recipe(path: &str, info: &MaterialInfo) -> Option<&'static InspectedSceneRecipe> {
    let short = strip_package_prefix(path);
    let entry = INSPECTED_SCENE_RECIPES
        .iter()
        .find(|e| e.material.eq_ignore_ascii_case(short))?;
    let actual_base = info.base.as_deref().map(strip_package_prefix)?;
    if !actual_base.eq_ignore_ascii_case(entry.base) {
        return None;
    }
    Some(entry)
}

/// Validates a linear RGB triple read from a vector parameter (finite, in `[0, MAX_COLOR_COMPONENT]`).
fn valid_rgb(rgba: [f32; 4]) -> Option<[f32; 3]> {
    let rgb = [rgba[0], rgba[1], rgba[2]];
    if rgb
        .iter()
        .all(|&v| v.is_finite() && (0.0..=MAX_COLOR_COMPONENT).contains(&v))
    {
        Some(rgb)
    } else {
        None
    }
}

/// Inspected unlit constant colour (`INSPECTED_UNLIT_CONSTANT_COLORS`), if `path` matches.
fn inspected_unlit_constant_color(path: &str, info: &MaterialInfo) -> Option<[f32; 3]> {
    if !info.unlit() {
        return None;
    }
    let short = strip_package_prefix(path);
    let actual_base = info.base.as_deref().map(strip_package_prefix)?;
    let &(_, expected_base, param) = INSPECTED_UNLIT_CONSTANT_COLORS
        .iter()
        .find(|&&(m, _, _)| m.eq_ignore_ascii_case(short))?;
    if !actual_base.eq_ignore_ascii_case(expected_base) {
        return None;
    }
    valid_rgb(info.vector(param)?)
}

/// Linear RGB colour fallback for an untextured material from its vector parameters (UNVERIFIED host approximation).
fn untextured_vector_color(path: &str, info: &MaterialInfo) -> Option<[f32; 3]> {
    if let Some(rgb) = inspected_unlit_constant_color(path, info) {
        return Some(rgb);
    }
    for &param in UNTEXTURED_COLOR_PARAMS {
        if let Some(rgb) = info.vector(param).and_then(valid_rgb)
            && rgb[0].max(rgb[1]).max(rgb[2]) > 0.01
        {
            return Some(rgb);
        }
    }
    None
}

/// Resolves normal-map texture candidates for `material`: named `Channel::Normal` parameters first, then any
/// inspected fallback normal, then cooked `_Nrm`/`_Norm`/`_NM`/`_N` `Texture2D` entries.
pub fn resolve_normal_candidates(
    path: &str,
    material: &SceneMaterial,
    info: &MaterialInfo,
    class_of: &dyn Fn(&str) -> Option<String>,
) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for c in normal_candidates(material) {
        if !c.stub && !out.contains(&c.path) {
            out.push(c.path);
        }
    }
    if let Some(fb) = inspected_color_fallback(path, info)
        && let Some(nrm) = fb.normal
        && let Some(found) = find_cooked_texture(info, nrm, class_of)
        && !out.iter().any(|p| p == found)
    {
        out.push(found.to_string());
    }
    let cooked_nrms = dedup_preserve_order(
        info.cooked_textures
            .iter()
            .map(String::as_str)
            .filter(|t| class_of(t).as_deref() == Some("Engine.Texture2D") && is_normal_name(t)),
    );
    // Prefer non-secondary normal maps, skipping stub placeholders.
    for &t in cooked_nrms
        .iter()
        .filter(|t| !is_stub_texture(t) && !is_secondary_overlay_name(t))
        .chain(
            cooked_nrms
                .iter()
                .filter(|t| !is_stub_texture(t) && is_secondary_overlay_name(t)),
        )
    {
        if !out.iter().any(|p| p == t) {
            out.push(t.to_string());
        }
    }
    out
}

/// Resolves emissive-map texture candidates for `material`: non-stub named `Channel::Emissive` parameters first, then
/// any inspected fallback/recipe emissive texture, then non-stub cooked `_Emis`/`_Emi` `Texture2D` entries.
pub fn resolve_emissive_candidates(
    path: &str,
    material: &SceneMaterial,
    info: &MaterialInfo,
    class_of: &dyn Fn(&str) -> Option<String>,
) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for c in emissive_candidates(material) {
        if !c.stub && !out.contains(&c.path) {
            out.push(c.path);
        }
    }
    if let Some(fb) = inspected_color_fallback(path, info)
        && let Some(emis) = fb.emissive
        && let Some(found) = find_cooked_texture(info, emis, class_of)
        && !is_stub_texture(found)
        && !out.iter().any(|p| p == found)
    {
        out.push(found.to_string());
    }
    if let Some(recipe) = inspected_scene_recipe(path, info)
        && let Some(emis) = recipe.emissive
        && let Some(found) = find_cooked_texture(info, emis, class_of)
        && !is_stub_texture(found)
        && !out.iter().any(|p| p == found)
    {
        out.push(found.to_string());
    }
    let cooked_emis = dedup_preserve_order(
        info.cooked_textures
            .iter()
            .map(String::as_str)
            .filter(|t| {
                class_of(t).as_deref() == Some("Engine.Texture2D")
                    && is_emissive_name(t)
                    && !is_stub_texture(t)
            }),
    );
    for &t in cooked_emis
        .iter()
        .filter(|t| !is_secondary_overlay_name(t))
    {
        if !out.iter().any(|p| p == t) {
            out.push(t.to_string());
        }
    }
    out
}

/// Resolves linear RGB diffuse tint multiplier for `path` (default `[1.0, 1.0, 1.0]`; UNVERIFIED host approximation).
pub fn resolve_diffuse_tint(path: &str, info: &MaterialInfo) -> [f32; 3] {
    let short = strip_package_prefix(path);
    if let Some(recipe) = inspected_scene_recipe(path, info)
        && let Some(tint) = recipe.diffuse_tint
    {
        return tint;
    }
    if info.unlit()
        && let Some(actual_base) = info.base.as_deref().map(strip_package_prefix)
        && let Some(&(_, expected_base, param)) = INSPECTED_UNLIT_COLOR_MULTIPLIERS
            .iter()
            .find(|&&(m, _, _)| m.eq_ignore_ascii_case(short))
        && actual_base.eq_ignore_ascii_case(expected_base)
        && let Some(rgb) = info.vector(param).and_then(valid_rgb)
    {
        return rgb;
    }
    if !info.unlit()
        && let Some(actual_base) = info.base.as_deref().map(strip_package_prefix)
    {
        for &(expected_base, param, scope) in INSPECTED_DIFFUSE_TINTS {
            if short
                .to_ascii_lowercase()
                .starts_with(&scope.to_ascii_lowercase())
                && actual_base.eq_ignore_ascii_case(expected_base)
                && let Some(rgb) = info.vector(param).and_then(valid_rgb)
            {
                return rgb;
            }
        }
    }
    for &param in DIFFUSE_TINT_PARAMS {
        if let Some(rgb) = info.vector(param).and_then(valid_rgb)
            && rgb.iter().all(|&c| (0.05..=2.0).contains(&c))
        {
            return rgb;
        }
    }
    [1.0, 1.0, 1.0]
}

/// Resolves linear RGB emissive colour/multiplier for `path` (default `[0.0, 0.0, 0.0]`; UNVERIFIED host
/// approximation).
pub fn resolve_emissive_color(path: &str, info: &MaterialInfo) -> [f32; 3] {
    let short = strip_package_prefix(path);
    if let Some(recipe) = inspected_scene_recipe(path, info)
        && let Some(rgb) = recipe.emissive_color
    {
        return rgb;
    }
    if let Some(rgb) = inspected_unlit_constant_color(path, info) {
        return rgb;
    }
    if let Some(actual_base) = info.base.as_deref().map(strip_package_prefix)
        && let Some(&(_, expected_base, param)) = INSPECTED_EMISSIVE_MULTIPLIERS
            .iter()
            .find(|&&(m, _, _)| m.eq_ignore_ascii_case(short))
        && actual_base.eq_ignore_ascii_case(expected_base)
        && let Some(rgb) = info.vector(param).and_then(valid_rgb)
    {
        return rgb;
    }
    let intensity = EMISSIVE_SCALAR_PARAMS
        .iter()
        .find_map(|&p| info.scalar(p))
        .filter(|&v| v.is_finite() && (0.0..=MAX_COLOR_COMPONENT).contains(&v))
        .unwrap_or(1.0);
    if intensity <= 0.0 {
        return [0.0, 0.0, 0.0];
    }
    let has_emissive_tex = info
        .emissive_candidates
        .iter()
        .any(|t| !is_stub_texture(t));
    if !has_emissive_tex {
        return [0.0, 0.0, 0.0];
    }
    for &param in EMISSIVE_COLOR_PARAMS {
        if let Some(rgb) = info.vector(param).and_then(valid_rgb) {
            if rgb[0].max(rgb[1]).max(rgb[2]) <= 0.001 {
                return [0.0, 0.0, 0.0];
            }
            return [rgb[0] * intensity, rgb[1] * intensity, rgb[2] * intensity];
        }
    }
    let capped = intensity.min(4.0);
    [capped, capped, capped]
}

/// `prepare_level.py` `AUXILIARY_TEXTURE`: a name that marks a normal, packed, mask, noise or utility map.
pub fn is_auxiliary_name(path: &str) -> bool {
    ends_with_suffix(
        path,
        &[
            "_n",
            "_nm",
            "_nrm",
            "normal",
            "_gray",
            "_grey",
            "_hs",
            "_spec",
            "_emis",
            "_emissive",
            "_alpha",
            "_mask",
            "_comp",
            "_lm",
            "noise",
            "_cube",
            "_detail",
            "_rough",
            "_roughness",
            "_height",
            "_bump",
            "_opacity",
            "_illum",
            "_lightmap",
            "_gloss",
            "_metal",
            "_metallic",
            "_ao",
            "_cavity",
            "_disp",
            "_displacement",
            "_refl",
            "_reflection",
            "_env",
        ],
    )
}

/// `materialexpressiontexturesampleparameter2d_<digits>`, the whole name (the tool's `fullmatch`).
fn is_unnamed_sample(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower
        .strip_prefix("materialexpressiontexturesampleparameter2d_")
        .is_some_and(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()))
}

/// The diffuse source of a material (module documentation), `class_of` giving a texture's class path.
pub fn diffuse_source(
    material: &SceneMaterial,
    info: &MaterialInfo,
    class_of: &dyn Fn(&str) -> Option<String>,
) -> DiffuseSource {
    diffuse_source_for("", material, info, class_of)
}

/// [`diffuse_source`] with the material's object `path`, enabling `INSPECTED_COLOR_FALLBACKS`,
/// `INSPECTED_SCENE_RECIPES`, `INSPECTED_UNLIT_CONSTANT_COLORS`, and material-stem matching on multi-`_Dif` cooked
/// lists (all UNVERIFIED host approximations).
pub fn diffuse_source_for(
    path: &str,
    material: &SceneMaterial,
    info: &MaterialInfo,
    class_of: &dyn Fn(&str) -> Option<String>,
) -> DiffuseSource {
    if !diffuse_candidates(material).is_empty() {
        return DiffuseSource::Named;
    }
    if let Some(rgb) = inspected_unlit_constant_color(path, info) {
        return DiffuseSource::VectorColor(rgb);
    }
    if let Some(fb) = inspected_color_fallback(path, info)
        && let Some(found) = find_cooked_texture(info, fb.color, class_of)
    {
        return DiffuseSource::InspectedFallback(found.to_string());
    }
    if let Some(recipe) = inspected_scene_recipe(path, info)
        && let Some(dif) = recipe.diffuse
        && let Some(found) = find_cooked_texture(info, dif, class_of)
    {
        return DiffuseSource::InspectedFallback(found.to_string());
    }
    // `unnamed_diffuse_candidate`: the chain's parameter dict (deepest first, nearer replacing), its unnamed sample
    // parameters whose texture ends in `_Dif` (with an optional `_<digits>`); exactly one.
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
        if channel_for_parameter(name).is_none() && !is_unnamed_sample(name) {
            continue;
        }
        let folded = name.to_lowercase();
        match parameters.iter_mut().find(|(n, _)| *n == folded) {
            Some(slot) => slot.1 = t.path.as_str(),
            None => parameters.push((folded, t.path.as_str())),
        }
    }
    let no_diffuse_name = !parameters
        .iter()
        .any(|(n, _)| channel_for_parameter(n) == Some(Channel::Diffuse));
    if no_diffuse_name {
        let mut unnamed: Vec<&str> = parameters
            .iter()
            .filter(|(n, t)| is_unnamed_sample(n) && ends_with_suffix(t, &["_dif"]))
            .map(|&(_, t)| t)
            .collect();
        unnamed.dedup();
        if let [only] = unnamed.as_slice() {
            return DiffuseSource::Unnamed((*only).to_string());
        }
    }
    // `cooked_diffuse_candidate` over the base's cooked list, extended for opaque/masked materials with multiple
    // `_Dif`/`_Diff` or plain textures by deterministic primary selection (UNVERIFIED host approximation).
    let planar: Vec<&str> = info
        .cooked_textures
        .iter()
        .map(String::as_str)
        .filter(|t| class_of(t).as_deref() == Some("Engine.Texture2D"))
        .collect();
    let named = dedup_preserve_order(planar.iter().copied().filter(|t| is_diffuse_name(t)));
    if let [only] = named.as_slice() {
        return DiffuseSource::CookedDif((*only).to_string());
    }
    if named.len() > 1 && matches!(info.blend, Blend::Opaque | Blend::Masked) {
        if let Some(primary) = pick_primary_cooked(path, &named) {
            return DiffuseSource::CookedPrimaryDif(primary.to_string());
        }
    }
    if named.is_empty() && matches!(info.blend, Blend::Opaque | Blend::Masked) {
        let plain = dedup_preserve_order(planar.iter().copied().filter(|t| !is_auxiliary_name(t)));
        if let [only] = plain.as_slice() {
            return DiffuseSource::CookedSole((*only).to_string());
        }
        if plain.len() > 1
            && let Some(primary) = pick_primary_cooked(path, &plain)
        {
            return DiffuseSource::CookedSole(primary.to_string());
        }
    }
    DiffuseSource::None
}

/// `prepare_level.py` `unconnected_diffuse_constant`, for an opaque base with an empty cooked list: the input's
/// `Expression` null and none of its masks set gives its `Constant`.
pub fn unconnected_constant(space: &ObjectSpace, base: ObjRef) -> Option<[f32; 3]> {
    let input = read(space, base, "DiffuseColor").ok()??;
    if let Some(Value::Object(Some(_))) = struct_field(space, input, "Expression") {
        return None;
    }
    for mask in ["Mask", "MaskR", "MaskG", "MaskB", "MaskA"] {
        match struct_field(space, input, mask) {
            Some(Value::Int(0) | Value::Bool(false) | Value::Byte(0)) | None => {}
            Some(_) => return None,
        }
    }
    let constant = struct_field(space, input, "Constant")?;
    let channel = |c: &str| match struct_field(space, constant, c) {
        Some(Value::Byte(b)) => Some(*b),
        _ => None,
    };
    Some(crate::lighting::linear_color([
        channel("R")?,
        channel("G")?,
        channel("B")?,
    ]))
}

/// The sky inputs of a [`SKY_MASTER`] chain, or `None` when one is missing (the tool then keeps the diffuse path).
fn sky_inputs(material: &SceneMaterial, info: &MaterialInfo) -> Option<SkyInputs> {
    let texture = |name: &str| {
        let folded = name.to_lowercase();
        let mut entries: Vec<_> = material
            .textures
            .iter()
            .filter(|t| {
                t.parameter.as_deref().map(str::to_lowercase).as_deref() == Some(folded.as_str())
            })
            .collect();
        // The nearest level wins.
        entries.sort_by_key(|t| t.depth);
        entries.first().map(|t| t.path.clone())
    };
    let finite = |v: Option<f32>| v.filter(|x| x.is_finite());
    let time = finite(info.scalar("Time_of_Day"))?;
    if !(0.0..SKY_TIME_AXIS).contains(&time) {
        return None;
    }
    Some(SkyInputs {
        strip: texture("Transition_Track")?,
        clouds: texture("clouds")?,
        time_of_day: time,
        sky_brightness: finite(info.scalar("sky_brightness"))?,
        cloud_brightness: finite(info.scalar("p_CouldBrightness"))?,
        cloud_cap_opacity: finite(info.scalar("cloud_cap_opacity"))?,
    })
}

#[cfg(test)]
mod tests;
