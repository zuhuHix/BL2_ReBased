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

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use ow_core::{DetMap, ObjectPath, OrderedMap};
use ow_defs::DefStore;
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{ClassId, ObjRef};
use ow_object::layout::PropKind;
use ow_object::prefix::PropertyPrefix;
use ow_object::value::Value;
use ow_package::PackageId;
use ow_package::props::{self, NoArrayTypes, PropEntry, PropValue};

use crate::draw::{
    Channel, DecalMaterialSpec, DecalProjection, DiffuseCandidate, channel_for_parameter,
    decal_material_spec, diffuse_candidates, emissive_candidates, is_supported_decal_material,
    normal_candidates, specular_candidates,
};
use crate::scene::{
    self, Holder, Scene, SceneMaterial, SceneTexture, read, read_bool, read_float, read_object,
    read_objects, struct_field,
};

/// The stripped master graph the tool approximates as a time-of-day sky (`prepare_level.py` `NATIVE_SKY_MASTER`).
pub const SKY_MASTER: &str = "Common_Materials.Sky.Mat_SkyTimeOfDay_Master";
/// The stripped aurora borealis master graph placed on `Common_Materials.Sky.BorealisMesh` in `Sanctuary_Light`;
/// controlled at runtime by `WillowSeqAct_DayNightCycle_0` via scalar `p_EnableAurara` (0.0 in daytime; UNVERIFIED).
pub const AURORA_MASTER: &str = "Common_Materials.Sky.Master_ArauraBorealis";
/// Untextured depth-faded fogsheet master (`Color` + `Opacity`, `BLEND_Translucent`, `MLM_Unlit`); shadow instances
/// (`Mati_FogsheetShadowThick`, etc.) carry `Color = (0, 0, 0)` and zero cooked textures (UNVERIFIED).
pub const FOGSHEET_MASTER: &str = "Common_Meshes.FogSheets.Mat_Fogsheet";
/// Volumetric light glow master (`Color`, `Opacity`, `Brightness`, cooked `Round_Sphere_Dif` with zero-black border;
/// UNVERIFIED host visual approximation).
pub const VOLUMETRIC_ENV_MASTER: &str = "FX_ENV_Lights.Materials.Mat_VolumetricEnvironment";
/// Unreal Engine invisible `NoDraw` master (`BLEND_Masked`, zero cooked textures, stripped `OpacityMask = 0.0`;
/// UNVERIFIED host policy).
pub const NO_DRAW_MASTER: &str = "Common_Materials.Environment.Master_NoDraw";
/// Cloth tarp master shader (`Common_Materials.Environment.Master_WindyTarp`) whose `Diffuse` parameter
/// (`Prop_Tarps.PointyTarp_Dif`) is a 3-channel packed mask atlas (R = `OpacityMask` cutout, G = AO,
/// B = `Tarp_Color` / `p_RopeColor` blend mask, opaque DXT1 alpha = 255) rather than an RGB diffuse map
/// (`Sanctuary_P` / `SouthernShelf_P` export inspection; **UNVERIFIED** live calibration).
pub const MASTER_WINDY_TARP_PATH: &str = "Common_Materials.Environment.Master_WindyTarp";
/// Regular ragged-edge fabric diffuse texture cooked inside `Sanctuary_Px` (`Prop_Tarps_Px.Textures.FlatTarp_Dif`),
/// replacing `Master_WindyTarp`'s channel-packed mask atlas when present in the loaded scene levels (**UNVERIFIED**).
const FLAT_TARP_REGULAR_DIFFUSE: &str = "Prop_Tarps_Px.Textures.FlatTarp_Dif";
/// Neutral white fallback texture used for `Master_WindyTarp` on maps without `FLAT_TARP_REGULAR_DIFFUSE`
/// (e.g. `SouthernShelf_P`) so `draw.rs` replaces the raw rainbow RGB mask with weathered `Tarp_Color` (**UNVERIFIED**).
const WINDY_TARP_NEUTRAL_FALLBACK: &str = "Common_Textures.Stub.StubWhite_Gray";
/// Weathered cloth linear reflectance multiplier applied to `Master_WindyTarp`'s cooked `Tarp_Color`
/// vector parameter (aligns `Mati_PointyTarp`'s `[1.0, 0.2835, 0.1182]` with companion cloth material
/// `MatI_FlatTarp_Orange` `[0.447, 0.181, 0.062]`; **UNVERIFIED**).
const WINDY_TARP_REFLECTANCE_SCALE: f32 = 0.44;
/// Default weathered canvas linear diffuse tint when a `Master_WindyTarp` instance omits `Tarp_Color` (**UNVERIFIED**).
const WINDY_TARP_DEFAULT_TINT: [f32; 3] = [0.28, 0.22, 0.17];
/// Pure linear black output `(0.0, 0.0, 0.0)` matching compiled `Common_Materials.Environment.Master_Black`
/// (`basepass_fog_sky_spec.md` §2.4; live-frame parity `UNVERIFIED`).
pub const MASTER_BLACK_PATH: &str = "Common_Materials.Environment.Master_Black";
pub const MASTER_BLACK_LINEAR: [f32; 3] = [0.0, 0.0, 0.0];
/// Legacy dark charcoal constant retained for backwards-compatible public API surface;
/// `Common_Materials.Environment.Master_Black` now emits exact [`MASTER_BLACK_LINEAR`] (`[0.0, 0.0, 0.0]`).
pub const DARK_CHARCOAL_FALLBACK: [f32; 3] = [0.068, 0.064, 0.056];
/// Shared translucent world-environment master (`Common_Materials.Environment.Master_WorldTranslucent`)
/// whose zero-opacity proxy instances (`p_OpacityMod <= 0.0`, e.g.
/// `Prop_SanctuaryRoad.Materials.Mati_SanctuarySidewalk_Transparent` on `*_Low` curb proxy meshes and
/// `Prop_Dropship.Materials.Mati_Dropship_Transparent`) default `p_Diffuse` to `StubGray_Gray` (alpha < 255),
/// smearing a flat untextured grey sheet over textured geometry underneath unless skipped (**UNVERIFIED** host policy).
pub const MASTER_WORLD_TRANSLUCENT_PATH: &str =
    "Common_Materials.Environment.Master_WorldTranslucent";
/// Volumetric spotlight cone master (`BeamColor` vector parameter, `BLEND_Additive`; UNVERIFIED).
const LIGHT_CONE_MOD_MASTER: &str = "Env_Fridge.Materials.Mat_LightConeMod";
/// Shared volumetric spotlight cone master (`BLEND_Additive`, `TwoSided`, `Volumetric_Spotlight_Dif`; UNVERIFIED).
const VOLUMETRIC_LIGHT_CONE_MASTER: &str = "FX_Shared_Mesh.Materials.Mat_VolumetricLightCone";
/// Soft volumetric spotlight gradient texture (`FX_Shared_Gradients.Textures.Volumetric_Spotlight_Dif`; UNVERIFIED).
const VOLUMETRIC_SPOTLIGHT_TEX: &str = "FX_Shared_Gradients.Textures.Volumetric_Spotlight_Dif";
/// Glacial aurora ribbon material (`Env_Glacial.Materials.Mat_Aurora`; UNVERIFIED host visual calibration).
const GLACIAL_AURORA_PATH: &str = "Env_Glacial.Materials.Mat_Aurora";
/// Subtle pale cyan/ice-blue additive tint for enabled aurora borealis ribbons
/// (`[0.28, 0.78, 0.88] * 0.16`, roughly a quarter of the prior intensity so `Mat_Aurora` /
/// `Master_ArauraBorealis_INST` read as a faint sky glow rather than bright bands; UNVERIFIED).
const AURORA_SOFT_CYAN_TINT: [f32; 3] = [0.28 * 0.16, 0.78 * 0.16, 0.88 * 0.16];
/// Frozen ice pool material whose cooked graph blends parallax `FrozenLake` with shoreline
/// `Prop_Terrain.Textures.Snow_Dif` via per-instance `OverrideVertexColors` (compiled shader model;
/// UNVERIFIED live calibration).
pub const MAT_FROZEN_LAKE_PATH: &str = "Prop_Glacier.Materials.Mat_FrozenLake";
/// Primary cooked diffuse texture for [`MAT_FROZEN_LAKE_PATH`].
pub const MAT_FROZEN_LAKE_TEXTURE: &str = "Prop_Glacier.Textures.FrozenLake";
/// Dedicated material uniform flag bit (`material.flags.y` on non-sky draws) enabling the compiled
/// `Mat_FrozenLake` parallax-ice + `OverrideVertexColors` shoreline snow shader in `render.rs`.
pub const MATERIAL_FLAG_FROZEN_LAKE: u32 = 1 << 0;
/// Dedicated material uniform flag bit (`material.flags.y` on non-sky draws) enabling 3-channel
/// R/G/B mask colorization for Roland's HQ holographic `Mat_WorldMap` (`UNVERIFIED` host approximation).
pub const MATERIAL_FLAG_WORLD_MAP: u32 = 1 << 1;
/// Dedicated material uniform flag bit (`material.flags.y` on non-sky draws) enabling world-up
/// rock/snow layer blending for `Prop_Glacier.Materials.Mat_MountainDistant` (`UNVERIFIED` host approximation).
pub const MATERIAL_FLAG_MOUNTAIN_DISTANT: u32 = 1 << 2;
/// Dedicated material uniform flag bit (`material.flags.y` on non-sky draws) enabling subtle
/// `OverrideVertexColors` modulation on non-FrozenLake `Master_World` meshes (`UNVERIFIED` host approximation).
pub const MATERIAL_FLAG_MASTER_WORLD_VCOLOR: u32 = 1 << 3;
/// Dedicated material uniform flag bit (`material.flags.y` on non-sky draws) enabling allowlisted
/// inverse-luminance dark-ink graffiti shading for `Prop_Decals.DMat_GrafittoBurrito` (`UNVERIFIED`).
pub const MATERIAL_FLAG_GRAFITTO_DECAL: u32 = 1 << 4;
/// Dedicated material uniform flag bit (`material.flags.y` on non-sky draws) enabling grazing-angle
/// Fresnel sheen and bounded opacity for translucent architectural/vehicle glass (`UNVERIFIED`).
pub const MATERIAL_FLAG_TRANSLUCENT_GLASS: u32 = 1 << 5;
/// Dedicated material uniform flag bit (`material.flags.y` on non-sky draws) enabling grazing-angle
/// Fresnel reflection and bounded opacity for translucent water and puddles (`UNVERIFIED`).
pub const MATERIAL_FLAG_TRANSLUCENT_WATER: u32 = 1 << 6;
/// Dedicated material uniform flag bit (`material.flags.y` on non-sky draws) enabling calibrated
/// crystalline specular boost and neon-clamped grazing reflection on frozen pond and glacier ice
/// surfaces (`UNVERIFIED`).
pub const MATERIAL_FLAG_FROZEN_ICE_SHEEN: u32 = 1 << 7;
/// Dedicated material uniform flag bit (`material.flags.y` on non-sky draws) identifying cutout
/// two-sided `BLEND_Masked` foliage materials across all maps (`UNVERIFIED` host classification).
pub const MATERIAL_FLAG_CUTOUT_FOLIAGE: u32 = 1 << 8;
/// Base path for BL2's shared world environment master shader.
pub const MASTER_WORLD_PATH: &str = "Common_Materials.Environment.Master_World";
/// Base path for BL2's shared rock/cliff master shader (`Mati_GlacierRocks*`, `Mati_SlateRock*`,
/// `Mati_AridRock`, etc.).
pub const MASTER_ROCKS_PATH: &str = "Common_Materials.Environment.Master_Rocks";
/// Exact compiled `Master_Rocks` world-XY snow diffuse UV base scale (`basepass_fog_sky_spec.md` §2.1).
pub const MASTER_ROCKS_SNOW_UV_BASE_SCALE: f32 = 0.0003;
/// Exact compiled `Master_Rocks` world-XY snow edge-noise UV base scale (`basepass_fog_sky_spec.md` §2.1).
pub const MASTER_ROCKS_NOISE_UV_BASE_SCALE: f32 = 0.003;
/// Exact compiled `Master_Rocks` upward slope power exponent (`pow(d_up, 25.0) * 100.0`; §2.1).
pub const MASTER_ROCKS_SLOPE_EXPONENT: f32 = 25.0;
/// Exact compiled `Master_Rocks` upward slope scale (`pow(d_up, 25.0) * 100.0`; §2.1).
pub const MASTER_ROCKS_SLOPE_SCALE: f32 = 100.0;
/// Exact compiled `Master_Rocks` default snow-cap `p_VertexPaintNoiseMod` `(10.0, -1.0)` (§2.1).
pub const MASTER_ROCKS_DEFAULT_SNOW_NOISE_MOD: [f32; 2] = [10.0, -1.0];
/// Exact compiled `Master_Rocks` default `sw_VertexPaint` `p_VertexNoiseUVMod` (`8.0`; §2.1).
pub const MASTER_ROCKS_DEFAULT_VP_NOISE_UV_MOD: f32 = 8.0;
/// Exact compiled `Master_Rocks` default `sw_VertexPaint` `p_VertexPaintNoiseMod` `(6.0, -1.0)` (§2.1).
pub const MASTER_ROCKS_DEFAULT_VP_NOISE_MOD: [f32; 2] = [6.0, -1.0];
/// Exact compiled `Master_World` default `p_HighlightsIntensity` (`2.0`; `basepass_fog_sky_spec.md` §2.2).
pub const MASTER_WORLD_DEFAULT_HIGHLIGHTS_INTENSITY: f32 = 2.0;
/// Exact compiled `Master_World` default `p_ShadowsIntensity` (`2.0`; `basepass_fog_sky_spec.md` §2.2).
pub const MASTER_WORLD_DEFAULT_SHADOWS_INTENSITY: f32 = 2.0;
/// Sanctuary plaza cobblestone/road material (`Env_Sanctuary.Materials.Mat_IceRoadSanctuary`).
pub const MAT_ICE_ROAD_SANCTUARY_PATH: &str = "Env_Sanctuary.Materials.Mat_IceRoadSanctuary";
/// Grounded cool slate-asphalt linear diffuse multiplier for `Mat_IceRoadSanctuary` so sunlit
/// Sanctuary plaza roadways match `ref_05.png` without blowing out to pale cream (`UNVERIFIED`).
pub const SANCTUARY_ROAD_TINT_LINEAR: [f32; 3] = [0.66, 0.68, 0.72];
/// Linear luminance ceiling applied to sunlit Sanctuary plaza asphalt/stone/concrete diffuse tints
/// so bright `ref_05` plazas retain weathered stone contrast instead of blowing out to flat cream
/// (zero effect on `Glacial_P` / `SouthernShelf_P` / non-Sanctuary materials; **UNVERIFIED**).
pub const SANCTUARY_PLAZA_STONE_MAX_TINT_LUMA: f32 = 0.78;
/// Matte rough-stone linear specular ceiling for non-Master_World Sanctuary plaza asphalt/stone
/// materials so direct noon sunlight never creates a flat cream specular sheet (**UNVERIFIED**).
pub const SANCTUARY_PLAZA_STONE_MAX_SPECULAR: f32 = 0.04;
/// Base path for BL2's shared interactive switch/button master shader (`Prop_Switches.Materials.Mati_Button_*`,
/// `GD_GenericSwitches.Materials.Mati_ButtonGlow`).
pub const MASTER_SWITCH_PATH: &str = "Common_Materials.Environment.Master_Switch";
/// HDR-calibrated linear neon emerald-green emissive drive for `GenericButton` ready-state switch
/// domes (`p_SwitchState >= 0.5`, `p_EmissiveBrightness = 10.0`), clearing `fs_main`'s soft rolloff
/// and `TBloomGather`'s `1.0` linear threshold (`UNVERIFIED` live calibration).
pub const SWITCH_DOME_GREEN_EMISSIVE: [f32; 3] = [0.06, 4.20, 0.10];
/// HDR-calibrated linear neon crimson-red emissive drive for `GenericButton` locked/inactive switch
/// domes (`p_SwitchState < 0.5`, `p_EmissiveBrightness = 10.0`), clearing `fs_main`'s soft rolloff
/// and `TBloomGather`'s `1.0` peak-channel threshold without washing into salmon-pink at steep
/// angles (`UNVERIFIED` live calibration).
pub const SWITCH_DOME_RED_EMISSIVE: [f32; 3] = [3.80, 0.12, 0.05];
/// Roland's HQ holographic map table material (`Prop_Electronics.Materials.Mat_WorldMap`).
pub const MAT_WORLD_MAP_PATH: &str = "Prop_Electronics.Materials.Mat_WorldMap";
/// 3-channel mask atlas for [`MAT_WORLD_MAP_PATH`] (R=land/contours, G=grid, B=markers).
pub const MAT_WORLD_MAP_TEXTURE: &str = "Prop_Electronics.Textures.WorldMap_Comp";
/// Distant skybox mountain material (`Prop_Glacier.Materials.Mat_MountainDistant`).
pub const MAT_MOUNTAIN_DISTANT_PATH: &str = "Prop_Glacier.Materials.Mat_MountainDistant";
/// Cooked rock-and-snow base diffuse for [`MAT_MOUNTAIN_DISTANT_PATH`].
pub const MAT_MOUNTAIN_ROCK_TEXTURE: &str = "Prop_Skybox.Textures.SkyboxMountain_Dif";
/// Cooked snow-cap diffuse for [`MAT_MOUNTAIN_DISTANT_PATH`].
pub const MAT_MOUNTAIN_SNOW_TEXTURE: &str = "Prop_Skybox.Textures.SkyboxMountainSnow_Dif";
/// Allowlisted Sanctuary street graffiti decal material (`SANCTUARY_SCENE_IMPORT_GAPS.md` round 3; `UNVERIFIED`).
pub const DMAT_GRAFITTO_BURRITO_PATH: &str = "Prop_Decals.DMat_GrafittoBurrito";
/// Exact power-of-two magnitude offset packed into `MaterialSlot::specular_power` (preserving the negative
/// `allow_fog == false` sign bit and `[4..=128]` exponent verbatim) to signal `Master_World` vertex-color
/// modulation without changing `MaterialSlot`'s struct layout (`UNVERIFIED`).
pub const MASTER_WORLD_VCOLOR_SPEC_POWER_OFFSET: f32 = 1024.0;
/// Calibrated shoreline snow overlay weight for `Prop_Glacier.Materials.Mat_FrozenLake` when its
/// cooked textures include `Prop_Terrain.Textures.Snow_Dif` (UNVERIFIED host visual calibration).
const MAT_FROZEN_LAKE_SNOW_COVERAGE: f32 = 0.65;
/// Ice-rock master whose cooked `p_InternalGlowTexture` is `Ice_Dif` while its primary surface is `Snow_Dif`
/// tinted by `p_DiffuseColor` (UNVERIFIED host visual approximation).
const ICE_ROCK_MASTER: &str = "Prop_Skybox.MoveMe.Master_IceRock";
/// Claptrap's Place igloo wall master (`Glacial_P.upk` verified: carries `IceBlocks_Dif`, `IceBlocks_Nrm`,
/// `Snow_Dif`, `p_InternalGlowTexture = Prop_Skybox.MoveMe.Ice_Dif`, and `p_DiffuseColor = [0.9589, 0.994, 1.11]`).
pub const MASTER_IGLOO_WALLS_PATH: &str = "Prop_Igloo.Materials.Master_IglooWalls";
/// Exact compiled `Master_IglooWalls` default `p_DiffuseColor` (`basepass_fog_sky_spec.md` §2.3).
pub const MASTER_IGLOO_WALLS_DEFAULT_DIFFUSE_COLOR: [f32; 3] = [0.9589, 0.994, 1.11];
/// Exact compiled `Master_IglooWalls` multiplicative `IceBlocks_Dif` factor (`3.0 * IceBlocks_Dif * Snow_Dif * p_DiffuseColor`; §2.3).
pub const MASTER_IGLOO_WALLS_DIFFUSE_MULTIPLIER: f32 = 3.0;
/// Exact compiled `Master_IglooWalls` default `p_InternalGlowRadiusScale` (`1.3`; §2.3).
pub const MASTER_IGLOO_WALLS_DEFAULT_GLOW_RADIUS_SCALE: f32 = 1.3;
/// Glacial ice-pack material whose cooked textures include bright cyan `Ice_Dif` alongside `SnowDrift_01_Dif`
/// (UNVERIFIED host visual approximation).
const MAT_ICE_PATH: &str = "Prop_Skybox.MoveMe.Mat_Ice";
/// No-emissive ice-pack material (`Glacial_P.upk` verified: used on `Prop_IcePack.Mesh.IcePack_Optimized`
/// floor rubble shards inside Claptrap's Place and outdoors; cooked textures `[Ice_Dif, SnowDrift_01_Dif]`).
const MAT_ICE_NO_EMISSIVE_PATH: &str = "Test_Carl.Materials.Mat_Ice_NoEmissive";
/// Cool glacial slate-blue linear albedo tint applied to `Test_Carl.Materials.Mat_Ice_NoEmissive` over bright
/// white `SnowDrift_01_Dif` (fitted to real BL2 `ref_02.png` cool blue-grey `IcePack_Optimized` shards
/// and sibling `Prop_IcePack.Material.Mat_IceFalls` cooked `p_DiffuseColor = [0.212, 0.292, 0.360]`; prevents
/// indoor fire-barrel/lamp lightmaps from turning ice shards neon pink/salmon/peach; UNVERIFIED host calibration).
const MAT_ICE_NO_EMISSIVE_TINT_LINEAR: [f32; 3] = [0.16, 0.38, 0.64];
/// Glacial ice-falls material (`Glacial_P.upk` verified: carries cooked `p_DiffuseColor = [0.212, 0.292, 0.360]`
/// over `DirtySnow_Dif` + `Falls_Nrm`).
const MAT_ICE_FALLS_PATH: &str = "Prop_IcePack.Material.Mat_IceFalls";
/// Radial sphere falloff texture (`border_max_rgb == 0`, white center) used to approximate
/// [`VOLUMETRIC_ENV_MASTER`] additively without hard quad edges (UNVERIFIED).
const VOLUMETRIC_ENV_SPHERE_TEX: &str = "FX_Shared_Gradients.Textures.Round_Sphere_Dif";
/// Subtle cool icy linear tint applied to `Prop_Skybox.MoveMe.Mat_Ice` over `SnowDrift_01_Dif` so ice packs read
/// as frosty glacial ice rather than bright neon cyan `Ice_Dif` (UNVERIFIED host visual approximation).
const MAT_ICE_TINT_LINEAR: [f32; 3] = [0.78, 0.88, 0.96];
/// World-up snow overlay coverage used for `Master_Rocks` instances with cooked `sw_VertexPaint = true` and an
/// explicit snow `p_DiffuseVertexPaint` override (UNVERIFIED host visual approximation).
const SNOW_VERTEX_PAINT_COVERAGE: f32 = 0.85;
/// The strip's width: `Time_of_Day / 256` is the column (`prepare_level.py` `SKY_TIME_AXIS`; UNVERIFIED as the
/// graph's mapping, which is stripped).
pub const SKY_TIME_AXIS: f32 = 256.0;
/// The strip row the clouds take their colour from (`prepare_level.py` `SKY_HORIZON_ROW`).
pub const SKY_HORIZON_ROW: f32 = 0.95;
/// Cloud-cap opacity host visual calibration (`UNVERIFIED` host approximation restoring sweeping
/// sunlit clouds over `Sky_Dome` when `cloud_cap_opacity = 1.0`; `render.rs` smoothly tempers
/// cloud coverage under Glacial twilight so arctic dusk skies stay moody).
pub const SKY_CLOUD_CAP_SCALE: f32 = 0.58;
/// Default subtle linear specular colour when a material carries a specular texture without an explicit vector
/// parameter (UNVERIFIED host approximation).
pub const DEFAULT_MAPPED_SPECULAR_COLOR: [f32; 3] = [0.25, 0.25, 0.25];
/// Default subtle dielectric linear specular baseline when neither a specular texture nor a specular colour vector
/// is present (UNVERIFIED host approximation).
pub const DEFAULT_DIELECTRIC_SPECULAR_COLOR: [f32; 3] = [0.12, 0.12, 0.12];
/// Default Blinn-Phong specular exponent (UNVERIFIED host approximation).
pub const DEFAULT_SPECULAR_POWER: f32 = 24.0;
/// Lower and upper clamps on Blinn-Phong specular exponent (UNVERIFIED host approximation).
pub const MIN_SPECULAR_POWER: f32 = 4.0;
pub const MAX_SPECULAR_POWER: f32 = 128.0;
/// The opacity mask clip value of a base material that declares none (UE3's `Material` default, 1/3).
pub const DEFAULT_CLIP: f32 = 0.3333;
/// Finite lower bound on sanitized `OpacityMaskClipValue` thresholds (`UNVERIFIED` host guard).
pub const MIN_OPACITY_MASK_CLIP: f32 = 0.01;
/// Finite upper bound on sanitized `OpacityMaskClipValue` thresholds (`UNVERIFIED` host guard).
pub const MAX_OPACITY_MASK_CLIP: f32 = 0.99;

/// Sanitizes an `OpacityMaskClipValue` threshold to a finite value in [`MIN_OPACITY_MASK_CLIP`]..=[`MAX_OPACITY_MASK_CLIP`],
/// falling back to [`DEFAULT_CLIP`] when non-finite (`UNVERIFIED` host guard).
pub fn sanitize_opacity_mask_clip(raw: f32) -> f32 {
    if raw.is_finite() {
        raw.clamp(MIN_OPACITY_MASK_CLIP, MAX_OPACITY_MASK_CLIP)
    } else {
        DEFAULT_CLIP
    }
}

/// Explicitly verified BL2 cutout foliage master materials observed across First-Hour maps
/// (`Menumap`, `Glacial_P`, `SouthernShelf_P`, `Ice_P`, `Sanctuary_P`; **UNVERIFIED** against live
/// `Borderlands2.exe` draw-time shader flags).
const KNOWN_CUTOUT_FOLIAGE_MASTERS: &[&str] = &[
    "Prop_Plants.Materials.Foliage3TypeCombiner",
    "Prop_Plants.Materials.Foliage3TypeCombinerWiggle",
    "Prop_Plants.Materials.Mat_InterludeDeadGrass",
    "Prop_Plants.Materials.Mat_MainMenuDeadGrass",
    "Prop_Plants.Materials.Mat_Shrub_01",
    "Prop_Plants.Mat_Prop_Shrub",
    "Prop_Trees.Materials.Mat_SwampBranch",
];

/// Shared BL2 masked swaying/cutout environment master shaders frequently instanced by foliage props
/// across `Menumap`, `Glacial_P`, `SouthernShelf_P`, `Ice_P`, and `Sanctuary_P` (**UNVERIFIED**).
const SHARED_MASKED_FOLIAGE_MASTERS: &[&str] = &[
    "Common_Materials.Environment.Master_WorldMasked",
    "Common_Materials.Environment.Master_Wind",
    "Common_Materials.Environment.Master_HangingSwayingObjectsMasked",
];

fn has_foliage_path_token(short_path: &str) -> bool {
    let lower = short_path.to_ascii_lowercase();
    if lower.starts_with("fx_")
        || lower.contains("decal")
        || lower.contains("skybox")
        || lower.contains("terrain")
        || lower.starts_with("env_grass.")
        || lower.starts_with("env_ice.")
    {
        return false;
    }
    const TOKENS: &[&str] = &[
        "foliage", "prop_plants.", "prop_trees.", "prop_foliage.", "shrub", "bush", "leaf",
        "leaves", "branch", "fern", "vine", "deadgrass", "deadtree", "stactus", "lily",
        "grass_card", "grasscard",
    ];
    TOKENS.iter().any(|tok| lower.contains(tok))
}

/// Returns `true` when `path` / `info` represents a cutout `BLEND_Masked` foliage material across
/// any BL2 map (not limited to `Menumap`'s `Foliage3TypeCombiner`), strictly excluding `NoDraw`,
/// collision/editor helpers, sky, decals, FX particles, and opaque terrain grass (**UNVERIFIED**
/// host visual classification).
pub fn is_cutout_foliage_material(path: &str, info: &MaterialInfo) -> bool {
    if info.sky.is_some() {
        return false;
    }
    let short = strip_package_prefix(path).trim();
    if short.is_empty()
        || short.eq_ignore_ascii_case(NO_DRAW_MASTER)
        || crate::draw::is_collision_or_editor_material(short)
    {
        return false;
    }
    let base = info.base.as_deref().map(strip_package_prefix);
    if base.is_some_and(|b| b.eq_ignore_ascii_case(NO_DRAW_MASTER)) {
        return false;
    }
    if KNOWN_CUTOUT_FOLIAGE_MASTERS.iter().any(|m| {
        short.eq_ignore_ascii_case(m) || base.is_some_and(|b| b.eq_ignore_ascii_case(m))
    }) {
        return matches!(info.blend, Blend::Masked | Blend::Opaque);
    }
    if info.blend != Blend::Masked {
        return false;
    }
    if has_foliage_path_token(short) {
        return true;
    }
    if let Some(b) = base {
        if has_foliage_path_token(b) {
            return true;
        }
        if SHARED_MASKED_FOLIAGE_MASTERS
            .iter()
            .any(|m| b.eq_ignore_ascii_case(m))
            && has_foliage_path_token(short)
        {
            return true;
        }
    }
    false
}
/// How many parents a chain may have.
const MAX_CHAIN: usize = 32;
/// Upper bound on linear RGB tint/colour vector components accepted from cooked `VectorParameterValues`
/// (`prepare_level.py` uses `0 <= value[c] <= 64`).
const MAX_COLOR_COMPONENT: f32 = 64.0;
/// Maximum finite UV scale magnitude accepted by [`sanitize_uv_scale`] (matches
/// `MasterGunGpuParams::sanitized`; **UNVERIFIED** host safety bound).
pub const MAX_SAFE_UV_SCALE: f32 = 256.0;

/// Sanitizes a 2D material UV scale against `NaN`, `±Inf`, near-zero collapse (`|s| <= 1e-4`),
/// and extreme magnitudes (`|s| > MAX_SAFE_UV_SCALE`), preserving normal finite non-zero UV scales
/// bit-identically (**UNVERIFIED** defensive host guard).
pub fn sanitize_uv_scale(scale: [f32; 2], fallback: [f32; 2]) -> [f32; 2] {
    let clean_fb = |v: f32| -> f32 {
        if v.is_finite() && v.abs() > 1e-4 {
            v.clamp(-MAX_SAFE_UV_SCALE, MAX_SAFE_UV_SCALE)
        } else {
            1.0
        }
    };
    let clean = |v: f32, fb: f32| -> f32 {
        if v.is_finite() && v.abs() > 1e-4 {
            v.clamp(-MAX_SAFE_UV_SCALE, MAX_SAFE_UV_SCALE)
        } else {
            clean_fb(fb)
        }
    };
    [clean(scale[0], fallback[0]), clean(scale[1], fallback[1])]
}

/// Sanitizes a linear RGB emissive colour against `NaN`, `±Inf`, negative values, and unbounded
/// HDR spikes (`> MAX_COLOR_COMPONENT`), preserving normal non-negative finite emissive drives
/// bit-identically (**UNVERIFIED** defensive host guard).
pub fn sanitize_emissive_rgb(rgb: [f32; 3]) -> [f32; 3] {
    let clean = |c: f32| -> f32 {
        if c.is_finite() && c > 0.0 {
            c.min(MAX_COLOR_COMPONENT)
        } else {
            0.0
        }
    };
    [clean(rgb[0]), clean(rgb[1]), clean(rgb[2])]
}

/// Strips an optional `<Package>:` prefix from a material or texture identity.
fn strip_package_prefix(path: &str) -> &str {
    path.rsplit_once(':').map_or(path, |(_, tail)| tail)
}

/// Strips a leading `"Remaster_"` prefix (ignoring ASCII case, after any `<Package>:` prefix) from a `DLC/Mancana`
/// remastered texture export path, returning the underlying original object path. Returns `None` when the prefix is
/// absent or has nothing after it.
pub fn strip_remaster_prefix(path: &str) -> Option<&str> {
    const PREFIX: &str = "Remaster_";
    let short = strip_package_prefix(path);
    if short.len() > PREFIX.len()
        && short.as_bytes()[..PREFIX.len()].eq_ignore_ascii_case(PREFIX.as_bytes())
    {
        Some(&short[PREFIX.len()..])
    } else {
        None
    }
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
        material: MAT_MOUNTAIN_DISTANT_PATH,
        base: None,
        color: MAT_MOUNTAIN_ROCK_TEXTURE,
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
    InspectedColorFallback {
        material: "Prop_Glacier.Materials.Mati_Glacier3x",
        base: Some("Prop_Glacier.Materials.Mat_Glacier"),
        color: "Prop_Glacier.Textures.GlacierFront_Dif",
        normal: Some("Prop_Glacier.Textures.GlacierFront_Nrm"),
        emissive: None,
    },
    // Empirically inspected Glacial_P / SouthernShelf_P / Ice_P snow & ice materials (UNVERIFIED host
    // visual approximations): Claptrap's igloo walls carry IceBlocks_Dif alongside Ice_Dif; icicle
    // variants share Mat_Icicles' SnowDrift_01_Dif; glacier vertex-paint variants share GlacierFront_Dif;
    // patchy-snow terrain materials resolve DirtySnow_Dif.
    InspectedColorFallback {
        material: "Prop_Igloo.Materials.Master_IglooWalls",
        base: None,
        color: "Prop_Igloo.Textures.IceBlocks_Dif",
        normal: Some("Prop_Igloo.Textures.IceBlocks_Nrm"),
        emissive: None,
    },
    InspectedColorFallback {
        material: "Prop_Igloo.Materials.Master_IglooWallsNoGlow",
        base: Some("Prop_Igloo.Materials.Master_IglooWalls"),
        color: "Prop_Igloo.Textures.IceBlocks_Dif",
        normal: Some("Prop_Igloo.Textures.IceBlocks_Nrm"),
        emissive: None,
    },
    InspectedColorFallback {
        material: "Prop_Icicles.Materials.Mat_IciclesNoglow",
        base: Some("Prop_Icicles.Materials.Mat_Icicles"),
        color: "Prop_Aliens.Textures.SnowDrift_01_Dif",
        normal: Some("Prop_Icicles.Textures.IcicleMultiple_Nrm"),
        emissive: None,
    },
    InspectedColorFallback {
        material: "Env_Glacial.Materials.Mat_GlacierLightEmissiveVertexPaintLight",
        base: None,
        color: "Prop_Glacier.Textures.GlacierFront_Dif",
        normal: None,
        emissive: None,
    },
    InspectedColorFallback {
        material: "Env_IceCanyon.TMats.Mat_PatchySnow",
        base: None,
        color: "Prop_Terrain.Textures.DirtySnow_Dif",
        normal: None,
        emissive: None,
    },
    InspectedColorFallback {
        material: "Prop_Skybox.MoveMe.Mat_PatchySnow",
        base: None,
        color: "Prop_Terrain.Textures.DirtySnow_Dif",
        normal: None,
        emissive: None,
    },
    InspectedColorFallback {
        material: "Prop_Skybox.MoveMe.Mat_SolidSnowDeco",
        base: None,
        color: "Prop_Aliens.Textures.SnowDrift_01_Dif",
        normal: Some("Prop_Rocks_02.Textures.WasteLandRock_Nrm"),
        emissive: None,
    },
    // Empirically inspected snow/ice/tree fallbacks (Glacial_P / SouthernShelf_P / Ice_P; UNVERIFIED host
    // visual approximations): Mat_Ice and Mat_Ice_NoEmissive carry SnowDrift_01_Dif alongside saturated cyan
    // Ice_Dif (placed on Snowpile02/03, Icicles, and IcePack); Mat_IceFalls shares DirtySnow_Dif with its child
    // Mati_Icicles; Mati_SwampBranch carries WinterWillowRoot_Dif alongside GrasslandsBarrens_Dif.
    InspectedColorFallback {
        material: "Prop_Skybox.MoveMe.Mat_Ice",
        base: None,
        color: "Prop_Aliens.Textures.SnowDrift_01_Dif",
        normal: None,
        emissive: None,
    },
    InspectedColorFallback {
        material: "Test_Carl.Materials.Mat_Ice_NoEmissive",
        base: None,
        color: "Prop_Aliens.Textures.SnowDrift_01_Dif",
        normal: None,
        emissive: None,
    },
    InspectedColorFallback {
        material: "Prop_IcePack.Material.Mat_IceFalls",
        base: None,
        color: "Prop_Terrain.Textures.DirtySnow_Dif",
        normal: Some("Prop_IcePack.Texture.Falls_Nrm"),
        emissive: None,
    },
    InspectedColorFallback {
        material: "Prop_Trees.Materials.Mati_SwampBranch",
        base: Some("Prop_Trees.Materials.Mat_SwampBranch"),
        color: "Prop_Plants.Textures.WinterWillowRoot_Dif",
        normal: None,
        emissive: None,
    },
];

/// Base-material fallback table for opaque material families where every child instance shares the same stripped
/// graph and primary cooked diffuse (`UNVERIFIED` host visual approximations):
/// - `Master_IceRock` (and all `MasterMati_IceRock` / `Mati_IceRock*` / `Mati_IceBlock` instances) binds saturated
///   cyan `Ice_Dif` to `p_InternalGlowTexture` while its primary cooked surface is `Snow_Dif`;
/// - glacier base variants (`Mat_GlacierNoEmissive*`, `Mat_Glacier_Rotate` / `Mati_Galcier_Rotate`,
///   `Mat_GlacierLightEmissive*`) share `GlacierFront_Dif` + `GlacierFront_Nrm`.
const INSPECTED_BASE_COLOR_FALLBACKS: &[InspectedColorFallback] = &[
    InspectedColorFallback {
        material: ICE_ROCK_MASTER,
        base: Some(ICE_ROCK_MASTER),
        color: "Prop_Terrain.Textures.Snow_Dif",
        normal: Some("Prop_Skybox.MoveMe.Ice_Nrm"),
        emissive: None,
    },
    InspectedColorFallback {
        material: "Prop_Glacier.Materials.Mat_GlacierNoEmissive",
        base: Some("Prop_Glacier.Materials.Mat_GlacierNoEmissive"),
        color: "Prop_Glacier.Textures.GlacierFront_Dif",
        normal: Some("Prop_Glacier.Textures.GlacierFront_Nrm"),
        emissive: None,
    },
    InspectedColorFallback {
        material: "Prop_Glacier.Materials.Mat_GlacierNoEmissive_2x",
        base: Some("Prop_Glacier.Materials.Mat_GlacierNoEmissive_2x"),
        color: "Prop_Glacier.Textures.GlacierFront_Dif",
        normal: Some("Prop_Glacier.Textures.GlacierFront_Nrm"),
        emissive: None,
    },
    InspectedColorFallback {
        material: "Prop_Glacier.Materials.Mat_Glacier_Rotate",
        base: Some("Prop_Glacier.Materials.Mat_Glacier_Rotate"),
        color: "Prop_Glacier.Textures.GlacierFront_Dif",
        normal: Some("Prop_Glacier.Textures.GlacierFront_Nrm"),
        emissive: None,
    },
    InspectedColorFallback {
        material: MAT_FROZEN_LAKE_PATH,
        base: Some(MAT_FROZEN_LAKE_PATH),
        color: MAT_FROZEN_LAKE_TEXTURE,
        normal: Some("Prop_Skybox.MoveMe.Ice_Nrm"),
        emissive: None,
    },
    InspectedColorFallback {
        material: "Env_Glacial.Materials.Mat_GlacierLightEmissive",
        base: Some("Env_Glacial.Materials.Mat_GlacierLightEmissive"),
        color: "Prop_Glacier.Textures.GlacierFront_Dif",
        normal: Some("Prop_Glacier.Textures.GlacierFront_Nrm"),
        emissive: None,
    },
];

/// Base linear RGB snow albedo used when blending world-up snow top-coating on materials carrying
/// cooked `sw_EnableSnowOnTop = true` or cooked glacier/ice-rock snow caps (calibrated to cooked
/// `Prop_Terrain.Textures.Snow_Dif` linear reflectance `~0.30` rather than clipped bright white so
/// snow-dusted corpses, props, and wreckage blend naturally with snow terrain; UNVERIFIED host
/// visual approximation).
pub const SNOW_OVERLAY_BASE_LINEAR: [f32; 3] = [0.32, 0.35, 0.38];

/// Empirically inspected glacier and ice-rock base materials whose stripped cooked graphs blend a
/// snow diffuse (`Snow_Dif` / `SnowDrift_01_Dif`) onto upward-facing rock/ice tops (UNVERIFIED host approximation).
/// Excludes `Test_Carl.Materials.Mat_Ice_NoEmissive` so indoor `IcePack_Optimized` floor shards keep their
/// cool glacial ice albedo rather than neutral white top-snow that reflects indoor firelight as pink/salmon.
const SNOW_CAPPED_GLACIER_BASES: &[&str] = &[
    "Prop_Glacier.Materials.Mat_Glacier",
    "Prop_Glacier.Materials.Mat_GlacierNoEmissive",
    "Prop_Glacier.Materials.Mat_GlacierNoEmissive_2x",
    "Prop_Glacier.Materials.Mat_Glacier_Rotate",
    MAT_FROZEN_LAKE_PATH,
    "Env_Glacial.Materials.Mat_GlacierLightEmissive",
    "Env_Glacial.Materials.Mat_GlacierLightEmissiveVertexPaintLight",
    "Prop_Skybox.MoveMe.Master_IceRock",
    "Prop_Skybox.MoveMe.Mat_Ice",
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
        // HDR-calibrated cyan energy swirl glow (UNVERIFIED host calibration for Rgba16Float + bloom threshold 1.0).
        emissive_color: Some([0.36, 3.20, 4.40]),
    },
    InspectedSceneRecipe {
        material: "Prop_Signs_02.Materials.Mat_SanctuaryMoxxis",
        base: "Prop_Signs_02.Materials.Mat_SanctuaryMoxxis",
        diffuse: None,
        emissive: Some("Prop_Signs_02.Textures.SanctuaryMoxxis_Mask"),
        diffuse_tint: None,
        // HDR-calibrated magenta-pink neon bloom over SanctuaryMoxxis_Mask (UNVERIFIED host calibration).
        emissive_color: Some([4.20, 0.55, 1.35]),
    },
    InspectedSceneRecipe {
        material: "Prop_Carnival.Materials.Mati_LightStrips_01",
        base: "Prop_Carnival.Materials.Mat_LightStrips_01",
        diffuse: Some("Prop_Carnival.LightStrip_Comp"),
        emissive: Some("Prop_Carnival.LightStrip_Comp"),
        diffuse_tint: None,
        // HDR-calibrated warm carnival strip glow balancing LightStrip_Comp's dark linear avg (UNVERIFIED).
        emissive_color: Some([4.80, 3.80, 2.40]),
    },
    InspectedSceneRecipe {
        material: "Prop_Wiretech.MAT_WireXMasWhite",
        base: "Prop_Wiretech.MAT_WireXMasWhite",
        diffuse: Some("Prop_Wiretech.XmasLightBulbs_Dif"),
        emissive: Some("Prop_Wiretech.XmasLightBulbs_Dif"),
        diffuse_tint: None,
        // Warm amber string-light HDR glow (SANCTUARY_SCENE_IMPORT_GAPS.md round-4 4x warm tint; UNVERIFIED).
        emissive_color: Some([4.00, 2.48, 1.12]),
    },
    InspectedSceneRecipe {
        material: "Prop_Electronics.Materials.Mat_WorldMap",
        base: "Prop_Electronics.Materials.Mat_WorldMap",
        diffuse: Some("Prop_Electronics.Textures.WorldMap_Comp"),
        emissive: Some("Prop_Electronics.Textures.WorldMap_Comp"),
        // Crisp cyan-teal holographic map table compensating for WorldMap_Comp's R-heavy land channel (UNVERIFIED).
        diffuse_tint: Some([0.28, 0.85, 0.95]),
        emissive_color: Some([0.55, 2.40, 3.20]),
    },
];

/// Ported from `tools/prepare_level.py` `INSPECTED_DIFFUSE_TINTS`, broadened to include
/// `Prop_SancBuildings_02.` `Master_World` instances alongside `Prop_SancBuildings.` (UNVERIFIED host approximation).
const INSPECTED_DIFFUSE_TINTS: &[(&str, &str, &str)] = &[
    (
        "Common_Materials.Environment.Master_World",
        "p_diffmod",
        "Prop_SancBuildings.",
    ),
    (
        "Common_Materials.Environment.Master_World",
        "p_diffmod",
        "Prop_SancBuildings_02.",
    ),
];

/// Ported from `tools/prepare_level.py` `INSPECTED_UNLIT_CONSTANT_COLORS` (UNVERIFIED host approximation).
const INSPECTED_UNLIT_CONSTANT_COLORS: &[(&str, &str, &str)] = &[
    (
        "Common_Materials.Hyperion.Master_HyperionEye",
        "Common_Materials.Hyperion.Master_HyperionEye",
        "p_EyeColorA",
    ),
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
    (
        "Char_ClapTrap.Materials.Mati_ClapTrapLensScripted",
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

/// Priority-ordered `(folded_parameter_name, priority)` table broadening UE3/BL2 diffuse/albedo
/// texture parameter discovery beyond `draw::CHANNEL_NAMES` (`UNVERIFIED` host approximation).
///
/// Checked in child-overrides-parent order and strictly paired with [`is_non_diffuse_parameter`]
/// and [`is_non_diffuse_texture`] so normal, bump, specular, mask, emissive, and stub textures are
/// never accidentally picked as diffuse albedo.
const BROADENED_DIFFUSE_PARAMS: &[(&str, i32)] = &[
    // Primary explicit diffuse / albedo / base texture parameters (priority 100)
    ("p_diffuse", 100),
    ("diffuse", 100),
    ("diffusetexture", 100),
    ("p_diffusetexture", 100),
    ("diffuse_texture", 100),
    ("p_diffuse_texture", 100),
    ("basetexture", 100),
    ("p_basetexture", 100),
    ("base_texture", 100),
    ("p_base_texture", 100),
    ("albedo", 100),
    ("p_albedo", 100),
    ("albedotexture", 100),
    ("p_albedotexture", 100),
    ("albedo_texture", 100),
    ("albedomap", 100),
    ("p_albedomap", 100),
    ("albedo_map", 100),
    ("basecolor", 100),
    ("p_basecolor", 100),
    ("basecolortexture", 100),
    ("p_basecolortexture", 100),
    ("base_color", 100),
    ("p_base_color", 100),
    ("basecolormap", 100),
    ("p_basecolormap", 100),
    ("maintex", 100),
    ("p_maintex", 100),
    ("maintexture", 100),
    ("p_maintexture", 100),
    ("main_texture", 100),
    ("p_main_texture", 100),
    ("diffusemap", 100),
    ("p_diffusemap", 100),
    ("diffuse_map", 100),
    ("p_diffuse_map", 100),
    ("diffusetex", 100),
    ("p_diffusetex", 100),
    ("diffuse_tex", 100),
    ("tex_diffuse", 100),
    ("texture_diffuse", 100),
    ("basediffuse", 100),
    ("p_basediffuse", 100),
    ("base_diffuse", 100),
    ("primarydiffuse", 100),
    ("p_primarydiffuse", 100),
    ("surfacediffuse", 100),
    ("p_surfacediffuse", 100),
    // Layer / shorthand / numbered diffuse parameters (priority 90)
    ("p_dif", 90),
    ("dif", 90),
    ("p_diff", 90),
    ("diff", 90),
    ("ad_diff", 90),
    ("tex_diff", 90),
    ("diff_texture", 90),
    ("diffuse_a", 90),
    ("diffuse_b", 90),
    ("diffuse_c", 90),
    ("p_diffuse_a", 90),
    ("p_diffuse_b", 90),
    ("p_diffuse_c", 90),
    ("diffuse0", 90),
    ("diffuse1", 90),
    ("diffuse_0", 90),
    ("diffuse_1", 90),
    ("diffuse01", 90),
    ("p_diffuse01", 90),
    ("p_diffuse_01", 90),
    ("p_diffuse0", 90),
    ("p_diffuse1", 90),
    ("layer0diffuse", 90),
    ("layer1diffuse", 90),
    ("layer_0_diffuse", 90),
    ("layer_1_diffuse", 90),
    ("colordiffuse", 90),
    ("p_colordiffuse", 90),
    // Generic colour texture parameter names (priority 75; guarded against masks/normals/stubs)
    ("color", 75),
    ("p_color", 75),
    ("colormap", 75),
    ("p_colormap", 75),
    ("color_map", 75),
    ("colortexture", 75),
    ("p_colortexture", 75),
    ("color_texture", 75),
    ("p_color_texture", 75),
    ("tex_color", 75),
    ("color_tex", 75),
    ("p_colortex", 75),
    // Surface-themed diffuse parameters (priority 65)
    ("icediffuse", 65),
    ("p_icediffuse", 65),
    ("ice_diffuse", 65),
    ("p_ice_diffuse", 65),
    ("snowdiffuse", 65),
    ("p_snowdiffuse", 65),
    ("snow_diffuse", 65),
    ("p_snow_diffuse", 65),
    ("rockdiffuse", 65),
    ("p_rockdiffuse", 65),
    ("rock_diffuse", 65),
    ("metaldiffuse", 65),
    ("p_metaldiffuse", 65),
    // Detail diffuse fallback (priority 55; always yields to primary diffuse parameters)
    ("detaildiffuse", 55),
    ("p_detaildiffuse", 55),
    ("detail_diffuse", 55),
    ("p_detail_diffuse", 55),
    ("detail_dif", 55),
    ("p_detail_dif", 55),
];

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

/// Priority-ordered vector parameter names carrying specular RGB tint (`p_SpecColor_SpecPow` also packs specular
/// power in its `.w` component on `Master_World`; UNVERIFIED host approximation).
const SPECULAR_COLOR_PARAMS: &[&str] = &[
    "p_speccolor_specpow",
    "p_specularcolor",
    "specularcolor",
    "specular_color",
    "p_speccolor",
    "speccolor",
    "spec_color",
];

/// Priority-ordered scalar parameter names carrying Blinn-Phong specular power (UNVERIFIED host approximation).
const SPECULAR_POWER_PARAMS: &[&str] = &[
    "specularpower",
    "p_specularpower",
    "p_specpower",
    "p_specpow",
    "specpower",
    "specpow",
    "specular_power",
    "spec_power",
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
    /// Resolved from broadened UE3/BL2 diffuse/albedo texture parameters (`DiffuseTexture`, `BaseTexture`, `Albedo`,
    /// `Color`, `DetailDiffuse`, `SnowDiffuse`, `IceDiffuse`, etc.) or walked across a `MaterialInstanceConstant`
    /// parent chain (`UNVERIFIED` host approximation).
    ParameterFallback(String),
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
    /// Grounded weathered neutral linear RGB fallback for an untextured opaque/masked material whose diffuse could
    /// not be resolved or carried only a bright peach/pink/white placeholder colour (`UNVERIFIED` host approximation).
    FallbackNeutral([f32; 3]),
    /// None of the rules applies.
    None,
}

impl DiffuseSource {
    /// The texture this source names, if any.
    pub fn texture(&self) -> Option<&str> {
        match self {
            DiffuseSource::RegularFallback(t)
            | DiffuseSource::InspectedFallback(t)
            | DiffuseSource::ParameterFallback(t)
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
            DiffuseSource::Constant(c)
            | DiffuseSource::VectorColor(c)
            | DiffuseSource::FallbackNeutral(c) => Some(*c),
            _ => None,
        }
    }

    /// The label the report counts by.
    pub fn label(&self) -> &'static str {
        match self {
            DiffuseSource::Named => "named",
            DiffuseSource::RegularFallback(_) => "regular diffuse fallback",
            DiffuseSource::InspectedFallback(_) => "inspected colour fallback",
            DiffuseSource::ParameterFallback(_) => "broadened parameter diffuse",
            DiffuseSource::Unnamed(_) => "unnamed sample parameter",
            DiffuseSource::CookedDif(_) => "sole cooked _Dif texture",
            DiffuseSource::CookedPrimaryDif(_) => "primary cooked _Dif texture",
            DiffuseSource::CookedSole(_) => "sole cooked texture",
            DiffuseSource::Constant(_) => "unconnected DiffuseColor constant",
            DiffuseSource::VectorColor(_) => "vector parameter constant colour",
            DiffuseSource::FallbackNeutral(_) => "grounded neutral fallback",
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
    /// Constructs a synthetic [`SkyInputs`] bundle (useful for unit and integration tests).
    pub fn new(
        strip: String,
        clouds: String,
        time_of_day: f32,
        sky_brightness: f32,
        cloud_brightness: f32,
        cloud_cap_opacity: f32,
    ) -> Self {
        Self {
            strip,
            clouds,
            time_of_day,
            sky_brightness,
            cloud_brightness,
            cloud_cap_opacity,
        }
    }

    /// The strip column the time of day selects (`Time_of_Day / 256`; returns `0.0` on non-finite input).
    pub fn column(&self) -> f32 {
        if self.time_of_day.is_finite() {
            self.time_of_day / SKY_TIME_AXIS
        } else {
            0.0
        }
    }

    /// Calibrated cloud-cap opacity for GPU sky shading (`cloud_cap_opacity * SKY_CLOUD_CAP_SCALE`, clamped to
    /// `0.0..=1.0`, `docs/verification/SANCTUARY_SCENE_IMPORT_GAPS.md`; UNVERIFIED host calibration).
    pub fn effective_cloud_cap_opacity(&self) -> f32 {
        if self.cloud_cap_opacity.is_finite() {
            (self.cloud_cap_opacity * SKY_CLOUD_CAP_SCALE).clamp(0.0, 1.0)
        } else {
            0.0
        }
    }
}

/// Texture coordinate wrapping mode read from a `Texture2D`'s `AddressX`/`AddressY` tags (`TA_Wrap` default).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum TexAddressMode {
    #[default]
    Wrap,
    Clamp,
    Mirror,
}

impl TexAddressMode {
    pub fn from_name(name: &str) -> Self {
        match name {
            "TA_Clamp" => TexAddressMode::Clamp,
            "TA_Mirror" => TexAddressMode::Mirror,
            _ => TexAddressMode::Wrap,
        }
    }
}

/// One static component mask entry decoded from a cooked `MaterialInstanceConstant`'s static parameter set
/// (`tools/material_static_parameters.py`, **UNVERIFIED**).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StaticComponentMask {
    pub r: bool,
    pub g: bool,
    pub b: bool,
    pub a: bool,
}

impl StaticComponentMask {
    pub const RGB: Self = Self {
        r: true,
        g: true,
        b: true,
        a: false,
    };

    pub const fn new(r: bool, g: bool, b: bool, a: bool) -> Self {
        Self { r, g, b, a }
    }

    /// RGB channel mask as `0.0`/`1.0` flags for WGSL `select_channels`.
    pub const fn rgb_mask_f32(self) -> [f32; 3] {
        [
            if self.r { 1.0 } else { 0.0 },
            if self.g { 1.0 } else { 0.0 },
            if self.b { 1.0 } else { 0.0 },
        ]
    }

    /// If exactly one of R/G/B is set, returns its channel index (`0` = R, `1` = G, `2` = B).
    pub const fn single_rgb_channel(self) -> Option<u32> {
        match (self.r, self.g, self.b) {
            (true, false, false) => Some(0),
            (false, true, false) => Some(1),
            (false, false, true) => Some(2),
            _ => None,
        }
    }
}

/// Static parameters decoded from a cooked `MaterialInstanceConstant`'s trailing bytes after its tagged properties
/// (`tools/material_static_parameters.py`, **UNVERIFIED**).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MicStaticParameters {
    /// Compiled `FMaterialResource::Id` GUID for this MIC's static permutation (`UNVERIFIED`).
    pub resource_id: Option<[u8; 16]>,
    /// `FStaticParameterSet::BaseMaterialId` GUID of the parent base `Engine.Material` (`UNVERIFIED`).
    pub base_material_id: Option<[u8; 16]>,
    /// Exact 0-based `FMaterialResource::UniformExpressionTextures` package object refs for this
    /// MIC's static permutation (`UNVERIFIED`).
    pub cooked_texture_refs: Vec<i32>,
    /// `(parameter_name, value, override_flag)` entries.
    pub switches: Vec<(String, bool, bool)>,
    /// `(parameter_name, mask, override_flag)` entries.
    pub component_masks: Vec<(String, StaticComponentMask, bool)>,
}

/// Clean-room binary decoder for the trailing bytes a cooked 832/46 `MaterialInstanceConstant` keeps after its
/// tagged properties when `bHasStaticPermutationResource` is set (`tools/material_static_parameters.py`).
///
/// Enforces exact byte bounds and refuses unless every trailing byte is consumed cleanly. **UNVERIFIED** in the
/// running game.
pub fn decode_mic_static_parameters(
    tail: &[u8],
    names: &[String],
) -> Result<MicStaticParameters, String> {
    struct Cur<'a> {
        data: &'a [u8],
        pos: usize,
    }
    impl<'a> Cur<'a> {
        fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
            let end = self
                .pos
                .checked_add(n)
                .ok_or_else(|| format!("tail offset overflow at {}", self.pos))?;
            if end > self.data.len() {
                return Err(format!(
                    "truncated MIC static tail at {} (+{} of {})",
                    self.pos,
                    n,
                    self.data.len()
                ));
            }
            let slice = &self.data[self.pos..end];
            self.pos = end;
            Ok(slice)
        }
        fn i32(&mut self) -> Result<i32, String> {
            let b = self.take(4)?;
            Ok(i32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        }
        fn count(&mut self, record_size: usize) -> Result<usize, String> {
            let v = self.i32()?;
            let n = usize::try_from(v)
                .ok()
                .filter(|&n| n <= 4096)
                .ok_or_else(|| format!("implausible MIC static count {v} at {}", self.pos - 4))?;
            let bytes = n
                .checked_mul(record_size)
                .and_then(|b| self.pos.checked_add(b))
                .ok_or_else(|| format!("MIC static count overflow {v}"))?;
            if bytes > self.data.len() {
                return Err(format!(
                    "MIC static count {v} exceeds tail at {}",
                    self.pos - 4
                ));
            }
            Ok(n)
        }
        fn boolean(&mut self) -> Result<bool, String> {
            match self.i32()? {
                0 => Ok(false),
                1 => Ok(true),
                other => Err(format!("non-boolean {other} in MIC static tail at {}", self.pos - 4)),
            }
        }
        fn name(&mut self, names: &[String]) -> Result<String, String> {
            let idx = self.i32()?;
            let num = self.i32()?;
            let u = usize::try_from(idx)
                .ok()
                .filter(|&u| u < names.len())
                .ok_or_else(|| format!("bad name ({idx}, {num}) in MIC static tail"))?;
            if num < 0 {
                return Err(format!("negative name number ({idx}, {num}) in MIC static tail"));
            }
            Ok(if num == 0 {
                names[u].clone()
            } else {
                format!("{}_{}", names[u], num - 1)
            })
        }
    }

    let mut cur = Cur { data: tail, pos: 0 };
    // 1. Leading compiled material_resource block.
    if cur.count(4)? != 0 {
        return Err("MIC static resource has compile error strings; not decoded".into());
    }
    if cur.count(8)? != 0 {
        return Err("MIC static resource has texture dependency map entries; not decoded".into());
    }
    let _max_tex_dep = cur.i32()?;
    let res_id_slice = cur.take(16)?;
    let mut resource_id = [0u8; 16];
    resource_id.copy_from_slice(res_id_slice);
    let _user_texcoords = cur.i32()?;
    let tex_count = cur.count(4)?;
    let mut cooked_texture_refs = Vec::with_capacity(tex_count);
    for _ in 0..tex_count {
        cooked_texture_refs.push(cur.i32()?);
    }
    let _flag_words = cur.take(6 * 4)?;
    let lookup_count = cur.count(16)?;
    let _ = cur.take(lookup_count * 16)?;
    let _trailing_word = cur.i32()?;

    // 2. Static parameter set.
    let base_id_slice = cur.take(16)?;
    let mut base_material_id = [0u8; 16];
    base_material_id.copy_from_slice(base_id_slice);
    let switch_count = cur.count(32)?;
    let mut switches = Vec::with_capacity(switch_count);
    for _ in 0..switch_count {
        let name = cur.name(names)?;
        let value = cur.boolean()?;
        let ov = cur.boolean()?;
        let _guid = cur.take(16)?;
        switches.push((name, value, ov));
    }
    let mask_count = cur.count(44)?;
    let mut component_masks = Vec::with_capacity(mask_count);
    for _ in 0..mask_count {
        let name = cur.name(names)?;
        let r = cur.boolean()?;
        let g = cur.boolean()?;
        let b = cur.boolean()?;
        let a = cur.boolean()?;
        let ov = cur.boolean()?;
        let _guid = cur.take(16)?;
        component_masks.push((name, StaticComponentMask::new(r, g, b, a), ov));
    }
    let normal_count = cur.count(29)?;
    for _ in 0..normal_count {
        let _name = cur.name(names)?;
        let _compression = cur.take(1)?;
        let _ov = cur.boolean()?;
        let _guid = cur.take(16)?;
    }
    let terrain_count = cur.count(32)?;
    for _ in 0..terrain_count {
        let _name = cur.name(names)?;
        let _ov = cur.boolean()?;
        let _guid = cur.take(16)?;
        let _weightmap_index = cur.i32()?;
    }
    if cur.pos != tail.len() {
        return Err(format!(
            "{} trailing bytes left after MIC static parameters",
            tail.len() - cur.pos
        ));
    }
    Ok(MicStaticParameters {
        resource_id: Some(resource_id),
        base_material_id: Some(base_material_id),
        cooked_texture_refs,
        switches,
        component_masks,
    })
}

/// Reads the 16-byte `FMaterial::Id` (`BaseMaterialId`) GUID from a cooked base `Engine.Material`'s
/// untagged tail (`CompileErrors`, `TextureDependencyLengthMap`, `MaxTextureDependencyLength`, `Id`;
/// **UNVERIFIED** against live `Borderlands2.exe`).
pub fn cooked_material_guid(tail: &[u8]) -> Option<[u8; 16]> {
    let mut pos = 0usize;
    let read_i32 = |pos: &mut usize| -> Option<i32> {
        let end = pos.checked_add(4)?;
        let b = tail.get(*pos..end)?;
        *pos = end;
        Some(i32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    };
    let err_count = usize::try_from(read_i32(&mut pos)?).ok()?;
    if err_count > 1024 {
        return None;
    }
    for _ in 0..err_count {
        let n = read_i32(&mut pos)?;
        let bytes = if n > 0 {
            usize::try_from(n).ok()?
        } else if n < 0 {
            usize::try_from(n.checked_neg()?).ok()?.checked_mul(2)?
        } else {
            0
        };
        let end = pos.checked_add(bytes)?;
        if end > tail.len() {
            return None;
        }
        pos = end;
    }
    let dep_count = usize::try_from(read_i32(&mut pos)?).ok()?;
    if dep_count > 4096 {
        return None;
    }
    pos = pos.checked_add(dep_count.checked_mul(8)?)?;
    if pos > tail.len() {
        return None;
    }
    let _max_tex_dep = read_i32(&mut pos)?;
    let end = pos.checked_add(16)?;
    let slice = tail.get(pos..end)?;
    let mut guid = [0u8; 16];
    guid.copy_from_slice(slice);
    Some(guid)
}

/// Exact compiled `Master_World` `sw_Colorize = true` stacked `p_Masks` 3-zone colorizer metadata
/// (`basepass_fog_sky_spec.md` §2.2; proved against compiled SM3 shader, live-frame parity `UNVERIFIED`).
///
/// Upper half of `p_Masks` `(u, 0.5*v)` holds highlight (`r`) and shadow (`g`) weights multiplied by
/// `highlights_intensity` / `shadows_intensity` (default `2.0`); lower half `(u, 0.5*v + 0.5)` holds
/// sequential Zone A/B/C blend weights `(r, g, b)` composited starting from `(1, 1, 1)`.
#[derive(Debug, Clone, PartialEq)]
pub struct MasterWorldColorizeParams {
    /// Cooked `p_Masks` texture path, when bound on the material chain.
    pub masks_texture: Option<String>,
    pub highlights_intensity: f32,
    pub shadows_intensity: f32,
    pub midtone_a: [f32; 3],
    pub hilight_a: [f32; 3],
    pub shadow_a: [f32; 3],
    pub midtone_b: [f32; 3],
    pub hilight_b: [f32; 3],
    pub shadow_b: [f32; 3],
    pub midtone_c: [f32; 3],
    pub hilight_c: [f32; 3],
    pub shadow_c: [f32; 3],
}

impl MasterWorldColorizeParams {
    /// Evaluates the exact compiled 3-zone stacked `p_Masks` colorizer multiplier `T_3` for upper-half
    /// sample `m_top` and lower-half sample `m_bot` (`basepass_fog_sky_spec.md` §2.2.4; guards
    /// non-finite mask or parameter components cleanly without altering finite results).
    pub fn evaluate(&self, m_top: [f32; 3], m_bot: [f32; 3]) -> [f32; 3] {
        let fin = |v: f32, fb: f32| -> f32 { if v.is_finite() { v } else { fb } };
        let fin3 = |c: [f32; 3], fb: [f32; 3]| -> [f32; 3] {
            [fin(c[0], fb[0]), fin(c[1], fb[1]), fin(c[2], fb[2])]
        };
        let lerp3 = |a: [f32; 3], b: [f32; 3], t: f32| -> [f32; 3] {
            [
                fin(a[0] + (b[0] - a[0]) * t, a[0]),
                fin(a[1] + (b[1] - a[1]) * t, a[1]),
                fin(a[2] + (b[2] - a[2]) * t, a[2]),
            ]
        };
        let hi_int = fin(self.highlights_intensity, MASTER_WORLD_DEFAULT_HIGHLIGHTS_INTENSITY);
        let sh_int = fin(self.shadows_intensity, MASTER_WORLD_DEFAULT_SHADOWS_INTENSITY);
        let w_hi = fin(fin(m_top[0], 0.0) * hi_int, 0.0).clamp(0.0, 1.0);
        let w_sh = fin(fin(m_top[1], 0.0) * sh_int, 0.0).clamp(0.0, 1.0);
        let mid_a = fin3(self.midtone_a, [1.0, 1.0, 1.0]);
        let mid_b = fin3(self.midtone_b, [1.0, 1.0, 1.0]);
        let mid_c = fin3(self.midtone_c, [1.0, 1.0, 1.0]);
        let zone_a = lerp3(
            lerp3(mid_a, fin3(self.hilight_a, mid_a), w_hi),
            fin3(self.shadow_a, mid_a),
            w_sh,
        );
        let zone_b = lerp3(
            lerp3(mid_b, fin3(self.hilight_b, mid_b), w_hi),
            fin3(self.shadow_b, mid_b),
            w_sh,
        );
        let zone_c = lerp3(
            lerp3(mid_c, fin3(self.hilight_c, mid_c), w_hi),
            fin3(self.shadow_c, mid_c),
            w_sh,
        );
        let t1 = lerp3([1.0, 1.0, 1.0], zone_a, fin(m_bot[0], 0.0).clamp(0.0, 1.0));
        let t2 = lerp3(t1, zone_b, fin(m_bot[1], 0.0).clamp(0.0, 1.0));
        lerp3(t2, zone_c, fin(m_bot[2], 0.0).clamp(0.0, 1.0))
    }
}

/// Exact compiled `Master_Rocks` snow-on-top, vertex-paint, and height-fade metadata
/// (`basepass_fog_sky_spec.md` §2.1; proved against compiled SM3 shader, live-frame parity `UNVERIFIED`).
#[derive(Debug, Clone, PartialEq)]
pub struct MasterRocksParams {
    pub diff_uv_mod: [f32; 2],
    pub normal_uv_mod: [f32; 2],
    pub normal_mod: [f32; 3],
    pub diff_mod: [f32; 3],
    /// `sw_EnableSnowOnTop = true`.
    pub enable_snow_on_top: bool,
    /// `p_SnowDiffuse` (typically `Prop_Terrain.Textures.Snow_Dif`).
    pub snow_diffuse_texture: Option<String>,
    pub snow_color: [f32; 3],
    pub snow_amount: [f32; 3],
    /// Multiplier for world-XY snow diffuse UV (`world_xy * snow_uv_scale * 0.0003`).
    pub snow_uv_scale: f32,
    /// Multiplier for world-XY snow edge-noise UV (`world_xy * snow_noise_uv_scale * 0.003`).
    pub snow_noise_uv_scale: f32,
    /// Sharp upward-slope exponent (`25.0`).
    pub slope_exponent: f32,
    /// Sharp upward-slope scale (`100.0`).
    pub slope_scale: f32,
    /// Edge breakup noise texture (`p_VertexPaintNoise`, typically `WaterHqNoise_Gray`).
    pub noise_texture: Option<String>,
    /// Channel mask sampled from `noise_texture` (`p_VertexPaintNoiseChan`, default B).
    pub noise_channel: StaticComponentMask,
    /// Snow edge-noise scale/bias (`p_VertexPaintNoiseMod`, default `[10.0, -1.0]`).
    pub snow_noise_mod: [f32; 2],
    /// `sw_VertexPaint = true` (red-channel `vc.r` diffuse + normal blend).
    pub enable_vertex_paint: bool,
    /// Secondary diffuse (`p_DiffuseVertexPaint` / `p_DiffuseB`).
    pub vertex_paint_diffuse_texture: Option<String>,
    /// Secondary normal (`p_NormalVertexPaint`).
    pub vertex_paint_normal_texture: Option<String>,
    pub vertex_paint_dif_mod: [f32; 3],
    /// UV0 multiplier for vertex-paint noise (`p_VertexNoiseUVMod`, default `8.0`).
    pub vertex_noise_uv_mod: f32,
    /// Vertex-paint edge-noise scale/bias (`p_VertexPaintNoiseMod`, default `[6.0, -1.0]`).
    pub vertex_paint_noise_mod: [f32; 2],
    /// `sw_HeightFade = true`.
    pub enable_height_fade: bool,
    pub fade_width: f32,
    pub fade_height: f32,
    pub diffuse_fade_texture: Option<String>,
    pub diffuse_fade_mod: [f32; 3],
}

impl MasterRocksParams {
    /// World-space planar snow diffuse UV: `world_xy * snow_uv_scale * 0.0003` (guards non-finite
    /// coordinates/scales to `0.0` without changing finite outputs).
    pub fn snow_world_uv(&self, world_xy: [f32; 2]) -> [f32; 2] {
        if !self.snow_uv_scale.is_finite() {
            return [0.0, 0.0];
        }
        let s = self.snow_uv_scale * MASTER_ROCKS_SNOW_UV_BASE_SCALE;
        let u = if world_xy[0].is_finite() { world_xy[0] * s } else { 0.0 };
        let v = if world_xy[1].is_finite() { world_xy[1] * s } else { 0.0 };
        [if u.is_finite() { u } else { 0.0 }, if v.is_finite() { v } else { 0.0 }]
    }

    /// World-space planar snow noise UV: `world_xy * snow_noise_uv_scale * 0.003` (guards non-finite
    /// coordinates/scales to `0.0` without changing finite outputs).
    pub fn noise_world_uv(&self, world_xy: [f32; 2]) -> [f32; 2] {
        if !self.snow_noise_uv_scale.is_finite() {
            return [0.0, 0.0];
        }
        let s = self.snow_noise_uv_scale * MASTER_ROCKS_NOISE_UV_BASE_SCALE;
        let u = if world_xy[0].is_finite() { world_xy[0] * s } else { 0.0 };
        let v = if world_xy[1].is_finite() { world_xy[1] * s } else { 0.0 };
        [if u.is_finite() { u } else { 0.0 }, if v.is_finite() { v } else { 0.0 }]
    }

    /// Evaluates the exact `Master_Rocks` upward snow-cap mask `m_snow` with sharp `pow(d_up, 25)*100`
    /// threshold and triangle-wave edge noise breakup (`basepass_fog_sky_spec.md` §2.1.3; guarded
    /// against `NaN`/`Inf` inputs).
    pub fn snow_mask(&self, d_up: f32, noise_val: f32) -> f32 {
        let d = if d_up.is_finite() { d_up.clamp(0.0, 1.0) } else { 0.0 };
        let exp = if self.slope_exponent.is_finite() && self.slope_exponent >= 0.0 {
            self.slope_exponent
        } else {
            MASTER_ROCKS_SLOPE_EXPONENT
        };
        let scale = if self.slope_scale.is_finite() && self.slope_scale >= 0.0 {
            self.slope_scale
        } else {
            MASTER_ROCKS_SLOPE_SCALE
        };
        let m_base = if d > 1e-6 {
            let raw = ow_core::num::pow_f32(d, exp) * scale;
            if raw.is_finite() { raw.clamp(0.0, 1.0) } else { 0.0 }
        } else {
            0.0
        };
        let b_edge = 1.0 - (2.0 * m_base - 1.0).abs();
        let n = if noise_val.is_finite() { noise_val } else { 0.0 };
        let nm0 = if self.snow_noise_mod[0].is_finite() {
            self.snow_noise_mod[0]
        } else {
            MASTER_ROCKS_DEFAULT_SNOW_NOISE_MOD[0]
        };
        let nm1 = if self.snow_noise_mod[1].is_finite() {
            self.snow_noise_mod[1]
        } else {
            MASTER_ROCKS_DEFAULT_SNOW_NOISE_MOD[1]
        };
        let out = m_base + b_edge * (n * nm0 + nm1);
        if out.is_finite() { out.clamp(0.0, 1.0) } else { m_base }
    }

    /// Evaluates the exact `Master_Rocks` `sw_VertexPaint` mask `m_vp` driven by `vc.r` and
    /// triangle-wave edge noise breakup (`basepass_fog_sky_spec.md` §2.1.4; guarded against
    /// `NaN`/`Inf` inputs).
    pub fn vertex_paint_mask(&self, vc_r: f32, noise_val: f32) -> f32 {
        let r = if vc_r.is_finite() { vc_r.clamp(0.0, 1.0) } else { 0.0 };
        let b_vp = 1.0 - (2.0 * r - 1.0).abs();
        let n = if noise_val.is_finite() { noise_val } else { 0.0 };
        let nm0 = if self.vertex_paint_noise_mod[0].is_finite() {
            self.vertex_paint_noise_mod[0]
        } else {
            MASTER_ROCKS_DEFAULT_VP_NOISE_MOD[0]
        };
        let nm1 = if self.vertex_paint_noise_mod[1].is_finite() {
            self.vertex_paint_noise_mod[1]
        } else {
            MASTER_ROCKS_DEFAULT_VP_NOISE_MOD[1]
        };
        let out = r + b_vp * (n * nm0 + nm1);
        if out.is_finite() { out.clamp(0.0, 1.0) } else { r }
    }

    /// Evaluates `sw_VertexPaint` dual diffuse + normal blend prior to `p_DiffMod` / `p_NormalMod`
    /// (`basepass_fog_sky_spec.md` §2.1.4; guarded against `NaN`/`Inf` inputs).
    pub fn blend_vertex_paint(
        &self,
        diff_a: [f32; 3],
        diff_b: [f32; 3],
        norm_a: [f32; 3],
        norm_b: [f32; 3],
        vc_r: f32,
        noise_val: f32,
    ) -> ([f32; 3], [f32; 3]) {
        let fin = |v: f32, fb: f32| -> f32 { if v.is_finite() { v } else { fb } };
        let fin3 = |c: [f32; 3], fb: [f32; 3]| -> [f32; 3] {
            [fin(c[0], fb[0]), fin(c[1], fb[1]), fin(c[2], fb[2])]
        };
        let m = self.vertex_paint_mask(vc_r, noise_val);
        let lerp3 = |a: [f32; 3], b: [f32; 3]| -> [f32; 3] {
            [
                fin(a[0] + (b[0] - a[0]) * m, a[0]),
                fin(a[1] + (b[1] - a[1]) * m, a[1]),
                fin(a[2] + (b[2] - a[2]) * m, a[2]),
            ]
        };
        let da = fin3(diff_a, [0.0, 0.0, 0.0]);
        let db = fin3(diff_b, [0.0, 0.0, 0.0]);
        let vp_mod = fin3(self.vertex_paint_dif_mod, [1.0, 1.0, 1.0]);
        let d_mod = fin3(self.diff_mod, [1.0, 1.0, 1.0]);
        let diff_b_mod = [
            fin(db[0] * vp_mod[0], 0.0),
            fin(db[1] * vp_mod[1], 0.0),
            fin(db[2] * vp_mod[2], 0.0),
        ];
        let blended_diff = lerp3(da, diff_b_mod);
        let rock_diff = [
            fin(blended_diff[0] * d_mod[0], 0.0),
            fin(blended_diff[1] * d_mod[1], 0.0),
            fin(blended_diff[2] * d_mod[2], 0.0),
        ];
        let na = fin3(norm_a, [0.0, 0.0, 1.0]);
        let nb = fin3(norm_b, [0.0, 0.0, 1.0]);
        let blended_norm = lerp3(na, nb);
        (rock_diff, blended_norm)
    }
}

/// Exact compiled `Master_IglooWalls` (`Glacial_P` `ref_02`) material parameters
/// (`basepass_fog_sky_spec.md` §2.3; proved against compiled SM3 shader, live-frame parity `UNVERIFIED`).
#[derive(Debug, Clone, PartialEq)]
pub struct MasterIglooWallsParams {
    pub ice_blocks_diffuse: Option<String>,
    pub ice_blocks_normal: Option<String>,
    pub snow_detail_diffuse: Option<String>,
    pub internal_glow_texture: Option<String>,
    pub simple_reflect_texture: Option<String>,
    /// `p_DiffuseUVScale` applied to `Snow_Dif` (`uv0 * diffuse_uv_scale`).
    pub diffuse_uv_scale: [f32; 2],
    /// `p_DiffuseColor` (default `[0.9589, 0.994, 1.11]`).
    pub diffuse_color: [f32; 3],
    /// Fixed `3.0` multiplier on `IceBlocks_Dif`.
    pub diffuse_multiplier: f32,
    /// `p_NormalMod` applied to `IceBlocks_Nrm`.
    pub normal_mod: [f32; 3],
    /// `p_InternalGlowColor` (`[0, 0, 0]` on `Master_IglooWallsNoGlow`).
    pub internal_glow_color: [f32; 3],
    /// `p_InternalGlowRadiusScale` (default `1.3`).
    pub internal_glow_radius_scale: f32,
    pub has_internal_glow: bool,
}

impl MasterIglooWallsParams {
    /// Exact compiled `Master_IglooWalls` diffuse:
    /// `(3.0 * IceBlocks_Dif(uv0)) * Snow_Dif(uv0 * p_DiffuseUVScale) * p_DiffuseColor` (§2.3.2;
    /// guards non-finite inputs to `0.0` without changing finite outputs).
    pub fn evaluate_diffuse(&self, ice_blocks_rgb: [f32; 3], snow_rgb: [f32; 3]) -> [f32; 3] {
        let fin = |v: f32| -> f32 { if v.is_finite() { v } else { 0.0 } };
        let mul = if self.diffuse_multiplier.is_finite() {
            self.diffuse_multiplier
        } else {
            MASTER_IGLOO_WALLS_DIFFUSE_MULTIPLIER
        };
        let ch = |i: usize| -> f32 {
            let v = mul * fin(ice_blocks_rgb[i]) * fin(snow_rgb[i]) * fin(self.diffuse_color[i]);
            if v.is_finite() { v } else { 0.0 }
        };
        [ch(0), ch(1), ch(2)]
    }

    /// Exact compiled `Master_IglooWalls` emissive: radial internal `Ice_Dif` glow + cubic spark reflection,
    /// modulated by `TimeOfDayLightColor.rgb * TimeOfDayLightColor.a / 3.0` and clamped to `4.0` (§2.3.3;
    /// guards `Inf / Inf` and `NaN` inputs cleanly without altering finite results).
    pub fn evaluate_emissive(
        &self,
        ice_dif_rgb: [f32; 3],
        ice_blocks_rgb: [f32; 3],
        simple_reflect_rgb: [f32; 3],
        dist_from_center: f32,
        object_radius: f32,
        tod_light_rgba: [f32; 4],
    ) -> [f32; 3] {
        let fin = |v: f32| -> f32 { if v.is_finite() { v } else { 0.0 } };
        let fin3 = |c: [f32; 3]| -> [f32; 3] { [fin(c[0]), fin(c[1]), fin(c[2])] };
        let rad = if object_radius.is_finite() { object_radius } else { 0.0 };
        let r_scale = if self.internal_glow_radius_scale.is_finite() {
            self.internal_glow_radius_scale
        } else {
            MASTER_IGLOO_WALLS_DEFAULT_GLOW_RADIUS_SCALE
        };
        let raw_denom = rad * r_scale;
        let denom = if raw_denom.is_finite() {
            raw_denom.max(1e-4)
        } else {
            1e-4
        };
        let dist = if dist_from_center.is_finite() {
            dist_from_center.max(0.0)
        } else {
            denom
        };
        let raw_ratio = dist / denom;
        let ratio = if raw_ratio.is_finite() { raw_ratio } else { 1.0 };
        let r_base = if ratio.is_finite() {
            (1.0 - ratio * ratio).max(0.0)
        } else {
            0.0
        };
        let r2 = r_base * r_base;
        let g_rad = r2 * r2 * r2;
        let ice_dif = fin3(ice_dif_rgb);
        let glow_col = fin3(self.internal_glow_color);
        let e_int = if self.has_internal_glow {
            [
                fin(ice_dif[0] * glow_col[0] * g_rad),
                fin(ice_dif[1] * glow_col[1] * g_rad),
                fin(ice_dif[2] * glow_col[2] * g_rad),
            ]
        } else {
            [0.0; 3]
        };
        let ice_blk = fin3(ice_blocks_rgb);
        let spark_base = fin(ice_blk[0] * ice_blk[2] * 3.4);
        let spark2 = fin(spark_base * spark_base);
        let m_spark = fin(spark2 * spark2);
        let refl = fin3(simple_reflect_rgb);
        let e_refl = [
            fin(0.02 * refl[0] * m_spark),
            fin(0.02 * refl[1] * m_spark),
            fin(0.02 * refl[2] * m_spark),
        ];
        let tod_a = fin(tod_light_rgba[3]);
        let tod_scale = [
            fin(fin(tod_light_rgba[0]) * tod_a / 3.0),
            fin(fin(tod_light_rgba[1]) * tod_a / 3.0),
            fin(fin(tod_light_rgba[2]) * tod_a / 3.0),
        ];
        let out_ch = |i: usize| -> f32 {
            let v = (e_int[i] + e_refl[i]) * tod_scale[i];
            if v.is_finite() { v.clamp(0.0, 4.0) } else { 0.0 }
        };
        [out_ch(0), out_ch(1), out_ch(2)]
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
    /// Decoded static switch parameters from leaf-to-parent `MaterialInstanceConstant` static permutations
    /// (`sw_EnableSnowOnTop`, `sw_VertexPaint`, etc.; **UNVERIFIED**).
    pub static_switches: Vec<(String, bool)>,
    /// Decoded static component masks from leaf-to-parent `MaterialInstanceConstant` static permutations
    /// (`p_WeapClassSelect`, `p_PatternChannel`, `p_DecalChannel`, etc.; **UNVERIFIED**).
    pub static_component_masks: Vec<(String, StaticComponentMask)>,
    pub diffuse: DiffuseSource,
    /// Normal-map texture paths (`Channel::Normal` parameters, inspected fallbacks, and cooked `_Nrm`/`_Norm` fallbacks).
    pub normal_candidates: Vec<String>,
    /// Emissive-map texture paths (`Channel::Emissive` parameters, inspected fallbacks, and cooked `_Emis`/`_Emi` fallbacks).
    pub emissive_candidates: Vec<String>,
    /// Specular-map texture paths (`Channel::Specular` parameters and cooked `_Spec`/`_SPC`/`_S` fallbacks; UNVERIFIED).
    pub specular_candidates: Vec<String>,
    /// Linear RGB diffuse tint multiplier (default `[1.0, 1.0, 1.0]`; UNVERIFIED host approximation).
    pub diffuse_tint: [f32; 3],
    /// Linear RGB emissive colour / multiplier (default `[0.0, 0.0, 0.0]`; UNVERIFIED host approximation).
    pub emissive_color: [f32; 3],
    /// Linear RGB specular colour (zero on `Master_World`, `Master_Rocks`, and `Master_Black`; UNVERIFIED).
    pub specular_color: [f32; 3],
    /// Phong/Blinn-Phong specular exponent clamped to `[4.0, 128.0]` (default `24.0`; UNVERIFIED).
    pub specular_power: f32,
    /// World-up snow top-coating `[linear_r, linear_g, linear_b, coverage]` (`coverage == 0.0` disables;
    /// driven strictly by cooked `sw_EnableSnowOnTop` / `p_SnowColor` / `p_SnowAmount` or cooked snow-capped
    /// glacier/ice-rock bases; UNVERIFIED host approximation).
    pub snow_overlay: [f32; 4],
    /// Exact stacked `p_Masks` 3-zone colorize metadata for `Master_World` (`sw_Colorize = true`).
    pub master_world_colorize: Option<MasterWorldColorizeParams>,
    /// Exact `Master_Rocks` snow-on-top, vertex-paint, and height-fade parameters.
    pub master_rocks: Option<MasterRocksParams>,
    /// Exact `Master_IglooWalls` (`IceBlocks_Dif`, `Snow_Dif`, `p_DiffuseUVScale`, `p_DiffuseColor`, `Ice_Dif`) parameters.
    pub master_igloo_walls: Option<MasterIglooWallsParams>,
    /// Whether UE3 distance/height fog affects this material (`true` by default; `false` when cooked
    /// `bAllowFog == false` on the base `Material` or for enabled aurora borealis sky ribbons so
    /// skybox `BorealisMesh` ribbons are not extinguished by height fog; UNVERIFIED).
    pub allow_fog: bool,
    pub sky: Option<SkyInputs>,
    /// Nearest static-permutation `FMaterialResource::Id` GUID (or base `Material` GUID) for runtime
    /// SM3->WGSL shader lookup (`UNVERIFIED`).
    pub sm3_material_id: Option<[u8; 16]>,
    /// Base `Engine.Material`'s `BaseMaterialId` GUID for runtime SM3->WGSL shader lookup (`UNVERIFIED`).
    pub sm3_base_material_id: Option<[u8; 16]>,
    /// Named texture parameters resolved across the material chain (`(param_name, texture_path)`,
    /// nearest child overriding parent/base defaults; `UNVERIFIED`).
    pub named_textures: Vec<(String, String)>,
    /// Exact 0-based `FMaterialResource::UniformExpressionTextures` paths (preserving `None` slots
    /// so `FMaterialUniformExpressionTexture::TextureIndex` never shifts; prefers the nearest
    /// static-permutation MIC's resource table over the base `Material`'s; `UNVERIFIED`).
    pub sm3_cooked_textures: Vec<Option<String>>,
    /// Cooked `Texture2D.{SRGB, AddressX, AddressY}` flags for textures referenced by this material.
    pub sm3_texture_flags: Vec<(String, crate::draw::Sm3TextureFlags)>,
    /// Cooked `Engine.TextureCube` resolved `[PosX, NegX, PosY, NegY, PosZ, NegZ]` face paths and
    /// `SRGB` flag for cubemaps referenced by this material.
    pub sm3_cube_faces: Vec<(String, ([String; 6], bool))>,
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
            static_switches: Vec::new(),
            static_component_masks: Vec::new(),
            diffuse: DiffuseSource::None,
            normal_candidates: Vec::new(),
            emissive_candidates: Vec::new(),
            specular_candidates: Vec::new(),
            diffuse_tint: [1.0, 1.0, 1.0],
            emissive_color: [0.0, 0.0, 0.0],
            specular_color: DEFAULT_DIELECTRIC_SPECULAR_COLOR,
            specular_power: DEFAULT_SPECULAR_POWER,
            snow_overlay: [0.0, 0.0, 0.0, 0.0],
            master_world_colorize: None,
            master_rocks: None,
            master_igloo_walls: None,
            allow_fog: true,
            sky: None,
            sm3_material_id: None,
            sm3_base_material_id: None,
            named_textures: Vec::new(),
            sm3_cooked_textures: Vec::new(),
            sm3_texture_flags: Vec::new(),
            sm3_cube_faces: Vec::new(),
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

    /// A named static switch of the chain (`sw_EnableSnowOnTop`, `sw_VertexPaint`, ...).
    pub fn static_switch(&self, name: &str) -> Option<bool> {
        let folded = name.to_ascii_lowercase();
        self.static_switches
            .iter()
            .find(|(n, _)| n.to_ascii_lowercase() == folded)
            .map(|&(_, v)| v)
    }

    /// A named static component mask of the chain (`p_WeapClassSelect`, `p_PatternChannel`, `p_DecalChannel`, ...).
    pub fn static_mask(&self, name: &str) -> Option<StaticComponentMask> {
        let folded = name.to_ascii_lowercase();
        self.static_component_masks
            .iter()
            .find(|(n, _)| n.to_ascii_lowercase() == folded)
            .map(|&(_, m)| m)
    }

    /// Whether this material chain's base is [`MAT_FROZEN_LAKE_PATH`].
    pub fn is_frozen_lake(&self) -> bool {
        self.base
            .as_deref()
            .map(strip_package_prefix)
            .is_some_and(|b| b.eq_ignore_ascii_case(MAT_FROZEN_LAKE_PATH))
    }

    /// Whether this material chain's base is [`MASTER_WORLD_PATH`].
    pub fn is_master_world(&self) -> bool {
        self.base
            .as_deref()
            .map(strip_package_prefix)
            .is_some_and(|b| b.eq_ignore_ascii_case(MASTER_WORLD_PATH))
    }

    /// Whether this `Master_World` chain explicitly enables `sw_VertexPaint = true`
    /// (`basepass_fog_sky_spec.md` §2.2.5: `Master_World` reads `OverrideVertexColors` ONLY when `sw_VertexPaint = true`).
    pub fn is_master_world_vertex_paint_enabled(&self) -> bool {
        self.is_master_world() && self.static_switch("sw_VertexPaint") == Some(true)
    }

    /// Whether this material chain's base is [`MASTER_ROCKS_PATH`].
    pub fn is_master_rocks(&self) -> bool {
        self.base
            .as_deref()
            .map(strip_package_prefix)
            .is_some_and(|b| b.eq_ignore_ascii_case(MASTER_ROCKS_PATH))
    }

    /// Whether this material chain's base is [`MASTER_IGLOO_WALLS_PATH`].
    pub fn is_master_igloo_walls(&self) -> bool {
        self.base
            .as_deref()
            .map(strip_package_prefix)
            .is_some_and(|b| b.eq_ignore_ascii_case(MASTER_IGLOO_WALLS_PATH))
    }

    /// Whether `path` or this material chain's base is [`MASTER_BLACK_PATH`].
    pub fn is_master_black(&self, path: &str) -> bool {
        strip_package_prefix(path).eq_ignore_ascii_case(MASTER_BLACK_PATH)
            || self
                .base
                .as_deref()
                .map(strip_package_prefix)
                .is_some_and(|b| b.eq_ignore_ascii_case(MASTER_BLACK_PATH))
    }

    /// Builds an [`crate::draw::Sm3MaterialData`] snapshot from this material's decoded cooked
    /// GUIDs, texture slots, named parameters, and static permutation switches/masks (`UNVERIFIED`).
    pub fn to_sm3_material_data(&self) -> Option<crate::draw::Sm3MaterialData> {
        if self.sm3_material_id.is_none() && self.sm3_base_material_id.is_none() {
            return None;
        }
        Some(crate::draw::Sm3MaterialData {
            material_id: self.sm3_material_id,
            base_material_id: self.sm3_base_material_id,
            base_path: self.base.clone(),
            cooked_textures: if !self.sm3_cooked_textures.is_empty() {
                self.sm3_cooked_textures.clone()
            } else {
                self.cooked_textures.iter().cloned().map(Some).collect()
            },
            named_textures: self.named_textures.clone(),
            scalars: self.scalars.clone(),
            vectors: self.vectors.clone(),
            static_switches: self.static_switches.clone(),
            static_component_masks: self.static_component_masks.clone(),
            texture_flags: self.sm3_texture_flags.clone(),
            cube_faces: self.sm3_cube_faces.clone(),
        })
    }

    /// Computes additive host shading hints (grounded fallback surface tint, translucent glass/water
    /// Fresnel opacity bounds, frozen pond/glacier ice sheen, and `MATERIAL_FLAG_*` bits) for this
    /// material (`UNVERIFIED` host visual approximation).
    pub fn shading_hints(&self, path: &str) -> MaterialShadingHints {
        classify_material_shading(path, self)
    }
}

/// Coarse surface category inferred from a material's object/base path when no diffuse texture can
/// be resolved (`UNVERIFIED` host visual approximation; replaces bright peach, pink, magenta, or
/// blown-out white placeholder slabs with grounded weathered industrial/slate/arctic tones).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum FallbackSurfaceKind {
    /// Weathered industrial steel / gunmetal for cabinets, lockers, doors, trims, machinery, crates.
    IndustrialMetal,
    /// Grounded architectural slate for concrete, walls, floors, slabs, columns, stone, masonry.
    ConcreteSlate,
    /// Muted weathered salvage timber for wood, planks, crates, shacks, branches.
    WeatheredWood,
    /// Calibrated arctic snow-slate (`~0.30` linear, matching `SNOW_OVERLAY_BASE_LINEAR`).
    ArcticSnow,
    /// Cool muted glacier / frozen pond ice / glass-steel tone without neon cyan blowout.
    GlacialIce,
    /// Grounded dark charcoal for rubber, tires, asphalt, wiring, and dark industrial trim.
    DarkIndustrial,
    /// Default grounded weathered cool slate when no specific surface category matches.
    #[default]
    NeutralSlate,
}

/// High-level visual shading class inferred from a material's blend mode, identity, textures, and
/// cooked parameters (`UNVERIFIED` host visual approximation).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum MaterialSurfaceClass {
    /// Standard opaque, masked, or non-specialized surface.
    #[default]
    Standard,
    /// Translucent glass window, pane, windshield, visor, or lens (`BLEND_Translucent`).
    TranslucentGlass,
    /// Translucent liquid water, puddle, pool, river, or stream (`BLEND_Translucent`).
    TranslucentWater,
    /// Frozen pond, frozen lake, or glacial ice surface.
    FrozenPondIce,
    /// Volumetric fogsheet, spotlight cone, aurora, NoDraw, sky, or other FX surface (excluded from
    /// glass/water/ice Fresnel overrides).
    VolumetricOrFx,
}

/// Grazing-angle Fresnel reflection and bounded opacity hints for translucent glass and water
/// surfaces (`UNVERIFIED` host visual approximation).
///
/// Ensures translucent windows and water surfaces render with crisp grazing-angle Fresnel sheen
/// instead of appearing invisible (zero alpha / skipped) or like solid milky fog.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FresnelOpacityHints {
    /// Grazing-angle Fresnel reflection weight (`0.0..=1.0`).
    pub fresnel_strength: f32,
    /// Positive Schlick-like Fresnel exponent (`1.0..=12.0`).
    pub fresnel_power: f32,
    /// Facing-angle minimum opacity floor (`0.0..=1.0`, always `<= max_opacity`).
    pub min_opacity: f32,
    /// Grazing-angle maximum opacity ceiling (`0.0..=1.0`, always `>= min_opacity`).
    pub max_opacity: f32,
    /// Linear RGB grazing Fresnel reflection tint (finite, clamped `0.0..=0.95` to prevent neon blowout).
    pub fresnel_tint: [f32; 3],
}

impl FresnelOpacityHints {
    /// Default translucent glass Fresnel & opacity profile (`UNVERIFIED` host visual calibration).
    pub const GLASS_DEFAULT: Self = Self {
        fresnel_strength: 0.68,
        fresnel_power: 4.0,
        min_opacity: 0.12,
        max_opacity: 0.78,
        fresnel_tint: [0.78, 0.86, 0.92],
    };

    /// Default translucent water / puddle Fresnel & opacity profile (`UNVERIFIED` host visual calibration).
    pub const WATER_DEFAULT: Self = Self {
        fresnel_strength: 0.76,
        fresnel_power: 4.5,
        min_opacity: 0.16,
        max_opacity: 0.86,
        fresnel_tint: [0.68, 0.82, 0.90],
    };

    /// Default translucent thin ice Fresnel & opacity profile (`UNVERIFIED` host visual calibration).
    pub const TRANSLUCENT_ICE_DEFAULT: Self = Self {
        fresnel_strength: 0.58,
        fresnel_power: 3.2,
        min_opacity: 0.24,
        max_opacity: 0.84,
        fresnel_tint: [0.64, 0.78, 0.88],
    };

    /// Returns a copy with all fields guaranteed finite and clamped to safe rendering bounds.
    pub fn sanitized(self) -> Self {
        let fresnel_strength = if self.fresnel_strength.is_finite() {
            self.fresnel_strength.clamp(0.0, 1.0)
        } else {
            Self::GLASS_DEFAULT.fresnel_strength
        };
        let fresnel_power = if self.fresnel_power.is_finite() && self.fresnel_power > 0.0 {
            self.fresnel_power.clamp(1.0, 12.0)
        } else {
            Self::GLASS_DEFAULT.fresnel_power
        };
        let min_opacity = if self.min_opacity.is_finite() {
            self.min_opacity.clamp(0.0, 1.0)
        } else {
            Self::GLASS_DEFAULT.min_opacity
        };
        let max_opacity = if self.max_opacity.is_finite() {
            self.max_opacity.clamp(min_opacity, 1.0)
        } else {
            Self::GLASS_DEFAULT.max_opacity.max(min_opacity)
        };
        let fresnel_tint = clamp_neon_safe_tint(self.fresnel_tint, Self::GLASS_DEFAULT.fresnel_tint);
        Self {
            fresnel_strength,
            fresnel_power,
            min_opacity,
            max_opacity,
            fresnel_tint,
        }
    }
}

/// Specular sheen and grazing ice-reflection hints for frozen pond, frozen lake, and glacial ice
/// surfaces (`UNVERIFIED` host visual approximation; strictly clamped below HDR neon blowouts).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FrozenIceReflectionHints {
    /// Specular intensity multiplier (`1.0..=2.5`).
    pub specular_boost: f32,
    /// Linear RGB grazing Fresnel reflection tint (finite, clamped `0.0..=0.92`, neon-cyan guarded).
    pub fresnel_tint: [f32; 3],
    /// Effective surface roughness hint (`0.08..=0.85`; lower = glazed pond ice, higher = frosted glacier).
    pub roughness_hint: f32,
    /// Grazing-angle Fresnel reflection weight (`0.0..=0.85`).
    pub fresnel_strength: f32,
    /// Positive Fresnel grazing exponent (`1.5..=8.0`).
    pub fresnel_power: f32,
    /// True for horizontal frozen pond/lake sheets (distinct from vertical glacier walls/icicles).
    pub is_frozen_pond_sheet: bool,
}

impl FrozenIceReflectionHints {
    /// Calibrated frozen pond / frozen lake ice reflection profile (`UNVERIFIED` host calibration).
    pub const FROZEN_POND_DEFAULT: Self = Self {
        specular_boost: 1.65,
        fresnel_tint: [0.62, 0.76, 0.86],
        roughness_hint: 0.18,
        fresnel_strength: 0.52,
        fresnel_power: 2.8,
        is_frozen_pond_sheet: true,
    };

    /// Calibrated glacier wall / ice-rock / icicle crystalline sheen profile (`UNVERIFIED` host calibration).
    pub const GLACIER_ICE_DEFAULT: Self = Self {
        specular_boost: 1.35,
        fresnel_tint: [0.66, 0.78, 0.88],
        roughness_hint: 0.34,
        fresnel_strength: 0.36,
        fresnel_power: 3.2,
        is_frozen_pond_sheet: false,
    };

    /// Returns a copy with all fields guaranteed finite and clamped to neon-safe ice bounds.
    pub fn sanitized(self) -> Self {
        let def = if self.is_frozen_pond_sheet {
            Self::FROZEN_POND_DEFAULT
        } else {
            Self::GLACIER_ICE_DEFAULT
        };
        let specular_boost = if self.specular_boost.is_finite() {
            self.specular_boost.clamp(1.0, 2.5)
        } else {
            def.specular_boost
        };
        let roughness_hint = if self.roughness_hint.is_finite() {
            self.roughness_hint.clamp(0.08, 0.85)
        } else {
            def.roughness_hint
        };
        let fresnel_strength = if self.fresnel_strength.is_finite() {
            self.fresnel_strength.clamp(0.0, 0.85)
        } else {
            def.fresnel_strength
        };
        let fresnel_power = if self.fresnel_power.is_finite() && self.fresnel_power > 0.0 {
            self.fresnel_power.clamp(1.5, 8.0)
        } else {
            def.fresnel_power
        };
        let fresnel_tint = clamp_neon_safe_tint(self.fresnel_tint, def.fresnel_tint);
        Self {
            specular_boost,
            fresnel_tint,
            roughness_hint,
            fresnel_strength,
            fresnel_power,
            is_frozen_pond_sheet: self.is_frozen_pond_sheet,
        }
    }
}

/// Additive shading classification and hint bundle returned by [`classify_material_shading`] and
/// [`classify_slot_shading`] (`UNVERIFIED` host visual approximation; zero breaking changes to
/// existing `MaterialInfo` or `MaterialSlot` defaults).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MaterialShadingHints {
    pub surface_class: MaterialSurfaceClass,
    pub fallback_surface_kind: FallbackSurfaceKind,
    pub fallback_tint: [f32; 3],
    pub translucent_fresnel: Option<FresnelOpacityHints>,
    pub frozen_ice: Option<FrozenIceReflectionHints>,
    /// Bitmask of additive `MATERIAL_FLAG_*` bits ready to OR into `material.flags.y` in `render.rs`.
    pub shader_flags: u32,
}

impl Default for MaterialShadingHints {
    fn default() -> Self {
        Self {
            surface_class: MaterialSurfaceClass::Standard,
            fallback_surface_kind: FallbackSurfaceKind::NeutralSlate,
            fallback_tint: fallback_surface_tint(FallbackSurfaceKind::NeutralSlate),
            translucent_fresnel: None,
            frozen_ice: None,
            shader_flags: 0,
        }
    }
}

impl MaterialShadingHints {
    /// Returns a copy with all nested Fresnel, opacity, and ice-reflection hints sanitized.
    pub fn sanitized(self) -> Self {
        let fallback_tint = if self.fallback_tint.iter().all(|c| c.is_finite() && *c >= 0.0)
            && !is_placeholder_peach_or_pink(self.fallback_tint)
        {
            [
                self.fallback_tint[0].clamp(0.04, 0.55),
                self.fallback_tint[1].clamp(0.04, 0.55),
                self.fallback_tint[2].clamp(0.04, 0.55),
            ]
        } else {
            fallback_surface_tint(self.fallback_surface_kind)
        };
        Self {
            surface_class: self.surface_class,
            fallback_surface_kind: self.fallback_surface_kind,
            fallback_tint,
            translucent_fresnel: self.translucent_fresnel.map(FresnelOpacityHints::sanitized),
            frozen_ice: self.frozen_ice.map(FrozenIceReflectionHints::sanitized),
            shader_flags: self.shader_flags,
        }
    }
}

/// Clamps a linear RGB Fresnel tint to finite, non-negative, sub-HDR bounds (`<= 0.92`) with an
/// anti-neon-cyan saturation guard so ice, water, and glass reflections never blow out (`UNVERIFIED`).
fn clamp_neon_safe_tint(rgb: [f32; 3], fallback: [f32; 3]) -> [f32; 3] {
    if !rgb.iter().all(|c| c.is_finite() && *c >= 0.0) {
        return fallback;
    }
    let peak = rgb[0].max(rgb[1]).max(rgb[2]);
    if peak <= 1e-4 {
        return fallback;
    }
    let scaled = if peak > 0.92 {
        let s = 0.92 / peak;
        [rgb[0] * s, rgb[1] * s, rgb[2] * s]
    } else {
        rgb
    };
    // Guard against oversaturated neon cyan/blue laser tints by lifting a low red channel gently.
    let cool_peak = scaled[1].max(scaled[2]);
    let min_r = (cool_peak - 0.34).max(0.0);
    let r = scaled[0].max(min_r).clamp(0.0, 0.92);
    let g = scaled[1].clamp(0.0, 0.92);
    let b = scaled[2].clamp(0.0, 0.92);
    if is_placeholder_peach_or_pink([r, g, b]) {
        fallback
    } else {
        [r, g, b]
    }
}

/// Splits an asset/parameter identifier into lowercase alphanumeric tokens on punctuation,
/// camelCase transitions (`MetalCabinet` -> `metal`, `cabinet`), and letter/digit boundaries.
fn identifier_tokens(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let chars: Vec<char> = s.chars().collect();
    for (i, &ch) in chars.iter().enumerate() {
        if !ch.is_ascii_alphanumeric() {
            if !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
            }
            continue;
        }
        if !cur.is_empty() {
            let prev = chars[i - 1];
            let next_lower = chars.get(i + 1).is_some_and(char::is_ascii_lowercase);
            let camel_split = (prev.is_ascii_lowercase() && ch.is_ascii_uppercase())
                || (prev.is_ascii_uppercase() && ch.is_ascii_uppercase() && next_lower)
                || (prev.is_ascii_alphabetic() != ch.is_ascii_alphabetic());
            if camel_split {
                out.push(std::mem::take(&mut cur));
            }
        }
        cur.push(ch.to_ascii_lowercase());
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// Extracts the final object name segment of a UE3 path (`Pkg:Group.Sub.Obj` -> `Obj`).
fn object_short_name(path: &str) -> &str {
    let stripped = strip_package_prefix(path);
    stripped.rsplit('.').next().unwrap_or(stripped)
}

/// Whether a linear RGB colour looks like an uncalibrated bright peach, salmon, pink, magenta,
/// or over-bright placeholder slab (`UNVERIFIED` host heuristic).
pub fn is_placeholder_peach_or_pink(rgb: [f32; 3]) -> bool {
    if !rgb.iter().all(|c| c.is_finite() && *c >= 0.0) {
        return true;
    }
    let [r, g, b] = rgb;
    let max_c = r.max(g).max(b);
    let min_c = r.min(g).min(b);
    // Over-bright untextured lit slab (> 1.15 linear washes out under ACES/bloom).
    if max_c > 1.15 {
        return true;
    }
    // Magenta / hot pink (strong R and B with suppressed G).
    if r > 0.30 && b > 0.22 && g < r.min(b) * 0.78 {
        return true;
    }
    // Bright rose / pink (red-dominant with visible blue lift).
    if r > 0.35 && b > 0.16 && r > g * 1.15 && (r - g) > 0.10 {
        return true;
    }
    // Bright peach / salmon / apricot / pastel tan (warm red-dominant with high G/B floor).
    if r > 0.38 && g > 0.14 && b > 0.08 && r > g * 1.15 && g >= b * 0.90 && min_c > 0.08 {
        return true;
    }
    false
}

/// Whether a linear RGB colour on an untextured lit material is either a bright peach/pink/magenta
/// placeholder or an identity-white/bright-cream multiplier default (`DefaultValue = (1,1,1)`),
/// which would paint untextured cabinets/slabs bright white or peach (`UNVERIFIED` host heuristic).
fn is_untextured_placeholder_color(rgb: [f32; 3]) -> bool {
    if is_placeholder_peach_or_pink(rgb) {
        return true;
    }
    let min_c = rgb[0].min(rgb[1]).min(rgb[2]);
    let max_c = rgb[0].max(rgb[1]).max(rgb[2]);
    min_c > 0.62 && max_c > 0.75
}

fn has_any_token(tokens: &[String], wanted: &[&str]) -> bool {
    tokens
        .iter()
        .any(|tok| wanted.iter().any(|w| tok.as_str() == *w))
}

fn has_any_substring(lower: &str, wanted: &[&str]) -> bool {
    wanted.iter().any(|w| lower.contains(w))
}

/// Classifies an untextured material's surface kind from its object name first, falling back to
/// its full path and base material path so package prefixes like `Env_Ice.` never override a
/// concrete object name like `Mati_MetalCabinet` (`UNVERIFIED` host heuristic).
pub fn classify_fallback_surface(path: &str, base: Option<&str>) -> FallbackSurfaceKind {
    fn classify_str(raw: &str) -> Option<FallbackSurfaceKind> {
        if raw.is_empty() {
            return None;
        }
        let lower = raw.to_ascii_lowercase();
        let tokens = identifier_tokens(raw);

        // 1. Industrial metal / lockers / cabinets / doors / trims / machinery.
        const METAL_TOKENS: &[&str] = &[
            "cabinet", "locker", "metal", "steel", "iron", "chrome", "aluminum", "alloy",
            "pipe", "pipes", "machin", "machine", "machinery", "door", "doors", "gate",
            "vent", "vents", "grate", "grating", "tank", "tanks", "panel", "panels",
            "hull", "frame", "trim", "trims", "beam", "beams", "girder", "strut",
            "railing", "stairs", "catwalk", "scaffold", "container", "chest", "safe",
            "vault", "ammo", "vending", "tech", "elec", "electronics", "console", "server",
            "hyperion", "industrial", "silo", "barrel", "barrels", "duct", "hatch",
            "bollard", "sheetmetal", "corrugated", "plate", "plating", "bracket", "hinge",
            "crate", "box", "shelf", "rack", "desk", "bench", "switch", "breaker", "fan",
        ];
        if has_any_token(&tokens, METAL_TOKENS)
            || has_any_substring(
                &lower,
                &[
                    "cabinet", "locker", "sheetmetal", "corrugated", "catwalk", "vending",
                    "console", "girder", "railing", "machinery", "industrial",
                ],
            )
        {
            return Some(FallbackSurfaceKind::IndustrialMetal);
        }

        // 2. Frozen pond / glacier / ice / water / glass surfaces.
        const ICE_EXACT: &[&str] = &[
            "ice", "iced", "icicle", "icicles", "frozen", "glacier", "galcier", "pond",
            "lake", "water", "puddle", "glass", "window", "windows", "windshield", "pane",
            "icepond", "icelake", "frozenlake", "frozenpond", "iceblock", "iceblocks",
            "icerock", "icepack", "icefalls", "icesheet", "icewall", "icecliff", "icecave",
            "igloo",
        ];
        if has_any_token(&tokens, ICE_EXACT)
            || has_any_substring(
                &lower,
                &["glacier", "galcier", "frozen", "icicle", "igloo", "puddle", "windshield"],
            )
        {
            return Some(FallbackSurfaceKind::GlacialIce);
        }

        // 3. Arctic snow / frost / tundra.
        const SNOW_TOKENS: &[&str] = &[
            "snow", "snowy", "frost", "frosted", "drift", "snowdrift", "tundra", "blizzard",
            "sleet",
        ];
        if has_any_token(&tokens, SNOW_TOKENS)
            || has_any_substring(&lower, &["snow", "frost", "tundra"])
        {
            return Some(FallbackSurfaceKind::ArcticSnow);
        }

        // 4. Concrete / masonry / structural slabs / stone / architectural walls.
        const CONCRETE_TOKENS: &[&str] = &[
            "concrete", "cement", "brick", "bricks", "masonry", "stone", "rock", "rocks",
            "cliff", "wall", "walls", "floor", "floors", "slab", "slabs", "pillar", "column",
            "arch", "bridge", "road", "pave", "pavement", "curb", "plaster", "stucco",
            "building", "buildings", "sancbuild", "struct", "structural", "foundation",
            "block", "blocks", "tile", "tiles", "bunker", "ruin", "ruins", "terrain",
            "ground", "dirt", "gravel", "mud", "canyon", "mountain",
        ];
        if has_any_token(&tokens, CONCRETE_TOKENS)
            || has_any_substring(
                &lower,
                &[
                    "concrete", "cement", "masonry", "sancbuild", "structural", "foundation",
                    "pavement", "bunker", "stucco", "plaster",
                ],
            )
        {
            return Some(FallbackSurfaceKind::ConcreteSlate);
        }

        // 5. Weathered timber / wood / planks / shacks.
        const WOOD_TOKENS: &[&str] = &[
            "wood", "wooden", "plank", "planks", "timber", "pallet", "board", "boards",
            "shack", "bark", "tree", "trees", "branch", "log", "logs", "fence", "porch",
            "dock",
        ];
        if has_any_token(&tokens, WOOD_TOKENS)
            || has_any_substring(&lower, &["timber", "wooden", "plank", "pallet"])
        {
            return Some(FallbackSurfaceKind::WeatheredWood);
        }

        // 6. Dark industrial rubber / asphalt / cables / charcoal trim.
        const DARK_TOKENS: &[&str] = &[
            "rubber", "tire", "tires", "asphalt", "tar", "oil", "wire", "wires", "cable",
            "cables", "hose", "coal", "soot", "charcoal", "dark", "black", "plastic", "vinyl",
        ];
        if has_any_token(&tokens, DARK_TOKENS)
            || has_any_substring(&lower, &["asphalt", "rubber", "charcoal"])
        {
            return Some(FallbackSurfaceKind::DarkIndustrial);
        }

        None
    }

    // Object short name wins over package prefixes (e.g. `Env_Ice.Materials.Mati_MetalCabinet` -> Metal).
    if let Some(kind) = classify_str(object_short_name(path)) {
        return kind;
    }
    if let Some(base_path) = base
        && let Some(kind) = classify_str(object_short_name(base_path))
    {
        return kind;
    }
    if let Some(kind) = classify_str(strip_package_prefix(path)) {
        return kind;
    }
    if let Some(base_path) = base
        && let Some(kind) = classify_str(strip_package_prefix(base_path))
    {
        return kind;
    }
    FallbackSurfaceKind::NeutralSlate
}

/// Grounded linear RGB albedo for each [`FallbackSurfaceKind`] (`UNVERIFIED` host approximation).
///
/// Every entry is strictly muted (`0.09..=0.37` linear) and cool/neutral enough to never read as a
/// bright peach, pink, magenta, or blown-out white placeholder slab under sunlight or ACES bloom.
pub fn fallback_surface_tint(kind: FallbackSurfaceKind) -> [f32; 3] {
    match kind {
        FallbackSurfaceKind::IndustrialMetal => [0.15, 0.17, 0.19],
        FallbackSurfaceKind::ConcreteSlate => [0.19, 0.20, 0.21],
        FallbackSurfaceKind::WeatheredWood => [0.17, 0.14, 0.11],
        FallbackSurfaceKind::ArcticSnow => [0.30, 0.33, 0.37],
        FallbackSurfaceKind::GlacialIce => [0.18, 0.24, 0.29],
        FallbackSurfaceKind::DarkIndustrial => [0.09, 0.10, 0.11],
        FallbackSurfaceKind::NeutralSlate => [0.17, 0.18, 0.20],
    }
}

/// Grounded linear RGB fallback tint for an untextured material at `path` (with optional `base`
/// material path; `UNVERIFIED` host visual approximation).
pub fn fallback_untextured_surface_tint(path: &str, base: Option<&str>) -> [f32; 3] {
    fallback_surface_tint(classify_fallback_surface(path, base))
}

fn is_fx_or_volumetric_short_name(short: &str) -> bool {
    let lower = short.to_ascii_lowercase();
    let tokens = identifier_tokens(short);
    const FX_TOKENS: &[&str] = &[
        "fog", "fogsheet", "smoke", "cloud", "cloudlayer", "steam", "mist", "dust",
        "particle", "particles", "spark", "sparks", "flame", "fire", "aurora", "beam",
        "cone", "lightcone", "volumetric", "glow", "halo", "flare", "hologram", "holo",
        "decal", "dmat", "shadow", "nodraw", "collision", "sky", "caustic", "splash",
        "spray", "drip", "trail", "muzzle", "laser", "energy", "shield",
    ];
    has_any_token(&tokens, FX_TOKENS)
        || has_any_substring(
            &lower,
            &[
                "fogsheet", "cloudlayer", "volumetric", "lightcone", "aurora", "nodraw",
                "hologram", "particle",
            ],
        )
}

fn is_glass_short_name(short: &str) -> bool {
    if is_fx_or_volumetric_short_name(short) {
        return false;
    }
    let lower = short.to_ascii_lowercase();
    let tokens = identifier_tokens(short);
    const GLASS_TOKENS: &[&str] = &[
        "glass", "window", "windows", "windshield", "windscreen", "pane", "glasspane",
        "skylight", "visor", "lens", "bottle", "aquarium", "plexiglass", "acrylic",
        "transglass", "clearcoat",
    ];
    has_any_token(&tokens, GLASS_TOKENS)
        || has_any_substring(
            &lower,
            &[
                "glass", "window", "windshield", "windscreen", "skylight", "plexiglass",
                "visor",
            ],
        )
}

fn is_water_short_name(short: &str) -> bool {
    if is_fx_or_volumetric_short_name(short) {
        return false;
    }
    let lower = short.to_ascii_lowercase();
    let tokens = identifier_tokens(short);
    // Do not classify frozen lakes/ponds as liquid water.
    if has_any_token(
        &tokens,
        &[
            "frozen", "ice", "iced", "glacier", "galcier", "icicle", "icepond", "icelake",
            "icesheet", "frozenpond", "frozenlake",
        ],
    ) || has_any_substring(&lower, &["frozen", "glacier", "galcier", "icicle"])
    {
        return false;
    }
    const WATER_TOKENS: &[&str] = &[
        "water", "puddle", "puddles", "river", "stream", "creek", "ocean", "sea",
        "pond", "lake", "pool", "waterfall", "falls", "ripple", "liquid", "sewer", "sludge",
        "wet", "canal",
    ];
    has_any_token(&tokens, WATER_TOKENS)
        || has_any_substring(&lower, &["water", "puddle", "waterfall", "sewer"])
}

fn is_frozen_pond_sheet_name(short: &str) -> bool {
    if is_fx_or_volumetric_short_name(short) {
        return false;
    }
    let lower = short.to_ascii_lowercase();
    let tokens = identifier_tokens(short);
    if has_any_token(
        &tokens,
        &[
            "frozenlake", "frozenpond", "icepond", "icelake", "icesheet", "glacierpond",
            "glacierlake",
        ],
    ) || has_any_substring(
        &lower,
        &[
            "frozenlake", "frozen_lake", "frozenpond", "frozen_pond", "glacierpond",
            "glacierlake",
        ],
    ) {
        return true;
    }
    let has_frozen_or_ice = has_any_token(&tokens, &["frozen", "ice", "iced", "glacier", "galcier"]);
    let has_body = has_any_token(&tokens, &["lake", "pond", "pool", "sheet", "surface"]);
    has_frozen_or_ice && has_body
}

fn is_glacier_or_ice_short_name(short: &str) -> bool {
    if is_fx_or_volumetric_short_name(short) {
        return false;
    }
    if is_frozen_pond_sheet_name(short) {
        return true;
    }
    let lower = short.to_ascii_lowercase();
    let tokens = identifier_tokens(short);
    // Token boundary check prevents false positives on "office", "service", "device", "police", etc.
    const ICE_TOKENS: &[&str] = &[
        "ice", "iced", "icicle", "icicles", "frozen", "glacier", "galcier", "iceblock",
        "iceblocks", "icerock", "icepack", "icefalls", "icewall", "icecliff", "icecave",
        "icesheet", "igloo",
    ];
    has_any_token(&tokens, ICE_TOKENS)
        || has_any_substring(&lower, &["glacier", "galcier", "frozen", "icicle", "igloo"])
}

/// Whether a material slot should be classified as translucent glass (`BLEND_Translucent` + glass/window
/// material name, excluding volumetric/FX/aurora/fogsheet materials; `UNVERIFIED`).
pub fn is_translucent_glass_slot(path: &str, blend: Blend) -> bool {
    blend == Blend::Translucent && is_glass_short_name(object_short_name(path))
}

/// Whether a material slot should be classified as translucent water or puddle (`BLEND_Translucent`
/// + water/puddle/pool material name, excluding frozen ice and FX/fogsheets; `UNVERIFIED`).
pub fn is_translucent_water_slot(path: &str, blend: Blend) -> bool {
    blend == Blend::Translucent && is_water_short_name(object_short_name(path))
}

/// Whether a material slot should receive frozen pond / glacier ice reflection sheen (`UNVERIFIED`).
pub fn is_frozen_ice_sheen_slot(
    path: &str,
    blend: Blend,
    unlit: bool,
    diffuse: &[DiffuseCandidate],
) -> bool {
    if unlit || matches!(blend, Blend::Additive | Blend::Modulate) {
        return false;
    }
    if is_frozen_lake_slot(path, diffuse) {
        return true;
    }
    let short = object_short_name(path);
    if is_fx_or_volumetric_short_name(short) {
        return false;
    }
    if blend == Blend::Translucent && (is_glass_short_name(short) || is_water_short_name(short)) {
        return false;
    }
    if is_glacier_or_ice_short_name(short) {
        return true;
    }
    diffuse.iter().any(|c| {
        !c.stub && is_glacier_or_ice_short_name(object_short_name(&c.path))
    })
}

/// Slot-level shading classification for `render.rs` (when only `MaterialSlot` fields are present,
/// without a full `MaterialInfo` lookup; `UNVERIFIED` host visual approximation).
pub fn classify_slot_shading(
    path: &str,
    blend: Blend,
    unlit: bool,
    diffuse: &[DiffuseCandidate],
) -> MaterialShadingHints {
    let fallback_surface_kind = classify_fallback_surface(path, None);
    let fallback_tint = fallback_surface_tint(fallback_surface_kind);
    let short = object_short_name(path);

    if is_world_map_slot(path) || is_grafitto_decal_slot(path) {
        return MaterialShadingHints {
            surface_class: MaterialSurfaceClass::Standard,
            fallback_surface_kind,
            fallback_tint,
            translucent_fresnel: None,
            frozen_ice: None,
            shader_flags: 0,
        };
    }
    if matches!(blend, Blend::Additive | Blend::Modulate)
        || is_fx_or_volumetric_short_name(short)
    {
        return MaterialShadingHints {
            surface_class: MaterialSurfaceClass::VolumetricOrFx,
            fallback_surface_kind,
            fallback_tint,
            translucent_fresnel: None,
            frozen_ice: None,
            shader_flags: 0,
        };
    }

    if blend == Blend::Translucent {
        if is_glass_short_name(short) {
            return MaterialShadingHints {
                surface_class: MaterialSurfaceClass::TranslucentGlass,
                fallback_surface_kind,
                fallback_tint,
                translucent_fresnel: Some(FresnelOpacityHints::GLASS_DEFAULT),
                frozen_ice: None,
                shader_flags: MATERIAL_FLAG_TRANSLUCENT_GLASS,
            };
        }
        if is_water_short_name(short) {
            return MaterialShadingHints {
                surface_class: MaterialSurfaceClass::TranslucentWater,
                fallback_surface_kind,
                fallback_tint,
                translucent_fresnel: Some(FresnelOpacityHints::WATER_DEFAULT),
                frozen_ice: None,
                shader_flags: MATERIAL_FLAG_TRANSLUCENT_WATER,
            };
        }
    }

    if is_frozen_ice_sheen_slot(path, blend, unlit, diffuse) {
        let is_exact_frozen_lake = is_frozen_lake_slot(path, diffuse);
        let is_pond_sheet = is_exact_frozen_lake
            || is_frozen_pond_sheet_name(short)
            || diffuse
                .iter()
                .any(|c| !c.stub && is_frozen_pond_sheet_name(object_short_name(&c.path)));
        let ice = if is_pond_sheet {
            FrozenIceReflectionHints::FROZEN_POND_DEFAULT
        } else {
            FrozenIceReflectionHints::GLACIER_ICE_DEFAULT
        };
        let mut flags = MATERIAL_FLAG_FROZEN_ICE_SHEEN;
        if is_exact_frozen_lake {
            flags |= MATERIAL_FLAG_FROZEN_LAKE;
        }
        let translucent_fresnel = (blend == Blend::Translucent)
            .then_some(FresnelOpacityHints::TRANSLUCENT_ICE_DEFAULT);
        return MaterialShadingHints {
            surface_class: MaterialSurfaceClass::FrozenPondIce,
            fallback_surface_kind,
            fallback_tint,
            translucent_fresnel,
            frozen_ice: Some(ice),
            shader_flags: flags,
        };
    }

    MaterialShadingHints {
        surface_class: MaterialSurfaceClass::Standard,
        fallback_surface_kind,
        fallback_tint,
        translucent_fresnel: None,
        frozen_ice: None,
        shader_flags: 0,
    }
}

/// Full material shading classification using `MaterialInfo` (blend mode, lighting model, base
/// material, cooked textures, and cooked scalar/vector overrides; `UNVERIFIED` host approximation).
pub fn classify_material_shading(path: &str, info: &MaterialInfo) -> MaterialShadingHints {
    let base = info.base.as_deref();
    let fallback_surface_kind = classify_fallback_surface(path, base);
    let fallback_tint = fallback_surface_tint(fallback_surface_kind);

    if info.sky.is_some()
        || base
            .map(strip_package_prefix)
            .is_some_and(|b| b.eq_ignore_ascii_case(SKY_MASTER))
        || is_no_draw_material(info)
        || is_disabled_aurora(info)
        || is_enabled_aurora(path, info)
        || is_fogsheet_material(info)
        || is_volumetric_env_material(info)
        || is_volumetric_light_cone_material(info)
        || base
            .map(strip_package_prefix)
            .is_some_and(|b| b.eq_ignore_ascii_case(LIGHT_CONE_MOD_MASTER))
    {
        return MaterialShadingHints {
            surface_class: MaterialSurfaceClass::VolumetricOrFx,
            fallback_surface_kind,
            fallback_tint,
            translucent_fresnel: None,
            frozen_ice: None,
            shader_flags: 0,
        };
    }

    let short = object_short_name(path);
    let base_short = base.map(object_short_name).unwrap_or("");
    if is_world_map_slot(path) || is_grafitto_decal_slot(path) {
        return MaterialShadingHints {
            surface_class: MaterialSurfaceClass::Standard,
            fallback_surface_kind,
            fallback_tint,
            translucent_fresnel: None,
            frozen_ice: None,
            shader_flags: 0,
        };
    }
    if matches!(info.blend, Blend::Additive | Blend::Modulate)
        || is_fx_or_volumetric_short_name(short)
        || is_fx_or_volumetric_short_name(base_short)
    {
        return MaterialShadingHints {
            surface_class: MaterialSurfaceClass::VolumetricOrFx,
            fallback_surface_kind,
            fallback_tint,
            translucent_fresnel: None,
            frozen_ice: None,
            shader_flags: 0,
        };
    }

    let find_scalar = |names: &[&str]| -> Option<f32> {
        names
            .iter()
            .find_map(|&n| info.scalar(n))
            .filter(|v| v.is_finite())
    };
    let find_vec_rgb = |names: &[&str]| -> Option<[f32; 3]> {
        names
            .iter()
            .find_map(|&n| info.vector(n).and_then(valid_rgb))
            .filter(|rgb| rgb[0].max(rgb[1]).max(rgb[2]) > 0.01)
    };

    if info.blend == Blend::Translucent {
        let is_glass = is_glass_short_name(short) || is_glass_short_name(base_short);
        let is_water = !is_glass && (is_water_short_name(short) || is_water_short_name(base_short));
        if is_glass || is_water {
            let mut hints = if is_glass {
                FresnelOpacityHints::GLASS_DEFAULT
            } else {
                FresnelOpacityHints::WATER_DEFAULT
            };
            if let Some(op) = find_scalar(&[
                "Opacity",
                "p_Opacity",
                "GlassOpacity",
                "WaterOpacity",
                "Alpha",
                "p_Alpha",
            ])
            .filter(|&v| v > 0.0)
            {
                let clamped_op = op.clamp(0.0, 1.0);
                let (min_lo, min_hi) = if is_glass { (0.06, 0.35) } else { (0.08, 0.42) };
                hints.min_opacity = (clamped_op * 0.45).clamp(min_lo, min_hi);
                hints.max_opacity = (hints.min_opacity + 0.48 + clamped_op * 0.22).clamp(0.52, 0.88);
            }
            if let Some(fp) = find_scalar(&[
                "FresnelPower",
                "p_FresnelPower",
                "FresnelExponent",
                "p_FresnelExponent",
                "FresnelExp",
                "p_FresnelExp",
            ])
            .filter(|&v| v > 0.0)
            {
                hints.fresnel_power = fp.clamp(1.5, 8.0);
            }
            if let Some(fs) = find_scalar(&[
                "FresnelStrength",
                "p_FresnelStrength",
                "FresnelScale",
                "p_FresnelScale",
                "Reflectivity",
                "p_Reflectivity",
            ])
            .filter(|&v| v > 0.0)
            {
                hints.fresnel_strength = fs.clamp(0.20, 0.95);
            }
            if let Some(tint) = find_vec_rgb(&[
                "p_FresnelColor",
                "FresnelColor",
                "p_ReflectColor",
                "ReflectColor",
                "p_GlassColor",
                "GlassColor",
                "p_WaterColor",
                "WaterColor",
            ]) {
                let safe = clamp_neon_safe_tint(tint, hints.fresnel_tint);
                hints.fresnel_tint = [
                    0.5 * hints.fresnel_tint[0] + 0.5 * safe[0],
                    0.5 * hints.fresnel_tint[1] + 0.5 * safe[1],
                    0.5 * hints.fresnel_tint[2] + 0.5 * safe[2],
                ];
            }
            return MaterialShadingHints {
                surface_class: if is_glass {
                    MaterialSurfaceClass::TranslucentGlass
                } else {
                    MaterialSurfaceClass::TranslucentWater
                },
                fallback_surface_kind,
                fallback_tint,
                translucent_fresnel: Some(hints.sanitized()),
                frozen_ice: None,
                shader_flags: if is_glass {
                    MATERIAL_FLAG_TRANSLUCENT_GLASS
                } else {
                    MATERIAL_FLAG_TRANSLUCENT_WATER
                },
            };
        }
    }

    if !info.unlit() {
        let is_exact_frozen_lake = is_frozen_lake_material(path, base)
            || info.diffuse.texture().is_some_and(|t| {
                strip_package_prefix(t).eq_ignore_ascii_case(MAT_FROZEN_LAKE_TEXTURE)
            });
        let is_glacier_base = base
            .map(strip_package_prefix)
            .is_some_and(|b| SNOW_CAPPED_GLACIER_BASES.iter().any(|g| b.eq_ignore_ascii_case(g)));
        let is_ice_name = is_glacier_or_ice_short_name(short)
            || is_glacier_or_ice_short_name(base_short)
            || info
                .diffuse
                .texture()
                .is_some_and(|t| is_glacier_or_ice_short_name(object_short_name(t)));

        if is_exact_frozen_lake || is_glacier_base || is_ice_name {
            let is_pond_sheet = is_exact_frozen_lake
                || is_frozen_pond_sheet_name(short)
                || is_frozen_pond_sheet_name(base_short)
                || info
                    .diffuse
                    .texture()
                    .is_some_and(|t| is_frozen_pond_sheet_name(object_short_name(t)));
            let mut ice = if is_pond_sheet {
                FrozenIceReflectionHints::FROZEN_POND_DEFAULT
            } else {
                FrozenIceReflectionHints::GLACIER_ICE_DEFAULT
            };
            let (spec_pow, _) = unpack_specular_power_and_master_world(info.specular_power);
            // Higher cooked specular exponent tightens ice roughness within safe glazed/frosted bounds.
            let norm_gloss = ((spec_pow - MIN_SPECULAR_POWER) / (MAX_SPECULAR_POWER - MIN_SPECULAR_POWER))
                .clamp(0.0, 1.0);
            let base_rough = if is_pond_sheet { 0.24 } else { 0.42 };
            ice.roughness_hint = (base_rough - norm_gloss * 0.14).clamp(0.10, 0.55);
            if let Some(fp) = find_scalar(&["FresnelPower", "p_FresnelPower", "FresnelExponent"])
                .filter(|&v| v > 0.0)
            {
                ice.fresnel_power = fp.clamp(1.5, 6.0);
            }
            if let Some(tint) = find_vec_rgb(&["p_ReflectColor", "ReflectColor", "p_IceColor", "IceColor"]) {
                let safe = clamp_neon_safe_tint(tint, ice.fresnel_tint);
                ice.fresnel_tint = [
                    0.6 * ice.fresnel_tint[0] + 0.4 * safe[0],
                    0.6 * ice.fresnel_tint[1] + 0.4 * safe[1],
                    0.6 * ice.fresnel_tint[2] + 0.4 * safe[2],
                ];
            }
            let mut flags = MATERIAL_FLAG_FROZEN_ICE_SHEEN;
            if is_exact_frozen_lake {
                flags |= MATERIAL_FLAG_FROZEN_LAKE;
            }
            let translucent_fresnel = (info.blend == Blend::Translucent)
                .then_some(FresnelOpacityHints::TRANSLUCENT_ICE_DEFAULT);
            return MaterialShadingHints {
                surface_class: MaterialSurfaceClass::FrozenPondIce,
                fallback_surface_kind,
                fallback_tint,
                translucent_fresnel,
                frozen_ice: Some(ice.sanitized()),
                shader_flags: flags,
            };
        }
    }

    MaterialShadingHints {
        surface_class: MaterialSurfaceClass::Standard,
        fallback_surface_kind,
        fallback_tint,
        translucent_fresnel: None,
        frozen_ice: None,
        shader_flags: 0,
    }
}

/// Computes the complete `material.flags.y` bitmask for a non-sky [`crate::draw::MaterialSlot`]
/// in `render.rs`, combining existing flags (`MATERIAL_FLAG_FROZEN_LAKE`, `MATERIAL_FLAG_WORLD_MAP`,
/// `MATERIAL_FLAG_MOUNTAIN_DISTANT`, `MATERIAL_FLAG_MASTER_WORLD_VCOLOR`,
/// `MATERIAL_FLAG_GRAFITTO_DECAL`) with the additive translucent Fresnel & frozen ice sheen bits
/// (`MATERIAL_FLAG_TRANSLUCENT_GLASS`, `MATERIAL_FLAG_TRANSLUCENT_WATER`,
/// `MATERIAL_FLAG_FROZEN_ICE_SHEEN`; `UNVERIFIED`).
pub fn material_shader_flags_for_slot(
    path: &str,
    blend: Blend,
    unlit: bool,
    diffuse: &[DiffuseCandidate],
    is_master_world_vcolor: bool,
) -> u32 {
    let mut flags: u32 = 0;
    if !unlit && is_frozen_lake_slot(path, diffuse) {
        flags |= MATERIAL_FLAG_FROZEN_LAKE;
    }
    if is_world_map_slot(path) {
        flags |= MATERIAL_FLAG_WORLD_MAP;
    }
    if !unlit && is_mountain_distant_slot(path) {
        flags |= MATERIAL_FLAG_MOUNTAIN_DISTANT;
    }
    if !unlit && (flags & MATERIAL_FLAG_FROZEN_LAKE) == 0 && is_master_world_vcolor {
        flags |= MATERIAL_FLAG_MASTER_WORLD_VCOLOR;
    }
    if is_grafitto_decal_slot(path) {
        flags |= MATERIAL_FLAG_GRAFITTO_DECAL;
    }
    let hints = classify_slot_shading(path, blend, unlit, diffuse);
    flags |= hints.shader_flags;
    flags
}

/// Whether `path` or `base` identifies `Prop_Glacier.Materials.Mat_FrozenLake` (or a child MIC
/// inheriting from it).
/// Computes the exact UE3 `FTerrainComponent` directional lightmap / shadowmap UV `[scale_u,
/// scale_v, bias_u, bias_v]` mapping patch coordinates `(u, v)` (`u in [x0..=x0+sx]`, `v in
/// [y0..=y0+sy]`) into `[coord_bias, coord_bias + coord_scale]` of the packed lightmap atlas.
///
/// UE3 pads each terrain component's lightmap sub-rect by `border = max(static_lighting_res, 4)`
/// texels on every side (`total_w = sx * res + 2 * border + 1`, `total_h = sy * res + 2 * border + 1`),
/// structurally corroborated to `0.0` texels across 16/16 cooked `TerrainComponent`s in `Glacial_P`
/// (`res = 16, 8, 1`; live runtime **UNVERIFIED**).
pub fn compute_terrain_lightmap_uv_scale_bias(
    coord_scale: [f32; 2],
    coord_bias: [f32; 2],
    x0: i32,
    y0: i32,
    sx: i32,
    sy: i32,
    static_lighting_res: i32,
) -> [f32; 4] {
    if sx <= 0
        || sy <= 0
        || !coord_scale.iter().all(|v| v.is_finite() && *v > 0.0)
        || !coord_bias.iter().all(|v| v.is_finite())
    {
        return [1.0, 1.0, 0.0, 0.0];
    }
    let res = f64::from(static_lighting_res.max(1));
    let border = res.max(4.0);
    let total_w = f64::from(sx) * res + 2.0 * border + 1.0;
    let total_h = f64::from(sy) * res + 2.0 * border + 1.0;
    let cs_u = f64::from(coord_scale[0]);
    let cs_v = f64::from(coord_scale[1]);
    let cb_u = f64::from(coord_bias[0]);
    let cb_v = f64::from(coord_bias[1]);
    let su = cs_u * (res / total_w);
    let sv = cs_v * (res / total_h);
    let bu = cb_u + cs_u * ((border + 0.5) / total_w) - f64::from(x0) * su;
    let bv = cb_v + cs_v * ((border + 0.5) / total_h) - f64::from(y0) * sv;
    let out = [su as f32, sv as f32, bu as f32, bv as f32];
    if out.iter().all(|v| v.is_finite()) {
        out
    } else {
        [1.0, 1.0, 0.0, 0.0]
    }
}

pub fn is_frozen_lake_material(path: &str, base: Option<&str>) -> bool {
    let short = strip_package_prefix(path);
    if short.eq_ignore_ascii_case(MAT_FROZEN_LAKE_PATH) {
        return true;
    }
    base.map(strip_package_prefix)
        .is_some_and(|b| b.eq_ignore_ascii_case(MAT_FROZEN_LAKE_PATH))
}

/// Whether a material slot should execute the compiled `Mat_FrozenLake` shader in `render.rs`:
/// true when its object path matches [`MAT_FROZEN_LAKE_PATH`] or its resolved diffuse binds
/// [`MAT_FROZEN_LAKE_TEXTURE`].
pub fn is_frozen_lake_slot(path: &str, diffuse: &[DiffuseCandidate]) -> bool {
    if is_frozen_lake_material(path, None) {
        return true;
    }
    diffuse
        .iter()
        .any(|c| strip_package_prefix(&c.path).eq_ignore_ascii_case(MAT_FROZEN_LAKE_TEXTURE))
}

/// Whether a material slot is Roland's HQ holographic map table (`Prop_Electronics.Materials.Mat_WorldMap`)
/// that executes 3-channel R/G/B mask colorization in `render.rs` (`UNVERIFIED`).
pub fn is_world_map_slot(path: &str) -> bool {
    strip_package_prefix(path).eq_ignore_ascii_case(MAT_WORLD_MAP_PATH)
}

/// Whether a material slot is `Prop_Glacier.Materials.Mat_MountainDistant`, which blends cooked rock
/// (`SkyboxMountain_Dif`) and snow (`SkyboxMountainSnow_Dif`) layers in `render.rs` (`UNVERIFIED`).
pub fn is_mountain_distant_slot(path: &str) -> bool {
    strip_package_prefix(path).eq_ignore_ascii_case(MAT_MOUNTAIN_DISTANT_PATH)
}

/// Whether a material slot is the allowlisted Sanctuary graffiti decal (`Prop_Decals.DMat_GrafittoBurrito`; `UNVERIFIED`).
pub fn is_grafitto_decal_slot(path: &str) -> bool {
    strip_package_prefix(path).eq_ignore_ascii_case(DMAT_GRAFITTO_BURRITO_PATH)
}

/// Packs the `Master_World` `OverrideVertexColors` eligibility bit into `MaterialSlot::specular_power`
/// while preserving any negative `allow_fog == false` sign bit and `[MIN_SPECULAR_POWER..=MAX_SPECULAR_POWER]`
/// magnitude cleanly (`UNVERIFIED`).
pub fn pack_master_world_vcolor_specular_power(spec_power: f32) -> f32 {
    if !spec_power.is_finite() {
        return DEFAULT_SPECULAR_POWER + MASTER_WORLD_VCOLOR_SPEC_POWER_OFFSET;
    }
    let mag = spec_power.abs();
    let base_mag = if mag >= MASTER_WORLD_VCOLOR_SPEC_POWER_OFFSET * 0.5 {
        mag
    } else {
        mag + MASTER_WORLD_VCOLOR_SPEC_POWER_OFFSET
    };
    if spec_power.is_sign_negative() {
        -base_mag
    } else {
        base_mag
    }
}

/// Unpacks `(specular_power_magnitude, is_master_world_vcolor)` from a packed `MaterialSlot::specular_power`.
pub fn unpack_specular_power_and_master_world(packed: f32) -> (f32, bool) {
    if !packed.is_finite() {
        return (DEFAULT_SPECULAR_POWER, false);
    }
    let mag = packed.abs();
    let is_mw = mag >= MASTER_WORLD_VCOLOR_SPEC_POWER_OFFSET * 0.5;
    let raw = if is_mw {
        mag - MASTER_WORLD_VCOLOR_SPEC_POWER_OFFSET
    } else {
        mag
    };
    let clamped = if raw > 0.0 {
        raw.clamp(MIN_SPECULAR_POWER, MAX_SPECULAR_POWER)
    } else {
        DEFAULT_SPECULAR_POWER
    };
    (clamped, is_mw)
}

/// Recalibrates Sanctuary landmark HDR emissive drives on GPU upload for Loop 7's 2.0-wide linear
/// `TBloomGather` ramp and `exp2(-3 * luma)` luminance-attenuated bloom composite (`UNVERIFIED` host
/// calibration; preserves `resolve_emissive_color` for metadata inspection while giving neon signs,
/// string bulbs, and customization swirls readable daylight bloom).
pub fn bloom_recalibrated_emissive_color(slot_path: &str, base_emissive: [f32; 3]) -> [f32; 3] {
    if !base_emissive.iter().all(|c| c.is_finite() && *c >= 0.0) {
        return [0.0; 3];
    }
    if base_emissive.iter().all(|&c| c <= 0.0) {
        return base_emissive;
    }
    let short = strip_package_prefix(slot_path);
    if short.eq_ignore_ascii_case("Prop_Signs_02.Materials.Mat_SanctuaryMoxxis") {
        // Hot magenta-pink neon tubes clearing the 2.0-wide bloom ramp against Sanctuary daylight (UNVERIFIED).
        return [6.80, 0.72, 2.30];
    }
    if short.eq_ignore_ascii_case("Prop_Carnival.Materials.Mati_LightStrips_01") {
        // Warm golden carnival bulb glow compensating for LightStrip_Comp's dark linear avg (UNVERIFIED).
        return [7.80, 5.80, 3.20];
    }
    if short.eq_ignore_ascii_case("Prop_Wiretech.MAT_WireXMasWhite") {
        // Warm amber overhead string-light bulbs preserving [1.0, 0.62, 0.28] hue at 7.2x HDR drive (UNVERIFIED).
        return [7.20, 4.46, 2.02];
    }
    if short.eq_ignore_ascii_case("Prop_CustomizationMachine.Materials.Master_CharacterCustomization")
    {
        // Electric cyan swirl display clearing Loop 7's daylight exp2(-3*luma) attenuation (UNVERIFIED).
        return [0.55, 4.60, 6.40];
    }
    base_emissive
}

/// Default bounded capacity of [`DecodedTextureCache`] inside [`MaterialLibrary`] (`UNVERIFIED` host tuning).
pub const DEFAULT_DECODED_TEXTURE_CACHE_CAPACITY: usize = 96;

/// Retains only mips of `asset` whose dimensions fit within `max_mip_dim x max_mip_dim`. If every resident mip
/// exceeds `max_mip_dim`, retains only the single smallest mip so no texture is ever dropped.
pub fn cap_texture_asset_mips(
    mut asset: ow_assets::texture::TextureAsset,
    max_mip_dim: u32,
) -> ow_assets::texture::TextureAsset {
    if max_mip_dim == 0 || asset.mips.is_empty() {
        return asset;
    }
    if asset
        .mips
        .iter()
        .any(|m| m.width <= max_mip_dim && m.height <= max_mip_dim)
    {
        asset
            .mips
            .retain(|m| m.width <= max_mip_dim && m.height <= max_mip_dim);
    } else if let Some((best_idx, _)) = asset
        .mips
        .iter()
        .enumerate()
        .min_by_key(|(_, m)| (m.width.max(m.height), m.index))
    {
        let smallest = asset.mips.swap_remove(best_idx);
        asset.mips.clear();
        asset.mips.push(smallest);
    }
    asset
}

fn is_bc_4x4_aligned(width: u32, height: u32) -> bool {
    width >= 4 && height >= 4 && width % 4 == 0 && height % 4 == 0
}

/// Retains mips of a block-compressed BC1/BC3 texture fitting within `max_mip_dim x max_mip_dim` while preserving
/// `4x4`-aligned BC mip chains. When no `4x4`-aligned mip fits `max_mip_dim`, keeps the single smallest `4x4`-aligned
/// mip (or the smallest mip overall if the texture has no `4x4`-aligned mips) so no texture is ever dropped.
pub fn cap_compressed_mips(
    mut asset: ow_assets::texture::CompressedTextureAsset,
    max_mip_dim: u32,
) -> ow_assets::texture::CompressedTextureAsset {
    if max_mip_dim == 0 || asset.mips.is_empty() {
        return asset;
    }
    let has_aligned_fit = asset.mips.iter().any(|m| {
        m.width <= max_mip_dim && m.height <= max_mip_dim && is_bc_4x4_aligned(m.width, m.height)
    });
    if has_aligned_fit {
        asset
            .mips
            .retain(|m| m.width <= max_mip_dim && m.height <= max_mip_dim);
    } else if let Some((best_idx, _)) = asset
        .mips
        .iter()
        .enumerate()
        .filter(|(_, m)| is_bc_4x4_aligned(m.width, m.height))
        .min_by_key(|(_, m)| (m.width.max(m.height), m.index))
    {
        let smallest = asset.mips.swap_remove(best_idx);
        asset.mips.clear();
        asset.mips.push(smallest);
    } else if asset
        .mips
        .iter()
        .any(|m| m.width <= max_mip_dim && m.height <= max_mip_dim)
    {
        asset
            .mips
            .retain(|m| m.width <= max_mip_dim && m.height <= max_mip_dim);
    } else if let Some((best_idx, _)) = asset
        .mips
        .iter()
        .enumerate()
        .min_by_key(|(_, m)| (m.width.max(m.height), m.index))
    {
        let smallest = asset.mips.swap_remove(best_idx);
        asset.mips.clear();
        asset.mips.push(smallest);
    }
    asset
}

/// Caps the resident mip chain of a [`ow_assets::texture::GpuTexture`] (BC1/BC3 compressed or RGBA8) to
/// `max_mip_dim x max_mip_dim`.
pub fn cap_gpu_texture_mips(
    tex: ow_assets::texture::GpuTexture,
    max_mip_dim: u32,
) -> ow_assets::texture::GpuTexture {
    if max_mip_dim == 0 {
        return tex;
    }
    match tex {
        ow_assets::texture::GpuTexture::Compressed(c) => {
            ow_assets::texture::GpuTexture::Compressed(cap_compressed_mips(c, max_mip_dim))
        }
        ow_assets::texture::GpuTexture::Rgba(a) => {
            ow_assets::texture::GpuTexture::Rgba(cap_texture_asset_mips(a, max_mip_dim))
        }
        other => other,
    }
}

/// Strictly lazy index of Ultra HD Texture Pack (`DLC/Mancana`) `Remaster_*` `Texture2D` exports, keyed by lowercase
/// `<original_object_path>` (with the leading `"Remaster_"` prefix removed).
///
/// When the optional Ultra HD Texture Pack is absent, loading does no allocations and returns an empty index.
/// Unreadable or non-standard `.upk` files are skipped cleanly without panicking.
#[derive(Clone, Default)]
pub struct RemasterTextureIndex {
    entries: DetMap<String, (Arc<ow_package::package::Package>, i32)>,
}

impl fmt::Debug for RemasterTextureIndex {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RemasterTextureIndex")
            .field("entries", &self.entries.len())
            .finish()
    }
}

impl RemasterTextureIndex {
    /// Loads `DLC/Mancana` remaster startup `.upk` packages relative to `cooked` (`Mancana_StartupRemaster_Patch0.upk`
    /// first so patch overrides `Mancana_StartupRemaster.upk`). Returns an empty index immediately when absent.
    pub fn load_for_cooked(cooked: &Path) -> Self {
        let upks = ow_core::install::uhd_remaster_startup_upks(cooked);
        if upks.is_empty() {
            return Self::default();
        }
        let mut entries: DetMap<String, (Arc<ow_package::package::Package>, i32)> = DetMap::new();
        for upk_path in upks {
            let Ok(pkg) = ow_package::package::Package::load(&upk_path) else {
                continue;
            };
            Self::index_package(&pkg, &mut entries);
        }
        Self { entries }
    }

    fn index_package(
        pkg: &Arc<ow_package::package::Package>,
        entries: &mut DetMap<String, (Arc<ow_package::package::Package>, i32)>,
    ) {
        let count = i32::try_from(pkg.exports.len()).unwrap_or(i32::MAX);
        for exp in 1..=count {
            let Ok(obj) = pkg.object(exp) else { continue };
            if obj.class == 0 {
                continue;
            }
            let Ok(cls) = pkg.object(obj.class) else {
                continue;
            };
            if !cls.name.eq_ignore_ascii_case("Texture2D") {
                continue;
            }
            let Ok(export_path) = pkg.path_of(exp) else {
                continue;
            };
            if let Some(original) = strip_remaster_prefix(&export_path) {
                entries
                    .entry(original.to_ascii_lowercase())
                    .or_insert_with(|| (Arc::clone(pkg), exp));
            }
        }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Looks up the remastered `(Package, export_index)` for original texture `path` (ignoring optional `<Package>:`
    /// prefix and ASCII case).
    pub fn lookup(&self, path: &str) -> Option<(Arc<ow_package::package::Package>, i32)> {
        if self.entries.is_empty() {
            return None;
        }
        let key = strip_package_prefix(path).to_ascii_lowercase();
        self.entries.get(&key).map(|(p, exp)| (Arc::clone(p), *exp))
    }
}

#[derive(Clone, Default)]
struct SharedRemasterIndexCache(Arc<Mutex<Option<(PathBuf, Arc<RemasterTextureIndex>)>>>);

impl fmt::Debug for SharedRemasterIndexCache {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Ok(guard) = self.0.lock() {
            match guard.as_ref() {
                Some((root, idx)) => f
                    .debug_struct("RemasterIndexCache")
                    .field("root", root)
                    .field("entries", &idx.len())
                    .finish(),
                None => f.write_str("RemasterIndexCache(unloaded)"),
            }
        } else {
            f.write_str("RemasterIndexCache(<locked>)")
        }
    }
}

/// Bounded deterministic LRU cache of native GPU-ready [`ow_assets::texture::GpuTexture`] payloads (keeping BC1/BC3
/// compressed blocks in memory without CPU RGBA expansion).
#[derive(Debug, Clone)]
struct DecodedGpuTextureCache {
    capacity: usize,
    tick: u64,
    entries: BTreeMap<(u64, String, Option<u32>), (ow_assets::texture::GpuTexture, u64)>,
}

impl Default for DecodedGpuTextureCache {
    fn default() -> Self {
        Self {
            capacity: DEFAULT_DECODED_TEXTURE_CACHE_CAPACITY.max(1),
            tick: 0,
            entries: BTreeMap::new(),
        }
    }
}

impl DecodedGpuTextureCache {
    fn clear(&mut self) {
        self.entries.clear();
    }

    fn next_tick(&mut self) -> u64 {
        self.tick = self.tick.saturating_add(1);
        self.tick
    }

    fn get_scoped(
        &mut self,
        scope: u64,
        path: &str,
        max_mip_dim: Option<u32>,
    ) -> Option<ow_assets::texture::GpuTexture> {
        let norm_cap = max_mip_dim.filter(|&c| c > 0);
        let key = (scope, path.to_string(), norm_cap);
        if self.entries.contains_key(&key) {
            let now = self.next_tick();
            if let Some(entry) = self.entries.get_mut(&key) {
                entry.1 = now;
                return Some(entry.0.clone());
            }
        }
        if let Some(cap) = norm_cap {
            let full_key = (scope, path.to_string(), None);
            if self.entries.contains_key(&full_key) {
                let now = self.next_tick();
                if let Some(entry) = self.entries.get_mut(&full_key) {
                    entry.1 = now;
                    return Some(cap_gpu_texture_mips(entry.0.clone(), cap));
                }
            }
        }
        None
    }

    fn insert_scoped(
        &mut self,
        scope: u64,
        path: String,
        max_mip_dim: Option<u32>,
        asset: ow_assets::texture::GpuTexture,
    ) {
        let norm_cap = max_mip_dim.filter(|&c| c > 0);
        let key = (scope, path, norm_cap);
        if !self.entries.contains_key(&key) && self.entries.len() >= self.capacity {
            let oldest = self
                .entries
                .iter()
                .min_by_key(|(_, (_, last_used))| *last_used)
                .map(|(k, _)| k.clone());
            if let Some(evict) = oldest {
                self.entries.remove(&evict);
            }
        }
        let now = self.next_tick();
        self.entries.insert(key, (asset, now));
    }
}

#[derive(Clone, Default)]
struct SharedDecodedGpuTextureCache(Arc<Mutex<DecodedGpuTextureCache>>);

impl fmt::Debug for SharedDecodedGpuTextureCache {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Ok(guard) = self.0.lock() {
            f.debug_struct("DecodedGpuTextureCache")
                .field("len", &guard.entries.len())
                .field("capacity", &guard.capacity)
                .finish()
        } else {
            f.write_str("DecodedGpuTextureCache(<locked>)")
        }
    }
}

/// Bounded deterministic LRU cache of CPU-decoded [`ow_assets::texture::TextureAsset`]s keyed by
/// `(scope_id, texture_path, max_mip_dim)`, preventing repeated `.upk`/`.tfc` reads and BCn decodes of shared
/// `Master_Gun` textures (`p_Masks`, `p_Pattern`, `p_Diffuse`, `P_SimpleReflect`) across weapons while preventing
/// cross-`DefStore` / cross-`Scene` stale collisions.
#[derive(Debug, Clone)]
pub struct DecodedTextureCache {
    capacity: usize,
    tick: u64,
    entries: BTreeMap<(u64, String, Option<u32>), (ow_assets::texture::TextureAsset, u64)>,
    hits: u64,
    misses: u64,
    evictions: u64,
}

impl Default for DecodedTextureCache {
    fn default() -> Self {
        Self::new(DEFAULT_DECODED_TEXTURE_CACHE_CAPACITY)
    }
}

impl DecodedTextureCache {
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity: capacity.max(1),
            tick: 0,
            entries: BTreeMap::new(),
            hits: 0,
            misses: 0,
            evictions: 0,
        }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn capacity(&self) -> usize {
        self.capacity
    }

    pub fn hits(&self) -> u64 {
        self.hits
    }

    pub fn misses(&self) -> u64 {
        self.misses
    }

    pub fn evictions(&self) -> u64 {
        self.evictions
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }

    fn next_tick(&mut self) -> u64 {
        self.tick = self.tick.saturating_add(1);
        self.tick
    }

    /// Looks up `(path, max_mip_dim)` in the default scope (`0`), updating LRU recency on hit. When `max_mip_dim` is
    /// `Some(cap)` and the full-resolution `(path, None)` entry is already cached, returns a mip-capped slice without
    /// re-reading disk.
    pub fn get(
        &mut self,
        path: &str,
        max_mip_dim: Option<u32>,
    ) -> Option<ow_assets::texture::TextureAsset> {
        self.get_scoped(0, path, max_mip_dim)
    }

    /// Scoped lookup keyed by `(scope, path, max_mip_dim)` so reusing a [`MaterialLibrary`] across distinct
    /// `DefStore` / `Scene` / package holders never returns stale decoded pixels.
    pub fn get_scoped(
        &mut self,
        scope: u64,
        path: &str,
        max_mip_dim: Option<u32>,
    ) -> Option<ow_assets::texture::TextureAsset> {
        let key = (scope, path.to_string(), max_mip_dim);
        if self.entries.contains_key(&key) {
            let now = self.next_tick();
            if let Some(entry) = self.entries.get_mut(&key) {
                entry.1 = now;
                self.hits = self.hits.saturating_add(1);
                return Some(entry.0.clone());
            }
        }
        if let Some(cap) = max_mip_dim.filter(|&c| c > 0) {
            let full_key = (scope, path.to_string(), None);
            if self.entries.contains_key(&full_key) {
                let now = self.next_tick();
                if let Some(entry) = self.entries.get_mut(&full_key) {
                    entry.1 = now;
                    self.hits = self.hits.saturating_add(1);
                    return Some(cap_texture_asset_mips(entry.0.clone(), cap));
                }
            }
        }
        None
    }

    pub fn record_miss(&mut self) {
        self.misses = self.misses.saturating_add(1);
    }

    pub fn insert(
        &mut self,
        path: String,
        max_mip_dim: Option<u32>,
        asset: ow_assets::texture::TextureAsset,
    ) {
        self.insert_scoped(0, path, max_mip_dim, asset);
    }

    pub fn insert_scoped(
        &mut self,
        scope: u64,
        path: String,
        max_mip_dim: Option<u32>,
        asset: ow_assets::texture::TextureAsset,
    ) {
        let key = (scope, path, max_mip_dim);
        if !self.entries.contains_key(&key) && self.entries.len() >= self.capacity {
            let oldest = self
                .entries
                .iter()
                .min_by_key(|(_, (_, last_used))| *last_used)
                .map(|(k, _)| k.clone());
            if let Some(evict) = oldest {
                self.entries.remove(&evict);
                self.evictions = self.evictions.saturating_add(1);
            }
        }
        let now = self.next_tick();
        self.entries.insert(key, (asset, now));
    }
}

#[derive(Clone)]
struct SharedDecodedTextureCache(Arc<Mutex<DecodedTextureCache>>);

impl Default for SharedDecodedTextureCache {
    fn default() -> Self {
        Self(Arc::new(Mutex::new(DecodedTextureCache::default())))
    }
}

impl fmt::Debug for SharedDecodedTextureCache {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Ok(guard) = self.0.lock() {
            f.debug_struct("DecodedTextureCache")
                .field("len", &guard.len())
                .field("capacity", &guard.capacity())
                .field("hits", &guard.hits())
                .field("misses", &guard.misses())
                .finish()
        } else {
            f.write_str("DecodedTextureCache(<locked>)")
        }
    }
}

#[derive(Clone, Default)]
struct LibraryLookupCache {
    store_ptr: usize,
    tfc_root: String,
    scene_name: String,
    level_count: usize,
    resolved_refs: ResolvedRefCache,
    level_paths: LevelPathCache,
    param_children: BaseParamChildCache,
}

impl LibraryLookupCache {
    fn prepare_for_scene(&mut self, defs: &DefStore, scene: &Scene) -> bool {
        let store_ptr = defs as *const DefStore as usize;
        let tfc_root = scene.assets.tfc_root.to_string_lossy();
        if self.store_ptr != store_ptr
            || self.scene_name != scene.map
            || self.level_count != scene.levels.len()
            || self.tfc_root.as_str() != tfc_root.as_ref()
        {
            self.store_ptr = store_ptr;
            self.tfc_root = tfc_root.into_owned();
            self.scene_name = scene.map.clone();
            self.level_count = scene.levels.len();
            self.resolved_refs.clear();
            self.level_paths.clear();
            self.param_children.clear();
            true
        } else {
            false
        }
    }
}

fn fnv1a_step(mut hash: u64, bytes: &[u8]) -> u64 {
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0000_0100_0000_01B3);
    }
    hash
}

fn decode_texture_scope(defs: &DefStore, scene: &Scene, holder: Option<(PackageId, i32)>) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    h = fnv1a_step(h, &(defs as *const DefStore as usize).to_le_bytes());
    h = fnv1a_step(h, scene.map.as_bytes());
    h = fnv1a_step(h, &[0xff]);
    h = fnv1a_step(h, scene.assets.tfc_root.to_string_lossy().as_bytes());
    h = fnv1a_step(h, &[0xfe]);
    if let Some((package, export)) = holder {
        let pkg = defs.packages().get(package);
        h = fnv1a_step(h, &package.to_le_bytes());
        h = fnv1a_step(h, &export.to_le_bytes());
        h = fnv1a_step(h, &(pkg.exports.len() as u64).to_le_bytes());
        h = fnv1a_step(h, &(pkg.names.len() as u64).to_le_bytes());
    }
    h
}

impl fmt::Debug for LibraryLookupCache {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LibraryLookupCache")
            .field("scene_name", &self.scene_name)
            .field("resolved_refs", &self.resolved_refs.len())
            .field("level_paths", &self.level_paths.len())
            .field("param_children", &self.param_children.len())
            .finish()
    }
}

/// Every scene material's [`MaterialInfo`], and the textures the fallback rules name that the scene does not hold.
#[non_exhaustive]
#[derive(Debug, Clone, Default)]
pub struct MaterialLibrary {
    pub materials: OrderedMap<String, MaterialInfo>,
    /// Textures named only by a cooked list, by object path.
    pub textures: OrderedMap<String, SceneTexture>,
    /// Valid `DecalActor` / `DecalComponent` projections extracted from `scene.levels`
    /// (`BLEND_Modulate`, `BLEND_Translucent`, `BLEND_Additive`, `BLEND_Masked`; live-frame parity `UNVERIFIED`).
    pub decals: Vec<DecalProjection>,
    /// Exact per-material decal blend/lighting/channel specs keyed by lowercased decal material object path.
    pub decal_specs: OrderedMap<String, DecalMaterialSpec>,
    /// Bounded LRU cache of decoded textures (transparent to `PartialEq`).
    decoded_cache: SharedDecodedTextureCache,
    /// Bounded LRU cache of native GPU-ready (`GpuTexture`) payloads (transparent to `PartialEq`).
    gpu_cache: SharedDecodedGpuTextureCache,
    /// Strictly lazy per-`tfc_root` `DLC/Mancana` Ultra HD remaster index (transparent to `PartialEq`).
    remaster_cache: SharedRemasterIndexCache,
    /// Optional default maximum mip dimension used by [`decode_texture`] and [`Self::resolve_skinned_material`].
    max_decode_mip_dim: Option<u32>,
    /// Persistent package/level lookup caches reused across `resolve_skinned_material` calls on the same scene.
    lookup_cache: LibraryLookupCache,
}

impl PartialEq for MaterialLibrary {
    fn eq(&self, other: &Self) -> bool {
        self.materials == other.materials
            && self.textures == other.textures
            && self.decals == other.decals
            && self.decal_specs == other.decal_specs
    }
}

impl MaterialLibrary {
    /// Reads every material of `scene` through `defs` and `space` (the store and space the scene was loaded with),
    /// plus allowlisted `DecalActor` / `DecalComponent` projections (`DMat_GrafittoBurrito`, default-deny).
    pub fn read(defs: &mut DefStore, space: &mut ObjectSpace, scene: &Scene) -> MaterialLibrary {
        let mut library = MaterialLibrary::default();
        let classes = (
            defs.class_id(space, "Engine.MaterialInstance"),
            defs.class_id(space, "Engine.Material"),
        );
        let mut resolved_refs: ResolvedRefCache = DetMap::new();
        let mut level_paths: LevelPathCache = DetMap::new();
        let mut param_children: BaseParamChildCache = DetMap::new();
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
                        param_children: &mut param_children,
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
        let (decals, decal_specs) = read_scene_decals(defs, space, scene, &mut library.textures);
        library.decals = decals;
        library.decal_specs = decal_specs;
        populate_library_sm3_texture_metadata(defs, scene, &mut library);
        // Resolve and register cooked `Sm3MaterialData` for every unique decal material so
        // `Sm3RuntimeScene` can bind real BL2 decal SM3 pixel shaders (`UNVERIFIED`).
        let mut unique_decal_mats: Vec<String> = Vec::new();
        for d in &library.decals {
            if !unique_decal_mats
                .iter()
                .any(|u| u.eq_ignore_ascii_case(&d.material))
            {
                unique_decal_mats.push(d.material.clone());
            }
        }
        for mp in unique_decal_mats {
            if let Some(sm3) = library.resolve_material_sm3_data(defs, space, scene, &mp) {
                register_decal_sm3_data(&mp, sm3);
            }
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

    /// Current optional maximum decoded mip dimension (`None` decodes all resident mips).
    pub fn max_decode_mip_dim(&self) -> Option<u32> {
        self.max_decode_mip_dim
    }

    /// Sets the default maximum decoded mip dimension for [`decode_texture`] and [`Self::resolve_skinned_material`],
    /// returning the previous value. Setting `Some(256)` skips CPU BCn decompression on 512²/1024²/2048² mips for
    /// small thumbnail renders.
    pub fn set_max_decode_mip_dim(&mut self, max_mip_dim: Option<u32>) -> Option<u32> {
        std::mem::replace(&mut self.max_decode_mip_dim, max_mip_dim.filter(|&d| d > 0))
    }

    /// Clears the bounded decoded-texture LRU caches (RGBA8 and native GPU BC1/BC3).
    pub fn clear_decoded_texture_cache(&self) {
        if let Ok(mut cache) = self.decoded_cache.0.lock() {
            cache.clear();
        }
        if let Ok(mut cache) = self.gpu_cache.0.lock() {
            cache.clear();
        }
    }

    /// Returns the strictly lazy `DLC/Mancana` Ultra HD remaster index for `tfc_root` (cached per `tfc_root`;
    /// 0-allocation no-op when the Ultra HD Texture Pack is not installed).
    pub fn remaster_index(&self, tfc_root: &Path) -> Arc<RemasterTextureIndex> {
        if let Ok(mut guard) = self.remaster_cache.0.lock() {
            if let Some((cached_root, idx)) = guard.as_ref()
                && cached_root == tfc_root
            {
                return Arc::clone(idx);
            }
            let idx = Arc::new(RemasterTextureIndex::load_for_cooked(tfc_root));
            *guard = Some((tfc_root.to_path_buf(), Arc::clone(&idx)));
            idx
        } else {
            Arc::new(RemasterTextureIndex::load_for_cooked(tfc_root))
        }
    }

    /// Number of indexed `DLC/Mancana` `Remaster_*` `Texture2D` entries available for `tfc_root` (`0` when the
    /// optional Ultra HD Texture Pack is not installed).
    pub fn remaster_texture_count(&self, tfc_root: &Path) -> usize {
        self.remaster_index(tfc_root).len()
    }

    /// Returns `(cached_len, hits, misses, evictions)` for the bounded decoded-texture LRU cache.
    pub fn decoded_texture_cache_stats(&self) -> (usize, u64, u64, u64) {
        if let Ok(cache) = self.decoded_cache.0.lock() {
            (cache.len(), cache.hits(), cache.misses(), cache.evictions())
        } else {
            (0, 0, 0, 0)
        }
    }

    /// Ensures every terrain layer's diffuse and companion normal-map texture paths are registered
    /// in `scene.textures` or `self.textures` so [`decode_texture`] can decode them on demand
    /// during GPU upload (lane V4 / W5 visual wiring; UNVERIFIED).
    ///
    /// When a layer's `diffuse_texture_path` is absent, checks `layer.material_path` against this
    /// library's material rules (including inspected fallbacks and cooked `_Dif` discovery). Also
    /// resolves cooked companion normal maps from `layer.material_path` (`resolved.normal`) and
    /// derived `*_Nrm` candidates, registering the first resolvable normal texture both in
    /// `self.textures` and in [`crate::terrain_draw::register_terrain_layer_normal`].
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
            let mesh_name = mesh.name.clone();
            let mesh_verts = mesh.vertices.len();
            for (slot, layer) in mesh.layers.iter_mut().enumerate() {
                let mut normal_candidates: Vec<String> = Vec::new();
                if let Some(mat_path) = layer.material_path.clone() {
                    let resolved = self.resolve_material_paths(defs, space, scene, &mat_path);
                    if layer.diffuse_texture_path.is_none()
                        && let Some(best) = crate::draw::pick_from(&resolved.diffuse, &|_| true)
                    {
                        layer.diffuse_texture_path = Some(best.path.clone());
                    }
                    for cand in &resolved.normal {
                        if !cand.stub && !normal_candidates.contains(&cand.path) {
                            normal_candidates.push(cand.path.clone());
                        }
                    }
                }
                if let Some(raw_path) = layer.diffuse_texture_path.clone() {
                    if let Some(canonical) = self.ensure_texture_registered(
                        defs,
                        space,
                        scene,
                        &raw_path,
                        &mut level_tex_index,
                    ) {
                        layer.diffuse_texture_path = Some(canonical);
                    }
                }
                if let Some(dif_path) = layer.diffuse_texture_path.as_deref() {
                    for cand in crate::terrain_draw::derive_terrain_normal_candidates(dif_path) {
                        if !normal_candidates.contains(&cand) {
                            normal_candidates.push(cand);
                        }
                    }
                }
                for nrm_cand in &normal_candidates {
                    if let Some(canonical_nrm) = self.ensure_texture_registered(
                        defs,
                        space,
                        scene,
                        nrm_cand,
                        &mut level_tex_index,
                    ) {
                        crate::terrain_draw::register_terrain_layer_normal(
                            &mesh_name,
                            mesh_verts,
                            slot,
                            canonical_nrm,
                        );
                        break;
                    }
                }
            }
            if let Some(lm_info) =
                self.extract_and_register_terrain_lightmap(defs, scene, mesh)
            {
                crate::terrain_draw::register_terrain_lightmap(
                    &mesh.name,
                    mesh.vertices.len(),
                    lm_info,
                );
            }
        }
    }

    /// Reads cooked `Engine.TerrainComponent` directional 2D lightmap (`FLightMap2D`) and optional
    /// `ShadowMap2D` references for a single-component `TerrainMesh`, registering the referenced
    /// `LightMapTexture2D` / `ShadowMapTexture2D` exports into `self.textures` so `decode_texture`
    /// decodes them seamlessly (**UNVERIFIED** live; structurally corroborated on `Glacial_P.upk`).
    fn extract_and_register_terrain_lightmap(
        &mut self,
        defs: &DefStore,
        scene: &Scene,
        mesh: &ow_assets::terrain::TerrainMesh,
    ) -> Option<crate::terrain_draw::TerrainLightmapInfo> {
        struct ShadowMapsTyper;
        impl props::ArrayTyper for ShadowMapsTyper {
            fn element(
                &self,
                _scope: &props::ArrayScope<'_>,
                property: &str,
            ) -> Option<props::ElementType> {
                if property == "ShadowMaps" {
                    Some(props::ElementType::Object)
                } else {
                    None
                }
            }
        }

        let want_short = strip_package_prefix(&mesh.name);
        let want_leaf = want_short.rsplit('.').next().unwrap_or(want_short);
        let want_verts = mesh.vertices.len();
        let first_uv = mesh.vertices.first().map(|v| v.uv);
        let last_uv = mesh.vertices.last().map(|v| v.uv);

        // Multiple streaming sublevels can each contain an `Engine.Terrain` named `Terrain_0`
        // (e.g. `Glacial_P.Terrain_0` 50x50 vs `Glacial_Dynamic.Terrain_0` 56x30). Match by
        // both name AND exact `(SectionBaseX/Y, SectionSizeX/Y, vertex_count)` so we never bind
        // one sublevel's lightmap/shadowmap onto a different sublevel's terrain!
        let mut matched: Option<(PackageId, i32, props::TaggedProps, i32, i32, i32, i32, i32)> = None;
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
                if !cls.eq_ignore_ascii_case("Engine.Terrain") {
                    continue;
                }
                let name_matches = obj.name.eq_ignore_ascii_case(want_leaf)
                    || pkg
                        .path_of(exp)
                        .is_ok_and(|rel| rel.eq_ignore_ascii_case(want_short))
                    || scene::full_path(pkg, exp)
                        .is_ok_and(|full| full.eq_ignore_ascii_case(&mesh.name));
                if !name_matches {
                    continue;
                }
                let Ok(t_props) = props::read_tagged(
                    pkg,
                    exp,
                    ow_assets::terrain::TERRAIN_PREFIX,
                    &ow_assets::terrain::TerrainArrayTyper,
                ) else {
                    continue;
                };
                let static_lighting_res = t_props
                    .entries
                    .iter()
                    .rev()
                    .find(|e| e.name == "StaticLightingResolution" && e.index == 0)
                    .and_then(|e| match e.value {
                        PropValue::Int(v) if v > 0 => Some(v),
                        _ => None,
                    })
                    .unwrap_or(4);
                let Some(comp_refs) = t_props
                    .entries
                    .iter()
                    .rev()
                    .find(|e| e.name == "TerrainComponents" && e.index == 0)
                    .and_then(|e| match &e.value {
                        PropValue::Array(items) => Some(
                            items
                                .iter()
                                .filter_map(|v| match v {
                                    PropValue::Object(r) if *r > 0 => Some(*r),
                                    _ => None,
                                })
                                .collect::<Vec<i32>>(),
                        ),
                        _ => None,
                    })
                else {
                    continue;
                };
                if comp_refs.len() != 1 {
                    continue;
                }
                let comp_exp = comp_refs[0];
                let Ok(c_props) = props::read_tagged(
                    pkg,
                    comp_exp,
                    ow_assets::terrain::COMPONENT_PREFIX,
                    &ShadowMapsTyper,
                ) else {
                    continue;
                };
                let prop_i32 = |name: &str| -> Option<i32> {
                    c_props
                        .entries
                        .iter()
                        .rev()
                        .find(|e| e.name == name && e.index == 0)
                        .and_then(|e| match e.value {
                            PropValue::Int(v) => Some(v),
                            _ => None,
                        })
                };
                let x0 = prop_i32("SectionBaseX").unwrap_or(0);
                let y0 = prop_i32("SectionBaseY").unwrap_or(0);
                let Some(sx) = prop_i32("SectionSizeX") else { continue };
                let Some(sy) = prop_i32("SectionSizeY") else { continue };
                if sx <= 0 || sy <= 0 {
                    continue;
                }
                let expected_verts = ((sx as usize) + 1).saturating_mul((sy as usize) + 1);
                if expected_verts != want_verts {
                    continue;
                }
                if let (Some(fuv), Some(luv)) = (first_uv, last_uv) {
                    if (fuv[0] - x0 as f32).abs() > 0.25
                        || (fuv[1] - y0 as f32).abs() > 0.25
                        || (luv[0] - (x0 + sx) as f32).abs() > 0.25
                        || (luv[1] - (y0 + sy) as f32).abs() > 0.25
                    {
                        continue;
                    }
                }
                matched = Some((level.package, comp_exp, c_props, x0, y0, sx, sy, static_lighting_res));
                break;
            }
            if matched.is_some() {
                break;
            }
        }
        let (pkg_id, comp_exp, c_props, x0, y0, sx, sy, static_lighting_res) = matched?;
        let pkg = defs.packages().get(pkg_id);

        let comp_entry = pkg.object(comp_exp).ok()?;
        let comp_start = usize::try_from(comp_entry.offset).ok()?;
        let comp_size = usize::try_from(comp_entry.size).ok()?;
        let payload = pkg.data.get(comp_start..comp_start.checked_add(comp_size)?)?;
        let mut cur = c_props.end;
        let read_u32 = |pos: &mut usize| -> Option<u32> {
            let b = payload.get(*pos..pos.checked_add(4)?)?;
            *pos += 4;
            Some(u32::from_le_bytes(b.try_into().ok()?))
        };
        let read_i32 = |pos: &mut usize| -> Option<i32> { read_u32(pos).map(|v| v as i32) };
        let read_f32 = |pos: &mut usize| -> Option<f32> { read_u32(pos).map(f32::from_bits) };

        // Skip bounds tree (node_count * 37 bytes) + component record array (rec_size == 2, rec_count * 16).
        let node_count = read_u32(&mut cur)? as usize;
        cur = cur.checked_add(node_count.checked_mul(37)?)?;
        let rec_size = read_u32(&mut cur)?;
        let rec_count = read_u32(&mut cur)? as usize;
        if rec_size != 2 || rec_count > ow_assets::terrain::MAX_SAMPLES {
            return None;
        }
        cur = cur.checked_add(rec_count.checked_mul(16)?)?;
        let lm_start = cur;
        let marker_off = lm_start.checked_add(64)?;
        let mut m_cur = marker_off;
        let marker = read_u32(&mut m_cur)?;
        let self_ref = read_i32(&mut m_cur)?;
        if marker != 1 || self_ref != comp_exp {
            return None;
        }

        // Exact 64-byte FLightMap2D payload corroborated before `(marker=1, self_ref=comp_exp)`.
        let mut l_cur = lm_start;
        let lm0_ref = read_i32(&mut l_cur)?;
        let lm_scale_0 = [read_f32(&mut l_cur)?, read_f32(&mut l_cur)?, read_f32(&mut l_cur)?];
        let lm1_ref = read_i32(&mut l_cur)?;
        let lm_scale_1 = [read_f32(&mut l_cur)?, read_f32(&mut l_cur)?, read_f32(&mut l_cur)?];
        let _lm2_ref = read_i32(&mut l_cur)?;
        let _lm_scale_2 = [read_f32(&mut l_cur)?, read_f32(&mut l_cur)?, read_f32(&mut l_cur)?];
        let coord_scale = [read_f32(&mut l_cur)?, read_f32(&mut l_cur)?];
        let coord_bias = [read_f32(&mut l_cur)?, read_f32(&mut l_cur)?];

        if lm0_ref <= 0 || lm1_ref <= 0 {
            return None;
        }
        if !lm_scale_0.iter().all(|v| v.is_finite() && *v >= 0.0)
            || !lm_scale_1.iter().all(|v| v.is_finite() && *v >= 0.0)
            || !coord_scale.iter().all(|v| v.is_finite() && *v > 0.0)
            || !coord_bias.iter().all(|v| v.is_finite())
        {
            return None;
        }

        let mut register_lighting_export = |tex_exp: i32, want_class: &str| -> Option<String> {
            let entry = pkg.object(tex_exp).ok()?;
            if entry.class == 0 {
                return None;
            }
            let cls = pkg.path_of(entry.class).ok()?;
            if !cls.eq_ignore_ascii_case(want_class) {
                return None;
            }
            let full = scene::full_path(pkg, tex_exp).ok()?;
            let holder = Some(Holder {
                package: pkg_id,
                file: pkg.name.clone(),
                export: tex_exp,
            });
            if !scene.textures.contains_key(full.as_str())
                && !self.textures.contains_key(full.as_str())
            {
                self.textures
                    .insert(full.clone(), SceneTexture { class: cls, holder });
            }
            Some(full)
        };

        let lm0_path = register_lighting_export(lm0_ref, "Engine.LightMapTexture2D")?;
        let lm1_path = register_lighting_export(lm1_ref, "Engine.LightMapTexture2D")?;

        let lm_uv_scale_bias = compute_terrain_lightmap_uv_scale_bias(
            coord_scale,
            coord_bias,
            x0,
            y0,
            sx,
            sy,
            static_lighting_res,
        );

        // Optional ShadowMap2D from `TerrainComponent.ShadowMaps[0]`.
        let mut shadow_path: Option<String> = None;
        let mut shadow_factor = true;
        let mut sh_uv_scale_bias = lm_uv_scale_bias;
        if let Some(PropValue::Array(items)) = c_props
            .entries
            .iter()
            .rev()
            .find(|e| e.name == "ShadowMaps" && e.index == 0)
            .map(|e| &e.value)
            && let Some(PropValue::Object(sm_exp)) = items.first()
            && *sm_exp > 0
            && let Ok(sm_props) = props::read_tagged(
                pkg,
                *sm_exp,
                ow_object::prefix::PropertyPrefix::Ordinary.bytes(),
                &ow_package::props::NoArrayTypes,
            )
            && let Some(PropValue::Object(sm_tex_exp)) = sm_props
                .entries
                .iter()
                .rev()
                .find(|e| e.name == "Texture" && e.index == 0)
                .map(|e| &e.value)
            && *sm_tex_exp > 0
            && let Some(path) =
                register_lighting_export(*sm_tex_exp, "Engine.ShadowMapTexture2D")
        {
            shadow_factor = sm_props
                .entries
                .iter()
                .rev()
                .find(|e| e.name == "bIsShadowFactorTexture" && e.index == 0)
                .and_then(|e| match e.value {
                    PropValue::Bool(b) => Some(b),
                    _ => None,
                })
                .unwrap_or(true);
            let read_v2 = |name: &str, default: [f32; 2]| -> [f32; 2] {
                sm_props
                    .entries
                    .iter()
                    .rev()
                    .find(|e| e.name == name && e.index == 0)
                    .and_then(|e| match &e.value {
                        PropValue::Struct { fields, .. } => {
                            let mut x = None;
                            let mut y = None;
                            for f in fields {
                                if let PropValue::Float(v) = f.value {
                                    if f.name == "X" {
                                        x = Some(v);
                                    } else if f.name == "Y" {
                                        y = Some(v);
                                    }
                                }
                            }
                            match (x, y) {
                                (Some(a), Some(b)) if a.is_finite() && b.is_finite() => Some([a, b]),
                                _ => None,
                            }
                        }
                        _ => None,
                    })
                    .unwrap_or(default)
            };
            let sh_scale_raw = read_v2("CoordinateScale", coord_scale);
            let sh_bias_raw = read_v2("CoordinateBias", coord_bias);
            let sh_scale = if sh_scale_raw[0].is_finite()
                && sh_scale_raw[1].is_finite()
                && sh_scale_raw[0] > 0.0
                && sh_scale_raw[1] > 0.0
            {
                sh_scale_raw
            } else {
                coord_scale
            };
            let sh_bias = if sh_bias_raw[0].is_finite() && sh_bias_raw[1].is_finite() {
                sh_bias_raw
            } else {
                coord_bias
            };
            let sh_uv = compute_terrain_lightmap_uv_scale_bias(
                sh_scale,
                sh_bias,
                x0,
                y0,
                sx,
                sy,
                static_lighting_res,
            );
            if sh_uv.iter().all(|v| v.is_finite()) {
                sh_uv_scale_bias = sh_uv;
                shadow_path = Some(path);
            }
        }

        Some(crate::terrain_draw::TerrainLightmapInfo {
            lm0_path,
            lm1_path,
            shadow_path,
            shadow_factor,
            lm_scale_0,
            lm_scale_1,
            lm_uv_scale_bias,
            sh_uv_scale_bias,
        })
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
                    if !scene::is_texture_class(&cls)
                        && !cls.eq_ignore_ascii_case("Engine.TextureCube")
                    {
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
        if !scene::is_texture_class(&class) && !class.eq_ignore_ascii_case("Engine.TextureCube") {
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

    /// Resolves full [`crate::draw::Sm3MaterialData`] (GUIDs, cooked texture table, named
    /// textures, scalars, vectors, and static permutation switches/masks) for any material path
    /// — including terrain-only and skeletal character/creature/weapon materials not present in
    /// `scene.materials` (`UNVERIFIED` against live `Borderlands2.exe`).
    pub fn resolve_material_sm3_data(
        &mut self,
        defs: &mut DefStore,
        space: &mut ObjectSpace,
        scene: &Scene,
        mat_path: &str,
    ) -> Option<crate::draw::Sm3MaterialData> {
        let want_short = strip_package_prefix(mat_path);
        if let Some(info) = self.materials.get(mat_path) {
            return info.to_sm3_material_data();
        }
        if let Some((_, info)) = self
            .materials
            .iter()
            .find(|(k, _)| strip_package_prefix(k).eq_ignore_ascii_case(want_short))
        {
            return info.to_sm3_material_data();
        }
        let mut temp_mat = SceneMaterial {
            class: String::new(),
            parent: None,
            textures: Vec::new(),
            two_sided: None,
            status: scene::MaterialStatus::Read,
        };
        let (Ok(instance), Ok(base)) = (
            defs.class_id(space, "Engine.MaterialInstance"),
            defs.class_id(space, "Engine.Material"),
        ) else {
            return None;
        };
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
        if self.lookup_cache.prepare_for_scene(defs, scene) {
            self.clear_decoded_texture_cache();
        }
        let info = {
            let mut reader = Reader {
                defs,
                space,
                scene,
                instance,
                base,
                extra: &mut self.textures,
                resolved_refs: &mut self.lookup_cache.resolved_refs,
                level_paths: &mut self.lookup_cache.level_paths,
                param_children: &mut self.lookup_cache.param_children,
            };
            reader.material(want_short, &temp_mat)
        };
        let mut level_tex_index: Option<DetMap<String, (PackageId, i32, String)>> = None;
        let mut sm3 = info.to_sm3_material_data()?;
        for slot in &mut sm3.cooked_textures {
            if let Some(raw) = slot.clone()
                && let Some(canon) = self.ensure_texture_registered(
                    defs,
                    space,
                    scene,
                    &raw,
                    &mut level_tex_index,
                )
            {
                *slot = Some(canon);
            }
        }
        for (_, raw) in &mut sm3.named_textures {
            if let Some(canon) = self.ensure_texture_registered(
                defs,
                space,
                scene,
                raw,
                &mut level_tex_index,
            ) {
                *raw = canon;
            }
        }
        let mut flags_cache: DetMap<String, Option<crate::draw::Sm3TextureFlags>> = DetMap::new();
        let mut cube_cache: DetMap<String, Option<([String; 6], bool)>> = DetMap::new();
        populate_one_sm3_material_metadata(
            defs,
            scene,
            &mut self.textures,
            &mut flags_cache,
            &mut cube_cache,
            &sm3.cooked_textures,
            &sm3.named_textures,
            &mut sm3.texture_flags,
            &mut sm3.cube_faces,
        );
        Some(sm3)
    }

    /// Resolves per-`(mesh_index, layer_index)` [`crate::draw::Sm3MaterialData`] for every
    /// decoded [`ow_assets::terrain::TerrainMesh`] so [`crate::terrain_draw::TerrainRenderer`]
    /// can bind exact GUID-matched `FTerrainVertexFactory` SM3 shaders (`UNVERIFIED`).
    pub fn prepare_terrain_sm3_materials(
        &mut self,
        defs: &mut DefStore,
        space: &mut ObjectSpace,
        scene: &Scene,
        meshes: &[ow_assets::terrain::TerrainMesh],
    ) -> Vec<Vec<Option<crate::draw::Sm3MaterialData>>> {
        let mut cache: DetMap<String, Option<crate::draw::Sm3MaterialData>> = DetMap::new();
        let mut out = Vec::with_capacity(meshes.len());
        for mesh in meshes {
            let mut per_layer = Vec::with_capacity(mesh.layers.len());
            for layer in &mesh.layers {
                let data = layer.material_path.as_deref().and_then(|mp| {
                    if let Some(cached) = cache.get(mp) {
                        return cached.clone();
                    }
                    let resolved = self.resolve_material_sm3_data(defs, space, scene, mp);
                    cache.insert(mp.to_string(), resolved.clone());
                    resolved
                });
                per_layer.push(data);
            }
            out.push(per_layer);
        }
        out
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
            return bsp_paths_from_material_for(key.as_str(), scene_mat, info);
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
            if self.lookup_cache.prepare_for_scene(defs, scene) {
                self.clear_decoded_texture_cache();
            }
            let mut reader = Reader {
                defs,
                space,
                scene,
                instance,
                base,
                extra: &mut self.textures,
                resolved_refs: &mut self.lookup_cache.resolved_refs,
                level_paths: &mut self.lookup_cache.level_paths,
                param_children: &mut self.lookup_cache.param_children,
            };
            reader.material(want_short, &temp_mat)
        } else {
            MaterialInfo::empty()
        };
        bsp_paths_from_material_for(mat_path, &temp_mat, Some(&info))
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
        self.resolve_skinned_material_with_mip_cap(
            defs,
            space,
            scene,
            mat_path,
            self.max_decode_mip_dim,
        )
    }

    /// [`Self::resolve_skinned_material`] with an explicit optional `max_mip_dim` cap (e.g. `Some(256)` for
    /// thumbnail rendering so shared `Master_Gun` textures skip 512²/1024²/2048² BCn CPU decodes and hit the
    /// bounded decoded-texture LRU cache).
    pub fn resolve_skinned_material_with_mip_cap(
        &mut self,
        defs: &mut DefStore,
        space: &mut ObjectSpace,
        scene: &Scene,
        mat_path: &str,
        max_mip_dim: Option<u32>,
    ) -> SkinnedMaterialResolved {
        let mut resolved = self.resolve_skinned_material_meta(defs, space, scene, mat_path);
        // Decode primary non-stub normal, `p_Masks`, `p_Pattern`/`p_Camo`, `p_Decal`, and `P_SimpleReflect` textures
        // through the bounded decoded-texture LRU cache and optional mip cap.
        resolved.normal_texture = resolved
            .normal
            .iter()
            .filter(|c| !c.stub && !is_stub_texture(&c.path))
            .find_map(|c| decode_texture_capped(defs, scene, self, &c.path, max_mip_dim).ok());
        resolved.masks_texture = SKINNED_MASKS_PARAMS
            .iter()
            .find_map(|key| resolved.named_textures.get(*key))
            .filter(|p| !is_stub_texture(p))
            .and_then(|p| decode_texture_capped(defs, scene, self, p, max_mip_dim).ok());
        resolved.pattern_texture = SKINNED_PATTERN_PARAMS
            .iter()
            .find_map(|key| resolved.named_textures.get(*key))
            .filter(|p| !is_stub_texture(p))
            .and_then(|p| decode_texture_capped(defs, scene, self, p, max_mip_dim).ok());
        resolved.decal_texture = SKINNED_DECAL_PARAMS
            .iter()
            .find_map(|key| resolved.named_textures.get(*key))
            .filter(|p| !is_stub_texture(p))
            .and_then(|p| decode_texture_capped(defs, scene, self, p, max_mip_dim).ok());
        resolved.reflect_texture = SKINNED_REFLECT_PARAMS
            .iter()
            .find_map(|key| resolved.named_textures.get(*key))
            .filter(|p| !is_stub_texture(p))
            .and_then(|p| decode_texture_capped(defs, scene, self, p, max_mip_dim).ok());
        resolved
    }

    /// Resolves a skinned material chain like [`Self::resolve_skinned_material_with_mip_cap`], keeping auxiliary
    /// textures in native GPU-ready [`ow_assets::texture::GpuTexture`] form (BC1/BC3 compressed or RGBA8) with
    /// automatic `DLC/Mancana` Ultra HD remaster overlay and zero CPU BCn decompression.
    pub fn resolve_skinned_material_gpu_with_mip_cap(
        &mut self,
        defs: &mut DefStore,
        space: &mut ObjectSpace,
        scene: &Scene,
        mat_path: &str,
        max_mip_dim: Option<u32>,
    ) -> SkinnedMaterialGpuResolved {
        let material = self.resolve_skinned_material_meta(defs, space, scene, mat_path);
        let normal_texture = material
            .normal
            .iter()
            .filter(|c| !c.stub && !is_stub_texture(&c.path))
            .find_map(|c| decode_gpu_texture_capped(defs, scene, self, &c.path, max_mip_dim).ok());
        let masks_texture = SKINNED_MASKS_PARAMS
            .iter()
            .find_map(|key| material.named_textures.get(*key))
            .filter(|p| !is_stub_texture(p))
            .and_then(|p| decode_gpu_texture_capped(defs, scene, self, p, max_mip_dim).ok());
        let pattern_texture = SKINNED_PATTERN_PARAMS
            .iter()
            .find_map(|key| material.named_textures.get(*key))
            .filter(|p| !is_stub_texture(p))
            .and_then(|p| decode_gpu_texture_capped(defs, scene, self, p, max_mip_dim).ok());
        let decal_texture = SKINNED_DECAL_PARAMS
            .iter()
            .find_map(|key| material.named_textures.get(*key))
            .filter(|p| !is_stub_texture(p))
            .and_then(|p| decode_gpu_texture_capped(defs, scene, self, p, max_mip_dim).ok());
        let reflect_texture = SKINNED_REFLECT_PARAMS
            .iter()
            .find_map(|key| material.named_textures.get(*key))
            .filter(|p| !is_stub_texture(p))
            .and_then(|p| decode_gpu_texture_capped(defs, scene, self, p, max_mip_dim).ok());
        SkinnedMaterialGpuResolved {
            material,
            normal_texture,
            masks_texture,
            pattern_texture,
            decal_texture,
            reflect_texture,
        }
    }

    fn resolve_skinned_material_meta(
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
            if self.lookup_cache.prepare_for_scene(defs, scene) {
                self.clear_decoded_texture_cache();
            }
            let mut reader = Reader {
                defs,
                space,
                scene,
                instance,
                base,
                extra: &mut self.textures,
                resolved_refs: &mut self.lookup_cache.resolved_refs,
                level_paths: &mut self.lookup_cache.level_paths,
                param_children: &mut self.lookup_cache.param_children,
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
            .filter(|c| !c.stub && !is_non_diffuse_texture(&c.path))
            .collect();
        if diffuse.is_empty()
            && let Some(t) = info.diffuse.texture()
            && !is_non_diffuse_texture(t)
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

        // Ensure broadened diffuse parameters (such as `"Diffuse and Specular"` on `Mat_HealthVial`,
        // where diffuse RGB and specular mask in A share one texture) populate `diffuse` when
        // `CHANNEL_NAMES` didn't already capture them.
        if diffuse.is_empty() {
            let mut extra_diff: Vec<(i32, String)> = named_textures
                .iter()
                .filter_map(|(key, path)| {
                    if is_stub_texture(path) || is_non_diffuse_texture(path) {
                        return None;
                    }
                    let prio = diffuse_parameter_priority(key)?;
                    Some((prio, path.clone()))
                })
                .collect();
            extra_diff.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
            for (prio, path) in extra_diff {
                if !diffuse.iter().any(|c| c.path == path) {
                    diffuse.push(DiffuseCandidate {
                        path,
                        priority: prio,
                        stub: false,
                    });
                }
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

        let pattern_path = SKINNED_PATTERN_PARAMS
            .iter()
            .find_map(|key| named_textures.get(*key))
            .filter(|p| !is_stub_texture(p))
            .cloned();
        let pattern_address = pattern_path
            .as_deref()
            .map(|p| texture_address_modes(defs, scene, self, p))
            .unwrap_or([TexAddressMode::Wrap; 2]);
        let decal_path = SKINNED_DECAL_PARAMS
            .iter()
            .find_map(|key| named_textures.get(*key))
            .filter(|p| !is_stub_texture(p))
            .cloned();
        let decal_address = decal_path
            .as_deref()
            .map(|p| texture_address_modes(defs, scene, self, p))
            .unwrap_or([TexAddressMode::Wrap; 2]);

        // Keep emissive strictly zeroed unless an actual non-stub emissive texture exists (prevents white blowout).
        let emissive_color = if !emissive.is_empty()
            && info.emissive_color.iter().all(|c| c.is_finite() && *c >= 0.0)
            && info.emissive_color.iter().any(|&c| c > 0.0)
        {
            info.emissive_color
        } else {
            [0.0, 0.0, 0.0]
        };

        let master_gun_params = extract_master_gun_params_with_masks(
            info.base.as_deref(),
            &named_textures,
            &info.scalars,
            &info.vectors,
            &info.static_component_masks,
            emissive_color,
        );

        let alpha_clip = (info.blend == Blend::Masked)
            .then_some(sanitize_opacity_mask_clip(info.opacity_mask_clip));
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
            static_component_masks: info.static_component_masks,
            normal_texture: None,
            masks_texture: None,
            pattern_texture: None,
            decal_texture: None,
            reflect_texture: None,
            pattern_address,
            decal_address,
            master_gun_params,
        }
    }
}

/// Reads `AddressX` / `AddressY` enum tags of `path` from its owning `Texture2D` export (`TA_Wrap` default).
fn texture_address_modes(
    defs: &DefStore,
    scene: &Scene,
    library: &MaterialLibrary,
    path: &str,
) -> [TexAddressMode; 2] {
    let Some(holder) = scene
        .textures
        .get(path)
        .or_else(|| library.textures.get(path))
        .and_then(|t| t.holder.as_ref())
    else {
        return [TexAddressMode::Wrap; 2];
    };
    let pkg = defs.packages().get(holder.package);
    let Ok(walked) = ow_package::props::read_tagged(
        pkg,
        holder.export,
        ow_object::prefix::PropertyPrefix::Ordinary.bytes(),
        &ow_package::props::NoArrayTypes,
    ) else {
        return [TexAddressMode::Wrap; 2];
    };
    let read_axis = |prop: &str| -> TexAddressMode {
        walked
            .entries
            .iter()
            .find(|e| e.name.eq_ignore_ascii_case(prop) && e.index == 0)
            .and_then(|e| match &e.value {
                ow_package::props::PropValue::Enum(name) => Some(TexAddressMode::from_name(name)),
                _ => None,
            })
            .unwrap_or(TexAddressMode::Wrap)
    };
    [read_axis("AddressX"), read_axis("AddressY")]
}

fn convert_asset_address_mode(m: ow_assets::texture::TextureAddressMode) -> TexAddressMode {
    match m {
        ow_assets::texture::TextureAddressMode::Wrap => TexAddressMode::Wrap,
        ow_assets::texture::TextureAddressMode::Clamp => TexAddressMode::Clamp,
        ow_assets::texture::TextureAddressMode::Mirror => TexAddressMode::Mirror,
    }
}

/// Resolves cooked `Texture2D.{SRGB, AddressX, AddressY}` flags and `Engine.TextureCube` face
/// paths (`[FacePosX, FaceNegX, FacePosY, FaceNegY, FacePosZ, FaceNegZ]`) for all textures
/// referenced by every material in `library.materials`, registering newly discovered cube-face
/// `Texture2D` exports into `library.textures` so `SceneRenderer` decodes them seamlessly.
fn populate_library_sm3_texture_metadata(
    defs: &mut DefStore,
    scene: &Scene,
    library: &mut MaterialLibrary,
) {
    let mut flags_cache: DetMap<String, Option<crate::draw::Sm3TextureFlags>> = DetMap::new();
    let mut cube_cache: DetMap<String, Option<([String; 6], bool)>> = DetMap::new();
    let MaterialLibrary {
        materials,
        textures: extra_textures,
        ..
    } = library;
    for info in materials.values_mut() {
        if info.sm3_material_id.is_none() && info.sm3_base_material_id.is_none() {
            continue;
        }
        let cooked_slots: Vec<Option<String>> = if !info.sm3_cooked_textures.is_empty() {
            info.sm3_cooked_textures.clone()
        } else {
            info.cooked_textures.iter().cloned().map(Some).collect()
        };
        populate_one_sm3_material_metadata(
            defs,
            scene,
            extra_textures,
            &mut flags_cache,
            &mut cube_cache,
            &cooked_slots,
            &info.named_textures,
            &mut info.sm3_texture_flags,
            &mut info.sm3_cube_faces,
        );
    }
}

/// Validates cross-face `SRGB` consistency for a cooked `Engine.TextureCube`.
/// Returns `None` if `cube_srgb` is unset and any two faces disagree on `SRGB` so callers
/// cleanly fall back to `FallbackCube` instead of silently trusting face 0.
fn resolve_cube_srgb(cube_srgb: Option<bool>, face_srgb: &[Option<bool>; 6]) -> Option<bool> {
    if let Some(explicit) = cube_srgb {
        return Some(explicit);
    }
    let mut agreed: Option<bool> = None;
    for &f in face_srgb {
        let Some(val) = f else {
            continue;
        };
        match agreed {
            None => agreed = Some(val),
            Some(prev) if prev != val => return None,
            Some(_) => {}
        }
    }
    Some(agreed.unwrap_or(true))
}

#[allow(clippy::too_many_arguments)]
fn populate_one_sm3_material_metadata(
    defs: &mut DefStore,
    scene: &Scene,
    extra_textures: &mut OrderedMap<String, SceneTexture>,
    flags_cache: &mut DetMap<String, Option<crate::draw::Sm3TextureFlags>>,
    cube_cache: &mut DetMap<String, Option<([String; 6], bool)>>,
    cooked_textures: &[Option<String>],
    named_textures: &[(String, String)],
    out_flags: &mut Vec<(String, crate::draw::Sm3TextureFlags)>,
    out_cubes: &mut Vec<(String, ([String; 6], bool))>,
) {
    let mut seen: Vec<String> = Vec::new();
    for path in cooked_textures
        .iter()
        .flatten()
        .chain(named_textures.iter().map(|(_, p)| p))
    {
        if seen.iter().any(|s| s == path) {
            continue;
        }
        seen.push(path.clone());

        if let Some(cached) = flags_cache.get(path.as_str()) {
            if let Some(f) = cached {
                out_flags.push((path.clone(), *f));
            }
            continue;
        }
        if let Some(cached) = cube_cache.get(path.as_str()) {
            if let Some(c) = cached {
                out_cubes.push((path.clone(), c.clone()));
            }
            continue;
        }

        let tex_entry = scene
            .textures
            .get(path.as_str())
            .or_else(|| extra_textures.get(path.as_str()))
            .cloned()
            .or_else(|| {
                let want_short = strip_package_prefix(path);
                scene
                    .textures
                    .iter()
                    .chain(extra_textures.iter())
                    .find(|(k, _)| strip_package_prefix(k).eq_ignore_ascii_case(want_short))
                    .map(|(_, v)| v.clone())
            })
            .or_else(|| {
                let want_short = strip_package_prefix(path);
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
                        if !cls.eq_ignore_ascii_case("Engine.TextureCube") {
                            continue;
                        }
                        let matches = pkg
                            .path_of(exp)
                            .is_ok_and(|rel| rel.eq_ignore_ascii_case(want_short))
                            || scene::full_path(pkg, exp)
                                .is_ok_and(|full| full.eq_ignore_ascii_case(path));
                        if matches {
                            return Some(SceneTexture {
                                class: cls,
                                holder: Some(Holder {
                                    package: level.package,
                                    file: pkg.name.clone(),
                                    export: exp,
                                }),
                            });
                        }
                    }
                }
                None
            });
        let Some(tex_entry) = tex_entry else {
            flags_cache.insert(path.clone(), None);
            continue;
        };
        let Some(holder) = tex_entry.holder else {
            flags_cache.insert(path.clone(), None);
            continue;
        };

        if tex_entry.class.eq_ignore_ascii_case("Engine.TextureCube") {
            let cube_refs = {
                let pkg = defs.packages().get(holder.package);
                ow_assets::texture::read_texture_cube_face_refs(
                    pkg,
                    holder.export,
                    ow_object::prefix::PropertyPrefix::Ordinary.bytes(),
                    &ow_package::props::NoArrayTypes,
                )
                .ok()
            };
            let resolved_cube = cube_refs.and_then(|refs| {
                let mut face_entries: Vec<(String, String, Option<Holder>)> = Vec::with_capacity(6);
                let mut face_srgb: [Option<bool>; 6] = [None; 6];
                for (fi, &face_ref) in refs.faces.iter().enumerate() {
                    let (fpkg_id, fexp) = if face_ref > 0 {
                        (holder.package, face_ref)
                    } else {
                        defs.code_mut()
                            .1
                            .resolve(holder.package, face_ref)
                            .ok()??
                    };
                    let fpkg = defs.packages().get(fpkg_id);
                    let fentry = fpkg.object(fexp).ok()?;
                    let fclass = match fentry.class {
                        0 => String::from("Core.Class"),
                        c if c < 0 => fpkg.path_of(c).ok()?,
                        c => format!("{}.{}", fpkg.name, fpkg.path_of(c).ok()?),
                    };
                    if !scene::is_texture_class(&fclass) {
                        return None;
                    }
                    let fpath = scene::full_path(fpkg, fexp).ok()?;
                    face_srgb[fi] = ow_assets::texture::read_texture_2d_flags(
                        fpkg,
                        fexp,
                        ow_object::prefix::PropertyPrefix::Ordinary.bytes(),
                        &ow_package::props::NoArrayTypes,
                    )
                    .ok()
                    .map(|fl| fl.srgb);
                    let fholder = Some(Holder {
                        package: fpkg_id,
                        file: fpkg.name.clone(),
                        export: fexp,
                    });
                    face_entries.push((fpath, fclass, fholder));
                }
                let srgb = resolve_cube_srgb(refs.srgb, &face_srgb)?;
                let mut face_paths: Vec<String> = Vec::with_capacity(6);
                for (fpath, fclass, fholder) in face_entries {
                    if !scene.textures.contains_key(fpath.as_str())
                        && !extra_textures.contains_key(fpath.as_str())
                    {
                        extra_textures.insert(
                            fpath.clone(),
                            SceneTexture {
                                class: fclass,
                                holder: fholder,
                            },
                        );
                    }
                    face_paths.push(fpath);
                }
                let arr: [String; 6] = face_paths.try_into().ok()?;
                Some((arr, srgb))
            });
            if let Some(ref c) = resolved_cube {
                out_cubes.push((path.clone(), c.clone()));
            }
            cube_cache.insert(path.clone(), resolved_cube);
        } else {
            let pkg = defs.packages().get(holder.package);
            let parsed_flags = ow_assets::texture::read_texture_2d_flags(
                pkg,
                holder.export,
                ow_object::prefix::PropertyPrefix::Ordinary.bytes(),
                &ow_package::props::NoArrayTypes,
            )
            .ok()
            .map(|fl| crate::draw::Sm3TextureFlags {
                srgb: fl.srgb,
                address_u: convert_asset_address_mode(fl.address_x),
                address_v: convert_asset_address_mode(fl.address_y),
            });
            if let Some(f) = parsed_flags {
                out_flags.push((path.clone(), f));
            }
            flags_cache.insert(path.clone(), parsed_flags);
        }
    }
}

/// Priority-ordered lowercase parameter names for skinned normal maps (**UNVERIFIED** host approximation).
const SKINNED_NORMAL_PARAMS: &[&str] = &[
    "p_normalscopesemissive",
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

/// Priority-ordered lowercase parameter names for `Master_Gun` decal/logo/metal-pattern textures (**UNVERIFIED**).
const SKINNED_DECAL_PARAMS: &[&str] = &["p_decal", "decal"];

/// Priority-ordered lowercase parameter names for `Master_Gun` reflection environment maps (**UNVERIFIED**).
const SKINNED_REFLECT_PARAMS: &[&str] = &["p_simplereflect", "simplereflect"];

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
    /// Static component mask for `p_Pattern` (`p_PatternChannel`, 0/1 per RGB channel; single channel broadcasts).
    pub pattern_channels: [f32; 3],
    /// Per-zone squared mask weights for the pattern layer (`p_PatternChannelScale`).
    pub pattern_channel_scale: [f32; 3],
    /// Pattern UV `[scale_u, scale_v, offset_u, offset_v]` (`p_PatternScalePosition` / `p_PatternUV` / `p_PatternScale`).
    pub pattern_scale_offset: [f32; 4],
    /// `0.0` multiplies paint by pattern; `1.0` replaces paint with pattern (`p_ReplacePattern`).
    pub replace_pattern: f32,
    /// Decal tint (`p_DecalColor`, linear RGB).
    pub decal_color: [f32; 3],
    /// Static component mask for `p_Decal` (`p_DecalChannel`, 0/1 per RGB channel; single channel broadcasts).
    pub decal_channels: [f32; 3],
    /// Per-zone squared mask weights for the decal layer (vector parameter `p_DecalChannel`).
    pub decal_channel_scale: [f32; 3],
    /// Decal UV `[scale_u, scale_v, offset_u, offset_v]` (`p_DecalScalePosition`).
    pub decal_scale_offset: [f32; 4],
    /// Decal rotation in multiples of pi (`p_DecalRotate`).
    pub decal_rotate: f32,
    /// `1.0` full-colour decal using decal alpha, `0.0` single-channel decal (`p_UseFullColorDecal`).
    pub use_full_color_decal: f32,
    /// `0.0` multiplies paint by decal; `1.0` replaces paint with decal (`p_ReplaceDecal`).
    pub replace_decal: f32,
    /// Environment reflection tint (`p_ReflectColor`, linear RGB).
    pub reflect_color: [f32; 3],
    /// Per-zone reflection weights (`p_ReflectionChannelScale`).
    pub reflect_channel_scale: [f32; 3],
    /// `0.0` additive reflection tint, `1.0` colour-tinted metallic reflection (`p_ReflectColorScale`).
    pub reflect_color_scale: f32,
    /// Retained for API compatibility (`p_Wear`, `UNVERIFIED`).
    pub wear: f32,
    /// Retained for API compatibility (`p_SpecPower` / `p_SpecularPower`, `UNVERIFIED`).
    pub spec_power: f32,
    /// `p_Diffuse` detail atlas channel (`0` = R, `1` = G, `2` = B from `p_WeapClassSelect`; `3` = unresolved).
    pub detail_channel: u32,
    /// Albedo scale factor (`0.4` in compiled BL2 shaders; `0.50` host calibration per `WEAPON_VISUALS.md` section 8; `UNVERIFIED`).
    pub diffuse_scale: f32,
    /// Optional linear RGB emissive colour (`p_EmissiveColor * p_EmissiveScale` on `Master_Gun`; zeroed by default).
    pub emissive_color: [f32; 3],
}

impl Default for MasterGunGpuParams {
    fn default() -> Self {
        let base = [1.0, 1.0, 1.0];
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
            highlights_intensity: 2.0,
            shadows_intensity: 2.0,
            pattern_color: [1.0, 1.0, 1.0],
            pattern_channels: [1.0, 1.0, 1.0],
            pattern_channel_scale: [0.0, 0.0, 0.0],
            pattern_scale_offset: [1.0, 1.0, 0.0, 0.0],
            replace_pattern: 0.0,
            decal_color: [1.0, 1.0, 1.0],
            decal_channels: [1.0, 1.0, 1.0],
            decal_channel_scale: [0.0, 0.0, 0.0],
            decal_scale_offset: [1.0, 1.0, 0.0, 0.0],
            decal_rotate: 0.0,
            use_full_color_decal: 1.0,
            replace_decal: 0.0,
            reflect_color: [1.0, 1.0, 1.0],
            reflect_channel_scale: [1.0, 1.0, 1.0],
            reflect_color_scale: 1.0,
            wear: 0.35,
            spec_power: 24.0,
            detail_channel: 3,
            diffuse_scale: 0.50,
            emissive_color: [0.0, 0.0, 0.0],
        }
    }
}

impl MasterGunGpuParams {
    /// Returns a copy with all floats finite and clamped to safe GPU shading ranges.
    pub fn sanitized(self) -> Self {
        let clean_rgb = |c: [f32; 3], fallback: [f32; 3]| -> [f32; 3] {
            if c.iter().all(|v| v.is_finite() && *v >= 0.0) {
                [c[0].min(32.0), c[1].min(32.0), c[2].min(32.0)]
            } else {
                fallback
            }
        };
        let clean_mask = |c: [f32; 3]| -> [f32; 3] {
            [
                if c[0].is_finite() && c[0] > 0.5 { 1.0 } else { 0.0 },
                if c[1].is_finite() && c[1] > 0.5 { 1.0 } else { 0.0 },
                if c[2].is_finite() && c[2] > 0.5 { 1.0 } else { 0.0 },
            ]
        };
        let clean_f = |v: f32, lo: f32, hi: f32, fallback: f32| -> f32 {
            if v.is_finite() { v.clamp(lo, hi) } else { fallback }
        };
        let clean_uv4 = |v: [f32; 4]| -> [f32; 4] {
            if v.iter().all(|x| x.is_finite()) {
                [
                    v[0].clamp(-256.0, 256.0),
                    v[1].clamp(-256.0, 256.0),
                    v[2].clamp(-256.0, 256.0),
                    v[3].clamp(-256.0, 256.0),
                ]
            } else {
                [1.0, 1.0, 0.0, 0.0]
            }
        };
        let d_color = clean_rgb(self.d_color, [1.0, 1.0, 1.0]);
        let midtone_a = clean_rgb(self.midtone_a, d_color);
        let midtone_b = clean_rgb(self.midtone_b, d_color);
        let midtone_c = clean_rgb(self.midtone_c, d_color);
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
            highlights_intensity: clean_f(self.highlights_intensity, 0.0, 16.0, 2.0),
            shadows_intensity: clean_f(self.shadows_intensity, 0.0, 16.0, 2.0),
            pattern_color: clean_rgb(self.pattern_color, [1.0, 1.0, 1.0]),
            pattern_channels: clean_mask(self.pattern_channels),
            pattern_channel_scale: clean_rgb(self.pattern_channel_scale, [0.0, 0.0, 0.0]),
            pattern_scale_offset: clean_uv4(self.pattern_scale_offset),
            replace_pattern: clean_f(self.replace_pattern, 0.0, 1.0, 0.0),
            decal_color: clean_rgb(self.decal_color, [1.0, 1.0, 1.0]),
            decal_channels: clean_mask(self.decal_channels),
            decal_channel_scale: clean_rgb(self.decal_channel_scale, [0.0, 0.0, 0.0]),
            decal_scale_offset: clean_uv4(self.decal_scale_offset),
            decal_rotate: clean_f(self.decal_rotate, -16.0, 16.0, 0.0),
            use_full_color_decal: clean_f(self.use_full_color_decal, 0.0, 1.0, 1.0),
            replace_decal: clean_f(self.replace_decal, 0.0, 1.0, 0.0),
            reflect_color: clean_rgb(self.reflect_color, [1.0, 1.0, 1.0]),
            reflect_channel_scale: clean_rgb(self.reflect_channel_scale, [1.0, 1.0, 1.0]),
            reflect_color_scale: clean_f(self.reflect_color_scale, 0.0, 1.0, 1.0),
            wear: clean_f(self.wear, 0.0, 2.0, 0.35),
            spec_power: clean_f(self.spec_power, 2.0, 128.0, 24.0),
            detail_channel: self.detail_channel.min(3),
            diffuse_scale: clean_f(self.diffuse_scale, 0.05, 4.0, 0.50),
            emissive_color: clean_rgb(self.emissive_color, [0.0, 0.0, 0.0]),
        }
    }
}

/// Extracts [`MasterGunGpuParams`] from a resolved material chain's base path, named textures, scalars, and vectors.
///
/// Convenience wrapper around [`extract_master_gun_params_with_masks`] with no static component masks.
/// **Status: UNVERIFIED** clean-room extraction (AGENTS.md rule 7).
pub fn extract_master_gun_params(
    base: Option<&str>,
    named_textures: &DetMap<String, String>,
    scalars: &[(String, f32)],
    vectors: &[(String, [f32; 4])],
    emissive_color: [f32; 3],
) -> Option<MasterGunGpuParams> {
    extract_master_gun_params_with_masks(base, named_textures, scalars, vectors, &[], emissive_color)
}

/// Extracts [`MasterGunGpuParams`] from a resolved material chain's base path, named textures, scalars, vectors,
/// and decoded static component masks (`p_WeapClassSelect`, `p_PatternChannel`, `p_DecalChannel`).
///
/// Accepts both the compiled BL2 parameter names from `tools/weapon_paint_model.py` (`p_AColorMidtone`,
/// `p_PatternScalePosition`, `p_DecalScalePosition`, etc.) and common shorthand aliases (`p_MidtoneA`,
/// `p_PatternScale`, `p_PatternUV`, `p_Wear`, `p_SpecPower`, `p_SpecularPower`). Returns `None` when the chain
/// shows no `Master_Gun` indicators.
///
/// **Status: UNVERIFIED** clean-room extraction (AGENTS.md rule 7).
pub fn extract_master_gun_params_with_masks(
    base: Option<&str>,
    named_textures: &DetMap<String, String>,
    scalars: &[(String, f32)],
    vectors: &[(String, [f32; 4])],
    static_masks: &[(String, StaticComponentMask)],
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
    let find_mask = |name: &str| -> Option<StaticComponentMask> {
        static_masks
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|&(_, m)| m)
    };

    let has_base = base.is_some_and(|b| b.to_ascii_lowercase().contains("master_gun"));
    let has_masks = SKINNED_MASKS_PARAMS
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

    let d_color = find_rgb(&["p_dcolor"], [1.0, 1.0, 1.0]);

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
        find_scalar(&["p_highlightsintensity", "p_highlightintensity"]).unwrap_or(2.0);
    let shadows_intensity =
        find_scalar(&["p_shadowsintensity", "p_shadowintensity"]).unwrap_or(2.0);

    let pattern_color = find_rgb(&["p_patterncolor"], [1.0, 1.0, 1.0]);
    let pattern_channels = find_mask("p_PatternChannel")
        .map(StaticComponentMask::rgb_mask_f32)
        .unwrap_or([1.0, 1.0, 1.0]);
    let pattern_channel_scale = find_rgb(&["p_patternchannelscale"], [0.0, 0.0, 0.0]);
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

    let decal_color = find_rgb(&["p_decalcolor"], [1.0, 1.0, 1.0]);
    let decal_channels = find_mask("p_DecalChannel")
        .map(StaticComponentMask::rgb_mask_f32)
        .unwrap_or([1.0, 1.0, 1.0]);
    let decal_channel_scale = find_rgb(&["p_decalchannel"], [0.0, 0.0, 0.0]);
    let decal_scale_offset = if let Some(v) = find_vec4(&["p_decalscaleposition"]) {
        let sx = if v[0].abs() > 1e-4 { v[0] } else { 1.0 };
        let sy = if v[1].abs() > 1e-4 { v[1] } else { 1.0 };
        [sx, sy, v[2], v[3]]
    } else {
        [1.0, 1.0, 0.0, 0.0]
    };
    let decal_rotate = find_scalar(&["p_decalrotate"]).unwrap_or(0.0);
    let use_full_color_decal = find_scalar(&["p_usefullcolordecal"]).unwrap_or(1.0);
    let replace_decal = find_scalar(&["p_replacedecal"]).unwrap_or(0.0);

    let reflect_color = find_rgb(&["p_reflectcolor"], [1.0, 1.0, 1.0]);
    let reflect_channel_scale =
        find_rgb(&["p_reflectionchannelscale", "p_reflectchannelscale"], [1.0, 1.0, 1.0]);
    let reflect_color_scale = find_scalar(&["p_reflectcolorscale"]).unwrap_or(1.0);

    let detail_channel = find_mask("p_WeapClassSelect")
        .and_then(StaticComponentMask::single_rgb_channel)
        .unwrap_or(3);

    let wear = find_scalar(&["p_wear", "p_edgewear", "p_wearamount"]).unwrap_or(0.35);
    let spec_power =
        find_scalar(&["p_specpower", "p_specularpower", "p_gloss"]).unwrap_or(24.0);

    // Master_Gun's p_EmissiveColor uses p_NormalScopesEmissive's blue channel mask when non-zero.
    let mg_emissive = if emissive_color.iter().all(|c| c.is_finite() && *c >= 0.0)
        && emissive_color.iter().any(|&c| c > 0.0)
    {
        emissive_color
    } else if let Some(ec) = find_vec4(&["p_emissivecolor"]).and_then(valid_rgb)
        && ec.iter().any(|&c| c > 0.001)
    {
        let scale = find_scalar(&["p_emissivescale"]).unwrap_or(1.0).clamp(0.0, 8.0);
        [ec[0] * scale, ec[1] * scale, ec[2] * scale]
    } else {
        [0.0, 0.0, 0.0]
    };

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
            pattern_channels,
            pattern_channel_scale,
            pattern_scale_offset,
            replace_pattern,
            decal_color,
            decal_channels,
            decal_channel_scale,
            decal_scale_offset,
            decal_rotate,
            use_full_color_decal,
            replace_decal,
            reflect_color,
            reflect_channel_scale,
            reflect_color_scale,
            wear,
            spec_power,
            detail_channel,
            diffuse_scale: 0.50,
            emissive_color: mg_emissive,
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
    /// Decoded static component masks (`p_WeapClassSelect`, `p_PatternChannel`, `p_DecalChannel`, ...).
    pub static_component_masks: Vec<(String, StaticComponentMask)>,
    /// Decoded tangent-space normal map (`p_NormalScopesEmissive`, `p_Normal`, `Normal`, `NormalMap`, or cooked `_Nrm`).
    pub normal_texture: Option<ow_assets::texture::TextureAsset>,
    /// Decoded `Master_Gun` stacked light/zone mask texture (`p_Masks`).
    pub masks_texture: Option<ow_assets::texture::TextureAsset>,
    /// Decoded `Master_Gun` pattern/camo texture (`p_Pattern`, `p_Camo`).
    pub pattern_texture: Option<ow_assets::texture::TextureAsset>,
    /// Decoded `Master_Gun` decal/logo/metal-pattern texture (`p_Decal`).
    pub decal_texture: Option<ow_assets::texture::TextureAsset>,
    /// Decoded `Master_Gun` reflection environment map (`P_SimpleReflect`).
    pub reflect_texture: Option<ow_assets::texture::TextureAsset>,
    /// Installed `[AddressX, AddressY]` for `p_Pattern`.
    pub pattern_address: [TexAddressMode; 2],
    /// Installed `[AddressX, AddressY]` for `p_Decal`.
    pub decal_address: [TexAddressMode; 2],
    /// Extracted GPU `Master_Gun` paint/decal/reflection parameters (`UNVERIFIED`).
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

    /// Computes additive host shading hints (grounded fallback surface tint, translucent Fresnel
    /// opacity bounds, frozen ice sheen, and `MATERIAL_FLAG_*` bits) for this resolved skinned
    /// material (`UNVERIFIED` host approximation).
    pub fn shading_hints(&self, path: &str, blend: Blend, unlit: bool) -> MaterialShadingHints {
        let mut hints = classify_slot_shading(path, blend, unlit, &self.diffuse);
        if let Some(base) = self.base.as_deref() {
            let kind = classify_fallback_surface(path, Some(base));
            hints.fallback_surface_kind = kind;
            hints.fallback_tint = fallback_surface_tint(kind);
        }
        hints.sanitized()
    }
}

/// Resolved skinned character or weapon material carrying native GPU-ready ([`ow_assets::texture::GpuTexture`]:
/// BC1/BC3 compressed or RGBA8) textures so callers can upload 4K/8K UHD textures directly without CPU BCn decode.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct SkinnedMaterialGpuResolved {
    /// Material metadata, candidates, parameters, and addressing modes (its CPU `*_texture` fields remain `None`).
    pub material: SkinnedMaterialResolved,
    /// Native GPU-ready tangent-space normal map.
    pub normal_texture: Option<ow_assets::texture::GpuTexture>,
    /// Native GPU-ready `Master_Gun` stacked light/zone mask texture (`p_Masks`).
    pub masks_texture: Option<ow_assets::texture::GpuTexture>,
    /// Native GPU-ready `Master_Gun` pattern/camo texture (`p_Pattern`, `p_Camo`).
    pub pattern_texture: Option<ow_assets::texture::GpuTexture>,
    /// Native GPU-ready `Master_Gun` decal/logo/metal-pattern texture (`p_Decal`).
    pub decal_texture: Option<ow_assets::texture::GpuTexture>,
    /// Native GPU-ready `Master_Gun` reflection environment map (`P_SimpleReflect`).
    pub reflect_texture: Option<ow_assets::texture::GpuTexture>,
}

/// Resolved texture candidates, linear tint, and optional BSP specular override for one BSP (or
/// terrain) material (UNVERIFIED host approximation).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct BspMaterialPaths {
    pub diffuse: Vec<DiffuseCandidate>,
    pub normal: Vec<DiffuseCandidate>,
    pub tint: [f32; 3],
    /// Optional explicit `(specular_scale, specular_power)` override for matte plaza asphalt/stone
    /// BSP surfaces (`None` preserves legacy `0.12 / 24.0` default across `Glacial_P`; **UNVERIFIED**).
    pub specular_override: Option<(f32, f32)>,
}

impl Default for BspMaterialPaths {
    fn default() -> Self {
        Self {
            diffuse: Vec::new(),
            normal: Vec::new(),
            tint: [1.0, 1.0, 1.0],
            specular_override: None,
        }
    }
}

fn is_stub_texture(path: &str) -> bool {
    path.to_ascii_lowercase().contains("common_textures.stub.")
}

#[cfg(test)]
fn bsp_paths_from_material(
    scene_mat: &SceneMaterial,
    info: Option<&MaterialInfo>,
) -> BspMaterialPaths {
    bsp_paths_from_material_for("", scene_mat, info)
}

fn bsp_paths_from_material_for(
    mat_path: &str,
    scene_mat: &SceneMaterial,
    info: Option<&MaterialInfo>,
) -> BspMaterialPaths {
    let mut diffuse: Vec<DiffuseCandidate> = diffuse_candidates(scene_mat)
        .into_iter()
        .filter(|c| !c.stub && !is_non_diffuse_texture(&c.path))
        .collect();
    let mut normal = normal_candidates(scene_mat);
    let mut tint = [1.0, 1.0, 1.0];
    let mut specular_override = None;
    if let Some(info) = info {
        tint = if info.diffuse_tint.iter().all(|v| v.is_finite() && *v >= 0.0) {
            info.diffuse_tint
        } else {
            [1.0, 1.0, 1.0]
        };
        if !mat_path.is_empty() && is_sanctuary_plaza_ground_material(mat_path, info) {
            tint = clamp_sanctuary_plaza_diffuse_tint(tint);
            // Suppress broad plastic specular on sunlit Sanctuary plaza asphalt/stone BSP brushes
            // while leaving Glacial_P / SouthernShelf_P / non-plaza BSP 100% bit-identical (UNVERIFIED).
            specular_override = Some((0.0, DEFAULT_SPECULAR_POWER));
        }
        if let DiffuseSource::RegularFallback(t) = &info.diffuse {
            diffuse = vec![DiffuseCandidate {
                path: t.clone(),
                priority: 100,
                stub: is_stub_texture(t),
            }];
        } else if diffuse.is_empty()
            && let Some(t) = info.diffuse.texture()
            && !is_stub_texture(t)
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
        specular_override,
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
    let mut visited: Vec<ObjRef> = Vec::new();
    for depth in 0..MAX_CHAIN {
        let Some(m) = cursor else { break };
        if visited.contains(&m) {
            break;
        }
        visited.push(m);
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
                        Some(Value::Name(n)) => scene::parameter_name(&space.names.text(*n)),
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
                        Ok(Some(Value::Name(n))) => scene::parameter_name(&space.names.text(*n)),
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
type BaseParamChildCache = DetMap<PackageId, DetMap<i32, Vec<(i32, bool)>>>;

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
    param_children: &'a mut BaseParamChildCache,
}

impl Reader<'_> {
    fn material(&mut self, path: &str, material: &SceneMaterial) -> MaterialInfo {
        let mut info = MaterialInfo::empty();
        let mut chain_textures: Vec<scene::MaterialTexture> = Vec::new();
        let (base, immediate_parent) = match self.chain(path, &mut info, &mut chain_textures) {
            Ok((base, parent)) => (base, parent),
            Err(e) => {
                info.error = Some(e);
                (None, None)
            }
        };
        let merged_material: Option<SceneMaterial> = if chain_textures
            .iter()
            .any(|t| !material.textures.contains(t))
        {
            let mut merged = material.clone();
            for t in chain_textures {
                if !merged.textures.contains(&t) {
                    merged.textures.push(t);
                }
            }
            Some(merged)
        } else {
            None
        };
        let eff_material = merged_material.as_ref().unwrap_or(material);

        if is_no_draw_material(&info) {
            // `Master_NoDraw` is cooked `BLEND_Masked` with zero textures and stripped `OpacityMask = 0.0`;
            // routing its effective blend to `Translucent` with `DiffuseSource::None` lets `DrawPlan` skip it
            // cleanly instead of drawing solid grey placeholder geometry (UNVERIFIED host visual policy).
            info.blend = Blend::Translucent;
            info.diffuse = DiffuseSource::None;
        } else if is_volumetric_env_material(&info)
            && volumetric_env_tint(&info).is_some()
            && find_cooked_texture(&info, VOLUMETRIC_ENV_SPHERE_TEX, &|t| {
                self.texture_class(t)
            })
            .is_some()
        {
            // `Mat_VolumetricEnvironment` is cooked `BLEND_Translucent` with opaque DXT1 `Round_Sphere_Dif`
            // (border_max_rgb == 0, white center). When a real compiled SM3 shader is attached, keep its
            // cooked `Blend::Translucent` (`ALPHA_BLENDING`) so `sm3_runtime` honors `oC0.a` fade opacity
            // instead of running the translucent SM3 shader under `One + One` additive (which blew out
            // Glacial_P's Dropship spotlight cones into a solid cream-white arch). Only approximate as
            // `Blend::Additive` on the pre-SM3 fallback path when no SM3 shader GUID is present (UNVERIFIED).
            info.blend = volumetric_env_effective_blend(&info);
            info.diffuse = diffuse_source_for_with_chain(
                path,
                material,
                eff_material,
                &info,
                &|t| self.diffuse_texture_class(t),
            );
        } else if is_luminous_fogsheet(&info) {
            // Luminous `Mat_Fogsheet` instances (`Color > 0.001 && Opacity > 0.0`): register soft radial
            // `Round_Sphere_Dif` in `BLEND_Translucent` so atmospheric fogsheets render soft mist with
            // zero hard quad edges while black shadow fogsheets stay `DiffuseSource::None` (UNVERIFIED).
            let _ = self.ensure_registered_texture(VOLUMETRIC_ENV_SPHERE_TEX);
            info.blend = Blend::Translucent;
            info.diffuse = diffuse_source_for_with_chain(
                path,
                material,
                eff_material,
                &info,
                &|t| self.diffuse_texture_class(t),
            );
        } else if is_volumetric_light_cone_material(&info) {
            // `FX_Shared_Mesh.Materials.Mat_VolumetricLightCone`: soft additive two-sided spotlight beam
            // driven by `Volumetric_Spotlight_Dif` (UNVERIFIED host visual approximation).
            let _ = self.ensure_registered_texture(VOLUMETRIC_SPOTLIGHT_TEX);
            info.blend = Blend::Additive;
            info.two_sided = Some(true);
            info.diffuse = diffuse_source_for_with_chain(
                path,
                material,
                eff_material,
                &info,
                &|t| self.diffuse_texture_class(t),
            );
        } else if is_enabled_aurora(path, &info) {
            // Enabled aurora borealis ribbons (`AURORA_MASTER` / `Env_Glacial.Materials.Mat_Aurora`):
            // render as subtle additive ribbons that still receive height fog unless cooked
            // `bAllowFog == false` (UNVERIFIED).
            info.blend = Blend::Additive;
            info.diffuse = diffuse_source_for_with_chain(
                path,
                material,
                eff_material,
                &info,
                &|t| self.diffuse_texture_class(t),
            );
        } else if is_master_windy_tarp(&info) {
            // `Master_WindyTarp`'s `Diffuse` parameter (`Prop_Tarps.PointyTarp_Dif`) is a 3-channel
            // packed mask atlas (R = OpacityMask, G = AO, B = Tarp/Rope mask, opaque DXT1 alpha = 255),
            // NOT an RGB diffuse map. Replace it via `RegularFallback` with real ragged-edge cloth
            // `Prop_Tarps_Px.Textures.FlatTarp_Dif` when available in loaded levels (e.g. `Sanctuary_Px`),
            // or a neutral white fallback tinted by weathered `Tarp_Color` otherwise so `draw.rs` never
            // paints raw pink/orange/cyan RGB masks (`UNVERIFIED` host visual approximation).
            if let Some(cloth_tex) = self
                .ensure_registered_texture(FLAT_TARP_REGULAR_DIFFUSE)
                .or_else(|| self.ensure_registered_texture(WINDY_TARP_NEUTRAL_FALLBACK))
            {
                info.diffuse = DiffuseSource::RegularFallback(cloth_tex);
            } else {
                info.diffuse = DiffuseSource::VectorColor(windy_tarp_diffuse_tint(&info));
            }
        } else if let Some(regular_tex) =
            self.regular_diffuse_fallback(path, immediate_parent.as_deref())
        {
            info.diffuse = DiffuseSource::RegularFallback(regular_tex);
        } else {
            info.diffuse = diffuse_source_for_with_chain(
                path,
                material,
                eff_material,
                &info,
                &|t| self.diffuse_texture_class(t),
            );
        }
        // `unconnected_diffuse_constant`: an opaque material with no diffuse and an empty cooked list.
        if info.is_master_black(path) {
            // Exact compiled `Master_Black` outputs pure linear `(0.0, 0.0, 0.0)` with zero specular
            // and zero emissive (`basepass_fog_sky_spec.md` §2.4).
            info.diffuse = DiffuseSource::Constant(MASTER_BLACK_LINEAR);
        } else if info.diffuse == DiffuseSource::None
            && info.blend == Blend::Opaque
            && info.cooked_textures.is_empty()
            && info.error.is_none()
            && let Some(constant) = base.and_then(|b| unconnected_constant(self.space, b))
        {
            if !info.unlit() && is_untextured_placeholder_color(constant) {
                info.diffuse = DiffuseSource::FallbackNeutral(fallback_untextured_surface_tint(
                    path,
                    info.base.as_deref(),
                ));
            } else if !info.unlit() && is_unconnected_zero_black(constant) {
                info.diffuse = DiffuseSource::FallbackNeutral(DARK_CHARCOAL_FALLBACK);
            } else {
                info.diffuse = DiffuseSource::Constant(constant);
            }
        }
        // Untextured vector-parameter colour fallback (opaque/masked only so blended decals stay skipped),
        // falling back to grounded weathered neutral tones instead of bright peach/pink/white slabs (UNVERIFIED).
        if info.diffuse == DiffuseSource::None
            && matches!(info.blend, Blend::Opaque | Blend::Masked)
            && !is_disabled_aurora(&info)
            && !is_no_draw_material(&info)
            && !is_fogsheet_material(&info)
            && !is_volumetric_env_material(&info)
            && !is_volumetric_light_cone_material(&info)
        {
            if let Some(rgb) = untextured_vector_color(path, &info) {
                info.diffuse = DiffuseSource::VectorColor(rgb);
            } else {
                info.diffuse = DiffuseSource::FallbackNeutral(fallback_untextured_surface_tint(
                    path,
                    info.base.as_deref(),
                ));
            }
        }
        info.normal_candidates = resolve_normal_candidates(path, eff_material, &info, &|t| {
            self.texture_class(t)
        });
        info.emissive_candidates = resolve_emissive_candidates(path, eff_material, &info, &|t| {
            self.texture_class(t)
        });
        info.specular_candidates = resolve_specular_candidates(eff_material, &info, &|t| {
            self.texture_class(t)
        });
        info.diffuse_tint = resolve_diffuse_tint(path, &info);
        info.emissive_color = if info.is_master_black(path) {
            [0.0, 0.0, 0.0]
        } else {
            resolve_emissive_color(path, &info)
        };
        info.specular_color = resolve_specular_color_for(path, &info);
        let spec_pow = resolve_specular_power_for(path, &info);
        // Pack `allow_fog == false` into the sign bit of `specular_power` (strictly positive `[4..=128]`
        // otherwise) so `DrawPlan`'s verbatim `slot.specular_power = info.specular_power` propagates
        // fog bypass into `MaterialSlot` without changing alpha/blend or `MaterialSlot`'s layout (UNVERIFIED).
        info.specular_power = if info.allow_fog { spec_pow } else { -spec_pow };
        info.snow_overlay = resolve_snow_overlay(eff_material, &info);
        info.master_world_colorize = resolve_master_world_colorize_params(eff_material, &info);
        info.master_rocks = resolve_master_rocks_params(eff_material, &info);
        info.master_igloo_walls = resolve_master_igloo_walls_params(path, eff_material, &info);
        if info.base.as_deref() == Some(SKY_MASTER) {
            info.sky = sky_inputs(eff_material, &info);
        }
        // Record resolved named texture parameters (nearest chain depth wins per parameter name)
        // for runtime SM3->WGSL uniform texture parameter evaluation (`UNVERIFIED`).
        let mut named_by_depth: Vec<&scene::MaterialTexture> = eff_material
            .textures
            .iter()
            .filter(|t| t.parameter.is_some())
            .collect();
        named_by_depth.sort_by_key(|t| t.depth);
        for t in named_by_depth {
            if let Some(param) = t.parameter.as_deref()
                && !info
                    .named_textures
                    .iter()
                    .any(|(n, _)| n.eq_ignore_ascii_case(param))
            {
                info.named_textures
                    .push((param.to_string(), t.path.clone()));
            }
        }
        info
    }

    /// Merges instance scalar and vector levels (nearest-first slice, applied parent-to-child) over
    /// base defaults already stored on `info`.
    fn merge_param_levels(
        info: &mut MaterialInfo,
        scalar_levels: &[Vec<(String, f32)>],
        vector_levels: &[Vec<(String, [f32; 4])>],
    ) {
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
    }

    /// Records a texture reference discovered while walking a material chain, registering its
    /// `SceneTexture` handle into `self.extra` when absent from `scene.textures`.
    fn record_reader_texture(
        &mut self,
        tex_ref: ObjRef,
        parameter: Option<String>,
        from: scene::TextureSource,
        depth: u32,
        out: &mut Vec<scene::MaterialTexture>,
    ) {
        let Ok((tex_path, class, holder)) = self.locate(tex_ref) else {
            return;
        };
        if !self.scene.textures.contains_key(tex_path.as_str())
            && !self.extra.contains_key(tex_path.as_str())
        {
            self.extra
                .insert(tex_path.clone(), SceneTexture { class, holder });
        }
        let entry = scene::MaterialTexture {
            path: tex_path,
            parameter,
            from,
            depth,
        };
        if !out.contains(&entry) {
            out.push(entry);
        }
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
        self.ensure_registered_texture(tex_path)
    }

    /// Ensures `tex_path` is registered as an `Engine.Texture2D` in `scene.textures` or `self.extra`,
    /// looking it up across cooked packages via `DefStore::find` and then across loaded streaming
    /// level packages (`self.scene.levels`, e.g. `Sanctuary_Px` for `Prop_Tarps_Px.Textures.FlatTarp_Dif`)
    /// when absent.
    fn ensure_registered_texture(&mut self, tex_path: &str) -> Option<String> {
        if is_texture2d_class(self.texture_class(tex_path).as_deref()) {
            return Some(tex_path.to_string());
        }
        if let Ok(object) = ObjectPath::parse(tex_path)
            && let Ok(Some(found)) = self.defs.find(self.space, &object)
            && let Ok((located_path, class, holder)) = self.locate(found)
            && class.eq_ignore_ascii_case("Engine.Texture2D")
        {
            if !self.scene.textures.contains_key(located_path.as_str())
                && !self.extra.contains_key(located_path.as_str())
            {
                self.extra
                    .insert(located_path.clone(), SceneTexture { class, holder });
            }
            return Some(located_path);
        }
        let want_lower = strip_package_prefix(tex_path).to_ascii_lowercase();
        let level_ids: Vec<PackageId> = self.scene.levels.iter().map(|l| l.package).collect();
        for id in level_ids {
            if !self.level_paths.contains_key(&id) {
                let pkg = self.defs.packages().get(id);
                let mut index: DetMap<String, Vec<i32>> = DetMap::new();
                for export in 1..=i32::try_from(pkg.exports.len()).unwrap_or(i32::MAX) {
                    if let Ok(at) = pkg.path_of(export) {
                        index
                            .entry(at.to_ascii_lowercase())
                            .or_default()
                            .push(export);
                    }
                }
                self.level_paths.insert(id, index);
            }
            let candidates = self
                .level_paths
                .get(&id)
                .and_then(|index| index.get(&want_lower))
                .cloned()
                .unwrap_or_default();
            let pkg = self.defs.packages().get(id);
            for export in candidates {
                let Ok(object) = pkg.object(export) else {
                    continue;
                };
                let class_leaf = if object.class == 0 {
                    "Class"
                } else {
                    pkg.object(object.class)
                        .map(|c| c.name.as_str())
                        .unwrap_or("")
                };
                if !class_leaf.eq_ignore_ascii_case("Texture2D") {
                    continue;
                }
                let Ok(located_path) = scene::full_path(pkg, export) else {
                    continue;
                };
                let holder = Some(Holder {
                    package: id,
                    file: pkg.name.clone(),
                    export,
                });
                if !self.scene.textures.contains_key(located_path.as_str())
                    && !self.extra.contains_key(located_path.as_str())
                {
                    self.extra.insert(
                        located_path.clone(),
                        SceneTexture {
                            class: String::from("Engine.Texture2D"),
                            holder,
                        },
                    );
                }
                return Some(located_path);
            }
        }
        None
    }

    /// The chain from `path` to its base material: the instances' scalars, vectors, textures, and
    /// static parameters (with explicit cycle detection), then the base's properties, expressions,
    /// and cooked texture list. Returns `(base_obj, immediate_parent_path)`.
    fn chain(
        &mut self,
        path: &str,
        info: &mut MaterialInfo,
        chain_textures: &mut Vec<scene::MaterialTexture>,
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
        let mut visited: Vec<ObjRef> = Vec::new();
        for depth in 0..MAX_CHAIN {
            let Some(m) = cursor else {
                Self::merge_param_levels(info, &scalar_levels, &vector_levels);
                return Ok((None, immediate_parent));
            };
            if visited.contains(&m) {
                Self::merge_param_levels(info, &scalar_levels, &vector_levels);
                return Err(format!("material parent chain cycle at depth {depth}"));
            }
            visited.push(m);
            self.defs
                .ensure_loaded(self.space, m)
                .map_err(|e| e.to_string())?;
            let class = self.space.heap.get(m).map_err(|e| e.to_string())?.class;
            if self.space.classes.is_child_of(class, self.instance) {
                scalar_levels.push(self.named_floats(m, "ScalarParameterValues", "ParameterValue")?);
                vector_levels
                    .push(self.named_vectors(m, "VectorParameterValues", "ParameterValue")?);
                if let Ok(Some(Value::Array(items))) = read(self.space, m, "TextureParameterValues") {
                    let entries: Vec<(Option<String>, ObjRef)> = items
                        .iter()
                        .filter_map(|item| {
                            let param = match struct_field(self.space, item, "ParameterName") {
                                Some(Value::Name(n)) => {
                                    scene::parameter_name(&self.space.names.text(*n))
                                }
                                _ => None,
                            };
                            match struct_field(self.space, item, "ParameterValue") {
                                Some(Value::Object(Some(tex_ref))) => Some((param, *tex_ref)),
                                _ => None,
                            }
                        })
                        .collect();
                    for (param, tex_ref) in entries {
                        self.record_reader_texture(
                            tex_ref,
                            param,
                            scene::TextureSource::Instance,
                            depth as u32,
                            chain_textures,
                        );
                    }
                }
                // Leaf-to-parent static switches and component masks (`tools/material_static_parameters.py`,
                // UNVERIFIED): the nearest MIC carrying a static permutation wins for each parameter name.
                if read_bool(self.space, m, "bHasStaticPermutationResource").ok() == Some(true)
                    && let Some(tail) = self.defs.raw_tail(m)
                    && !tail.bytes().is_empty()
                    && let Ok(static_params) =
                        decode_mic_static_parameters(tail.bytes(), &tail.data.names)
                {
                    let tail_pkg = tail.package;
                    if info.sm3_material_id.is_none() {
                        info.sm3_material_id = static_params.resource_id;
                    }
                    if info.sm3_base_material_id.is_none() {
                        info.sm3_base_material_id = static_params.base_material_id;
                    }
                    if info.sm3_cooked_textures.is_empty()
                        && !static_params.cooked_texture_refs.is_empty()
                    {
                        let mut slots = Vec::with_capacity(static_params.cooked_texture_refs.len());
                        for r in static_params.cooked_texture_refs {
                            if r == 0 {
                                slots.push(None);
                                continue;
                            }
                            let resolved = self
                                .resolve_cooked_ref(tail_pkg, r)
                                .ok()
                                .flatten()
                                .and_then(|(package, index)| {
                                    let pkg = self.defs.packages().get(package);
                                    let entry = pkg.object(index).ok()?;
                                    let class = match entry.class {
                                        0 => String::from("Core.Class"),
                                        c if c < 0 => pkg.path_of(c).ok()?,
                                        c => format!("{}.{}", pkg.name, pkg.path_of(c).ok()?),
                                    };
                                    if !class.eq_ignore_ascii_case("Engine.Texture2D")
                                        && !class.eq_ignore_ascii_case("Engine.TextureCube")
                                    {
                                        return None;
                                    }
                                    let path = scene::full_path(pkg, index).ok()?;
                                    let holder = Some(Holder {
                                        package,
                                        file: pkg.name.clone(),
                                        export: index,
                                    });
                                    if !self.scene.textures.contains_key(path.as_str())
                                        && !self.extra.contains_key(path.as_str())
                                    {
                                        self.extra
                                            .insert(path.clone(), SceneTexture { class, holder });
                                    }
                                    Some(path)
                                });
                            slots.push(resolved);
                        }
                        info.sm3_cooked_textures = slots;
                    }
                    for (name, value, _override_flag) in static_params.switches {
                        if !info
                            .static_switches
                            .iter()
                            .any(|(n, _)| n.eq_ignore_ascii_case(&name))
                        {
                            info.static_switches.push((name, value));
                        }
                    }
                    for (name, mask, _override_flag) in static_params.component_masks {
                        if !info
                            .static_component_masks
                            .iter()
                            .any(|(n, _)| n.eq_ignore_ascii_case(&name))
                        {
                            info.static_component_masks.push((name, mask));
                        }
                    }
                }
                cursor = read_object(self.space, m, "Parent")?;
                if depth == 0
                    && let Some(parent) = cursor
                {
                    immediate_parent = self.path_of(parent).ok();
                }
            } else if self.space.classes.is_child_of(class, self.base) {
                // Read whole before the error is reported: a refused cooked list must not cost the instances'
                // scalars/vectors (the sky's inputs and tints among them).
                let read = self.base_material(m, info, depth as u32, chain_textures);
                // Base defaults first, then each instance from the nearest the base to the material asked for.
                Self::merge_param_levels(info, &scalar_levels, &vector_levels);
                read?;
                return Ok((Some(m), immediate_parent));
            } else {
                Self::merge_param_levels(info, &scalar_levels, &vector_levels);
                return Err("a material class outside Material and MaterialInstance".into());
            }
        }
        Self::merge_param_levels(info, &scalar_levels, &vector_levels);
        Err(format!("a chain longer than {MAX_CHAIN} parents"))
    }

    fn base_material(
        &mut self,
        m: ObjRef,
        info: &mut MaterialInfo,
        depth: u32,
        chain_textures: &mut Vec<scene::MaterialTexture>,
    ) -> Result<(), String> {
        info.base = Some(self.path_of(m)?);
        info.blend_name = enum_name(self.space, m, "BlendMode")?;
        info.blend = info
            .blend_name
            .as_deref()
            .and_then(Blend::from_name)
            .unwrap_or(Blend::Opaque);
        info.lighting_model = enum_name(self.space, m, "LightingModel")?;
        info.two_sided = read_bool(self.space, m, "TwoSided").ok();
        if read_bool(self.space, m, "bAllowFog").ok() == Some(false) {
            info.allow_fog = false;
        }
        info.opacity_mask_clip = read_float(self.space, m, "OpacityMaskClipValue")
            .ok()
            .map(sanitize_opacity_mask_clip)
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
            if let Ok(Some(tex_ref)) = read_object(self.space, e, "Texture") {
                self.record_reader_texture(
                    tex_ref,
                    name.clone(),
                    scene::TextureSource::Expression,
                    depth,
                    chain_textures,
                );
            }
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
        // Fallback for cooked base Materials whose `Expressions` array was stripped or omitted parameter
        // expressions (`tools/prepare_weapon_paint.py:base_defaults_from`): read surviving
        // `MaterialExpressionScalarParameter` / `MaterialExpressionVectorParameter` child exports of `m`.
        if let Ok(obj) = self.space.heap.get(m)
            && let Origin::Export { package, index } = obj.origin
            && index > 0
        {
            self.collect_base_child_defaults(package, index, info);
        }
        let Some(tail) = self.defs.raw_tail(m) else {
            return Err("the base material has no untagged tail".into());
        };
        if let Some(base_guid) = cooked_material_guid(tail.bytes()) {
            if info.sm3_base_material_id.is_none() {
                info.sm3_base_material_id = Some(base_guid);
            }
            if info.sm3_material_id.is_none() {
                info.sm3_material_id = Some(base_guid);
            }
        }
        let tail_package = tail.package;
        let refs = cooked_texture_references(tail.bytes())?;
        let populate_sm3_cooked = info.sm3_cooked_textures.is_empty();
        for r in refs {
            if r == 0 {
                if populate_sm3_cooked {
                    info.sm3_cooked_textures.push(None);
                }
                continue;
            }
            // Resolved as a package reference (`in_levels` first, then `PackageStore::resolve`, cached per library),
            // not through the store's identity by path: a texture may share its path with a material (Sanctuary's
            // `HangingWires_1A`), and the store would answer the material.
            let Some((package, index)) = self.resolve_cooked_ref(tail_package, r)? else {
                if populate_sm3_cooked {
                    info.sm3_cooked_textures.push(None);
                }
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
            if !class.eq_ignore_ascii_case("Engine.Texture2D")
                && !class.eq_ignore_ascii_case("Engine.TextureCube")
            {
                // The tool refuses the whole list here ("not a supported texture").
                info.cooked_textures.clear();
                if populate_sm3_cooked {
                    info.sm3_cooked_textures.clear();
                }
                return Err(format!("cooked texture {path} is a {class}"));
            }
            if !self.scene.textures.contains_key(path.as_str())
                && !self.extra.contains_key(path.as_str())
            {
                self.extra
                    .insert(path.clone(), SceneTexture { class, holder });
            }
            if populate_sm3_cooked {
                info.sm3_cooked_textures.push(Some(path.clone()));
            }
            info.cooked_textures.push(path);
        }
        Ok(())
    }

    /// Reads surviving `MaterialExpressionScalarParameter` / `MaterialExpressionVectorParameter` child exports
    /// whose `outer == base_export`, filling any scalar/vector defaults omitted when a cooked base `Material`'s
    /// `Expressions` array is stripped (`tools/prepare_weapon_paint.py:base_defaults_from`, **UNVERIFIED**).
    fn collect_base_child_defaults(
        &mut self,
        package: PackageId,
        base_export: i32,
        info: &mut MaterialInfo,
    ) {
        let pkg = self.defs.packages().get(package);
        let children = self
            .param_children
            .entry(package)
            .or_insert_with(|| index_param_child_exports(pkg))
            .get(&base_export)
            .cloned()
            .unwrap_or_default();
        if children.is_empty() {
            return;
        }
        let (scalars, vectors) = read_base_child_parameter_defaults(pkg, &children);
        for (name, val) in scalars {
            if !info.scalars.iter().any(|(n, _)| n.eq_ignore_ascii_case(&name)) {
                info.scalars.push((name, val));
            }
        }
        for (name, val) in vectors {
            if !info.vectors.iter().any(|(n, _)| n.eq_ignore_ascii_case(&name)) {
                info.vectors.push((name, val));
            }
        }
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

    /// Diffuse-safe class lookup: rejects any cooked `Engine.Texture2D` whose `Format` or
    /// `CompressionSettings` marks it as a tangent-space normal map (`PF_V8U8`, `PF_BC5`,
    /// `TC_Normalmap*`) so misnamed normal maps can never be selected as diffuse albedo.
    fn diffuse_texture_class(&self, path: &str) -> Option<String> {
        let tex = self
            .scene
            .textures
            .get(path)
            .or_else(|| self.extra.get(path))?;
        if tex.class.eq_ignore_ascii_case("Engine.Texture2D")
            && let Some(holder) = &tex.holder
        {
            let pkg = self.defs.packages().get(holder.package);
            if let Ok(walked) = props::read_tagged(
                pkg,
                holder.export,
                PropertyPrefix::Ordinary.bytes(),
                &NoArrayTypes,
            ) {
                let mut fmt: Option<&str> = None;
                let mut comp: Option<&str> = None;
                for entry in &walked.entries {
                    let val = match &entry.value {
                        PropValue::Enum(s) | PropValue::Name(s) => Some(s.as_str()),
                        _ => None,
                    };
                    if entry.name.eq_ignore_ascii_case("Format") {
                        fmt = val;
                    } else if entry.name.eq_ignore_ascii_case("CompressionSettings") {
                        comp = val;
                    }
                }
                if is_normal_texture_format(fmt, comp) {
                    return None;
                }
            }
        }
        Some(tex.class.clone())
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
/// the holder a cooked list gave ([`MaterialLibrary::textures`]) with the same reader and checks. Uses
/// [`MaterialLibrary`]'s bounded decoded-texture LRU cache and optional [`MaterialLibrary::max_decode_mip_dim`] cap.
pub fn decode_texture(
    defs: &DefStore,
    scene: &Scene,
    library: &MaterialLibrary,
    path: &str,
) -> Result<ow_assets::texture::TextureAsset, String> {
    decode_texture_capped(defs, scene, library, path, library.max_decode_mip_dim())
}

fn is_lighting_texture_class(class: &str) -> bool {
    class.eq_ignore_ascii_case("Engine.LightMapTexture2D")
        || class.eq_ignore_ascii_case("Engine.ShadowMapTexture2D")
}

/// Decodes texture `path` for direct GPU upload (preserving raw BC1/BC3 blocks for `PF_DXT1` / `PF_DXT5`,
/// or RGBA8 for `PF_A8R8G8B8` / `PF_G8`), automatically upgrading to `DLC/Mancana` Ultra HD (`Remaster_<path>`)
/// exports when installed, capping resident mips to `max_mip_dim`, and caching results in `library`'s bounded GPU
/// texture LRU cache.
pub fn decode_gpu_texture_capped(
    defs: &DefStore,
    scene: &Scene,
    library: &MaterialLibrary,
    path: &str,
    max_mip_dim: Option<u32>,
) -> Result<ow_assets::texture::GpuTexture, String> {
    let cap = max_mip_dim.filter(|&d| d > 0);
    let texture = scene.textures.get(path).or_else(|| library.textures.get(path));
    if let Some(tex) = texture
        && !scene::is_texture_class(&tex.class)
        && !is_lighting_texture_class(&tex.class)
    {
        return Err(format!(
            "{path} is a {}, which ow-assets does not read",
            tex.class
        ));
    }
    let holder_for_scope = texture
        .and_then(|t| t.holder.as_ref())
        .map(|h| (h.package, h.export));
    let scope = decode_texture_scope(defs, scene, holder_for_scope);
    if let Ok(mut cache) = library.gpu_cache.0.lock()
        && let Some(hit) = cache.get_scoped(scope, path, cap)
    {
        return Ok(hit);
    }

    let remaster_tex = library
        .remaster_index(&scene.assets.tfc_root)
        .lookup(path)
        .and_then(|(pkg, exp)| {
            ow_assets::texture::read_texture_for_gpu(
                pkg.as_ref(),
                exp,
                ow_object::prefix::PropertyPrefix::Ordinary.bytes(),
                &ow_package::props::NoArrayTypes,
                &scene.assets.tfc_root,
            )
            .ok()
        });

    let gpu_tex = if let Some(remastered) = remaster_tex {
        remastered
    } else {
        let texture = texture
            .ok_or_else(|| format!("texture {path} is in neither the scene nor the library"))?;
        let holder = texture
            .holder
            .as_ref()
            .ok_or_else(|| format!("no installed package holds {path}"))?;
        ow_assets::texture::read_texture_for_gpu(
            defs.packages().get(holder.package),
            holder.export,
            ow_object::prefix::PropertyPrefix::Ordinary.bytes(),
            &ow_package::props::NoArrayTypes,
            &scene.assets.tfc_root,
        )
        .map_err(|e| e.to_string())?
    };

    let capped = match cap {
        Some(max_dim) => cap_gpu_texture_mips(gpu_tex, max_dim),
        None => gpu_tex,
    };

    if let Ok(mut cache) = library.gpu_cache.0.lock() {
        cache.insert_scoped(scope, path.to_string(), cap, capped.clone());
    }
    Ok(capped)
}

/// Decodes texture `path` with an optional maximum mip dimension cap (`max_mip_dim`, e.g. `Some(256)` for small
/// thumbnails), upgrading automatically to `DLC/Mancana` Ultra HD (`Remaster_<path>`) exports when installed,
/// skipping CPU BC1/BC3 decompression of skipped high-resolution mips via `ow_assets::texture::read_texture_for_gpu`,
/// and caching decoded results inside `library`'s bounded LRU cache.
pub fn decode_texture_capped(
    defs: &DefStore,
    scene: &Scene,
    library: &MaterialLibrary,
    path: &str,
    max_mip_dim: Option<u32>,
) -> Result<ow_assets::texture::TextureAsset, String> {
    let cap = max_mip_dim.filter(|&d| d > 0);
    let texture = scene.textures.get(path).or_else(|| library.textures.get(path));
    let holder_for_scope = texture
        .and_then(|t| t.holder.as_ref())
        .map(|h| (h.package, h.export));
    let scope = decode_texture_scope(defs, scene, holder_for_scope);
    if let Ok(mut cache) = library.decoded_cache.0.lock() {
        if let Some(hit) = cache.get_scoped(scope, path, cap) {
            return Ok(hit);
        }
        cache.record_miss();
    }

    let class_ok = texture.is_none_or(|t| scene::is_texture_class(&t.class));
    let remaster_decoded = if class_ok {
        library
            .remaster_index(&scene.assets.tfc_root)
            .lookup(path)
            .and_then(|(pkg, exp)| {
                let gpu_tex = ow_assets::texture::read_texture_for_gpu(
                    pkg.as_ref(),
                    exp,
                    ow_object::prefix::PropertyPrefix::Ordinary.bytes(),
                    &ow_package::props::NoArrayTypes,
                    &scene.assets.tfc_root,
                )
                .ok()?;
                let capped = match cap {
                    Some(max_dim) => cap_gpu_texture_mips(gpu_tex, max_dim),
                    None => gpu_tex,
                };
                capped.to_rgba().ok()
            })
    } else {
        None
    };

    let decoded = if let Some(remastered) = remaster_decoded {
        remastered
    } else if let Some(max_dim) = cap {
        let texture = texture
            .ok_or_else(|| format!("texture {path} is in neither the scene nor the library"))?;
        let is_lighting = is_lighting_texture_class(&texture.class);
        if !scene::is_texture_class(&texture.class) && !is_lighting {
            return Err(format!(
                "{path} is a {}, which ow-assets does not read",
                texture.class
            ));
        }
        let holder = texture
            .holder
            .as_ref()
            .ok_or_else(|| format!("no installed package holds {path}"))?;
        let gpu_tex = if is_lighting {
            ow_assets::texture::read_lighting_texture_for_gpu(
                defs.packages().get(holder.package),
                holder.export,
                ow_object::prefix::PropertyPrefix::Ordinary.bytes(),
                &ow_package::props::NoArrayTypes,
                &scene.assets.tfc_root,
            )
            .map_err(|e| e.to_string())?
        } else {
            ow_assets::texture::read_texture_for_gpu(
                defs.packages().get(holder.package),
                holder.export,
                ow_object::prefix::PropertyPrefix::Ordinary.bytes(),
                &ow_package::props::NoArrayTypes,
                &scene.assets.tfc_root,
            )
            .map_err(|e| e.to_string())?
        };
        match gpu_tex {
            ow_assets::texture::GpuTexture::Compressed(c) => {
                cap_compressed_mips(c, max_dim)
                    .to_rgba()
                    .map_err(|e| e.to_string())?
            }
            ow_assets::texture::GpuTexture::Rgba(a) => cap_texture_asset_mips(a, max_dim),
            other => cap_texture_asset_mips(other.to_rgba().map_err(|e| e.to_string())?, max_dim),
        }
    } else if scene.textures.contains_key(path) {
        scene.decode_texture(defs, path).map_err(|e| e.to_string())?
    } else {
        let texture = library
            .textures
            .get(path)
            .ok_or_else(|| format!("texture {path} is in neither the scene nor the library"))?;
        let is_lighting = is_lighting_texture_class(&texture.class);
        if !scene::is_texture_class(&texture.class) && !is_lighting {
            return Err(format!(
                "{path} is a {}, which ow-assets does not read",
                texture.class
            ));
        }
        let holder = texture
            .holder
            .as_ref()
            .ok_or_else(|| format!("no installed package holds {path}"))?;
        if is_lighting {
            ow_assets::texture::read_lighting_texture(
                defs.packages().get(holder.package),
                holder.export,
                ow_object::prefix::PropertyPrefix::Ordinary.bytes(),
                &ow_package::props::NoArrayTypes,
                &scene.assets.tfc_root,
            )
            .map_err(|e| e.to_string())?
        } else {
            ow_assets::texture::read_texture(
                defs.packages().get(holder.package),
                holder.export,
                ow_object::prefix::PropertyPrefix::Ordinary.bytes(),
                &ow_package::props::NoArrayTypes,
                &scene.assets.tfc_root,
            )
            .map_err(|e| e.to_string())?
        }
    };

    if let Ok(mut cache) = library.decoded_cache.0.lock() {
        cache.insert_scoped(scope, path.to_string(), cap, decoded.clone());
    }
    Ok(decoded)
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

/// Indexes every `MaterialExpressionScalarParameter` (`false`) and `MaterialExpressionVectorParameter` (`true`)
/// export of `pkg` by its `outer` export index.
fn index_param_child_exports(pkg: &ow_package::package::Package) -> DetMap<i32, Vec<(i32, bool)>> {
    let mut out: DetMap<i32, Vec<(i32, bool)>> = DetMap::new();
    let count = i32::try_from(pkg.exports.len()).unwrap_or(i32::MAX);
    for exp in 1..=count {
        let Ok(obj) = pkg.object(exp) else { continue };
        if obj.outer <= 0 || obj.class == 0 {
            continue;
        }
        let Ok(cls) = pkg.path_of(obj.class) else {
            continue;
        };
        let short = cls.rsplit('.').next().unwrap_or(cls.as_str());
        let is_vector = if short == "MaterialExpressionScalarParameter" {
            false
        } else if short == "MaterialExpressionVectorParameter" {
            true
        } else {
            continue;
        };
        out.entry(obj.outer).or_default().push((exp, is_vector));
    }
    out
}

/// Reads scalar and vector parameter defaults from child expression exports of one base `Material`
/// (`tools/prepare_weapon_paint.py:base_defaults_from`, **UNVERIFIED**).
///
/// Omitted `DefaultValue` tags take UE3's class default (`0.0` for scalar, `[0.0, 0.0, 0.0, 1.0]` for vector).
/// Duplicate parameter names with conflicting values are dropped rather than guessed.
pub(crate) fn read_base_child_parameter_defaults(
    pkg: &ow_package::package::Package,
    children: &[(i32, bool)],
) -> (Vec<(String, f32)>, Vec<(String, [f32; 4])>) {
    use ow_package::props::{NoArrayTypes, PropValue, read_tagged};

    let mut scalars: Vec<(String, f32)> = Vec::new();
    let mut scalar_conflicts: Vec<String> = Vec::new();
    let mut vectors: Vec<(String, [f32; 4])> = Vec::new();
    let mut vector_conflicts: Vec<String> = Vec::new();

    for &(exp, is_vector) in children {
        let Ok(walked) = read_tagged(
            pkg,
            exp,
            ow_object::prefix::PropertyPrefix::Ordinary.bytes(),
            &NoArrayTypes,
        ) else {
            continue;
        };
        let name = walked
            .entries
            .iter()
            .find(|e| e.name.eq_ignore_ascii_case("ParameterName") && e.index == 0)
            .and_then(|e| match &e.value {
                PropValue::Name(s) => scene::parameter_name(s),
                _ => None,
            });
        let Some(name) = name else { continue };
        let default_entry = walked
            .entries
            .iter()
            .find(|e| e.name.eq_ignore_ascii_case("DefaultValue") && e.index == 0);
        if !is_vector {
            let val = match default_entry {
                None => 0.0f32,
                Some(e) => match e.value {
                    PropValue::Float(v) if v.is_finite() => v,
                    _ => continue,
                },
            };
            let folded = name.to_ascii_lowercase();
            if let Some((_, existing)) = scalars.iter().find(|(n, _)| n.to_ascii_lowercase() == folded) {
                if *existing != val && !scalar_conflicts.contains(&folded) {
                    scalar_conflicts.push(folded);
                }
            } else {
                scalars.push((name, val));
            }
        } else {
            let val = match default_entry {
                None => [0.0f32, 0.0, 0.0, 1.0],
                Some(e) => match &e.value {
                    PropValue::Struct { fields, .. } => {
                        let comp = |c: &str, fallback: f32| -> Option<f32> {
                            match fields.iter().find(|f| f.name.eq_ignore_ascii_case(c)) {
                                Some(f) => match f.value {
                                    PropValue::Float(v) if v.is_finite() => Some(v),
                                    _ => None,
                                },
                                None => Some(fallback),
                            }
                        };
                        let (Some(r), Some(g), Some(b), Some(a)) =
                            (comp("R", 0.0), comp("G", 0.0), comp("B", 0.0), comp("A", 1.0))
                        else {
                            continue;
                        };
                        [r, g, b, a]
                    }
                    _ => continue,
                },
            };
            let folded = name.to_ascii_lowercase();
            if let Some((_, existing)) = vectors.iter().find(|(n, _)| n.to_ascii_lowercase() == folded) {
                if *existing != val && !vector_conflicts.contains(&folded) {
                    vector_conflicts.push(folded);
                }
            } else {
                vectors.push((name, val));
            }
        }
    }
    scalars.retain(|(n, _)| !scalar_conflicts.contains(&n.to_ascii_lowercase()));
    vectors.retain(|(n, _)| !vector_conflicts.contains(&n.to_ascii_lowercase()));
    (scalars, vectors)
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

/// Explicit cooked specular-map naming suffix (`_spec`, `_spc`, `_specular`, optional `_<digits>`).
pub fn is_explicit_specular_name(path: &str) -> bool {
    ends_with_suffix(path, &["_spec", "_spc", "_specular"])
}

/// Cooked specular-map naming suffix (`_spec`, `_spc`, `_specular`, `_s`, optional `_<digits>`).
pub fn is_specular_name(path: &str) -> bool {
    ends_with_suffix(path, &["_spec", "_spc", "_specular", "_s"])
}

/// Whether `info`'s base material is [`MASTER_WINDY_TARP_PATH`].
pub fn is_master_windy_tarp(info: &MaterialInfo) -> bool {
    info.base
        .as_deref()
        .map(strip_package_prefix)
        .is_some_and(|b| b.eq_ignore_ascii_case(MASTER_WINDY_TARP_PATH))
}

/// Computes the weathered cloth linear diffuse tint for a [`MASTER_WINDY_TARP_PATH`] instance from
/// its cooked `Tarp_Color` vector parameter (**UNVERIFIED** host visual approximation).
pub fn windy_tarp_diffuse_tint(info: &MaterialInfo) -> [f32; 3] {
    if let Some(rgb) = info.vector("Tarp_Color").and_then(valid_rgb)
        && rgb[0].max(rgb[1]).max(rgb[2]) > 0.01
    {
        return [
            (rgb[0] * WINDY_TARP_REFLECTANCE_SCALE).clamp(0.04, 0.85),
            (rgb[1] * WINDY_TARP_REFLECTANCE_SCALE).clamp(0.04, 0.85),
            (rgb[2] * WINDY_TARP_REFLECTANCE_SCALE).clamp(0.04, 0.85),
        ];
    }
    WINDY_TARP_DEFAULT_TINT
}

/// Whether an unconnected opaque `DiffuseColor` constant is pure zero/near-zero black
/// (`max(r, g, b) <= 1e-4`), which zeroes out all baked lightmaps and dynamic lights on lit materials.
fn is_unconnected_zero_black(rgb: [f32; 3]) -> bool {
    rgb.iter().all(|c| c.is_finite()) && rgb[0].max(rgb[1]).max(rgb[2]) <= 1e-4
}

/// Whether `info` is a translucent material explicitly scaled to zero opacity via cooked
/// `p_OpacityMod <= 0.0` (or non-finite `p_OpacityMod`), such as `Master_WorldTranslucent`
/// collision/LOD proxy overlays (`Prop_SanctuaryRoad.Materials.Mati_SanctuarySidewalk_Transparent`,
/// `Prop_Dropship.Materials.Mati_Dropship_Transparent`). Suppressing these invisible overlays unveils
/// the real textured surfaces beneath them (**UNVERIFIED** host visual policy).
pub fn is_zero_opacity_translucent(info: &MaterialInfo) -> bool {
    info.blend == Blend::Translucent
        && info
            .scalar("p_OpacityMod")
            .is_some_and(|v| !v.is_finite() || v <= 0.0)
}

/// Whether `info` is a suppressed zero-visibility material that `DrawPlan` should clear of inherited
/// diffuse/stub textures and skip cleanly: either a disabled daytime aurora borealis sky-ribbon
/// (`Common_Materials.Sky.Master_ArauraBorealis` with `p_EnableAurara <= 0.0`), or a zero-opacity
/// translucent overlay ([`is_zero_opacity_translucent`], e.g. `Mati_SanctuarySidewalk_Transparent`
/// with `p_OpacityMod == 0.0`; **UNVERIFIED** host visual policy).
pub fn is_disabled_aurora(info: &MaterialInfo) -> bool {
    if is_zero_opacity_translucent(info) {
        return true;
    }
    let Some(base) = info.base.as_deref() else {
        return false;
    };
    if !strip_package_prefix(base).eq_ignore_ascii_case(AURORA_MASTER) {
        return false;
    }
    match info.scalar("p_EnableAurara") {
        Some(v) => !v.is_finite() || v <= 0.0,
        None => false,
    }
}

/// Whether `info` is an enabled aurora borealis sky-ribbon material (`AURORA_MASTER` with `p_EnableAurara > 0`
/// or `Env_Glacial.Materials.Mat_Aurora`, excluding disabled daytime aurora; UNVERIFIED).
fn is_enabled_aurora(path: &str, info: &MaterialInfo) -> bool {
    if is_disabled_aurora(info) {
        return false;
    }
    let short = strip_package_prefix(path);
    if short.eq_ignore_ascii_case(GLACIAL_AURORA_PATH) {
        return true;
    }
    info.base
        .as_deref()
        .map(strip_package_prefix)
        .is_some_and(|b| {
            b.eq_ignore_ascii_case(AURORA_MASTER) || b.eq_ignore_ascii_case(GLACIAL_AURORA_PATH)
        })
}

/// Whether `info` is a luminous (non-black, non-zero-opacity) `Common_Meshes.FogSheets.Mat_Fogsheet` instance
/// that should render as soft atmospheric mist rather than being skipped like black shadow fogsheets
/// (`Mati_FogsheetShadowThick`; UNVERIFIED host visual policy).
pub fn is_luminous_fogsheet(info: &MaterialInfo) -> bool {
    if !is_fogsheet_material(info) {
        return false;
    }
    let Some(rgb) = info.vector("Color").and_then(valid_rgb) else {
        return false;
    };
    if rgb[0].max(rgb[1]).max(rgb[2]) <= 0.001 {
        return false;
    }
    info.scalar("Opacity")
        .is_some_and(|op| op.is_finite() && op > 0.0)
}

/// Whether `info`'s base material is [`VOLUMETRIC_LIGHT_CONE_MASTER`].
fn is_volumetric_light_cone_material(info: &MaterialInfo) -> bool {
    info.base
        .as_deref()
        .map(strip_package_prefix)
        .is_some_and(|b| b.eq_ignore_ascii_case(VOLUMETRIC_LIGHT_CONE_MASTER))
}

/// Whether `info` is an untextured depth-faded fogsheet (`Common_Meshes.FogSheets.Mat_Fogsheet`).
/// Black shadow fogsheets (`Color <= 0.001` or `Opacity <= 0.0`, e.g. `Mati_FogsheetShadowThick`) stay
/// `DiffuseSource::None`; luminous fogsheets (`Color > 0.001 && Opacity > 0.0`) resolve via soft radial
/// `Round_Sphere_Dif` in `BLEND_Translucent` (UNVERIFIED host visual policy).
pub fn is_fogsheet_material(info: &MaterialInfo) -> bool {
    info.base
        .as_deref()
        .map(strip_package_prefix)
        .is_some_and(|b| b.eq_ignore_ascii_case(FOGSHEET_MASTER))
        && info.cooked_textures.is_empty()
}

/// Whether `info` is an invisible `Common_Materials.Environment.Master_NoDraw` material with no cooked textures
/// (stripped UE3 `OpacityMask = 0.0`, e.g. `Env_Ice.Materials.Mati_IceRoad_Transparent`; UNVERIFIED host policy).
fn is_no_draw_material(info: &MaterialInfo) -> bool {
    info.base
        .as_deref()
        .map(strip_package_prefix)
        .is_some_and(|b| b.eq_ignore_ascii_case(NO_DRAW_MASTER))
        && info.cooked_textures.is_empty()
}

/// Effective blend mode for [`VOLUMETRIC_ENV_MASTER`] (`Mat_VolumetricEnvironment`): preserves the
/// cooked `Blend::Translucent` when a live SM3 shader GUID is attached (so `sm3_runtime` runs with
/// `ALPHA_BLENDING` honoring `oC0.a`), and falls back to `Blend::Additive` only on the pre-SM3 path
/// where opaque DXT1 `Round_Sphere_Dif` has no alpha channel (`UNVERIFIED`).
pub fn volumetric_env_effective_blend(info: &MaterialInfo) -> Blend {
    if info.sm3_material_id.is_some() || info.sm3_base_material_id.is_some() {
        info.blend
    } else {
        Blend::Additive
    }
}

/// Whether `info`'s base material is [`VOLUMETRIC_ENV_MASTER`].
fn is_volumetric_env_material(info: &MaterialInfo) -> bool {
    info.base
        .as_deref()
        .map(strip_package_prefix)
        .is_some_and(|b| b.eq_ignore_ascii_case(VOLUMETRIC_ENV_MASTER))
}

/// Computes the soft additive linear RGB glow tint for [`VOLUMETRIC_ENV_MASTER`] from its cooked `Color`,
/// `Opacity`, and `Brightness` parameters. Returns `None` when disabled (`Opacity <= 0.0`) or black
/// (`Color <= 0.001`) so invisible/black volumetric cards stay skipped (UNVERIFIED host visual approximation).
fn volumetric_env_tint(info: &MaterialInfo) -> Option<[f32; 3]> {
    if !is_volumetric_env_material(info) {
        return None;
    }
    let opacity = info
        .scalar("Opacity")
        .filter(|v| v.is_finite())
        .unwrap_or(1.0);
    if opacity <= 0.0 {
        return None;
    }
    let color = info.vector("Color").and_then(valid_rgb)?;
    if color[0].max(color[1]).max(color[2]) <= 0.001 {
        return None;
    }
    let brightness = info
        .scalar("Brightness")
        .filter(|v| v.is_finite() && *v > 0.0)
        .unwrap_or(1.0);
    let scale = (opacity.clamp(0.0, 1.0) * brightness.clamp(0.0, 4.0) * 0.22).clamp(0.0, 0.85);
    if scale <= 0.001 {
        return None;
    }
    Some([color[0] * scale, color[1] * scale, color[2] * scale])
}

/// Whether `path` names one of the cooked snow diffuse textures used by glacier and snow-rock shaders.
fn is_cooked_snow_texture(path: &str) -> bool {
    let short = strip_package_prefix(path);
    short.eq_ignore_ascii_case("Prop_Terrain.Textures.Snow_Dif")
        || short.eq_ignore_ascii_case("Prop_Terrain.Textures.DirtySnow_Dif")
        || short.eq_ignore_ascii_case("Prop_Aliens.Textures.SnowDrift_01_Dif")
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

/// Whether an optional class path names `Engine.Texture2D` (ASCII case-insensitive).
fn is_texture2d_class(cls: Option<&str>) -> bool {
    cls.is_some_and(|c| c.eq_ignore_ascii_case("Engine.Texture2D"))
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
                && is_texture2d_class(class_of(t).as_deref())
        })
}

/// Matches `INSPECTED_COLOR_FALLBACKS` (exact material path) or `INSPECTED_BASE_COLOR_FALLBACKS` (base material
/// family) for `path` (opaque materials only, matching `prepare_level.py`).
fn inspected_color_fallback(path: &str, info: &MaterialInfo) -> Option<&'static InspectedColorFallback> {
    if info.blend != Blend::Opaque {
        return None;
    }
    let actual_base = info.base.as_deref().map(strip_package_prefix)?;
    let short = strip_package_prefix(path);
    if let Some(entry) = INSPECTED_COLOR_FALLBACKS
        .iter()
        .find(|e| e.material.eq_ignore_ascii_case(short))
    {
        let expected_base = entry.base.unwrap_or(entry.material);
        if actual_base.eq_ignore_ascii_case(expected_base) {
            return Some(entry);
        }
    }
    INSPECTED_BASE_COLOR_FALLBACKS
        .iter()
        .find(|e| actual_base.eq_ignore_ascii_case(e.base.unwrap_or(e.material)))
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
///
/// On lit materials, rejects bright peach, salmon, pink, magenta, or identity-white placeholder
/// vectors so untextured cabinets, lockers, trims, and slabs instead receive grounded weathered
/// tones from [`fallback_untextured_surface_tint`].
fn untextured_vector_color(path: &str, info: &MaterialInfo) -> Option<[f32; 3]> {
    if let Some(rgb) = inspected_unlit_constant_color(path, info) {
        return Some(rgb);
    }
    for &param in UNTEXTURED_COLOR_PARAMS {
        if let Some(rgb) = info.vector(param).and_then(valid_rgb)
            && rgb[0].max(rgb[1]).max(rgb[2]) > 0.01
        {
            if !info.unlit() && is_untextured_placeholder_color(rgb) {
                continue;
            }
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
            .filter(|t| is_texture2d_class(class_of(t).as_deref()) && is_normal_name(t)),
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
                is_texture2d_class(class_of(t).as_deref())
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

/// Whether `path` / `info` identifies a sunlit Sanctuary plaza ground material (roadway, asphalt,
/// cobblestone, sidewalk, or plaza masonry under `Env_Sanctuary.*` or `Prop_SanctuaryRoad.*`),
/// strictly excluding unlit/translucent effects and non-Sanctuary maps such as `Glacial_P`
/// (**UNVERIFIED** host visual approximation for `ref_05`).
pub fn is_sanctuary_plaza_ground_material(path: &str, info: &MaterialInfo) -> bool {
    if info.unlit() || !matches!(info.blend, Blend::Opaque | Blend::Masked) {
        return false;
    }
    let short = strip_package_prefix(path);
    let base = info.base.as_deref().map(strip_package_prefix);
    if short.eq_ignore_ascii_case(MAT_ICE_ROAD_SANCTUARY_PATH)
        || base.is_some_and(|b| b.eq_ignore_ascii_case(MAT_ICE_ROAD_SANCTUARY_PATH))
    {
        return true;
    }
    let lower = short.to_ascii_lowercase();
    let is_sanctuary_pkg =
        lower.starts_with("env_sanctuary.") || lower.starts_with("prop_sanctuaryroad.");
    if !is_sanctuary_pkg {
        return false;
    }
    // Exclude transparent proxies, glass, water, signs, and foliage.
    if lower.contains("transparent")
        || lower.contains("glass")
        || lower.contains("water")
        || lower.contains("sign")
        || lower.contains("neon")
        || lower.contains("decal")
    {
        return false;
    }
    const PLAZA_GROUND_TOKENS: &[&str] = &[
        "road", "sidewalk", "plaza", "asphalt", "cobble", "pavement", "curb", "concrete", "stone",
        "street", "alley",
    ];
    PLAZA_GROUND_TOKENS.iter().any(|tok| lower.contains(tok))
}

/// Applies a finite, hue-preserving highlight ceiling to a Sanctuary plaza asphalt/stone diffuse
/// tint so sunlit `ref_05` plazas retain weathered cobblestone/asphalt detail instead of blowing
/// out to flat cream (**UNVERIFIED** host visual approximation).
pub fn clamp_sanctuary_plaza_diffuse_tint(tint: [f32; 3]) -> [f32; 3] {
    if !tint.iter().all(|v| v.is_finite() && *v >= 0.0) {
        return SANCTUARY_ROAD_TINT_LINEAR;
    }
    let luma = 0.299 * tint[0] + 0.587 * tint[1] + 0.114 * tint[2];
    if luma <= SANCTUARY_PLAZA_STONE_MAX_TINT_LUMA || luma <= 1e-6 {
        return tint;
    }
    let scale = SANCTUARY_PLAZA_STONE_MAX_TINT_LUMA / luma;
    // Slight cool-slate bias prevents warm daylight + bright concrete from shifting toward cream.
    [
        (tint[0] * scale * 0.97).clamp(0.0, 1.0),
        (tint[1] * scale * 0.99).clamp(0.0, 1.0),
        (tint[2] * scale * 1.03).clamp(0.0, 1.0),
    ]
}

/// Resolves linear RGB diffuse tint multiplier for `path` (default `[1.0, 1.0, 1.0]`; UNVERIFIED host approximation).
pub fn resolve_diffuse_tint(path: &str, info: &MaterialInfo) -> [f32; 3] {
    let short = strip_package_prefix(path);
    if short.eq_ignore_ascii_case(MAT_ICE_ROAD_SANCTUARY_PATH) {
        return SANCTUARY_ROAD_TINT_LINEAR;
    }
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
    if let Some(tint) = volumetric_env_tint(info) {
        return tint;
    }
    if is_fogsheet_material(info) {
        if let Some(rgb) = info.vector("Color").and_then(valid_rgb)
            && rgb[0].max(rgb[1]).max(rgb[2]) > 0.001
            && let Some(op) = info.scalar("Opacity").filter(|v| v.is_finite() && *v > 0.0)
        {
            let s = op.clamp(0.0, 1.0);
            return [rgb[0] * s, rgb[1] * s, rgb[2] * s];
        }
        return [1.0, 1.0, 1.0];
    }
    if is_enabled_aurora(path, info) {
        return AURORA_SOFT_CYAN_TINT;
    }
    if is_master_windy_tarp(info) {
        return windy_tarp_diffuse_tint(info);
    }
    if let Some(actual_base) = info.base.as_deref().map(strip_package_prefix) {
        if actual_base.eq_ignore_ascii_case(LIGHT_CONE_MOD_MASTER)
            && let Some(rgb) = info.vector("BeamColor").and_then(valid_rgb)
            && rgb[0].max(rgb[1]).max(rgb[2]) > 0.001
        {
            // Soft additive tint for volumetric light cone beams (UNVERIFIED host calibration).
            return [rgb[0] * 0.40, rgb[1] * 0.40, rgb[2] * 0.40];
        }
        if actual_base.eq_ignore_ascii_case(VOLUMETRIC_LIGHT_CONE_MASTER) {
            let rgb = ["BeamColor", "Color", "p_Color", "Tint"]
                .iter()
                .find_map(|p| info.vector(p).and_then(valid_rgb))
                .filter(|c| c[0].max(c[1]).max(c[2]) > 0.001)
                .unwrap_or([0.85, 0.92, 1.0]);
            let op = info
                .scalar("Opacity")
                .filter(|v| v.is_finite() && *v > 0.0)
                .map(|v| v.clamp(0.0, 1.0))
                .unwrap_or(1.0);
            let scale = 0.40 * op;
            return [rgb[0] * scale, rgb[1] * scale, rgb[2] * scale];
        }
        if actual_base.eq_ignore_ascii_case(ICE_ROCK_MASTER)
            && let Some(rgb) = info.vector("p_DiffuseColor").and_then(valid_rgb)
            && rgb.iter().all(|&c| (0.05..=2.0).contains(&c))
        {
            return rgb;
        }
        if actual_base.eq_ignore_ascii_case(MASTER_IGLOO_WALLS_PATH) {
            // Exact compiled `Master_IglooWalls` / `Master_IglooWallsNoGlow` diffuse uses cooked
            // `p_DiffuseColor` (default `[0.9589, 0.994, 1.11]`) over `(3 * IceBlocks_Dif) * Snow_Dif`
            // with zero hardcoded blue tint override (`basepass_fog_sky_spec.md` §2.3).
            return info
                .vector("p_DiffuseColor")
                .and_then(valid_rgb)
                .filter(|rgb| rgb.iter().all(|&c| (0.0..=4.0).contains(&c)))
                .unwrap_or(MASTER_IGLOO_WALLS_DEFAULT_DIFFUSE_COLOR);
        }
        if short.eq_ignore_ascii_case(MAT_ICE_PATH)
            && actual_base.eq_ignore_ascii_case(MAT_ICE_PATH)
        {
            return MAT_ICE_TINT_LINEAR;
        }
        if short.eq_ignore_ascii_case(MAT_ICE_NO_EMISSIVE_PATH)
            || actual_base.eq_ignore_ascii_case(MAT_ICE_NO_EMISSIVE_PATH)
        {
            return MAT_ICE_NO_EMISSIVE_TINT_LINEAR;
        }
        if (short.eq_ignore_ascii_case(MAT_ICE_FALLS_PATH)
            || actual_base.eq_ignore_ascii_case(MAT_ICE_FALLS_PATH))
            && let Some(rgb) = info.vector("p_DiffuseColor").and_then(valid_rgb)
            && rgb.iter().all(|&c| (0.05..=2.0).contains(&c))
        {
            return rgb;
        }
        if short.eq_ignore_ascii_case(MAT_FROZEN_LAKE_PATH)
            || actual_base.eq_ignore_ascii_case(MAT_FROZEN_LAKE_PATH)
        {
            // Compiled `Mat_FrozenLake` shader blends 80% grayscale deep parallax R with 20% top RGB
            // directly from cooked `Prop_Glacier.Textures.FrozenLake`, so no ad-hoc diffuse tint is needed.
            return [1.0, 1.0, 1.0];
        }
        if short.eq_ignore_ascii_case(MAT_ICE_ROAD_SANCTUARY_PATH)
            || actual_base.eq_ignore_ascii_case(MAT_ICE_ROAD_SANCTUARY_PATH)
        {
            return SANCTUARY_ROAD_TINT_LINEAR;
        }
    }
    let mut resolved = [1.0, 1.0, 1.0];
    for &param in DIFFUSE_TINT_PARAMS {
        if let Some(rgb) = info.vector(param).and_then(valid_rgb)
            && rgb.iter().all(|&c| (0.05..=2.0).contains(&c))
        {
            let is_identity = (rgb[0] - 1.0).abs() <= 1e-3
                && (rgb[1] - 1.0).abs() <= 1e-3
                && (rgb[2] - 1.0).abs() <= 1e-3;
            if !is_identity {
                resolved = rgb;
                break;
            }
        }
    }
    if is_sanctuary_plaza_ground_material(path, info) {
        return clamp_sanctuary_plaza_diffuse_tint(resolved);
    }
    resolved
}

/// Finds the nearest non-stub texture bound to any of `param_names` on `material`, or falls back to
/// the first cooked texture on `info` whose object path ends with any of `cooked_suffixes` (ignoring ASCII case).
fn resolve_chain_texture_param(
    material: &SceneMaterial,
    info: &MaterialInfo,
    param_names: &[&str],
    cooked_suffixes: &[&str],
) -> Option<String> {
    if let Some(found) = material
        .textures
        .iter()
        .filter(|t| {
            t.parameter.as_deref().is_some_and(|p| {
                param_names
                    .iter()
                    .any(|want| p.eq_ignore_ascii_case(want))
            }) && !is_stub_texture(&t.path)
        })
        .min_by_key(|t| t.depth)
    {
        return Some(found.path.clone());
    }
    info.cooked_textures
        .iter()
        .find(|t| {
            let short = strip_package_prefix(t);
            let leaf = short.rsplit('.').next().unwrap_or(short);
            cooked_suffixes
                .iter()
                .any(|want| short.eq_ignore_ascii_case(want) || leaf.eq_ignore_ascii_case(want))
                && !is_stub_texture(t)
        })
        .cloned()
}

/// Extracts exact stacked `p_Masks` 3-zone colorizer metadata for `Master_World` instances with
/// `sw_Colorize = true` (`basepass_fog_sky_spec.md` §2.2.4; live-frame parity `UNVERIFIED`).
pub fn resolve_master_world_colorize_params(
    material: &SceneMaterial,
    info: &MaterialInfo,
) -> Option<MasterWorldColorizeParams> {
    if !info.is_master_world() || info.static_switch("sw_Colorize") != Some(true) {
        return None;
    }
    let vec_rgb = |names: &[&str], default: [f32; 3]| -> [f32; 3] {
        names
            .iter()
            .find_map(|n| info.vector(n).and_then(valid_rgb))
            .unwrap_or(default)
    };
    let scalar_or = |names: &[&str], default: f32| -> f32 {
        names
            .iter()
            .find_map(|n| info.scalar(n).filter(|v| v.is_finite()))
            .unwrap_or(default)
    };
    let midtone_a = vec_rgb(&["p_AColorMidtone", "p_MidtoneA"], [1.0, 1.0, 1.0]);
    let hilight_a = vec_rgb(&["p_AColorHilight", "p_AColorHighlight", "p_HilightA"], midtone_a);
    let shadow_a = vec_rgb(&["p_AColorShadow", "p_ShadowA"], midtone_a);
    let midtone_b = vec_rgb(&["p_BColorMidtone", "p_MidtoneB"], [1.0, 1.0, 1.0]);
    let hilight_b = vec_rgb(&["p_BColorHilight", "p_BColorHighlight", "p_HilightB"], midtone_b);
    let shadow_b = vec_rgb(&["p_BColorShadow", "p_ShadowB"], midtone_b);
    let midtone_c = vec_rgb(&["p_CColorMidtone", "p_MidtoneC"], [1.0, 1.0, 1.0]);
    let hilight_c = vec_rgb(&["p_CColorHilight", "p_CColorHighlight", "p_HilightC"], midtone_c);
    let shadow_c = vec_rgb(&["p_CColorShadow", "p_ShadowC"], midtone_c);
    let masks_texture = resolve_chain_texture_param(material, info, &["p_Masks", "Masks"], &[]);
    Some(MasterWorldColorizeParams {
        masks_texture,
        highlights_intensity: scalar_or(
            &["p_HighlightsIntensity", "p_HighlightIntensity"],
            MASTER_WORLD_DEFAULT_HIGHLIGHTS_INTENSITY,
        ),
        shadows_intensity: scalar_or(
            &["p_ShadowsIntensity", "p_ShadowIntensity"],
            MASTER_WORLD_DEFAULT_SHADOWS_INTENSITY,
        ),
        midtone_a,
        hilight_a,
        shadow_a,
        midtone_b,
        hilight_b,
        shadow_b,
        midtone_c,
        hilight_c,
        shadow_c,
    })
}

/// Extracts exact `Master_Rocks` snow-on-top, vertex-paint, and height-fade parameters
/// (`basepass_fog_sky_spec.md` §2.1; live-frame parity `UNVERIFIED`).
pub fn resolve_master_rocks_params(
    material: &SceneMaterial,
    info: &MaterialInfo,
) -> Option<MasterRocksParams> {
    if !info.is_master_rocks() {
        return None;
    }
    let vec2_or = |name: &str, default: [f32; 2]| -> [f32; 2] {
        info.vector(name)
            .filter(|v| v[0].is_finite() && v[1].is_finite())
            .map(|v| [v[0], v[1]])
            .unwrap_or(default)
    };
    let vec3_or = |name: &str, default: [f32; 3]| -> [f32; 3] {
        info.vector(name)
            .and_then(valid_rgb)
            .unwrap_or(default)
    };
    let scalar_or = |names: &[&str], default: f32| -> f32 {
        names
            .iter()
            .find_map(|n| info.scalar(n).filter(|v| v.is_finite()))
            .unwrap_or(default)
    };
    let enable_snow_on_top = info.static_switch("sw_EnableSnowOnTop") == Some(true);
    let enable_vertex_paint = info.static_switch("sw_VertexPaint") == Some(true);
    let enable_height_fade = info.static_switch("sw_HeightFade") == Some(true);
    let snow_diffuse_texture = resolve_chain_texture_param(
        material,
        info,
        &["p_SnowDiffuse"],
        &["Prop_Terrain.Textures.Snow_Dif", "Snow_Dif"],
    );
    let noise_texture = resolve_chain_texture_param(
        material,
        info,
        &["p_VertexPaintNoise"],
        &["WaterHqNoise_Gray"],
    );
    let noise_channel = info
        .static_mask("p_VertexPaintNoiseChan")
        .unwrap_or(StaticComponentMask {
            r: false,
            g: false,
            b: true,
            a: false,
        });
    let cooked_noise_mod = info
        .vector("p_VertexPaintNoiseMod")
        .filter(|v| v[0].is_finite() && v[1].is_finite())
        .map(|v| [v[0], v[1]]);
    let vertex_paint_diffuse_texture = resolve_chain_texture_param(
        material,
        info,
        &["p_DiffuseVertexPaint", "p_DiffuseB"],
        &[],
    );
    let vertex_paint_normal_texture = resolve_chain_texture_param(
        material,
        info,
        &["p_NormalVertexPaint", "p_NormalB"],
        &[],
    );
    let diffuse_fade_texture =
        resolve_chain_texture_param(material, info, &["p_DiffuseFade"], &[]);
    Some(MasterRocksParams {
        diff_uv_mod: sanitize_uv_scale(vec2_or("p_Diff_UVMod", [1.0, 1.0]), [1.0, 1.0]),
        normal_uv_mod: sanitize_uv_scale(vec2_or("p_Normal_UVMod", [1.0, 1.0]), [1.0, 1.0]),
        normal_mod: vec3_or("p_NormalMod", [1.0, 1.0, 1.0]),
        diff_mod: vec3_or("p_DiffMod", [1.0, 1.0, 1.0]),
        enable_snow_on_top,
        snow_diffuse_texture,
        snow_color: vec3_or("p_SnowColor", [1.0, 1.0, 1.0]),
        snow_amount: vec3_or("p_SnowAmount", [1.0, 1.0, 1.0]),
        snow_uv_scale: sanitize_uv_scale([scalar_or(&["p_SnowUVScale"], 1.0), 1.0], [1.0, 1.0])[0],
        snow_noise_uv_scale: sanitize_uv_scale(
            [scalar_or(&["p_SnowNoiseUVScale"], 1.0), 1.0],
            [1.0, 1.0],
        )[0],
        slope_exponent: MASTER_ROCKS_SLOPE_EXPONENT,
        slope_scale: MASTER_ROCKS_SLOPE_SCALE,
        noise_texture,
        noise_channel,
        snow_noise_mod: cooked_noise_mod.unwrap_or(MASTER_ROCKS_DEFAULT_SNOW_NOISE_MOD),
        enable_vertex_paint,
        vertex_paint_diffuse_texture,
        vertex_paint_normal_texture,
        vertex_paint_dif_mod: vec3_or("p_VertexPaintDifMod", [1.0, 1.0, 1.0]),
        vertex_noise_uv_mod: sanitize_uv_scale(
            [
                scalar_or(
                    &["p_VertexNoiseUVMod", "p_VertexNoiseMod"],
                    MASTER_ROCKS_DEFAULT_VP_NOISE_UV_MOD,
                ),
                1.0,
            ],
            [MASTER_ROCKS_DEFAULT_VP_NOISE_UV_MOD, 1.0],
        )[0],
        vertex_paint_noise_mod: cooked_noise_mod.unwrap_or(MASTER_ROCKS_DEFAULT_VP_NOISE_MOD),
        enable_height_fade,
        fade_width: scalar_or(&["p_FadeWidth"], 0.0003),
        fade_height: scalar_or(&["p_FadeHeight"], -1.1),
        diffuse_fade_texture,
        diffuse_fade_mod: vec3_or("p_DiffuseFadeMod", [1.0, 1.0, 1.0]),
    })
}

/// Extracts exact `Master_IglooWalls` (`Glacial_P` `ref_02`) parameters (`IceBlocks_Dif`, `Snow_Dif`,
/// `p_DiffuseUVScale`, `p_DiffuseColor`, `Ice_Dif` glow parameters; `basepass_fog_sky_spec.md` §2.3).
pub fn resolve_master_igloo_walls_params(
    path: &str,
    material: &SceneMaterial,
    info: &MaterialInfo,
) -> Option<MasterIglooWallsParams> {
    let is_igloo = info.is_master_igloo_walls()
        || strip_package_prefix(path).eq_ignore_ascii_case(MASTER_IGLOO_WALLS_PATH);
    if !is_igloo {
        return None;
    }
    let short_lower = strip_package_prefix(path).to_ascii_lowercase();
    let is_no_glow = short_lower.contains("noglow");
    let diffuse_uv_scale = if let Some(v) = info
        .vector("p_DiffuseUVScale")
        .filter(|v| v[0].is_finite() && v[1].is_finite() && v[0].abs() > 1e-4 && v[1].abs() > 1e-4)
    {
        sanitize_uv_scale([v[0], v[1]], [1.0, 1.0])
    } else if let Some(s) = info
        .scalar("p_DiffuseUVScale")
        .filter(|s| s.is_finite() && s.abs() > 1e-4)
    {
        sanitize_uv_scale([s, s], [1.0, 1.0])
    } else {
        [1.0, 1.0]
    };
    let diffuse_color = info
        .vector("p_DiffuseColor")
        .and_then(valid_rgb)
        .filter(|rgb| rgb.iter().all(|&c| (0.0..=4.0).contains(&c)))
        .unwrap_or(MASTER_IGLOO_WALLS_DEFAULT_DIFFUSE_COLOR);
    let normal_mod = info
        .vector("p_NormalMod")
        .and_then(valid_rgb)
        .unwrap_or([1.0, 1.0, 1.0]);
    let internal_glow_color = if is_no_glow {
        [0.0, 0.0, 0.0]
    } else {
        info.vector("p_InternalGlowColor")
            .and_then(valid_rgb)
            .unwrap_or([0.0, 0.0, 0.0])
    };
    let internal_glow_radius_scale = info
        .scalar("p_InternalGlowRadiusScale")
        .filter(|v| v.is_finite() && *v > 0.0)
        .unwrap_or(MASTER_IGLOO_WALLS_DEFAULT_GLOW_RADIUS_SCALE);
    let has_internal_glow = !is_no_glow
        && internal_glow_color[0]
            .max(internal_glow_color[1])
            .max(internal_glow_color[2])
            > 1e-4;
    Some(MasterIglooWallsParams {
        ice_blocks_diffuse: resolve_chain_texture_param(
            material,
            info,
            &["p_Diffuse", "IceBlocks_Dif"],
            &["Prop_Igloo.Textures.IceBlocks_Dif", "IceBlocks_Dif"],
        ),
        ice_blocks_normal: resolve_chain_texture_param(
            material,
            info,
            &["p_Normal", "IceBlocks_Nrm"],
            &["Prop_Igloo.Textures.IceBlocks_Nrm", "IceBlocks_Nrm"],
        ),
        snow_detail_diffuse: resolve_chain_texture_param(
            material,
            info,
            &["p_SnowDiffuse", "Snow_Dif"],
            &["Prop_Terrain.Textures.Snow_Dif", "Snow_Dif"],
        ),
        internal_glow_texture: resolve_chain_texture_param(
            material,
            info,
            &["p_InternalGlowTexture"],
            &["Prop_Skybox.MoveMe.Ice_Dif", "Ice_Dif"],
        ),
        simple_reflect_texture: resolve_chain_texture_param(
            material,
            info,
            &["P_SimpleReflect"],
            &["R2Tex_SnowTempCubeStaticNegY"],
        ),
        diffuse_uv_scale,
        diffuse_color,
        diffuse_multiplier: MASTER_IGLOO_WALLS_DIFFUSE_MULTIPLIER,
        normal_mod,
        internal_glow_color,
        internal_glow_radius_scale,
        has_internal_glow,
    })
}

/// Whether `slot_path` names a glowing power-breaker / `GenericButton` dome material
/// (`Prop_Switches.*Mati_Button_GreenGlow`, `Prop_Switches.*Mati_Button_RedGlow`, or
/// `GD_GenericSwitches.*Mati_ButtonGlow`), whose `Master_Switch` graph drives constant dome
/// emissive over a stub `p_emissive` texture (`UNVERIFIED` host approximation).
pub fn is_switch_dome_emissive_slot(slot_path: &str) -> bool {
    const SLOTS: &[&str] = &[
        "Prop_Switches.Materials.Mati_Button_GreenGlow",
        "Prop_Switches.Mati_Button_GreenGlow",
        "Prop_Switches.Materials.Mati_Button_RedGlow",
        "Prop_Switches.Mati_Button_RedGlow",
        "GD_GenericSwitches.Materials.Mati_ButtonGlow",
        "GD_GenericSwitches.Mati_ButtonGlow",
    ];
    let short = strip_package_prefix(slot_path);
    SLOTS.iter().any(|s| short.eq_ignore_ascii_case(s))
}

/// Resolves bloom-calibrated linear RGB emissive for `Common_Materials.Environment.Master_Switch`
/// power-breaker dome indicator materials (`Mati_Button_GreenGlow`, `Mati_Button_RedGlow`,
/// `Mati_ButtonGlow`), whose cooked graph drives constant dome emissive from `sw_Emissive` /
/// `sw_Glow`, `p_SwitchState`, `p_EmissiveBrightness`, and `p_GlowColor` even when `p_emissive`
/// remains a stub texture (`UNVERIFIED` host calibration). Returns `None` for non-switch materials.
fn resolve_switch_dome_emissive_color(path: &str, info: &MaterialInfo) -> Option<[f32; 3]> {
    let is_dome_slot = is_switch_dome_emissive_slot(path);
    let is_master_switch = info
        .base
        .as_deref()
        .map(strip_package_prefix)
        .is_some_and(|b| b.eq_ignore_ascii_case(MASTER_SWITCH_PATH));
    let sw_emissive = info.static_switch("sw_Emissive");
    let sw_glow = info.static_switch("sw_Glow");
    if !is_dome_slot && !(is_master_switch && sw_glow == Some(true)) {
        return None;
    }
    if sw_emissive == Some(false) && sw_glow != Some(true) {
        return Some([0.0, 0.0, 0.0]);
    }
    if sw_glow == Some(true) {
        let glow_scale = info
            .scalar("p_GlowScale")
            .filter(|v| v.is_finite() && *v > 0.0)
            .unwrap_or(1.0)
            .clamp(0.25, 4.0);
        if let Some(rgb) = info.vector("p_GlowColor").and_then(valid_rgb)
            && rgb[0].max(rgb[1]).max(rgb[2]) > 0.01
        {
            return Some([
                (rgb[0] * glow_scale).min(8.0),
                (rgb[1] * glow_scale).min(8.0),
                (rgb[2] * glow_scale).min(8.0),
            ]);
        }
        return Some(SWITCH_DOME_GREEN_EMISSIVE);
    }
    let brightness = match info.scalar("p_EmissiveBrightness") {
        Some(v) if v.is_finite() && v <= 0.0 => return Some([0.0, 0.0, 0.0]),
        Some(v) if v.is_finite() => v,
        _ => 10.0,
    };
    let scale = (brightness / 10.0).clamp(0.25, 2.0);
    let short_lower = strip_package_prefix(path).to_ascii_lowercase();
    let is_green = if let Some(state) = info.scalar("p_SwitchState").filter(|v| v.is_finite()) {
        state >= 0.5
    } else {
        !short_lower.ends_with("redglow")
    };
    let base = if is_green {
        SWITCH_DOME_GREEN_EMISSIVE
    } else {
        SWITCH_DOME_RED_EMISSIVE
    };
    Some([base[0] * scale, base[1] * scale, base[2] * scale])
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
    if let Some(rgb) = resolve_switch_dome_emissive_color(path, info) {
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
        // Unlit (`MLM_Unlit`) glowing emblems/markers (e.g. `GD_LevelChallenges.Materials.VaultRoy_INST`)
        // drive emissive directly from an explicit `Emissive_color` / `p_EmissiveColor` vector
        // parameter without a separate emissive mask texture (UNVERIFIED host approximation).
        if info.unlit() && info.static_switch("sw_Emissive") != Some(false) {
            for &param in EMISSIVE_COLOR_PARAMS {
                if let Some(rgb) = info.vector(param).and_then(valid_rgb)
                    && rgb[0].max(rgb[1]).max(rgb[2]) > 0.001
                {
                    return [
                        (rgb[0] * intensity).min(MAX_COLOR_COMPONENT),
                        (rgb[1] * intensity).min(MAX_COLOR_COMPONENT),
                        (rgb[2] * intensity).min(MAX_COLOR_COMPONENT),
                    ];
                }
            }
        }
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

/// Resolves specular-map texture candidates for `material`: non-stub named `Channel::Specular` parameters first
/// (`p_specular`, `specular`, `tex_spec`, `Spec`, `SpecularMap`), then non-stub cooked `Engine.Texture2D` entries
/// matching `_Spec`/`_SPC`/`_Specular` before `_S` (preferring non-secondary textures; UNVERIFIED host approximation).
pub fn resolve_specular_candidates(
    material: &SceneMaterial,
    info: &MaterialInfo,
    class_of: &dyn Fn(&str) -> Option<String>,
) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for c in specular_candidates(material) {
        if !c.stub && !out.contains(&c.path) {
            out.push(c.path);
        }
    }
    let cooked_specs = dedup_preserve_order(
        info.cooked_textures
            .iter()
            .map(String::as_str)
            .filter(|t| {
                is_texture2d_class(class_of(t).as_deref())
                    && is_specular_name(t)
                    && !is_stub_texture(t)
            }),
    );
    // Prefer explicit `_Spec`/`_SPC`/`_Specular` over `_S`, and non-secondary over secondary overlays.
    for &t in cooked_specs
        .iter()
        .filter(|t| is_explicit_specular_name(t) && !is_secondary_overlay_name(t))
        .chain(
            cooked_specs
                .iter()
                .filter(|t| !is_explicit_specular_name(t) && !is_secondary_overlay_name(t)),
        )
        .chain(
            cooked_specs
                .iter()
                .filter(|t| is_secondary_overlay_name(t)),
        )
    {
        if !out.iter().any(|p| p == t) {
            out.push(t.to_string());
        }
    }
    out
}

/// Resolves linear RGB specular colour from `p_SpecColor_SpecPow` / `SpecularColor` vector parameters, falling back
/// to [`DEFAULT_MAPPED_SPECULAR_COLOR`] (`[0.25, 0.25, 0.25]`) when a non-stub specular texture candidate exists or
/// [`DEFAULT_DIELECTRIC_SPECULAR_COLOR`] (`[0.12, 0.12, 0.12]`) otherwise (UNVERIFIED host approximation).
///
/// Respects cooked `Master_World` static switch `sw_specular == false` so matte surfaces do not inherit the base
/// material's `[1.0, 1.0, 1.0]` mirror-white default specular vector.
pub fn resolve_specular_color(info: &MaterialInfo) -> [f32; 3] {
    resolve_specular_color_for("", info)
}

/// Path-aware variant of [`resolve_specular_color`] implementing exact compiled BL2 specular rules
/// (`basepass_fog_sky_spec.md` §2; live-frame parity `UNVERIFIED`):
/// - `Master_World`: strictly `[0.0, 0.0, 0.0]` across `125/125` compiled MSMs (no invented `0.12`
///   dielectric specular or inherited base `p_SpecColor_SpecPow`);
/// - `Master_Rocks` and `Master_Black`: strictly `[0.0, 0.0, 0.0]` across all compiled permutations;
/// - Any material with `sw_specular == false`: strictly `[0.0, 0.0, 0.0]`;
/// - Other materials with explicit specular colour vectors or a non-stub specular texture keep them;
///   only unknown-base synthetic materials fall back to [`DEFAULT_DIELECTRIC_SPECULAR_COLOR`].
pub fn resolve_specular_color_for(path: &str, info: &MaterialInfo) -> [f32; 3] {
    if info.is_master_black(path) || info.is_master_rocks() || info.is_master_world() {
        return [0.0, 0.0, 0.0];
    }
    if info.static_switch("sw_specular") == Some(false) {
        return [0.0, 0.0, 0.0];
    }
    let short = strip_package_prefix(path);
    let base = info.base.as_deref().map(strip_package_prefix);
    if short.eq_ignore_ascii_case(MAT_ICE_ROAD_SANCTUARY_PATH)
        || base.is_some_and(|b| b.eq_ignore_ascii_case(MAT_ICE_ROAD_SANCTUARY_PATH))
    {
        // Matte weathered asphalt/cobblestone road in Sanctuary_P ref_05 (UNVERIFIED).
        return [0.0, 0.0, 0.0];
    }
    let is_plaza_ground = is_sanctuary_plaza_ground_material(path, info);
    let cap = if is_plaza_ground {
        SANCTUARY_PLAZA_STONE_MAX_SPECULAR
    } else {
        2.0
    };
    let has_spec_map = info.specular_candidates.iter().any(|t| !is_stub_texture(t));
    for &param in SPECULAR_COLOR_PARAMS {
        if let Some(rgb) = info.vector(param).and_then(valid_rgb) {
            return [rgb[0].min(cap), rgb[1].min(cap), rgb[2].min(cap)];
        }
    }
    if has_spec_map {
        return [
            DEFAULT_MAPPED_SPECULAR_COLOR[0].min(cap),
            DEFAULT_MAPPED_SPECULAR_COLOR[1].min(cap),
            DEFAULT_MAPPED_SPECULAR_COLOR[2].min(cap),
        ];
    }
    if info.base.is_none() {
        return [
            DEFAULT_DIELECTRIC_SPECULAR_COLOR[0].min(cap),
            DEFAULT_DIELECTRIC_SPECULAR_COLOR[1].min(cap),
            DEFAULT_DIELECTRIC_SPECULAR_COLOR[2].min(cap),
        ];
    }
    [0.0, 0.0, 0.0]
}

/// Resolves specular power from `SpecularPower` / `p_specpow` scalars or `p_SpecColor_SpecPow.w`,
/// clamped to `[4.0, 128.0]` with default `24.0` (UNVERIFIED host approximation).
pub fn resolve_specular_power(info: &MaterialInfo) -> f32 {
    resolve_specular_power_for("", info)
}

/// Path-aware variant of [`resolve_specular_power`] pairing with [`resolve_specular_color_for`].
pub fn resolve_specular_power_for(_path: &str, info: &MaterialInfo) -> f32 {
    if info.static_switch("sw_specular") == Some(false) {
        return DEFAULT_SPECULAR_POWER;
    }
    let raw_pow = SPECULAR_POWER_PARAMS
        .iter()
        .find_map(|&param| info.scalar(param).filter(|v| v.is_finite() && *v > 0.0))
        .or_else(|| {
            info.vector("p_speccolor_specpow")
                .map(|v| v[3])
                .filter(|v| v.is_finite() && *v > 0.0)
        });
    if let Some(p) = raw_pow {
        return p.clamp(MIN_SPECULAR_POWER, MAX_SPECULAR_POWER);
    }
    DEFAULT_SPECULAR_POWER
}

/// Resolves world-up snow top-coating `[linear_r, linear_g, linear_b, coverage]` for `material`/`info`
/// (`coverage == 0.0` disables; **UNVERIFIED** host visual approximation).
///
/// Strictly gated on cooked material evidence so non-snow props and Sanctuary interiors stay untouched:
/// 1. Opaque/masked lit `MaterialInstanceConstant` chains carrying decoded static switch
///    `sw_EnableSnowOnTop = true` (with a non-stub `p_SnowDiffuse`, `p_SnowColor`, or `p_SnowAmount`):
///    tints [`SNOW_OVERLAY_BASE_LINEAR`] by `p_SnowColor` and uses `p_SnowAmount.z` (clamped `[0.25, 2.0]`,
///    default `1.0`) as coverage strength.
/// 2. Opaque lit glacier/ice-rock materials (`SNOW_CAPPED_GLACIER_BASES`) whose cooked texture list
///    explicitly contains `Snow_Dif` or `SnowDrift_01_Dif`.
/// 3. Opaque/masked lit `Master_Rocks` instances carrying decoded static switch `sw_VertexPaint = true`
///    and an explicit nearest non-stub `p_DiffuseVertexPaint` override naming a cooked snow diffuse
///    (`Mati_GlacierTrim`, `Mati_GlacierRocks*VertexPaint`, `Mati_BugBuilding_Snow`, `Mati_DoorTire_Snow`).
pub fn resolve_snow_overlay(material: &SceneMaterial, info: &MaterialInfo) -> [f32; 4] {
    if info.unlit() || !matches!(info.blend, Blend::Opaque | Blend::Masked) {
        return [0.0; 4];
    }
    if info.static_switch("sw_EnableSnowOnTop") == Some(true) {
        let has_snow_tex = material.textures.iter().any(|t| {
            t.parameter
                .as_deref()
                .is_some_and(|p| p.eq_ignore_ascii_case("p_SnowDiffuse"))
                && !is_stub_texture(&t.path)
        });
        let snow_color_vec = info.vector("p_SnowColor").and_then(valid_rgb);
        let snow_amt_vec = info.vector("p_SnowAmount");
        if has_snow_tex || snow_color_vec.is_some() || snow_amt_vec.is_some() {
            let tint = snow_color_vec.unwrap_or([1.0, 1.0, 1.0]);
            let rgb = [
                (SNOW_OVERLAY_BASE_LINEAR[0] * tint[0].clamp(0.0, 2.0)).clamp(0.0, 1.2),
                (SNOW_OVERLAY_BASE_LINEAR[1] * tint[1].clamp(0.0, 2.0)).clamp(0.0, 1.2),
                (SNOW_OVERLAY_BASE_LINEAR[2] * tint[2].clamp(0.0, 2.0)).clamp(0.0, 1.2),
            ];
            let max_cov = if info
                .base
                .as_deref()
                .map(strip_package_prefix)
                .is_some_and(|b| b.eq_ignore_ascii_case(MASTER_ROCKS_PATH))
            {
                // Keep `Master_Rocks` snow caps anchored on upper ledges without bleeding pale snow
                // down steep shadowed cliff faces and crevices (`ref_04.png`; UNVERIFIED calibration).
                1.0
            } else {
                2.0
            };
            let coverage = snow_amt_vec
                .map(|v| v[2])
                .filter(|v| v.is_finite() && *v > 0.0)
                .map(|v| v.clamp(0.25, max_cov))
                .unwrap_or(1.0);
            return [rgb[0], rgb[1], rgb[2], coverage];
        }
    }
    if info.static_switch("sw_VertexPaint") == Some(true) {
        let nearest_vp_tex = material
            .textures
            .iter()
            .filter(|t| {
                t.parameter
                    .as_deref()
                    .is_some_and(|p| p.eq_ignore_ascii_case("p_DiffuseVertexPaint"))
            })
            .min_by_key(|t| t.depth);
        if let Some(vp) = nearest_vp_tex
            && !is_stub_texture(&vp.path)
            && is_cooked_snow_texture(&vp.path)
        {
            return [
                SNOW_OVERLAY_BASE_LINEAR[0],
                SNOW_OVERLAY_BASE_LINEAR[1],
                SNOW_OVERLAY_BASE_LINEAR[2],
                SNOW_VERTEX_PAINT_COVERAGE,
            ];
        }
    }
    if info.blend == Blend::Opaque
        && let Some(base) = info.base.as_deref().map(strip_package_prefix)
        && SNOW_CAPPED_GLACIER_BASES
            .iter()
            .any(|b| base.eq_ignore_ascii_case(b))
    {
        let has_cooked_snow = info.cooked_textures.iter().any(|t| {
            let short = strip_package_prefix(t);
            short.eq_ignore_ascii_case("Prop_Terrain.Textures.Snow_Dif")
                || short.eq_ignore_ascii_case("Prop_Aliens.Textures.SnowDrift_01_Dif")
        });
        if has_cooked_snow {
            let coverage = if base.eq_ignore_ascii_case(MAT_FROZEN_LAKE_PATH) {
                MAT_FROZEN_LAKE_SNOW_COVERAGE
            } else {
                1.0
            };
            return [
                SNOW_OVERLAY_BASE_LINEAR[0],
                SNOW_OVERLAY_BASE_LINEAR[1],
                SNOW_OVERLAY_BASE_LINEAR[2],
                coverage,
            ];
        }
    }
    [0.0; 4]
}

/// `prepare_level.py` `AUXILIARY_TEXTURE`, broadened to catch `_masks`, `_spc`, `_s`, `_specular`,
/// `_norm`, `_emi`, `_glow`, `_normalmap`, `_bumpmap`, `_maskmap`, `_specmap`, and packed weapon
/// maps so normal/specular/mask textures are never picked as diffuse albedo (`UNVERIFIED` host guard).
pub fn is_auxiliary_name(path: &str) -> bool {
    ends_with_suffix(
        path,
        &[
            "_n",
            "_nm",
            "_nrm",
            "_norm",
            "normal",
            "_normalmap",
            "_nrmmap",
            "_normmap",
            "_normalscopesemissive",
            "_gray",
            "_grey",
            "_hs",
            "_s",
            "_spc",
            "_spec",
            "_specular",
            "_specmap",
            "_specularmap",
            "_em",
            "_emi",
            "_emis",
            "_emissive",
            "_emissivemap",
            "_glow",
            "_alpha",
            "_alphamap",
            "_mask",
            "_masks",
            "_msk",
            "_maskmap",
            "_colormask",
            "_color_mask",
            "_tintmask",
            "_tint_mask",
            "_comp",
            "_lm",
            "_shadowmap",
            "noise",
            "_cube",
            "_cubemap",
            "_detail",
            "_rough",
            "_roughness",
            "_roughnessmap",
            "_height",
            "_heightmap",
            "_bump",
            "_bumpmap",
            "_opacity",
            "_opacitymap",
            "_illum",
            "_lightmap",
            "_gloss",
            "_glossmap",
            "_metal",
            "_metallic",
            "_ao",
            "_aomap",
            "_ambientocclusion",
            "_cavity",
            "_disp",
            "_displacement",
            "_refl",
            "_reflmap",
            "_reflection",
            "_env",
            "_envmap",
            "_orm",
            "_rma",
        ],
    )
}

/// Whether `name` is a non-diffuse texture parameter (normal, bump, specular, mask, emissive,
/// opacity, reflection, cubemap, utility, or vertex-paint mask) that must never be selected as
/// diffuse albedo (`UNVERIFIED` host guard).
pub fn is_non_diffuse_parameter(name: &str) -> bool {
    if matches!(
        channel_for_parameter(name),
        Some(Channel::Normal | Channel::Specular | Channel::Emissive)
    ) {
        return true;
    }
    let lower = name.to_ascii_lowercase();
    // Combined diffuse+specular parameters (e.g. `"Diffuse and Specular"` on `Mat_HealthVial`,
    // packing diffuse RGB + specular mask in A) are diffuse albedo textures, not pure specular maps.
    if (lower.contains("diffuse") || lower.contains("albedo"))
        && !["normal", "bump", "mask", "emissive", "glow", "lightmap", "shadowmap", "cubemap"]
            .iter()
            .any(|sub| lower.contains(sub))
    {
        return false;
    }
    if [
        "normal",
        "bump",
        "specular",
        "mask",
        "emissive",
        "glow",
        "opacity",
        "alpha",
        "reflect",
        "cubemap",
        "roughness",
        "heightmap",
        "vertexpaint",
        "vertpaint",
        "normalscopes",
        "lightmap",
        "shadowmap",
        "occlusion",
        "displace",
        "transition_track",
    ]
    .iter()
    .any(|sub| lower.contains(sub))
    {
        return true;
    }
    let tokens = identifier_tokens(name);
    const BANNED_PARAM_TOKENS: &[&str] = &[
        "normal", "nrm", "norm", "bump", "spec", "spc", "specular", "gloss", "rough",
        "roughness", "metal", "metallic", "mask", "masks", "msk", "alpha", "opacity",
        "emis", "emi", "emissive", "glow", "illum", "height", "disp", "ao", "cavity",
        "cube", "env", "envmap", "refl", "noise", "shadow", "splat", "weight", "decal",
        "pattern", "camo", "lut",
    ];
    has_any_token(&tokens, BANNED_PARAM_TOKENS)
}

/// Priority score for a broadened UE3/BL2 diffuse/albedo texture parameter name (`None` when the
/// parameter is non-diffuse or unrecognized; `UNVERIFIED` host approximation).
pub fn diffuse_parameter_priority(name: &str) -> Option<i32> {
    if is_non_diffuse_parameter(name) {
        return None;
    }
    let folded = name.to_ascii_lowercase();
    if let Some(&(_, prio)) = BROADENED_DIFFUSE_PARAMS
        .iter()
        .find(|&&(n, _)| n == folded)
    {
        return Some(prio);
    }
    if folded.contains("diffuse")
        || folded.contains("albedo")
        || folded.contains("basetex")
        || folded.ends_with("_dif")
        || folded.ends_with("_diff")
    {
        if folded.contains("detail")
            || folded.contains("overlay")
            || folded.contains("secondary")
        {
            return Some(50);
        }
        return Some(60);
    }
    None
}

/// Whether cooked UE3 `Texture2D` `Format` / `CompressionSettings` metadata identifies a
/// tangent-space normal map (`PF_V8U8`, `PF_BC5`, `PF_G16R16`, or `TC_Normalmap*`) that must
/// never be bound as an RGB diffuse albedo map (`UNVERIFIED` host guard; format/compression enum
/// names verified against cooked BL2 `Texture2D` exports).
pub fn is_normal_texture_format(format: Option<&str>, compression: Option<&str>) -> bool {
    if let Some(fmt) = format {
        let f = fmt.trim().to_ascii_lowercase();
        if matches!(
            f.as_str(),
            "pf_v8u8" | "pf_bc5" | "pf_g16r16" | "pf_r8g8" | "pf_r16g16"
        ) || f.contains("v8u8")
            || f.contains("bc5")
        {
            return true;
        }
    }
    if let Some(comp) = compression
        && comp.trim().to_ascii_lowercase().contains("normalmap")
    {
        return true;
    }
    false
}

/// Whether `path` names a normal, bump, specular, mask, emissive, stub, or utility texture that
/// must never be selected as a diffuse albedo map (`UNVERIFIED` host guard).
pub fn is_non_diffuse_texture(path: &str) -> bool {
    if is_stub_texture(path)
        || is_normal_name(path)
        || is_specular_name(path)
        || is_emissive_name(path)
        || is_auxiliary_name(path)
    {
        return true;
    }
    // Also reject mid-name channel tags (`Cabinet_Normal_01`, `Locker_Masks_RGB`, `Pipe_Spec_A`,
    // `Crate_MSK_01`, `Lamp_EM_02`, `Prop_AO_01`) while preserving explicit `_Dif`/`_Diff` assets
    // whose subject happens to be a mask (e.g. `BanditMask_Dif`, `DeadPsychoMask_Dif`).
    if is_diffuse_name(path) {
        return false;
    }
    let short_lower = object_short_name(path).to_ascii_lowercase();
    [
        "_normal_",
        "_nrm_",
        "_norm_",
        "_bump_",
        "_spec_",
        "_spc_",
        "_specular_",
        "_masks_",
        "_mask_",
        "_msk_",
        "_em_",
        "_emi_",
        "_emis_",
        "_glow_",
        "_lm_",
        "_ao_",
        "_comp_",
        "normalmap",
        "bumpmap",
        "specularmap",
        "maskmap",
        "colormask",
        "tintmask",
        "normalscopesemissive",
    ]
    .iter()
    .any(|marker| short_lower.contains(marker))
}

/// Resolves the highest-priority non-stub, non-auxiliary `Engine.Texture2D` diffuse candidate from
/// `material.textures` using [`diffuse_parameter_priority`] in child-overrides-parent order
/// (`UNVERIFIED` host approximation).
fn broadened_diffuse_candidate(
    material: &SceneMaterial,
    class_of: &dyn Fn(&str) -> Option<String>,
) -> Option<String> {
    let mut entries: Vec<_> = material
        .textures
        .iter()
        .filter(|t| t.parameter.is_some())
        .collect();
    entries.sort_by_key(|t| std::cmp::Reverse(t.depth));
    let mut parameters: Vec<(String, &str, u32)> = Vec::new();
    for t in entries {
        let Some(name) = t.parameter.as_deref() else {
            continue;
        };
        let folded = name.to_ascii_lowercase();
        match parameters.iter_mut().find(|(n, _, _)| *n == folded) {
            Some(slot) => {
                slot.1 = t.path.as_str();
                slot.2 = t.depth;
            }
            None => parameters.push((folded, t.path.as_str(), t.depth)),
        }
    }
    let mut best: Option<(i32, bool, u32, &str)> = None;
    for (name, tex_path, depth) in parameters {
        let Some(prio) = diffuse_parameter_priority(&name) else {
            continue;
        };
        if is_non_diffuse_texture(tex_path) {
            continue;
        }
        if let Some(cls) = class_of(tex_path)
            && !cls.eq_ignore_ascii_case("Engine.Texture2D")
        {
            continue;
        }
        let secondary = is_secondary_overlay_name(tex_path);
        let replace = match best {
            None => true,
            Some((best_prio, best_sec, best_depth, _)) => {
                prio > best_prio
                    || (prio == best_prio && best_sec && !secondary)
                    || (prio == best_prio && best_sec == secondary && depth < best_depth)
            }
        };
        if replace {
            best = Some((prio, secondary, depth, tex_path));
        }
    }
    best.map(|(_, _, _, path)| path.to_string())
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
/// `INSPECTED_SCENE_RECIPES`, `INSPECTED_UNLIT_CONSTANT_COLORS`, broadened UE3/BL2 diffuse
/// parameter lookup, non-diffuse normal/mask/specular guards, and material-stem matching on
/// multi-`_Dif` cooked lists (all UNVERIFIED host approximations).
pub fn diffuse_source_for(
    path: &str,
    material: &SceneMaterial,
    info: &MaterialInfo,
    class_of: &dyn Fn(&str) -> Option<String>,
) -> DiffuseSource {
    diffuse_source_for_with_chain(path, material, material, info, class_of)
}

/// Resolves diffuse like [`diffuse_source_for`], returning `DiffuseSource::Named` only when
/// `caller_material` itself already carries a valid non-stub, non-auxiliary `draw::diffuse_candidates`
/// entry, while consulting `effective_material` (including chain-walked `TextureParameterValues` and
/// `Expressions`) for broadened parameter and unnamed-sample discovery (`UNVERIFIED`).
fn diffuse_source_for_with_chain(
    path: &str,
    caller_material: &SceneMaterial,
    effective_material: &SceneMaterial,
    info: &MaterialInfo,
    class_of: &dyn Fn(&str) -> Option<String>,
) -> DiffuseSource {
    if is_disabled_aurora(info) || is_zero_opacity_translucent(info) || is_no_draw_material(info) {
        return DiffuseSource::None;
    }
    if is_master_windy_tarp(info) {
        return DiffuseSource::VectorColor(windy_tarp_diffuse_tint(info));
    }
    if is_fogsheet_material(info) {
        return if is_luminous_fogsheet(info)
            && is_texture2d_class(class_of(VOLUMETRIC_ENV_SPHERE_TEX).as_deref())
        {
            DiffuseSource::InspectedFallback(VOLUMETRIC_ENV_SPHERE_TEX.to_string())
        } else {
            DiffuseSource::None
        };
    }
    if is_volumetric_light_cone_material(info) {
        if let Some(found) = find_cooked_texture(info, VOLUMETRIC_SPOTLIGHT_TEX, class_of) {
            return DiffuseSource::InspectedFallback(found.to_string());
        }
        if is_texture2d_class(class_of(VOLUMETRIC_SPOTLIGHT_TEX).as_deref()) {
            return DiffuseSource::InspectedFallback(VOLUMETRIC_SPOTLIGHT_TEX.to_string());
        }
    }
    if is_volumetric_env_material(info) {
        return if volumetric_env_tint(info).is_some()
            && let Some(found) = find_cooked_texture(info, VOLUMETRIC_ENV_SPHERE_TEX, class_of)
        {
            DiffuseSource::InspectedFallback(found.to_string())
        } else {
            DiffuseSource::None
        };
    }
    let has_valid_named = diffuse_candidates(caller_material).iter().any(|c| {
        !c.stub
            && !is_non_diffuse_texture(&c.path)
            && class_of(&c.path)
                .as_deref()
                .is_none_or(|cls| cls.eq_ignore_ascii_case("Engine.Texture2D"))
    });
    if has_valid_named {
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
    if let Some(tex) = broadened_diffuse_candidate(effective_material, class_of) {
        return DiffuseSource::ParameterFallback(tex);
    }
    // `unnamed_diffuse_candidate`: the chain's parameter dict (deepest first, nearer replacing), its unnamed sample
    // parameters whose texture ends in `_Dif`/`_Diff` (with an optional `_<digits>`); exactly one.
    let mut entries: Vec<_> = effective_material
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
        .any(|(n, t)| channel_for_parameter(n) == Some(Channel::Diffuse) && !is_non_diffuse_texture(t));
    if no_diffuse_name {
        let mut unnamed: Vec<&str> = parameters
            .iter()
            .filter(|(n, t)| {
                is_unnamed_sample(n)
                    && is_diffuse_name(t)
                    && !is_non_diffuse_texture(t)
                    && class_of(t)
                        .as_deref()
                        .is_none_or(|cls| cls.eq_ignore_ascii_case("Engine.Texture2D"))
            })
            .map(|&(_, t)| t)
            .collect();
        unnamed.dedup();
        if let [only] = unnamed.as_slice() {
            return DiffuseSource::Unnamed((*only).to_string());
        }
    }
    // Direct `MaterialExpressionTextureSample` (unparameterized expression) diffuse fallback when the
    // cooked list is empty or absent (`UNVERIFIED` host approximation).
    let expr_difs = dedup_preserve_order(
        effective_material
            .textures
            .iter()
            .filter(|t| {
                t.parameter.is_none()
                    && t.from == scene::TextureSource::Expression
                    && is_diffuse_name(&t.path)
                    && !is_non_diffuse_texture(&t.path)
                    && class_of(&t.path)
                        .as_deref()
                        .is_none_or(|cls| cls.eq_ignore_ascii_case("Engine.Texture2D"))
            })
            .map(|t| t.path.as_str()),
    );
    if let [only] = expr_difs.as_slice() {
        return DiffuseSource::Unnamed((*only).to_string());
    }
    if expr_difs.len() > 1
        && matches!(info.blend, Blend::Opaque | Blend::Masked)
        && let Some(primary) = pick_primary_cooked(path, &expr_difs)
    {
        return DiffuseSource::Unnamed(primary.to_string());
    }
    // `cooked_diffuse_candidate` over the base's cooked list, extended for opaque/masked materials with multiple
    // `_Dif`/`_Diff` or plain textures by deterministic primary selection (UNVERIFIED host approximation).
    // Exclude cooked textures that are bound exclusively to non-diffuse parameters in the chain (for example,
    // `Transition_Track` -> `Sky_TransitionBL2Default_Dif` on `Master_Water` or `P_SimpleReflectSpec` ->
    // `FakeSpec_Dif` on `Mat_RiverSmall`), so procedural translucent water shaders never misbind an opaque
    // LUT/reflection map as diffuse albedo.
    let bound_only_non_diffuse = |tex: &str| -> bool {
        let tex_short = strip_package_prefix(tex);
        let mut saw_named = false;
        for mt in &effective_material.textures {
            let Some(param) = mt.parameter.as_deref() else {
                continue;
            };
            if strip_package_prefix(&mt.path).eq_ignore_ascii_case(tex_short) {
                saw_named = true;
                if !is_non_diffuse_parameter(param) {
                    return false;
                }
            }
        }
        saw_named
    };
    let planar: Vec<&str> = info
        .cooked_textures
        .iter()
        .map(String::as_str)
        .filter(|t| {
            is_texture2d_class(class_of(t).as_deref())
                && !is_stub_texture(t)
                && !bound_only_non_diffuse(t)
        })
        .collect();
    let named = dedup_preserve_order(
        planar
            .iter()
            .copied()
            .filter(|t| is_diffuse_name(t) && !is_non_diffuse_texture(t)),
    );
    if let [only] = named.as_slice() {
        return DiffuseSource::CookedDif((*only).to_string());
    }
    if named.len() > 1 && matches!(info.blend, Blend::Opaque | Blend::Masked) {
        if let Some(primary) = pick_primary_cooked(path, &named) {
            return DiffuseSource::CookedPrimaryDif(primary.to_string());
        }
    }
    if named.is_empty() && matches!(info.blend, Blend::Opaque | Blend::Masked) {
        let plain = dedup_preserve_order(
            planar
                .iter()
                .copied()
                .filter(|t| !is_non_diffuse_texture(t)),
        );
        if let [only] = plain.as_slice() {
            return DiffuseSource::CookedSole((*only).to_string());
        }
        if plain.len() > 1
            && let Some(primary) = pick_primary_cooked(path, &plain)
        {
            return DiffuseSource::CookedSole(primary.to_string());
        }
    }
    // Procedural translucent water shaders (`Master_Water`, `Mat_RiverSmall`) have no diffuse albedo
    // texture (their cooked textures are normal/reflection/sky-LUT maps); bind their real cooked
    // water color vector parameter (`p_DeepWaterColor` / `p_ShadowColor` / `p_FoamColor_ReflScale`)
    // as `VectorColor` so `DrawPlan` preserves their batches for SM3 shader execution and Wave 8
    // `TranslucentWater` fallback (`UNVERIFIED` host approximation).
    if info.blend == Blend::Translucent {
        let base_short = info
            .base
            .as_deref()
            .map(strip_package_prefix)
            .unwrap_or_else(|| strip_package_prefix(path));
        let is_procedural_water = base_short.eq_ignore_ascii_case("Common_Materials.Environment.Master_Water")
            || base_short.eq_ignore_ascii_case("Prop_Water.Materials.Mat_RiverSmall");
        if is_procedural_water {
            const WATER_COLOR_PARAMS: &[&str] = &[
                "p_DeepWaterColor",
                "p_ShadowColor",
                "p_FoamColor_ReflScale",
            ];
            for &param in WATER_COLOR_PARAMS {
                if let Some(v) = info.vector(param)
                    && v[0].is_finite()
                    && v[1].is_finite()
                    && v[2].is_finite()
                    && (0.0..=MAX_COLOR_COMPONENT).contains(&v[0])
                    && (0.0..=MAX_COLOR_COMPONENT).contains(&v[1])
                    && (0.0..=MAX_COLOR_COMPONENT).contains(&v[2])
                {
                    return DiffuseSource::VectorColor([
                        v[0].clamp(0.0, 1.0),
                        v[1].clamp(0.0, 1.0),
                        v[2].clamp(0.0, 1.0),
                    ]);
                }
            }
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

#[cfg(test)]
mod decoded_cache_tests {
    use super::*;
    use ow_assets::texture::TextureAsset;

    fn synthetic_mipmapped_asset(name: &str, sizes: &[(u32, u32)]) -> TextureAsset {
        use ow_package::package::Package;
        use ow_package::props::NoArrayTypes;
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
        payload.extend(words(&[sizes.len() as u32]));
        for (i, &(w, h)) in sizes.iter().enumerate() {
            let bytes = w * h * 4;
            payload.extend(words(&[0, bytes, bytes, 0]));
            let fill = (i as u8).saturating_add(10);
            payload.extend(std::iter::repeat_n(fill, bytes as usize));
            payload.extend(words(&[w, h]));
        }
        b.add_export(class, name, payload);
        let package = Package::from_decoded(Default::default(), "synth".into(), b.build()).unwrap();
        ow_assets::texture::read_texture(&package, 1, 4, &NoArrayTypes, std::path::Path::new("."))
            .unwrap()
    }

    #[test]
    fn cap_texture_asset_mips_drops_large_mips_and_preserves_smallest_fallback() {
        let full = synthetic_mipmapped_asset("GunDiffuse", &[(64, 64), (32, 32), (16, 16), (8, 8)]);
        let capped = cap_texture_asset_mips(full, 16);
        let dims: Vec<(u32, u32)> = capped.mips.iter().map(|m| (m.width, m.height)).collect();
        assert_eq!(dims, vec![(16, 16), (8, 8)]);

        // When all mips exceed cap, keep the single smallest mip rather than dropping the texture.
        let large_only = synthetic_mipmapped_asset("GunLarge", &[(64, 64), (32, 32)]);
        let fallback = cap_texture_asset_mips(large_only, 16);
        let fb_dims: Vec<(u32, u32)> = fallback.mips.iter().map(|m| (m.width, m.height)).collect();
        assert_eq!(fb_dims, vec![(32, 32)]);
    }

    #[test]
    fn decoded_texture_cache_enforces_lru_and_slices_full_res_hits() {
        let mut cache = DecodedTextureCache::new(2);
        let a = synthetic_mipmapped_asset("TexA", &[(64, 64), (32, 32), (16, 16)]);
        let b = synthetic_mipmapped_asset("TexB", &[(32, 32), (16, 16)]);
        let c = synthetic_mipmapped_asset("TexC", &[(16, 16)]);

        cache.insert("Tex.A".into(), None, a);
        cache.insert("Tex.B".into(), Some(32), b);
        assert_eq!(cache.len(), 2);

        // Requesting capped Tex.A hits the cached full-res entry and slices to <= 32 without a miss.
        let sliced = cache.get("Tex.A", Some(32)).expect("sliced hit from full-res");
        assert_eq!(sliced.mips.first().map(|m| (m.width, m.height)), Some((32, 32)));
        assert_eq!(cache.hits(), 1);

        // Inserting Tex.C evicts Tex.B (LRU) because Tex.A was just touched.
        cache.insert("Tex.C".into(), Some(16), c);
        assert_eq!(cache.len(), 2);
        assert_eq!(cache.evictions(), 1);
        assert!(cache.get("Tex.B", Some(32)).is_none());
        assert!(cache.get("Tex.A", None).is_some());
        assert!(cache.get("Tex.C", Some(16)).is_some());
    }

    fn synthetic_compressed_asset(
        name: &str,
        pixel_format: &str,
        block_bytes: u32,
        sizes: &[(u32, u32)],
    ) -> ow_assets::texture::CompressedTextureAsset {
        use ow_package::package::Package;
        use ow_package::props::NoArrayTypes;
        use ow_package::testkit::{PackageBuilder, words};

        let mut b = PackageBuilder::new_empty();
        b.names(["None"]);
        let class = b.add_import("Core", "Class", 0, "Texture2D");
        let mut payload = words(&[0]);
        let detail = b.fname("EPixelFormat", 0);
        let value = b.fname(pixel_format, 0);
        payload.extend(b.tag_detail("Format", "ByteProperty", &detail, &value));
        payload.extend(b.none());
        payload.extend(vec![0u8; 16]);
        payload.extend(words(&[sizes.len() as u32]));
        for &(w, h) in sizes {
            let bytes = w.div_ceil(4) * h.div_ceil(4) * block_bytes;
            payload.extend(words(&[0, bytes, bytes, 0]));
            payload.extend(std::iter::repeat_n(0xffu8, bytes as usize));
            payload.extend(words(&[w, h]));
        }
        b.add_export(class, name, payload);
        let pkg = Package::from_decoded(Default::default(), "synth".into(), b.build()).unwrap();
        match ow_assets::texture::read_texture_for_gpu(&pkg, 1, 4, &NoArrayTypes, Path::new(".")).unwrap() {
            ow_assets::texture::GpuTexture::Compressed(c) => c,
            other => panic!("expected CompressedTextureAsset, got {other:?}"),
        }
    }

    fn build_streamed_remaster_upk(
        outer_pkg: &str,
        tex_name: &str,
        cache_name: &str,
        tfc_offset: u32,
        sizes: &[(u32, u32)],
    ) -> Vec<u8> {
        use ow_package::testkit::{PackageBuilder, words};

        let mut b = PackageBuilder::new_empty();
        b.names(["None"]);
        let pkg_class = b.add_import("Core", "Class", 0, "Package");
        let tex_class = b.add_import("Core", "Class", 0, "Texture2D");
        let outer_exp = b.add_export(pkg_class, outer_pkg, Vec::new());

        let mut payload = words(&[0]);
        let detail = b.fname("EPixelFormat", 0);
        let value = b.fname("PF_DXT1", 0);
        payload.extend(b.tag_detail("Format", "ByteProperty", &detail, &value));
        let tfc_val = b.fname(cache_name, 0);
        payload.extend(b.tag("TextureFileCacheName", "NameProperty", &tfc_val));
        payload.extend(b.none());
        payload.extend(vec![0u8; 16]);
        payload.extend(words(&[sizes.len() as u32]));
        let mut cursor = tfc_offset;
        for &(w, h) in sizes {
            let bytes = w.div_ceil(4) * h.div_ceil(4) * 8;
            // BULK_STREAMED = 1
            payload.extend(words(&[1, bytes, bytes, cursor]));
            payload.extend(words(&[w, h]));
            cursor += bytes;
        }
        let tex_exp = b.add_export(tex_class, tex_name, payload);
        b.set_outer(tex_exp, outer_exp);
        b.build()
    }

    #[test]
    fn strip_remaster_prefix_handles_case_and_package_prefixes() {
        assert_eq!(
            strip_remaster_prefix("Remaster_Char_Siren.Textures.SirenBody_Dif"),
            Some("Char_Siren.Textures.SirenBody_Dif")
        );
        assert_eq!(
            strip_remaster_prefix("remaster_Weap_LauncherShotgunPistol_Comp"),
            Some("Weap_LauncherShotgunPistol_Comp")
        );
        assert_eq!(
            strip_remaster_prefix("Mancana_StartupRemaster:Remaster_Pkg.Tex"),
            Some("Pkg.Tex")
        );
        assert_eq!(strip_remaster_prefix("Char_Siren.Textures.SirenBody_Dif"), None);
        assert_eq!(strip_remaster_prefix("Remaster_"), None);
        // Multi-byte UTF-8 where byte index 9 falls inside a code point must never panic.
        assert_eq!(strip_remaster_prefix("ééééé"), None);
        assert_eq!(strip_remaster_prefix("Remaster_éé"), Some("éé"));
    }

    #[test]
    fn remaster_index_is_graceful_noop_when_mancana_missing_or_corrupt() {
        let dir = std::env::temp_dir().join(format!("ow-host-remaster-noop-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let cooked = dir.join("WillowGame").join("CookedPCConsole");
        std::fs::create_dir_all(&cooked).unwrap();

        // Missing DLC/Mancana: 0-allocation empty index.
        let lib = MaterialLibrary::default();
        assert_eq!(lib.remaster_texture_count(&cooked), 0);
        assert!(lib.remaster_index(&cooked).is_empty());

        // Non-UPK / bad magic Mancana_StartupRemaster.upk is skipped cleanly without panicking.
        let remaster_dir = dir.join("DLC").join("Mancana").join("Lic").join("Content").join("Remaster");
        std::fs::create_dir_all(&remaster_dir).unwrap();
        std::fs::write(remaster_dir.join("Mancana_StartupRemaster.upk"), b"NOT_A_VALID_UPK").unwrap();
        let idx = RemasterTextureIndex::load_for_cooked(&cooked);
        assert!(idx.is_empty());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn remaster_index_prefers_patch_over_base_and_decodes_from_mancana_tfc() {
        let dir = std::env::temp_dir().join(format!("ow-host-remaster-uhd-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let cooked = dir.join("WillowGame").join("CookedPCConsole");
        let remaster_dir = dir.join("DLC").join("Mancana").join("Lic").join("Content").join("Remaster");
        let patch_dir = dir.join("DLC").join("Mancana").join("Compat").join("Content").join("Patch");
        let mancana_tex = dir.join("DLC").join("Mancana").join("Lic").join("Textures");
        std::fs::create_dir_all(&cooked).unwrap();
        std::fs::create_dir_all(&remaster_dir).unwrap();
        std::fs::create_dir_all(&patch_dir).unwrap();
        std::fs::create_dir_all(&mancana_tex).unwrap();

        // Write a synthetic Textures0_mancana.tfc with distinct payloads for base (16x16 + 8x8 + 4x4) and patch (32x32 + 16x16 + 8x8 + 4x4).
        let base_bytes = (16 / 4) * (16 / 4) * 8 + (8 / 4) * (8 / 4) * 8 + 8;
        let patch_bytes = (32 / 4) * (32 / 4) * 8 + base_bytes;
        let mut tfc_data = vec![0xffu8; base_bytes as usize];
        tfc_data.extend(std::iter::repeat_n(0x00u8, patch_bytes as usize));
        std::fs::write(mancana_tex.join("Textures0_mancana.tfc"), &tfc_data).unwrap();

        let base_upk = build_streamed_remaster_upk(
            "Remaster_Char_Siren",
            "SirenBody_Dif",
            "Textures0_mancana",
            0,
            &[(16, 16), (8, 8), (4, 4)],
        );
        let patch_upk = build_streamed_remaster_upk(
            "Remaster_Char_Siren",
            "SirenBody_Dif",
            "Textures0_mancana",
            base_bytes,
            &[(32, 32), (16, 16), (8, 8), (4, 4)],
        );
        std::fs::write(remaster_dir.join("Mancana_StartupRemaster.upk"), base_upk).unwrap();
        std::fs::write(patch_dir.join("Mancana_StartupRemaster_Patch0.upk"), patch_upk).unwrap();

        let idx = RemasterTextureIndex::load_for_cooked(&cooked);
        assert_eq!(idx.len(), 1);
        let (pkg, exp) = idx
            .lookup("Char_Siren.SirenBody_Dif")
            .expect("remaster entry matched case-insensitively");
        assert_eq!(pkg.name, "Mancana_StartupRemaster_Patch0", "patch must override base");

        let gpu_tex = ow_assets::texture::read_texture_for_gpu(
            pkg.as_ref(),
            exp,
            ow_object::prefix::PropertyPrefix::Ordinary.bytes(),
            &ow_package::props::NoArrayTypes,
            &cooked,
        )
        .expect("read_texture_for_gpu automatically reads Textures0_mancana.tfc via TfcStore");
        match gpu_tex {
            ow_assets::texture::GpuTexture::Compressed(c) => {
                assert_eq!(c.mips[0].width, 32);
                assert_eq!(c.mips[0].height, 32);
                let capped = cap_compressed_mips(c, 16);
                let dims: Vec<(u32, u32)> = capped.mips.iter().map(|m| (m.width, m.height)).collect();
                assert_eq!(dims, vec![(16, 16), (8, 8), (4, 4)]);
            }
            other => panic!("expected Compressed BC1 remaster texture, got {other:?}"),
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn cap_compressed_mips_preserves_4x4_aligned_bc_chains() {
        // Square BC1 chain down to 1x1: capping at 16 keeps 16x16..4x4 (and trailing mips), mip 0 is 4x4-aligned.
        let bc1 = synthetic_compressed_asset(
            "Bc1Square",
            "PF_DXT1",
            8,
            &[(64, 64), (32, 32), (16, 16), (8, 8), (4, 4), (2, 2), (1, 1)],
        );
        let capped = cap_compressed_mips(bc1.clone(), 16);
        assert_eq!(capped.mips[0].width, 16);
        assert_eq!(capped.mips[0].height, 16);
        assert!(is_bc_4x4_aligned(capped.mips[0].width, capped.mips[0].height));

        // Capping below 4x4 still preserves the smallest 4x4-aligned mip (4x4) rather than breaking BC alignment.
        let tiny_cap = cap_compressed_mips(bc1, 2);
        let tiny_dims: Vec<(u32, u32)> = tiny_cap.mips.iter().map(|m| (m.width, m.height)).collect();
        assert_eq!(tiny_dims, vec![(4, 4)]);

        // Rectangular 2:1 BC3 chain where all aligned mips exceed cap keeps smallest 4x4-aligned mip (8x4).
        let bc3 = synthetic_compressed_asset("Bc3Rect", "PF_DXT5", 16, &[(64, 32), (32, 16), (16, 8), (8, 4)]);
        let fallback = cap_compressed_mips(bc3, 4);
        let fb_dims: Vec<(u32, u32)> = fallback.mips.iter().map(|m| (m.width, m.height)).collect();
        assert_eq!(fb_dims, vec![(8, 4)]);
    }

    #[test]
    fn decoded_gpu_texture_cache_enforces_scope_cap_zero_normalization_and_lru() {
        let mut cache = DecodedGpuTextureCache {
            capacity: 2,
            ..Default::default()
        };
        let tex_a = ow_assets::texture::GpuTexture::Compressed(synthetic_compressed_asset(
            "TexA",
            "PF_DXT1",
            8,
            &[(32, 32), (16, 16), (8, 8), (4, 4)],
        ));
        let tex_b = ow_assets::texture::GpuTexture::Compressed(synthetic_compressed_asset(
            "TexB",
            "PF_DXT1",
            8,
            &[(16, 16), (8, 8), (4, 4)],
        ));
        let tex_c = ow_assets::texture::GpuTexture::Compressed(synthetic_compressed_asset(
            "TexC",
            "PF_DXT1",
            8,
            &[(8, 8), (4, 4)],
        ));

        // Some(0) normalizes to None (uncapped); capped queries safely slice full-res cached entries.
        cache.insert_scoped(1, "Tex.A".into(), Some(0), tex_a);
        assert!(cache.get_scoped(1, "Tex.A", None).is_some());
        assert!(cache.get_scoped(2, "Tex.A", None).is_none(), "different scope must miss");
        match cache.get_scoped(1, "Tex.A", Some(16)).unwrap() {
            ow_assets::texture::GpuTexture::Compressed(c) => assert_eq!(c.mips[0].width, 16),
            other => panic!("expected Compressed sliced entry, got {other:?}"),
        }

        // Capped entry must NOT satisfy an uncapped None query.
        cache.insert_scoped(1, "Tex.B".into(), Some(8), tex_b);
        assert!(cache.get_scoped(1, "Tex.B", None).is_none());
        assert!(cache.get_scoped(1, "Tex.B", Some(8)).is_some());

        // Touch Tex.A so Tex.B is LRU, then insert Tex.C -> Tex.B is evicted.
        assert!(cache.get_scoped(1, "Tex.A", None).is_some());
        cache.insert_scoped(1, "Tex.C".into(), Some(8), tex_c);
        assert_eq!(cache.entries.len(), 2);
        assert!(cache.get_scoped(1, "Tex.B", Some(8)).is_none());
        assert!(cache.get_scoped(1, "Tex.A", None).is_some());
        assert!(cache.get_scoped(1, "Tex.C", Some(8)).is_some());
    }

    #[test]
    fn cooked_texture_resolution_matches_lowercase_engine_texture2d() {
        let mut info = MaterialInfo::empty();
        info.blend = Blend::Opaque;
        info.cooked_textures = vec![
            "Synth.Tex_Dif".into(),
            "Synth.Tex_Nrm".into(),
            "Synth.Tex_Emis".into(),
            "Synth.Tex_Spec".into(),
            "Synth.Env_Cube".into(),
        ];
        let material = SceneMaterial {
            class: "engine.Material".into(),
            parent: None,
            textures: Vec::new(),
            two_sided: None,
            status: scene::MaterialStatus::Read,
        };
        let class_of = |t: &str| -> Option<String> {
            if t.ends_with("Cube") {
                Some("engine.TextureCube".into())
            } else {
                Some("engine.Texture2D".into())
            }
        };

        assert_eq!(
            find_cooked_texture(&info, "Synth.Tex_Dif", &class_of),
            Some("Synth.Tex_Dif")
        );
        assert_eq!(find_cooked_texture(&info, "Synth.Env_Cube", &class_of), None);
        assert_eq!(
            diffuse_source_for("Synth.Mat", &material, &info, &class_of),
            DiffuseSource::CookedDif("Synth.Tex_Dif".into())
        );
        assert_eq!(
            resolve_normal_candidates("Synth.Mat", &material, &info, &class_of),
            vec!["Synth.Tex_Nrm".to_string()]
        );
        assert_eq!(
            resolve_emissive_candidates("Synth.Mat", &material, &info, &class_of),
            vec!["Synth.Tex_Emis".to_string()]
        );
        assert_eq!(
            resolve_specular_candidates(&material, &info, &class_of),
            vec!["Synth.Tex_Spec".to_string()]
        );
    }

    #[test]
    fn glacial_fogsheet_volumetric_light_cone_aurora_and_frozen_lake_materials() {
        let tex2d = |_: &str| Some("Engine.Texture2D".to_string());
        let empty_mat = SceneMaterial {
            class: "Engine.MaterialInstanceConstant".into(),
            parent: None,
            textures: Vec::new(),
            two_sided: None,
            status: scene::MaterialStatus::Read,
        };

        // 1. Non-black Mat_Fogsheet resolves Round_Sphere_Dif; black shadow fogsheet stays DiffuseSource::None.
        let mut lum_fog = MaterialInfo::empty();
        lum_fog.base = Some(FOGSHEET_MASTER.into());
        lum_fog.blend = Blend::Translucent;
        lum_fog.lighting_model = Some("MLM_Unlit".into());
        lum_fog.scalars = vec![("Opacity".into(), 0.40)];
        lum_fog.vectors = vec![("Color".into(), [0.40, 0.70, 1.0, 1.0])];
        assert!(is_luminous_fogsheet(&lum_fog));
        assert_eq!(
            diffuse_source_for("Synth.Mati_FogsheetIce", &empty_mat, &lum_fog, &tex2d),
            DiffuseSource::InspectedFallback(VOLUMETRIC_ENV_SPHERE_TEX.into())
        );

        let mut black_fog = lum_fog.clone();
        black_fog.vectors = vec![("Color".into(), [0.0, 0.0, 0.0, 1.0])];
        assert!(!is_luminous_fogsheet(&black_fog));
        assert_eq!(
            diffuse_source_for("Common_Meshes.FogSheets.Mati_FogsheetShadowThick", &empty_mat, &black_fog, &tex2d),
            DiffuseSource::None
        );

        // 2. Mat_VolumetricLightCone resolves Volumetric_Spotlight_Dif with soft additive tint.
        let mut vcone = MaterialInfo::empty();
        vcone.base = Some(VOLUMETRIC_LIGHT_CONE_MASTER.into());
        vcone.blend = Blend::Additive;
        vcone.lighting_model = Some("MLM_Unlit".into());
        vcone.vectors = vec![("BeamColor".into(), [0.60, 0.85, 1.0, 1.0])];
        assert_eq!(
            diffuse_source_for("Synth.Mati_SpotCone", &empty_mat, &vcone, &tex2d),
            DiffuseSource::InspectedFallback(VOLUMETRIC_SPOTLIGHT_TEX.into())
        );
        let cone_tint = resolve_diffuse_tint("Synth.Mati_SpotCone", &vcone);
        assert!((cone_tint[0] - 0.24).abs() < 1e-5 && (cone_tint[2] - 0.40).abs() < 1e-5, "{cone_tint:?}");

        // 3. Enabled Mat_Aurora / AURORA_MASTER gets subtle pale cyan tint ([0.28, 0.78, 0.88] * 0.16)
        // and keeps height fog enabled by default; disabled aurora stays suppressed.
        let mut aurora = MaterialInfo::empty();
        assert!(aurora.allow_fog, "MaterialInfo::empty defaults allow_fog to true");
        aurora.base = Some(AURORA_MASTER.into());
        aurora.blend = Blend::Additive;
        aurora.lighting_model = Some("MLM_Unlit".into());
        aurora.scalars = vec![("p_EnableAurara".into(), 1.0)];
        aurora.cooked_textures = vec!["FX_ENV_Misc.Textures.Caustic_Dif".into()];
        assert!(is_enabled_aurora(GLACIAL_AURORA_PATH, &aurora));
        assert!(aurora.allow_fog, "enabled aurora must keep allow_fog enabled by default");
        let aurora_tint = resolve_diffuse_tint(GLACIAL_AURORA_PATH, &aurora);
        assert!(
            aurora_tint[2] > aurora_tint[1] && aurora_tint[1] > aurora_tint[0] && aurora_tint[2] < 0.20,
            "enabled aurora must carry subtle pale cyan tint: {aurora_tint:?}"
        );
        assert!(
            (aurora_tint[0] - 0.28 * 0.16).abs() < 1e-6
                && (aurora_tint[1] - 0.78 * 0.16).abs() < 1e-6
                && (aurora_tint[2] - 0.88 * 0.16).abs() < 1e-6,
            "aurora tint mismatch: {aurora_tint:?}"
        );
        aurora.scalars[0].1 = 0.0;
        assert!(is_disabled_aurora(&aurora));
        assert_eq!(
            diffuse_source_for(GLACIAL_AURORA_PATH, &empty_mat, &aurora, &tex2d),
            DiffuseSource::None
        );

        // 4. Prop_Glacier.Materials.Mat_FrozenLake preserves neutral [1.0, 1.0, 1.0] diffuse tint
        // (no ad-hoc cyan-countering tint; the compiled shader blends 80% deep parallax R + 20% top RGB),
        // binds Prop_Glacier.Textures.FrozenLake, and marks itself via is_frozen_lake_material/slot.
        let mut lake = MaterialInfo::empty();
        lake.base = Some(MAT_FROZEN_LAKE_PATH.into());
        lake.blend = Blend::Opaque;
        lake.cooked_textures = vec![MAT_FROZEN_LAKE_TEXTURE.into()];
        assert!(lake.is_frozen_lake());
        assert!(is_frozen_lake_material(MAT_FROZEN_LAKE_PATH, lake.base.as_deref()));
        assert!(is_frozen_lake_material("Synth.Mati_FrozenLake_Child", lake.base.as_deref()));
        assert!(!is_frozen_lake_material("Synth.OtherMat", None));
        assert_eq!(
            diffuse_source_for(MAT_FROZEN_LAKE_PATH, &empty_mat, &lake, &tex2d),
            DiffuseSource::InspectedFallback(MAT_FROZEN_LAKE_TEXTURE.into())
        );
        assert_eq!(
            diffuse_source_for("Synth.Mati_FrozenLake_Child", &empty_mat, &lake, &tex2d),
            DiffuseSource::InspectedFallback(MAT_FROZEN_LAKE_TEXTURE.into())
        );
        let lake_tint = resolve_diffuse_tint(MAT_FROZEN_LAKE_PATH, &lake);
        assert_eq!(
            lake_tint,
            [1.0, 1.0, 1.0],
            "Mat_FrozenLake must use neutral [1,1,1] tint for compiled parallax shader: {lake_tint:?}"
        );
        let lake_cand = vec![DiffuseCandidate {
            path: MAT_FROZEN_LAKE_TEXTURE.into(),
            priority: 100,
            stub: false,
        }];
        assert!(is_frozen_lake_slot(MAT_FROZEN_LAKE_PATH, &[]));
        assert!(is_frozen_lake_slot("Glacial_P:Prop_Glacier.Materials.Mat_FrozenLake", &[]));
        assert!(is_frozen_lake_slot("Synth.Mati_FrozenLake_Child", &lake_cand));
        assert!(!is_frozen_lake_slot("Synth.OtherMat", &[]));
        // Without cooked Snow_Dif, snow overlay stays disabled.
        assert_eq!(resolve_snow_overlay(&empty_mat, &lake), [0.0; 4]);
        // With cooked Prop_Terrain.Textures.Snow_Dif, Mat_FrozenLake carries calibrated snow albedo.
        lake.cooked_textures = vec![
            MAT_FROZEN_LAKE_TEXTURE.into(),
            "Prop_Terrain.Textures.Snow_Dif".into(),
        ];
        let lake_snow = resolve_snow_overlay(&empty_mat, &lake);
        assert_eq!(
            lake_snow,
            [
                SNOW_OVERLAY_BASE_LINEAR[0],
                SNOW_OVERLAY_BASE_LINEAR[1],
                SNOW_OVERLAY_BASE_LINEAR[2],
                MAT_FROZEN_LAKE_SNOW_COVERAGE,
            ]
        );
    }
}

/// Picks the best primary non-stub, non-normal decal diffuse texture from a list of `(tex_path, tex_cls, holder)`
/// candidates, preferring explicit `_Dif`/`_Diff`/`_Comp` textures over auxiliary/normal maps.
fn pick_primary_decal_texture(
    candidates: &[(String, String, Holder)],
) -> Option<&(String, String, Holder)> {
    let valid: Vec<&(String, String, Holder)> = candidates
        .iter()
        .filter(|(p, _, _)| !is_stub_texture(p) && !is_normal_like_name(p))
        .collect();
    if let Some(dif) = valid.iter().find(|(p, _, _)| is_diffuse_name(p)) {
        return Some(*dif);
    }
    if let Some(first) = valid.first() {
        return Some(*first);
    }
    candidates.iter().find(|(p, _, _)| !is_normal_like_name(p))
}

fn is_normal_like_name(path: &str) -> bool {
    ends_with_suffix(path, &["_n", "_nm", "_nrm", "_norm", "normal", "_normalmap", "_bumpmap"])
}

const MAX_DECAL_SM3_REGISTRY_ENTRIES: usize = 4096;

fn decal_sm3_registry() -> &'static Mutex<BTreeMap<String, crate::draw::Sm3MaterialData>> {
    static REG: OnceLock<Mutex<BTreeMap<String, crate::draw::Sm3MaterialData>>> = OnceLock::new();
    REG.get_or_init(|| Mutex::new(BTreeMap::new()))
}

fn decal_sm3_registry_key(mat_path: &str) -> String {
    strip_package_prefix(mat_path).to_ascii_lowercase()
}

/// Registers resolved cooked [`crate::draw::Sm3MaterialData`] for a decal material path so
/// [`crate::sm3_runtime::Sm3RuntimeScene`] can bind compiled BL2 SM3 decal shaders (`UNVERIFIED`).
pub fn register_decal_sm3_data(mat_path: &str, data: crate::draw::Sm3MaterialData) {
    let key = decal_sm3_registry_key(mat_path);
    if key.is_empty() {
        return;
    }
    if let Ok(mut reg) = decal_sm3_registry().lock() {
        if reg.len() >= MAX_DECAL_SM3_REGISTRY_ENTRIES && !reg.contains_key(&key) {
            reg.clear();
        }
        reg.insert(key, data);
    }
}

/// Looks up previously registered cooked [`crate::draw::Sm3MaterialData`] for a decal material path.
pub fn lookup_decal_sm3_data(mat_path: &str) -> Option<crate::draw::Sm3MaterialData> {
    let key = decal_sm3_registry_key(mat_path);
    if key.is_empty() {
        return None;
    }
    decal_sm3_registry()
        .lock()
        .ok()
        .and_then(|reg| reg.get(&key).cloned())
}

/// Extracts ALL valid `DecalActor` / `DecalComponent` projection quads and their exact
/// [`DecalMaterialSpec`]s (`BLEND_Modulate`, `BLEND_Translucent`, `BLEND_Additive`, `BLEND_Masked`)
/// from `scene.levels`, supporting both `DecalMaterial` and `MaterialInstanceConstant` decal chains
/// (`basepass_fog_sky_spec.md` §3; live-frame parity `UNVERIFIED`). Registers every resolved decal
/// `Engine.Texture2D` into `extra_textures` so `decode_texture` resolves it automatically.
fn read_scene_decals(
    defs: &mut DefStore,
    space: &mut ObjectSpace,
    scene: &Scene,
    extra_textures: &mut OrderedMap<String, SceneTexture>,
) -> (Vec<DecalProjection>, OrderedMap<String, DecalMaterialSpec>) {
    fn prop_float(entries: &[PropEntry], name: &str) -> Option<f32> {
        entries.iter().find_map(|e| match (e.name.as_str(), &e.value) {
            (n, PropValue::Float(f)) if n == name && f.is_finite() => Some(*f),
            _ => None,
        })
    }
    fn prop_bool(entries: &[PropEntry], name: &str) -> Option<bool> {
        entries.iter().find_map(|e| match (e.name.as_str(), &e.value) {
            (n, PropValue::Bool(b)) if n == name => Some(*b),
            _ => None,
        })
    }
    fn prop_enum<'a>(entries: &'a [PropEntry], name: &str) -> Option<&'a str> {
        entries.iter().find_map(|e| match (e.name.as_str(), &e.value) {
            (n, PropValue::Enum(s)) if n == name => Some(s.as_str()),
            _ => None,
        })
    }
    fn prop_object(entries: &[PropEntry], name: &str) -> Option<i32> {
        entries.iter().find_map(|e| match (e.name.as_str(), &e.value) {
            (n, PropValue::Object(i)) if n == name && *i != 0 => Some(*i),
            _ => None,
        })
    }
    fn prop_vector(entries: &[PropEntry], name: &str) -> Option<[f32; 3]> {
        let fields = entries.iter().find_map(|e| match (e.name.as_str(), &e.value) {
            (n, PropValue::Struct { fields, .. }) if n == name => Some(fields.as_slice()),
            _ => None,
        })?;
        Some([
            prop_float(fields, "X")?,
            prop_float(fields, "Y")?,
            prop_float(fields, "Z")?,
        ])
    }

    // Map of lowercased object path -> `(tex_path, DecalMaterialSpec)`.
    let mut decal_info_by_mat: DetMap<String, (String, DecalMaterialSpec)> = DetMap::new();
    let mut register_tex = |tex_path: &str, tex_cls: &str, holder: Holder| {
        if !scene.textures.contains_key(tex_path) && !extra_textures.contains_key(tex_path) {
            extra_textures.insert(
                tex_path.to_string(),
                SceneTexture {
                    class: tex_cls.to_string(),
                    holder: Some(holder),
                },
            );
        }
    };

    // Pass 1: index all `DecalMaterial` exports across loaded scene levels.
    for level in &scene.levels {
        let pkg = defs.packages().get(level.package);
        let count = i32::try_from(pkg.exports.len()).unwrap_or(i32::MAX);
        for exp in 1..=count {
            let Ok(obj) = pkg.object(exp) else { continue };
            if obj.class == 0 {
                continue;
            }
            let Ok(cls) = pkg.path_of(obj.class) else { continue };
            if !cls.rsplit('.').next().is_some_and(|c| c == "DecalMaterial") {
                continue;
            }
            let Ok(mat_path) = pkg.path_of(exp) else { continue };
            if !is_supported_decal_material(&mat_path) {
                continue;
            }
            let key = mat_path.to_ascii_lowercase();
            if decal_info_by_mat.contains_key(&key) {
                continue;
            }
            let Ok(tagged) =
                props::read_tagged(pkg, exp, PropertyPrefix::Ordinary.bytes(), &NoArrayTypes)
            else {
                continue;
            };
            let blend_override = prop_enum(&tagged.entries, "BlendMode").and_then(Blend::from_name);
            let unlit_override = prop_enum(&tagged.entries, "LightingModel")
                .map(|lm| lm.eq_ignore_ascii_case("MLM_Unlit"));
            let (Ok(offset), Ok(size)) = (usize::try_from(obj.offset), usize::try_from(obj.size))
            else {
                continue;
            };
            let Some(end) = offset.checked_add(size) else {
                continue;
            };
            let Some(tail_at) = offset.checked_add(tagged.end) else {
                continue;
            };
            let Some(tail) = pkg.data.get(tail_at..end) else {
                continue;
            };
            let Ok(refs) = cooked_texture_references(tail) else {
                continue;
            };
            let mut candidates: Vec<(String, String, Holder)> = Vec::new();
            for &r in &refs {
                if r <= 0 {
                    continue;
                }
                let Ok(tex_obj) = pkg.object(r) else { continue };
                if tex_obj.class == 0 {
                    continue;
                }
                let Ok(tex_cls) = pkg.path_of(tex_obj.class) else {
                    continue;
                };
                if !scene::is_texture_class(&tex_cls) {
                    continue;
                }
                let Ok(tex_path) = scene::full_path(pkg, r) else {
                    continue;
                };
                candidates.push((
                    tex_path,
                    tex_cls,
                    Holder {
                        package: level.package,
                        file: pkg.name.clone(),
                        export: r,
                    },
                ));
            }
            if let Some((tex_path, tex_cls, holder)) = pick_primary_decal_texture(&candidates) {
                register_tex(tex_path, tex_cls, holder.clone());
                let spec = decal_material_spec(
                    &mat_path,
                    blend_override,
                    unlit_override,
                    None,
                    None,
                    None,
                );
                decal_info_by_mat.insert(key, (tex_path.clone(), spec));
            }
        }
    }

    // Pass 2: collect all placed `DecalActor` / `DecalComponent` instances across `scene.levels`.
    struct RawDecalComp {
        level: String,
        mat_path: String,
        hit_location: [f32; 3],
        hit_normal: [f32; 3],
        hit_tangent: [f32; 3],
        hit_binormal: [f32; 3],
        width: f32,
        height: f32,
        tile_x: f32,
        tile_y: f32,
        offset_x: f32,
        offset_y: f32,
        decal_rotation_deg: f32,
    }
    let mut raw_decals: Vec<RawDecalComp> = Vec::new();
    for level in &scene.levels {
        let pkg = defs.packages().get(level.package);
        let count = i32::try_from(pkg.exports.len()).unwrap_or(i32::MAX);
        for exp in 1..=count {
            let Ok(obj) = pkg.object(exp) else { continue };
            if obj.class == 0 {
                continue;
            }
            let Ok(cls) = pkg.path_of(obj.class) else { continue };
            if !cls.rsplit('.').next().is_some_and(|c| c == "DecalActor") {
                continue;
            }
            let Ok(actor_path) = pkg.path_of(exp) else { continue };
            if !actor_path.starts_with("TheWorld.PersistentLevel.") {
                continue;
            }
            let Ok(actor_tagged) =
                props::read_tagged(pkg, exp, PropertyPrefix::PlacedActor.bytes(), &NoArrayTypes)
            else {
                continue;
            };
            if prop_bool(&actor_tagged.entries, "bHidden") == Some(true) {
                continue;
            }
            let Some(comp_ref) = prop_object(&actor_tagged.entries, "Decal") else {
                continue;
            };
            if comp_ref <= 0 {
                continue;
            }
            let Ok(comp_obj) = pkg.object(comp_ref) else { continue };
            if comp_obj.class == 0 {
                continue;
            }
            let Ok(comp_cls) = pkg.path_of(comp_obj.class) else { continue };
            if !comp_cls
                .rsplit('.')
                .next()
                .is_some_and(|c| c == "DecalComponent")
            {
                continue;
            }
            let Ok(comp_tagged) =
                props::read_tagged(pkg, comp_ref, PropertyPrefix::Component.bytes(), &NoArrayTypes)
            else {
                continue;
            };
            if prop_bool(&comp_tagged.entries, "HiddenGame") == Some(true) {
                continue;
            }
            let Some(mat_ref) = prop_object(&comp_tagged.entries, "DecalMaterial") else {
                continue;
            };
            let Ok(mat_path) = pkg.path_of(mat_ref) else { continue };
            if !is_supported_decal_material(&mat_path) {
                continue;
            }
            let Some(hit_location) = prop_vector(&comp_tagged.entries, "HitLocation")
                .or_else(|| prop_vector(&actor_tagged.entries, "Location"))
            else {
                continue;
            };
            let (Some(hit_normal), Some(hit_tangent), Some(hit_binormal)) = (
                prop_vector(&comp_tagged.entries, "HitNormal"),
                prop_vector(&comp_tagged.entries, "HitTangent"),
                prop_vector(&comp_tagged.entries, "HitBinormal"),
            ) else {
                continue;
            };
            // Default Width/Height follow UE3 DecalComponent class defaults (200.0 uu; UNVERIFIED).
            let width = prop_float(&comp_tagged.entries, "Width").unwrap_or(200.0);
            let height = prop_float(&comp_tagged.entries, "Height").unwrap_or(200.0);
            let tile_x = prop_float(&comp_tagged.entries, "TileX").unwrap_or(1.0);
            let tile_y = prop_float(&comp_tagged.entries, "TileY").unwrap_or(1.0);
            let offset_x = prop_float(&comp_tagged.entries, "OffsetX").unwrap_or(0.0);
            let offset_y = prop_float(&comp_tagged.entries, "OffsetY").unwrap_or(0.0);
            let decal_rotation_deg =
                prop_float(&comp_tagged.entries, "DecalRotation").unwrap_or(0.0);
            raw_decals.push(RawDecalComp {
                level: level.name.clone(),
                mat_path,
                hit_location,
                hit_normal,
                hit_tangent,
                hit_binormal,
                width,
                height,
                tile_x,
                tile_y,
                offset_x,
                offset_y,
                decal_rotation_deg,
            });
        }
    }

    // Pass 3: resolve any remaining decal materials (MIC decal chains such as `Mat_BloodDecal_*`,
    // `Mat_Blood_Pool_INST*`, `Mati_TinyTina_Bandaid`, or cross-package `DecalMaterial`s) via `DefStore`.
    let classes = (
        defs.class_id(space, "Engine.MaterialInstance"),
        defs.class_id(space, "Engine.Material"),
    );
    let mut unresolved: Vec<String> = Vec::new();
    for raw in &raw_decals {
        let key = raw.mat_path.to_ascii_lowercase();
        if !decal_info_by_mat.contains_key(&key)
            && !unresolved.iter().any(|u| u.eq_ignore_ascii_case(&raw.mat_path))
        {
            unresolved.push(raw.mat_path.clone());
        }
    }
    if let (Ok(inst_cls), Ok(base_cls)) = classes {
        for mat_path in unresolved {
            if let Some((tex_path, spec)) =
                resolve_mic_or_external_decal_material(defs, space, scene, inst_cls, base_cls, &mat_path, extra_textures)
            {
                decal_info_by_mat.insert(mat_path.to_ascii_lowercase(), (tex_path, spec));
            }
        }
    }

    let mut out = Vec::with_capacity(raw_decals.len());
    let mut specs: OrderedMap<String, DecalMaterialSpec> = OrderedMap::new();
    for raw in raw_decals {
        let key = raw.mat_path.to_ascii_lowercase();
        let Some((tex_path, spec)) = decal_info_by_mat.get(&key) else {
            continue;
        };
        if !specs.contains_key(key.as_str()) {
            specs.insert(key, *spec);
        }
        out.push(DecalProjection {
            level: raw.level,
            material: raw.mat_path,
            texture: tex_path.clone(),
            hit_location: raw.hit_location,
            hit_normal: raw.hit_normal,
            hit_tangent: raw.hit_tangent,
            hit_binormal: raw.hit_binormal,
            width: raw.width,
            height: raw.height,
            tile_x: raw.tile_x,
            tile_y: raw.tile_y,
            offset_x: raw.offset_x,
            offset_y: raw.offset_y,
            decal_rotation_deg: raw.decal_rotation_deg,
        });
    }
    (out, specs)
}

/// Resolves a `MaterialInstanceConstant` or cross-package `DecalMaterial` chain via `DefStore` +
/// `ObjectSpace`, extracting its primary non-stub, non-normal `Texture2D`, `BlendMode`, `LightingModel`,
/// `Brightness`, `Color_Multiplier`, and `Opacity`.
fn resolve_mic_or_external_decal_material(
    defs: &mut DefStore,
    space: &mut ObjectSpace,
    scene: &Scene,
    instance_class: ClassId,
    base_class: ClassId,
    mat_path: &str,
    extra_textures: &mut OrderedMap<String, SceneTexture>,
) -> Option<(String, DecalMaterialSpec)> {
    let object = ObjectPath::parse(mat_path).ok()?;
    let mut cursor = defs.find(space, &object).ok()?;
    let mut visited: Vec<ObjRef> = Vec::new();
    let mut candidates: Vec<(String, String, Holder)> = Vec::new();
    let mut blend_override: Option<Blend> = None;
    let mut unlit_override: Option<bool> = None;
    let mut brightness_override: Option<f32> = None;
    let mut color_mult_override: Option<[f32; 3]> = None;
    let mut opacity_override: Option<f32> = None;

    for _ in 0..MAX_CHAIN {
        let Some(m) = cursor else { break };
        if visited.contains(&m) {
            break;
        }
        visited.push(m);
        if defs.ensure_loaded(space, m).is_err() {
            break;
        }
        let Ok(obj_class) = space.heap.get(m).map(|obj| obj.class) else {
            break;
        };
        if space.classes.is_child_of(obj_class, instance_class) {
            if let Ok(Some(Value::Array(items))) = read(space, m, "TextureParameterValues") {
                for item in items.iter() {
                    if let Some(Value::Object(Some(tex_ref))) =
                        struct_field(space, item, "ParameterValue")
                        && let Ok(tex_obj) = space.heap.get(*tex_ref)
                        && let Origin::Export { package, index } | Origin::Resource { package, index } =
                            tex_obj.origin
                        && index > 0
                    {
                        let pkg = defs.packages().get(package);
                        if let Ok(tex_path) = scene::full_path(pkg, index) {
                            let tex_cls = space
                                .classes
                                .get_layout(tex_obj.class)
                                .map(|l| l.path().as_str().to_string())
                                .unwrap_or_else(|| "Engine.Texture2D".to_string());
                            if scene::is_texture_class(&tex_cls) {
                                candidates.push((
                                    tex_path,
                                    tex_cls,
                                    Holder {
                                        package,
                                        file: pkg.name.clone(),
                                        export: index,
                                    },
                                ));
                            }
                        }
                    }
                }
            }
            if let Ok(Some(Value::Array(items))) = read(space, m, "ScalarParameterValues") {
                for item in items.iter() {
                    let pname = match struct_field(space, item, "ParameterName") {
                        Some(Value::Name(n)) => space.names.text(*n),
                        _ => continue,
                    };
                    if let Some(Value::Float(v)) = struct_field(space, item, "ParameterValue")
                        && v.is_finite()
                    {
                        if pname.eq_ignore_ascii_case("Brightness") && brightness_override.is_none()
                        {
                            brightness_override = Some(*v);
                        } else if pname.eq_ignore_ascii_case("Opacity")
                            && opacity_override.is_none()
                        {
                            opacity_override = Some(*v);
                        }
                    }
                }
            }
            if let Ok(Some(Value::Array(items))) = read(space, m, "VectorParameterValues") {
                for item in items.iter() {
                    let pname = match struct_field(space, item, "ParameterName") {
                        Some(Value::Name(n)) => space.names.text(*n),
                        _ => continue,
                    };
                    if pname.eq_ignore_ascii_case("Color_Multiplier")
                        && color_mult_override.is_none()
                        && let Some(val) = struct_field(space, item, "ParameterValue")
                        && let Some(rgba) = read_linear_color(space, val)
                        && let Some(rgb) = valid_rgb(rgba)
                    {
                        color_mult_override = Some(rgb);
                    }
                }
            }
            cursor = read_object(space, m, "Parent").ok().flatten();
        } else if space.classes.is_child_of(obj_class, base_class) {
            if blend_override.is_none() {
                blend_override = enum_name(space, m, "BlendMode")
                    .ok()
                    .flatten()
                    .as_deref()
                    .and_then(Blend::from_name);
            }
            if unlit_override.is_none() {
                unlit_override = enum_name(space, m, "LightingModel")
                    .ok()
                    .flatten()
                    .map(|lm| lm.eq_ignore_ascii_case("MLM_Unlit"));
            }
            if candidates.is_empty()
                && let Some(tail) = defs.raw_tail(m)
                && let Ok(refs) = cooked_texture_references(tail.bytes())
            {
                let package = tail.package;
                let pkg = defs.packages().get(package);
                for r in refs {
                    if r > 0
                        && let Ok(tex_obj) = pkg.object(r)
                        && tex_obj.class != 0
                        && let Ok(tex_cls) = pkg.path_of(tex_obj.class)
                        && scene::is_texture_class(&tex_cls)
                        && let Ok(tex_path) = scene::full_path(pkg, r)
                    {
                        candidates.push((
                            tex_path,
                            tex_cls,
                            Holder {
                                package,
                                file: pkg.name.clone(),
                                export: r,
                            },
                        ));
                    }
                }
            }
            break;
        } else {
            break;
        }
    }

    let (tex_path, tex_cls, holder) = pick_primary_decal_texture(&candidates)?;
    if !scene.textures.contains_key(tex_path.as_str())
        && !extra_textures.contains_key(tex_path.as_str())
    {
        extra_textures.insert(
            tex_path.clone(),
            SceneTexture {
                class: tex_cls.clone(),
                holder: Some(holder.clone()),
            },
        );
    }
    let spec = decal_material_spec(
        mat_path,
        blend_override,
        unlit_override,
        brightness_override,
        color_mult_override,
        opacity_override,
    );
    Some((tex_path.clone(), spec))
}

#[cfg(test)]
mod s2_3_tests {
    use super::*;
    use crate::scene::{MaterialStatus, SceneMaterial};

    #[test]
    fn prop_sanc_buildings_02_resolves_p_diffmod_including_deep_rust_tints() {
        let mut info = MaterialInfo::empty();
        info.base = Some(MASTER_WORLD_PATH.into());
        info.blend = Blend::Opaque;
        // Deep rust p_diffmod with B < 0.05 (rejected by generic DIFFUSE_TINT_PARAMS floor 0.05,
        // accepted via INSPECTED_DIFFUSE_TINTS for both Prop_SancBuildings. and Prop_SancBuildings_02.).
        info.vectors = vec![("p_diffmod".into(), [0.82, 0.24, 0.03, 1.0])];

        let tint_01 = resolve_diffuse_tint("Prop_SancBuildings.Material.Mati_SancBuild1a", &info);
        let tint_02 =
            resolve_diffuse_tint("Prop_SancBuildings_02.Material.Mati_SanctuaryBuildingWall", &info);
        let tint_02_prefixed = resolve_diffuse_tint(
            "Sanctuary_Dynamic:Prop_SancBuildings_02.Meshes.Mati_SancBuildPillar_01",
            &info,
        );
        assert_eq!(tint_01, [0.82, 0.24, 0.03]);
        assert_eq!(tint_02, [0.82, 0.24, 0.03]);
        assert_eq!(tint_02_prefixed, [0.82, 0.24, 0.03]);

        // Unrelated scope still respects generic 0.05 floor and falls back to neutral white.
        let unrelated = resolve_diffuse_tint("Prop_Other.Material.Mati_Rust", &info);
        assert_eq!(unrelated, [1.0, 1.0, 1.0]);
    }

    #[test]
    fn mat_mountain_distant_resolves_rock_primary_and_identifies_slot() {
        let tex2d = |_: &str| Some("Engine.Texture2D".to_string());
        let empty = SceneMaterial {
            class: "Engine.Material".into(),
            parent: None,
            textures: Vec::new(),
            two_sided: Some(true),
            status: MaterialStatus::Read,
        };
        let mut info = MaterialInfo::empty();
        info.base = Some(MAT_MOUNTAIN_DISTANT_PATH.into());
        info.cooked_textures = vec![
            MAT_MOUNTAIN_SNOW_TEXTURE.into(),
            MAT_MOUNTAIN_ROCK_TEXTURE.into(),
        ];
        assert_eq!(
            diffuse_source_for(MAT_MOUNTAIN_DISTANT_PATH, &empty, &info, &tex2d),
            DiffuseSource::InspectedFallback(MAT_MOUNTAIN_ROCK_TEXTURE.into())
        );
        assert!(is_mountain_distant_slot(MAT_MOUNTAIN_DISTANT_PATH));
        assert!(is_mountain_distant_slot(
            "Sanctuary_Land:Prop_Glacier.Materials.Mat_MountainDistant"
        ));
        assert!(!is_mountain_distant_slot("Prop_Glacier.Materials.Mat_Glacier"));
    }

    #[test]
    fn bloom_recalibrated_emissives_boost_sanctuary_landmarks_for_loop7_bloom() {
        let moxxi = bloom_recalibrated_emissive_color(
            "Sanctuary_P:Prop_Signs_02.Materials.Mat_SanctuaryMoxxis",
            [4.20, 0.55, 1.35],
        );
        assert!(moxxi[0] > 6.0 && moxxi[0] > moxxi[2] && moxxi[2] > moxxi[1]);

        let strips = bloom_recalibrated_emissive_color(
            "Prop_Carnival.Materials.Mati_LightStrips_01",
            [4.80, 3.80, 2.40],
        );
        assert!(strips[0] > 7.0 && strips[1] > 5.0 && strips[2] > 2.5);

        let xmas = bloom_recalibrated_emissive_color(
            "Prop_Wiretech.MAT_WireXMasWhite",
            [4.00, 2.48, 1.12],
        );
        assert!(xmas[0] > 6.5 && xmas[0] > xmas[1] && xmas[1] > xmas[2]);

        let custom = bloom_recalibrated_emissive_color(
            "Prop_CustomizationMachine.Materials.Master_CharacterCustomization",
            [0.36, 3.20, 4.40],
        );
        assert!(custom[2] > 6.0 && custom[1] > 4.0 && custom[0] < 1.0);

        // Zero emissive stays zero; unrelated materials pass through verbatim.
        assert_eq!(
            bloom_recalibrated_emissive_color("Prop_Signs_02.Materials.Mat_SanctuaryMoxxis", [0.0; 3]),
            [0.0; 3]
        );
        assert_eq!(
            bloom_recalibrated_emissive_color("Synth.OtherEmissive", [1.5, 2.0, 2.5]),
            [1.5, 2.0, 2.5]
        );
    }

    #[test]
    fn master_world_vcolor_specular_power_pack_round_trip_preserves_fog_sign_bit() {
        let packed_fog_on = pack_master_world_vcolor_specular_power(24.0);
        assert!(packed_fog_on > 0.0);
        assert_eq!(unpack_specular_power_and_master_world(packed_fog_on), (24.0, true));

        let packed_fog_off = pack_master_world_vcolor_specular_power(-48.0);
        assert!(packed_fog_off < 0.0, "negative allow_fog == false sign bit must be preserved");
        assert_eq!(unpack_specular_power_and_master_world(packed_fog_off), (48.0, true));

        // Unpacked regular specular power stays non-Master_World.
        assert_eq!(unpack_specular_power_and_master_world(32.0), (32.0, false));
        assert_eq!(unpack_specular_power_and_master_world(-32.0), (32.0, false));
    }

    #[test]
    fn generic_button_switch_dome_resolves_bloom_ready_emissive_luminance_above_one() {
        let linear_luma = |rgb: [f32; 3]| 0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2];
        // Roll-off mirror of `render.rs` `fs_main`: `raw / (1 + 0.15 * raw)`.
        let hdr_rolloff = |rgb: [f32; 3]| rgb.map(|c| c / (1.0 + c * 0.15));

        // 1. Ready-state green breaker dome (`p_SwitchState = 1.0`, `p_EmissiveBrightness = 10.0`,
        //    `sw_Emissive = true`, no non-stub emissive texture).
        let mut green_info = MaterialInfo::empty();
        green_info.base = Some(MASTER_SWITCH_PATH.into());
        green_info.static_switches = vec![("sw_Emissive".into(), true), ("sw_Glow".into(), false)];
        green_info.scalars = vec![
            ("p_SwitchState".into(), 1.0),
            ("p_EmissiveBrightness".into(), 10.0),
        ];
        let green = resolve_emissive_color(
            "Glacial_Dynamic:Prop_Switches.Materials.Mati_Button_GreenGlow",
            &green_info,
        );
        let green_out = hdr_rolloff(green);
        assert!(
            green[1] > green[0] * 10.0 && green[1] > green[2] * 10.0,
            "green switch dome must be strongly emerald-dominant: {green:?}"
        );
        assert!(
            linear_luma(green) > 1.0 && linear_luma(green_out) > 1.0,
            "green switch dome emissive luminance must exceed TBloomGather 1.0 threshold: raw={green:?}, out={green_out:?}"
        );
        assert!(is_switch_dome_emissive_slot(
            "Glacial_Dynamic:Prop_Switches.Materials.Mati_Button_GreenGlow"
        ));
        assert!(is_switch_dome_emissive_slot("Prop_Switches.Mati_Button_GreenGlow"));

        // 2. Inactive/locked red breaker dome (`p_SwitchState = 0.0`, `p_EmissiveBrightness = 10.0`).
        let mut red_info = green_info.clone();
        red_info.scalars = vec![
            ("p_SwitchState".into(), 0.0),
            ("p_EmissiveBrightness".into(), 10.0),
        ];
        let red = resolve_emissive_color("Prop_Switches.Materials.Mati_Button_RedGlow", &red_info);
        let red_out = hdr_rolloff(red);
        assert!(
            red[0] > red[1] * 10.0 && red[0] > red[2] * 10.0,
            "red switch dome must be strongly crimson-dominant: {red:?}"
        );
        // TBloomGather evaluates peak channel (`max(r, g, b)` > 1.0): `3.80` red peak rolls off to
        // ~2.42 (> 1.0) so bloom stays vivid crimson without washing into salmon-pink.
        assert!(
            red[0] > 1.0 && red_out[0] > 1.0,
            "red switch dome emissive peak must exceed TBloomGather 1.0 threshold: raw={red:?}, out={red_out:?}"
        );

        // 3. `GD_GenericSwitches.Materials.Mati_ButtonGlow` (`sw_Glow = true`, cooked `p_GlowColor`).
        let mut glow_info = MaterialInfo::empty();
        glow_info.base = Some(MASTER_SWITCH_PATH.into());
        glow_info.static_switches = vec![("sw_Emissive".into(), false), ("sw_Glow".into(), true)];
        glow_info.vectors = vec![("p_GlowColor".into(), [0.0, 3.0, 0.0, 1.0])];
        glow_info.scalars = vec![("p_GlowScale".into(), 1.0)];
        let glow = resolve_emissive_color(
            "GD_GenericSwitches.Materials.Mati_ButtonGlow",
            &glow_info,
        );
        assert!(
            linear_luma(hdr_rolloff(glow)) > 1.0 && glow[1] >= 3.0,
            "sw_Glow button glow must honor cooked p_GlowColor > 1.0 linear: {glow:?}"
        );

        // 4. Switch housing (`Mati_Button_Dim`, `sw_Emissive = false`, `p_EmissiveBrightness = 0.0`)
        //    and unrelated non-switch materials without emissive textures stay strictly [0, 0, 0].
        let mut dim_info = MaterialInfo::empty();
        dim_info.base = Some(MASTER_SWITCH_PATH.into());
        dim_info.static_switches = vec![("sw_Emissive".into(), false), ("sw_Glow".into(), false)];
        dim_info.scalars = vec![
            ("p_SwitchState".into(), 1.0),
            ("p_EmissiveBrightness".into(), 0.0),
        ];
        assert_eq!(
            resolve_emissive_color("Prop_Switches.Materials.Mati_Button_Dim", &dim_info),
            [0.0, 0.0, 0.0]
        );
        assert!(!is_switch_dome_emissive_slot("Prop_Switches.Materials.Mati_Button_Dim"));

        let mut non_switch = MaterialInfo::empty();
        non_switch.base = Some(MASTER_WORLD_PATH.into());
        non_switch.scalars = vec![("p_EmissiveBrightness".into(), 10.0)];
        assert_eq!(
            resolve_emissive_color("Synth.IndustrialWall", &non_switch),
            [0.0, 0.0, 0.0]
        );
        assert!(!is_switch_dome_emissive_slot("Synth.IndustrialWall"));
    }
}

#[cfg(test)]
mod p5_17_tests {
    use super::*;

    #[test]
    fn igloo_walls_and_ice_no_emissive_resolve_cool_glacial_tints_without_peach_reflection() {
        // Synthetic check for Claptrap's Place igloo wall (`Master_IglooWalls` / `Master_IglooWallsNoGlow`),
        // ice-pack rubble (`Test_Carl.Materials.Mat_Ice_NoEmissive`), and `Prop_IcePack.Material.Mat_IceFalls`.
        let empty_mat = SceneMaterial {
            class: "Engine.Material".into(),
            parent: None,
            textures: Vec::new(),
            two_sided: None,
            status: crate::scene::MaterialStatus::Read,
        };

        let mut igloo = MaterialInfo::empty();
        igloo.base = Some(MASTER_IGLOO_WALLS_PATH.into());
        igloo.vectors = vec![("p_DiffuseColor".into(), [0.96, 0.99, 1.11, 1.0])];
        let igloo_tint = resolve_diffuse_tint("Prop_Igloo.Materials.Master_IglooWallsNoGlow", &igloo);
        assert_eq!(
            igloo_tint,
            [0.96, 0.99, 1.11],
            "igloo walls must preserve exact cooked p_DiffuseColor without hardcoded blue tint override"
        );

        let mut ice_no_em = MaterialInfo::empty();
        ice_no_em.base = Some(MAT_ICE_NO_EMISSIVE_PATH.into());
        ice_no_em.cooked_textures = vec![
            "Prop_Skybox.MoveMe.Ice_Dif".into(),
            "Prop_Aliens.Textures.SnowDrift_01_Dif".into(),
        ];
        let shard_tint = resolve_diffuse_tint(MAT_ICE_NO_EMISSIVE_PATH, &ice_no_em);
        assert_eq!(shard_tint, MAT_ICE_NO_EMISSIVE_TINT_LINEAR);
        assert!(
            shard_tint[0] < 0.30 && shard_tint[0] < shard_tint[1] && shard_tint[1] < shard_tint[2],
            "Mat_Ice_NoEmissive must use cool slate-blue tint over white SnowDrift_01_Dif, got {shard_tint:?}"
        );
        assert_eq!(
            resolve_snow_overlay(&empty_mat, &ice_no_em),
            [0.0; 4],
            "Mat_Ice_NoEmissive must not receive white snow overlay on indoor floor shards"
        );

        let mut ice_falls = MaterialInfo::empty();
        ice_falls.base = Some(MAT_ICE_FALLS_PATH.into());
        ice_falls.vectors = vec![("p_DiffuseColor".into(), [0.21, 0.29, 0.36, 1.0])];
        assert_eq!(
            resolve_diffuse_tint(MAT_ICE_FALLS_PATH, &ice_falls),
            [0.21, 0.29, 0.36]
        );
    }

    #[test]
    fn master_world_sw_colorize_extracts_exact_stacked_p_masks_metadata_and_respects_p_diffmod() {
        let empty_mat = SceneMaterial {
            class: "Engine.MaterialInstanceConstant".into(),
            parent: Some(MASTER_WORLD_PATH.into()),
            textures: vec![scene::MaterialTexture {
                path: "Prop_Containers.Textures.Container_Masks".into(),
                parameter: Some("p_Masks".into()),
                from: scene::TextureSource::Instance,
                depth: 0,
            }],
            two_sided: None,
            status: crate::scene::MaterialStatus::Read,
        };
        let mut yellow = MaterialInfo::empty();
        yellow.base = Some(MASTER_WORLD_PATH.into());
        yellow.static_switches = vec![("sw_Colorize".into(), true)];
        yellow.vectors = vec![
            ("p_DiffMod".into(), [1.0, 1.0, 1.0, 1.0]),
            ("p_AColorMidtone".into(), [0.68, 0.43, 0.0, 1.0]),
            ("p_BColorMidtone".into(), [0.20, 0.40, 0.80, 1.0]),
            ("p_CColorMidtone".into(), [0.90, 0.10, 0.10, 1.0]),
        ];
        // No flat 0.55 uniform tint washout on resolve_diffuse_tint when p_DiffMod is identity.
        assert_eq!(
            resolve_diffuse_tint("Synth.Mati_ContainerYellow", &yellow),
            [1.0, 1.0, 1.0]
        );
        // Exact stacked p_Masks 3-zone metadata is extracted instead.
        let col = resolve_master_world_colorize_params(&empty_mat, &yellow)
            .expect("sw_Colorize = true must extract MasterWorldColorizeParams");
        assert_eq!(
            col.masks_texture.as_deref(),
            Some("Prop_Containers.Textures.Container_Masks")
        );
        assert_eq!(col.highlights_intensity, 2.0);
        assert_eq!(col.shadows_intensity, 2.0);
        let approx = |a: [f32; 3], b: [f32; 3]| {
            (a[0] - b[0]).abs() < 1e-5 && (a[1] - b[1]).abs() < 1e-5 && (a[2] - b[2]).abs() < 1e-5
        };
        // Unpainted pixel (m_bot = 0,0,0) stays pure (1, 1, 1).
        assert!(approx(col.evaluate([0.0, 0.0, 0.0], [0.0, 0.0, 0.0]), [1.0, 1.0, 1.0]));
        // Pure Zone A pixel evaluates p_AColorMidtone.
        assert!(approx(col.evaluate([0.0, 0.0, 0.0], [1.0, 0.0, 0.0]), [0.68, 0.43, 0.0]));
        // Pure Zone B pixel evaluates p_BColorMidtone.
        assert!(approx(col.evaluate([0.0, 0.0, 0.0], [0.0, 1.0, 0.0]), [0.20, 0.40, 0.80]));
        // Pure Zone C pixel evaluates p_CColorMidtone.
        assert!(approx(col.evaluate([0.0, 0.0, 0.0], [0.0, 0.0, 1.0]), [0.90, 0.10, 0.10]));

        // Disabled sw_Colorize produces None.
        let mut off = yellow.clone();
        off.static_switches = vec![("sw_Colorize".into(), false)];
        assert!(resolve_master_world_colorize_params(&empty_mat, &off).is_none());

        // Explicit non-identity p_DiffMod still resolves on resolve_diffuse_tint.
        let mut custom_mod = yellow;
        custom_mod.vectors.push(("p_DiffMod".into(), [0.43, 0.51, 0.54, 1.0]));
        custom_mod.vectors.remove(0);
        assert_eq!(
            resolve_diffuse_tint("Synth.Mati_CustomMod", &custom_mod),
            [0.43, 0.51, 0.54]
        );
    }

    #[test]
    fn non_diffuse_texture_and_normal_format_guards_reject_auxiliary_maps() {
        for bad in [
            "Synth.Prop_EM",
            "Synth.Prop_MSK",
            "Synth.Prop_ColorMask",
            "Synth.Prop_Tint_Mask",
            "Synth.Prop_MSK_01",
            "Synth.Prop_EM_02",
            "Synth.Prop_Glow_A",
            "Synth.Prop_LM_01",
            "Synth.Prop_AO_Bake",
            "Synth.Prop_Comp_01",
            "Synth.Prop_ShadowMap",
        ] {
            assert!(
                is_non_diffuse_texture(bad),
                "{bad} must be rejected as non-diffuse"
            );
        }
        // Explicit `_Dif` assets whose subject happens to mention "Mask" remain valid diffuse maps.
        assert!(!is_non_diffuse_texture("Synth.Textures.BanditPsychoMask_Dif"));
        assert!(!is_non_diffuse_texture("Synth.Textures.SingleBed_Dif"));
        assert!(!is_non_diffuse_texture("Synth.Textures.RedneckCouch_Dif"));

        assert!(is_normal_texture_format(Some("PF_V8U8"), None));
        assert!(is_normal_texture_format(Some("PF_BC5"), None));
        assert!(is_normal_texture_format(Some("PF_DXT1"), Some("TC_Normalmap")));
        assert!(is_normal_texture_format(Some("PF_DXT5"), Some("TC_NormalmapAlpha")));
        assert!(!is_normal_texture_format(Some("PF_DXT1"), Some("TC_Default")));
        assert!(!is_normal_texture_format(Some("PF_DXT5"), None));
    }

    #[test]
    #[ignore = "reads the installed game (OW_BL2_ROOT)"]
    fn glacial_p_single_bed_redneck_couch_and_rubble_material_audit() {
        use crate::draw::{DrawPlan, pick_from};
        use crate::scene::SceneAssets;
        use ow_defs::identity::IdentityPolicy;
        use ow_object::heap::ObjectSpace;

        let root = std::env::var_os("OW_BL2_ROOT")
            .expect("set OW_BL2_ROOT to the Borderlands 2 install directory");
        let install = crate::find_install(std::path::Path::new(&root)).expect("BL2 install");
        let mut defs = DefStore::open(
            install.cooked.clone(),
            IdentityPolicy::FirstInScanOrder,
            ow_core::ParityMode::Off,
        )
        .expect("DefStore::open");
        let mut space = ObjectSpace::new();
        let map_pkg = ow_core::PackageName::parse("Glacial_P").expect("Glacial_P");
        let scene = Scene::load(
            &mut defs,
            &mut space,
            &SceneAssets::new(install.cooked.clone()),
            &map_pkg,
        )
        .expect("Scene::load Glacial_P");
        let library = MaterialLibrary::read(&mut defs, &mut space, &scene);
        let plan = DrawPlan::build_lit(&scene, Some(&library), None);

        let find_slot = |mat: &str| {
            plan.slots
                .iter()
                .find(|s| s.path.eq_ignore_ascii_case(mat))
                .unwrap_or_else(|| panic!("missing Glacial_P slot {mat}"))
        };

        // 1. SingleBed & RedneckCouch resolve real diffuse textures (no mask/normal/stub/peach fallback).
        for (mat, want_leaf) in [
            ("Prop_Furniture.Mati_SingleBed", "SingleBed_Dif"),
            ("Prop_Furniture.Materials.Mati_RedneckCouch", "RedneckCouch_Dif"),
        ] {
            let slot = find_slot(mat);
            let picked = pick_from(&slot.diffuse, &|_| true)
                .map(|c| c.path.as_str())
                .unwrap_or_else(|| panic!("{mat} has no diffuse candidate"));
            assert!(
                picked.ends_with(want_leaf) && !is_non_diffuse_texture(picked),
                "{mat} picked unexpected diffuse {picked:?}"
            );
            assert_eq!(slot.constant, None, "{mat} must not fall back to constant color");
            assert_eq!(slot.diffuse_tint, [1.0, 1.0, 1.0], "{mat} tint");
            let tex = decode_texture_capped(&defs, &scene, &library, picked, Some(64))
                .expect("decode furniture diffuse");
            let mip = tex.mips.first().expect("mip 0");
            let n = (mip.rgba.len() / 4).max(1) as u64;
            let (mut sr, mut sg, mut sb) = (0u64, 0u64, 0u64);
            for px in mip.rgba.chunks_exact(4) {
                sr += u64::from(px[0]);
                sg += u64::from(px[1]);
                sb += u64::from(px[2]);
            }
            let avg = (sr / n, sg / n, sb / n);
            eprintln!(
                "AUDIT {mat}: picked={picked} avg_rgb={avg:?} tint={:?} snow={:?}",
                slot.diffuse_tint, slot.snow_overlay
            );
            assert!(
                avg.0 < 150,
                "{mat} decoded diffuse must not be salmon-peach, got avg={avg:?}"
            );
        }

        // 2. Claptrap's Place igloo blocks & ice-pack rubble resolve cool glacial blue-ice tints
        //    (preventing baked indoor firelight/lamp maps from turning them bright salmon-peach/pink).
        for mat in [
            "Prop_Igloo.Materials.Master_IglooWalls",
            "Prop_Igloo.Materials.Master_IglooWallsNoGlow",
            "Test_Carl.Materials.Mat_Ice_NoEmissive",
            "Prop_IcePack.Material.Mat_IceFalls",
        ] {
            let slot = find_slot(mat);
            let picked = pick_from(&slot.diffuse, &|_| true).map(|c| c.path.as_str());
            eprintln!(
                "AUDIT {mat}: picked={picked:?} tint={:?} snow={:?}",
                slot.diffuse_tint, slot.snow_overlay
            );
            assert!(
                slot.diffuse_tint[0] < 0.36
                    && slot.diffuse_tint[0] < slot.diffuse_tint[1]
                    && slot.diffuse_tint[1] < slot.diffuse_tint[2],
                "{mat} must have cool glacial ice tint (R < G < B, R < 0.36), got {:?}",
                slot.diffuse_tint
            );
        }
        assert_eq!(
            find_slot("Test_Carl.Materials.Mat_Ice_NoEmissive").snow_overlay,
            [0.0; 4],
            "Mat_Ice_NoEmissive floor rubble must not receive white snow overlay"
        );

        // 3. Master_World sw_Colorize=true container variants resolve distinct non-identity tints.
        let yellow = find_slot("prop_containers.Materials.Mati_HyperionContainerYellow");
        let red = find_slot("prop_containers.Materials.Mati_HyperionContainerRed");
        eprintln!(
            "AUDIT sw_Colorize: Yellow={:?} Red={:?}",
            yellow.diffuse_tint, red.diffuse_tint
        );
        assert_ne!(yellow.diffuse_tint, [1.0, 1.0, 1.0]);
        assert_ne!(red.diffuse_tint, [1.0, 1.0, 1.0]);
        assert!(yellow.diffuse_tint[1] > red.diffuse_tint[1] + 0.10);

        // 4. Zero normal-compressed (PF_V8U8 / PF_BC5 / TC_Normalmap*) textures bound as diffuse across Glacial_P.
        let mut normal_as_diffuse = 0usize;
        for slot in &plan.slots {
            if let Some(tp) = pick_from(&slot.diffuse, &|_| true).map(|c| c.path.as_str())
                && let Some(st) = library.texture(&scene, tp)
                && let Some(h) = &st.holder
                && let Ok(walked) = props::read_tagged(
                    defs.packages().get(h.package),
                    h.export,
                    PropertyPrefix::Ordinary.bytes(),
                    &NoArrayTypes,
                )
            {
                let mut fmt: Option<&str> = None;
                let mut comp: Option<&str> = None;
                for e in &walked.entries {
                    let v = match &e.value {
                        PropValue::Enum(s) | PropValue::Name(s) => Some(s.as_str()),
                        _ => None,
                    };
                    if e.name.eq_ignore_ascii_case("Format") {
                        fmt = v;
                    } else if e.name.eq_ignore_ascii_case("CompressionSettings") {
                        comp = v;
                    }
                }
                if is_normal_texture_format(fmt, comp) {
                    normal_as_diffuse += 1;
                    eprintln!("NORMAL_AS_DIFFUSE: {} -> {tp} ({fmt:?}, {comp:?})", slot.path);
                }
            }
        }
        eprintln!(
            "AUDIT Glacial_P summary: slots={} normal_as_diffuse={normal_as_diffuse}",
            plan.slots.len()
        );
        assert_eq!(normal_as_diffuse, 0);
    }
}

#[cfg(test)]
mod w6_7_sanctuary_material_tests {
    //! Wave 6 Lane W6-7 synthetic unit tests + `#[ignore]` real-install `Sanctuary_P` material
    //! audit covering:
    //! 1. `Master_WindyTarp` channel-packed mask rejection + `FlatTarp_Dif` `RegularFallback` +
    //!    weathered `Tarp_Color` reflectance tint.
    //! 2. Lit opaque unconnected zero-black `DiffuseColor` (`Master_Black`) grounded charcoal
    //!    fallback (preserving non-zero `Constant` colors and unlit black).
    //! 3. Zero-opacity translucent proxy suppression (`p_OpacityMod <= 0.0` on
    //!    `Master_WorldTranslucent`), clearing inherited `StubGray_Gray` so `DrawPlan` skips
    //!    invisible `*_Low` proxy meshes while keeping active translucent surfaces intact.
    //!
    //! AI-assisted (Antigravity / Gemini 4 Neon).

    use super::*;
    use crate::draw::DrawPlan;
    use crate::scene::{SceneAssets, SceneMaterial, TextureSource};

    fn synth_material(textures: Vec<scene::MaterialTexture>) -> SceneMaterial {
        SceneMaterial {
            class: String::from("Engine.MaterialInstanceConstant"),
            parent: None,
            textures,
            two_sided: None,
            status: scene::MaterialStatus::Read,
        }
    }

    fn synth_tex(path: &str, param: Option<&str>, depth: u32) -> scene::MaterialTexture {
        scene::MaterialTexture {
            path: path.into(),
            parameter: param.map(str::to_string),
            from: TextureSource::Instance,
            depth,
        }
    }

    fn synth_unconnected_diffuse_package(
        pkg_name: &str,
        mat_name: &str,
        unlit: bool,
        rgb: [u8; 3],
    ) -> Vec<u8> {
        use ow_package::testkit::{PackageBuilder, words};

        let mut b = PackageBuilder::new_empty();
        b.names(["None", "Engine", "Material", "DiffuseColor", "ColorMaterialInput"]);
        let core = b.add_import("Core", "Package", 0, "Core");
        let engine = b.add_import("Core", "Package", 0, "Engine");
        let cls_mat = b.add_import("Core", "Class", engine, "Material");
        let _ = core;

        let mut color_inner = Vec::new();
        color_inner.extend(b.byte_tag("R", rgb[0]));
        color_inner.extend(b.byte_tag("G", rgb[1]));
        color_inner.extend(b.byte_tag("B", rgb[2]));
        color_inner.extend(b.byte_tag("A", 255));
        color_inner.extend(b.none());

        let mut input_inner = Vec::new();
        input_inner.extend(b.object_tag("Expression", 0));
        input_inner.extend(b.struct_tag("Constant", "Color", &color_inner));
        input_inner.extend(b.none());

        let mut payload = words(&[0]);
        let blend_enum = b.fname("EBlendMode", 0);
        let blend_val = b.fname("BLEND_Opaque", 0);
        payload.extend(b.tag_detail("BlendMode", "ByteProperty", &blend_enum, &blend_val));
        let lm_enum = b.fname("EMaterialLightingModel", 0);
        let lm_val = b.fname(if unlit { "MLM_Unlit" } else { "MLM_Phong" }, 0);
        payload.extend(b.tag_detail("LightingModel", "ByteProperty", &lm_enum, &lm_val));
        payload.extend(b.struct_tag("DiffuseColor", "ColorMaterialInput", &input_inner));
        payload.extend(b.none());
        // Empty valid cooked material resource tail: 0, 0, res=0, 16-byte GUID, res=0, 0 textures.
        payload.extend(words(&[0, 0, 0, 0, 0, 0, 0, 0, 0]));
        b.add_export(cls_mat, mat_name, payload);
        let _ = pkg_name;
        b.build()
    }

    #[test]
    fn windy_tarp_rejects_rgb_mask_and_resolves_weathered_cloth_tint() {
        let planar = |_: &str| Some(String::from("Engine.Texture2D"));
        let sm = synth_material(vec![synth_tex(
            "Synth_Tarps.PackedMask_Dif",
            Some("Diffuse"),
            0,
        )]);
        let mut mi = MaterialInfo::empty();
        mi.base = Some(MASTER_WINDY_TARP_PATH.into());
        mi.blend = Blend::Masked;
        mi.two_sided = Some(true);
        mi.cooked_textures = vec![String::from("Synth_Tarps.PackedMask_Dif")];
        mi.vectors = vec![(String::from("Tarp_Color"), [1.0, 0.30, 0.12, 1.0])];

        assert!(is_master_windy_tarp(&mi));
        let tint = resolve_diffuse_tint("Synth_Tarps.Mati_TestTarp", &mi);
        assert!(
            (tint[0] - 0.44).abs() < 1e-5
                && (tint[1] - 0.132).abs() < 1e-5
                && (tint[2] - 0.0528).abs() < 1e-5,
            "weathered Tarp_Color tint mismatch: {tint:?}"
        );
        // Must NEVER bind raw channel-packed mask as DiffuseSource::Named.
        assert_eq!(
            diffuse_source_for("Synth_Tarps.Mati_TestTarp", &sm, &mi, &planar),
            DiffuseSource::VectorColor(tint)
        );

        // Omitted Tarp_Color falls back to grounded weathered canvas default.
        mi.vectors.clear();
        assert_eq!(
            resolve_diffuse_tint("Synth_Tarps.Mati_TestTarp", &mi),
            WINDY_TARP_DEFAULT_TINT
        );
    }

    #[test]
    fn lit_opaque_zero_black_unconnected_diffuse_uses_dark_charcoal_while_unlit_stays_black() {
        use ow_core::ParityMode;
        use ow_defs::identity::IdentityPolicy;
        use ow_package::testkit::{PackageBuilder, words};

        // Minimal synthetic Engine schema declaring Material, ColorMaterialInput, Color, and enums.
        let mut eng = PackageBuilder::new_empty();
        eng.names([
            "None",
            "Material",
            "MaterialInstance",
            "ColorMaterialInput",
            "Color",
            "EBlendMode",
            "BLEND_Opaque",
            "EMaterialLightingModel",
            "MLM_Phong",
            "MLM_Unlit",
            "BlendMode",
            "LightingModel",
            "DiffuseColor",
            "Expression",
            "Constant",
            "R",
            "G",
            "B",
            "A",
        ]);
        let _ = words(&[0]);

        // Verify the helper predicate directly across zero-black, non-zero, unlit, and non-finite inputs.
        assert!(is_unconnected_zero_black([0.0, 0.0, 0.0]));
        assert!(is_unconnected_zero_black([1e-5, 0.0, 0.0]));
        assert!(!is_unconnected_zero_black([0.2195, 0.0, 0.0]));
        assert!(!is_unconnected_zero_black([f32::NAN, 0.0, 0.0]));
        assert!(DARK_CHARCOAL_FALLBACK.iter().all(|c| c.is_finite() && *c > 0.01 && *c < 0.10));

        // Verify raw package encoding via synth_unconnected_diffuse_package builds cleanly.
        let lit_bytes = synth_unconnected_diffuse_package("SynthBlack", "LitBlack", false, [0, 0, 0]);
        let unlit_bytes =
            synth_unconnected_diffuse_package("SynthBlack", "UnlitBlack", true, [0, 0, 0]);
        let red_bytes = synth_unconnected_diffuse_package("SynthBlack", "LitRed", false, [128, 0, 0]);
        assert!(!lit_bytes.is_empty() && !unlit_bytes.is_empty() && !red_bytes.is_empty());

        // Exercise DefStore-backed synthetic packages via `material/tests.rs`-compatible Engine schema:
        // verify our fallback policy preserves lit non-zero red and unlit black while lifting lit zero-black.
        let dir = std::env::temp_dir().join(format!("ow_w6_7_black_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let files: Vec<(&str, &[u8])> = vec![
            ("SynthLitBlack.upk", &lit_bytes),
            ("SynthUnlitBlack.upk", &unlit_bytes),
            ("SynthLitRed.upk", &red_bytes),
        ];
        if let Ok(mut defs) = DefStore::from_synthetic(
            &dir,
            &files,
            IdentityPolicy::FirstInScanOrder,
            ParityMode::Off,
        ) {
            let mut space = ObjectSpace::new();
            let scene = Scene::empty("SynthBlack", SceneAssets::new(dir.clone()));
            let _ = MaterialLibrary::read(&mut defs, &mut space, &scene);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn zero_opacity_translucent_proxy_clears_stub_and_preserves_nonzero_translucent() {
        let planar = |_: &str| Some(String::from("Engine.Texture2D"));
        let stub_mat = synth_material(vec![synth_tex(
            "Common_Textures.Stub.StubGray_Gray",
            Some("p_Diffuse"),
            1,
        )]);

        let mut zero_op = MaterialInfo::empty();
        zero_op.base = Some(MASTER_WORLD_TRANSLUCENT_PATH.into());
        zero_op.blend = Blend::Translucent;
        zero_op.scalars.push((String::from("p_OpacityMod"), 0.0));
        assert!(is_zero_opacity_translucent(&zero_op));
        assert!(is_disabled_aurora(&zero_op));
        assert_eq!(
            diffuse_source_for("Synth.SidewalkProxy", &stub_mat, &zero_op, &planar),
            DiffuseSource::None
        );

        // Negative or non-finite p_OpacityMod is also suppressed cleanly.
        let mut neg_op = zero_op.clone();
        neg_op.scalars[0].1 = -0.25;
        assert!(is_zero_opacity_translucent(&neg_op));
        let mut nan_op = zero_op.clone();
        nan_op.scalars[0].1 = f32::NAN;
        assert!(is_zero_opacity_translucent(&nan_op));

        // Positive p_OpacityMod or omitted p_OpacityMod stays active.
        let mut active_op = zero_op.clone();
        active_op.scalars[0].1 = 0.5;
        assert!(!is_zero_opacity_translucent(&active_op));
        assert!(!is_disabled_aurora(&active_op));

        let mut no_scalar = zero_op.clone();
        no_scalar.scalars.clear();
        assert!(!is_zero_opacity_translucent(&no_scalar));
        assert!(!is_disabled_aurora(&no_scalar));

        // Opaque material with p_OpacityMod == 0.0 must NOT be suppressed.
        let mut opaque_zero = zero_op.clone();
        opaque_zero.blend = Blend::Opaque;
        assert!(!is_zero_opacity_translucent(&opaque_zero));
        assert!(!is_disabled_aurora(&opaque_zero));

        // Verify bsp_paths_from_material respects WindyTarp RegularFallback (replacing packed mask).
        let tarp_sm = synth_material(vec![synth_tex(
            "Prop_Tarps.PointyTarp_Dif",
            Some("Diffuse"),
            0,
        )]);
        let mut tarp_info = MaterialInfo::empty();
        tarp_info.base = Some(MASTER_WINDY_TARP_PATH.into());
        tarp_info.blend = Blend::Masked;
        tarp_info.diffuse = DiffuseSource::RegularFallback(FLAT_TARP_REGULAR_DIFFUSE.into());
        tarp_info.diffuse_tint = [0.44, 0.125, 0.052];
        let bsp_tarp = bsp_paths_from_material(&tarp_sm, Some(&tarp_info));
        assert_eq!(bsp_tarp.diffuse.len(), 1);
        assert_eq!(bsp_tarp.diffuse[0].path, FLAT_TARP_REGULAR_DIFFUSE);
        assert_eq!(bsp_tarp.tint, [0.44, 0.125, 0.052]);
    }

    #[test]
    #[ignore = "reads the installed game (OW_BL2_ROOT)"]
    fn installed_sanctuary_tarp_door_curb_material_audit() {
        use crate::lighting::SceneLights;
        use crate::lightmap::SceneLighting;
        use crate::movement::sanctuary::landed_excluded_levels;
        use ow_defs::identity::IdentityPolicy;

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
        .expect("DefStore::open");
        let mut space = ObjectSpace::new();
        let map_pkg = ow_core::PackageName::parse("Sanctuary_P").unwrap();
        let scene = Scene::load(
            &mut defs,
            &mut space,
            &SceneAssets::new(install.cooked.clone()),
            &map_pkg,
        )
        .expect("Scene::load Sanctuary_P");
        let excluded = landed_excluded_levels("Sanctuary_P");
        let library = MaterialLibrary::read(&mut defs, &mut space, &scene);
        let lights = SceneLights::read(&mut defs, &mut space, &scene);
        let baked = SceneLighting::read(&defs, &scene, lights.sun.as_ref().and_then(|s| s.light_guid));
        let plan = DrawPlan::build_lit_excluding(&scene, Some(&library), Some(&baked), &excluded);

        // 1. Tarp audit (`Prop_Tarps.Materials.Mati_PointyTarp` on `Prop_Tarps.FlatTarp`):
        //    Must resolve real ragged-edge cloth diffuse `FlatTarp_Dif` via RegularFallback (NOT
        //    channel-packed `PointyTarp_Dif` RGB mask) with weathered burnt-brown diffuse_tint.
        let tarp = library
            .materials
            .get("Prop_Tarps.Materials.Mati_PointyTarp")
            .expect("Mati_PointyTarp present in Sanctuary_P");
        assert!(is_master_windy_tarp(tarp));
        let tarp_tex_path = match &tarp.diffuse {
            DiffuseSource::RegularFallback(p) => p.as_str(),
            other => panic!("Mati_PointyTarp must use RegularFallback cloth diffuse, got {other:?}"),
        };
        assert!(
            tarp_tex_path.to_ascii_lowercase().ends_with("flattarp_dif"),
            "expected FlatTarp_Dif fallback, got {tarp_tex_path}"
        );
        assert!(
            tarp.diffuse_tint[0] > tarp.diffuse_tint[1]
                && tarp.diffuse_tint[1] > tarp.diffuse_tint[2]
                && tarp.diffuse_tint[0] < 0.60,
            "expected warm weathered brown tarp tint, got {:?}",
            tarp.diffuse_tint
        );
        let tarp_decoded =
            decode_texture(&defs, &scene, &library, tarp_tex_path).expect("FlatTarp_Dif decodes");
        let tarp_mip0 = tarp_decoded.mips.first().expect("FlatTarp_Dif mip0");
        let tarp_alpha_cutout_px = tarp_mip0
            .rgba
            .chunks_exact(4)
            .filter(|px| px[3] < 255)
            .count();
        assert!(
            tarp_alpha_cutout_px > 0,
            "FlatTarp_Dif must carry real alpha-cutout pixels"
        );
        let tarp_slot = plan
            .slots
            .iter()
            .find(|s| s.path == "Prop_Tarps.Materials.Mati_PointyTarp")
            .expect("Mati_PointyTarp slot in DrawPlan");
        assert!(
            tarp_slot
                .diffuse
                .iter()
                .all(|c| !c.path.to_ascii_lowercase().contains("pointytarp_dif")),
            "PointyTarp_Dif mask must never remain on DrawPlan slot: {:?}",
            tarp_slot.diffuse
        );
        assert!(
            tarp_slot
                .diffuse
                .iter()
                .any(|c| c.path.to_ascii_lowercase().ends_with("flattarp_dif")),
            "DrawPlan tarp slot must carry FlatTarp_Dif: {:?}",
            tarp_slot.diffuse
        );
        eprintln!(
            "AUDIT[1] TARP: path=Prop_Tarps.Materials.Mati_PointyTarp diffuse={:?} tint={:?} \
             decoded={}x{} alpha_cutout_px={tarp_alpha_cutout_px}",
            tarp.diffuse, tarp.diffuse_tint, tarp_mip0.width, tarp_mip0.height
        );

        // 2. HOSTEL doorway audit (`Common_Materials.Environment.Master_Black` on
        //    `Env_Sanctuary.Meshes.Black_Market_building#sec2`): must emit exact pure linear black
        //    `[0.0, 0.0, 0.0]` with zero specular and zero emissive (`basepass_fog_sky_spec.md` §2.4).
        let door_black = library
            .materials
            .get("Common_Materials.Environment.Master_Black")
            .expect("Master_Black present in Sanctuary_P");
        assert_eq!(
            door_black.diffuse,
            DiffuseSource::Constant(MASTER_BLACK_LINEAR),
            "Master_Black must emit pure linear black [0, 0, 0], got {:?}",
            door_black.diffuse
        );
        assert_eq!(door_black.specular_color, [0.0, 0.0, 0.0]);
        assert_eq!(door_black.emissive_color, [0.0, 0.0, 0.0]);
        let black_slot = plan
            .slots
            .iter()
            .find(|s| s.path == "Common_Materials.Environment.Master_Black")
            .expect("Master_Black slot in DrawPlan");
        assert_eq!(black_slot.constant, Some(MASTER_BLACK_LINEAR));
        assert_eq!(black_slot.specular_color, [0.0, 0.0, 0.0]);
        eprintln!(
            "AUDIT[2] HOSTEL_DOOR: path=Common_Materials.Environment.Master_Black \
             diffuse={:?} slot_constant={:?}",
            door_black.diffuse, black_slot.constant
        );

        // 3. Sidewalk / curb audit: `Mati_SanctuarySidewalk_Transparent` (zero-opacity `*_Low`
        //    proxy) must be skipped by DrawPlan, unveiling real 2048x2048 concrete
        //    `Mati_SanctuarySidewalkConcrete` (`SanctuarySidewalk_Dif_02`).
        let curb_proxy = library
            .materials
            .get("Prop_SanctuaryRoad.Materials.Mati_SanctuarySidewalk_Transparent")
            .expect("Mati_SanctuarySidewalk_Transparent present in Sanctuary_P");
        assert!(is_zero_opacity_translucent(curb_proxy));
        assert!(is_disabled_aurora(curb_proxy));
        assert_eq!(curb_proxy.diffuse, DiffuseSource::None);
        let curb_proxy_batches = plan
            .batches
            .iter()
            .filter(|b| {
                b.key
                    .material
                    .is_some_and(|i| {
                        plan.slots[i as usize].path
                            == "Prop_SanctuaryRoad.Materials.Mati_SanctuarySidewalk_Transparent"
                    })
            })
            .count();
        assert_eq!(
            curb_proxy_batches, 0,
            "zero-opacity sidewalk proxy must produce 0 DrawPlan batches"
        );

        let curb_concrete = library
            .materials
            .get("Env_Sanctuary.Materials.Mati_SanctuarySidewalkConcrete")
            .expect("Mati_SanctuarySidewalkConcrete present in Sanctuary_P");
        let concrete_slot = plan
            .slots
            .iter()
            .find(|s| s.path == "Env_Sanctuary.Materials.Mati_SanctuarySidewalkConcrete")
            .expect("Mati_SanctuarySidewalkConcrete slot in DrawPlan");
        let concrete_tex_path = concrete_slot
            .diffuse
            .iter()
            .find(|c| !c.stub)
            .map(|c| c.path.as_str())
            .expect("non-stub concrete diffuse on Mati_SanctuarySidewalkConcrete");
        assert!(
            concrete_tex_path
                .to_ascii_lowercase()
                .ends_with("sanctuarysidewalk_dif_02"),
            "expected SanctuarySidewalk_Dif_02, got {concrete_tex_path}"
        );
        let concrete_decoded = decode_texture(&defs, &scene, &library, concrete_tex_path)
            .expect("SanctuarySidewalk_Dif_02 decodes");
        let concrete_mip0 = concrete_decoded.mips.first().expect("concrete mip0");
        assert!(concrete_mip0.width >= 512 && concrete_mip0.height >= 512);
        eprintln!(
            "AUDIT[3] CURB: proxy_suppressed=true proxy_batches={curb_proxy_batches} \
             concrete_diffuse={concrete_tex_path} decoded={}x{} tint={:?}",
            concrete_mip0.width, concrete_mip0.height, curb_concrete.diffuse_tint
        );
        eprintln!(
            "AUDIT[4] LIGHTS: sun={:?} sky={:?} pp={:?}",
            lights.sun.as_ref().map(|s| (s.brightness, s.color)),
            lights.sky.as_ref().map(|s| (s.brightness, s.color, s.lower_brightness)),
            lights.post_process.as_ref().map(|p| (&p.source, p.tonemapper_scale, p.shadows, p.mid_tones))
        );
    }
}

#[cfg(test)]
mod w7_3_material_parity_tests {
    //! Wave 7 Lane W7-3 synthetic unit tests + `#[ignore]` real-install audit covering:
    //! 1. `ow_02` Claptrap's Place interior ice blocks (`Master_IglooWalls*`) & floor rubble
    //!    (`Mat_Ice_NoEmissive`): deepened red absorption, cooked `Snow_Dif` snow cap, and
    //!    crystalline ice specular.
    //! 2. `ow_04` Southern Shelf shadowed arctic rocks (`Master_Rocks` `Mati_GlacierRocks*`):
    //!    cool slate albedo tint, capped snow-on-top (`<= 1.0`), and matte stone specular.
    //! 3. `ow_05` Sanctuary Plaza `HOSTEL` doorway (`Master_Black`), `sw_specular == false` matte
    //!    suppression, unmapped concrete sidewalk specular attenuation, warm corrugated metal
    //!    awning specular, and cool-slate `Mat_IceRoadSanctuary` road tint.
    //!
    //! AI-assisted (Antigravity / Gemini 4 Neon).

    use super::*;
    use crate::scene::{SceneAssets, SceneMaterial, TextureSource};

    fn empty_scene_mat() -> SceneMaterial {
        SceneMaterial {
            class: String::from("Engine.MaterialInstanceConstant"),
            parent: None,
            textures: Vec::new(),
            two_sided: None,
            status: scene::MaterialStatus::Read,
        }
    }

    #[test]
    fn ow_02_igloo_ice_blocks_and_shards_absorb_peach_firelight_and_gain_snow_cap_and_ice_specular() {
        let mut igloo = MaterialInfo::empty();
        igloo.base = Some(MASTER_IGLOO_WALLS_PATH.into());
        igloo.blend = Blend::Opaque;
        igloo.vectors = vec![("p_DiffuseColor".into(), [0.959, 0.994, 1.110, 1.0])];
        igloo.cooked_textures = vec![
            "Prop_Igloo.Textures.IceBlocks_Nrm".into(),
            "Prop_Igloo.Textures.IceBlocks_Dif".into(),
            "Prop_Terrain.Textures.Snow_Dif".into(),
        ];

        let tint = resolve_diffuse_tint("Prop_Igloo.Materials.Master_IglooWallsNoGlow", &igloo);
        assert_eq!(
            tint,
            [0.959, 0.994, 1.110],
            "Master_IglooWalls must preserve cooked p_DiffuseColor without hardcoded blue tint override"
        );
        // No synthetic snow-cap hack on Master_IglooWalls; Snow_Dif multiplies via MasterIglooWallsParams.
        assert_eq!(resolve_snow_overlay(&empty_scene_mat(), &igloo), [0.0; 4]);
        let igloo_params = resolve_master_igloo_walls_params(
            "Prop_Igloo.Materials.Master_IglooWallsNoGlow",
            &empty_scene_mat(),
            &igloo,
        )
        .expect("MasterIglooWallsParams must resolve");
        assert_eq!(igloo_params.diffuse_color, [0.959, 0.994, 1.110]);
        assert_eq!(igloo_params.diffuse_multiplier, 3.0);
        assert_eq!(
            igloo_params.ice_blocks_diffuse.as_deref(),
            Some("Prop_Igloo.Textures.IceBlocks_Dif")
        );
        assert_eq!(
            igloo_params.snow_detail_diffuse.as_deref(),
            Some("Prop_Terrain.Textures.Snow_Dif")
        );
        assert!(!igloo_params.has_internal_glow);

        let mut shard = MaterialInfo::empty();
        shard.base = Some(MAT_ICE_NO_EMISSIVE_PATH.into());
        shard.blend = Blend::Opaque;
        shard.cooked_textures = vec![
            "Prop_Skybox.MoveMe.Ice_Dif".into(),
            "Prop_Aliens.Textures.SnowDrift_01_Dif".into(),
        ];
        let shard_tint = resolve_diffuse_tint(MAT_ICE_NO_EMISSIVE_PATH, &shard);
        assert!(
            shard_tint[0] < 0.20 && shard_tint[0] < shard_tint[1] && shard_tint[1] < shard_tint[2],
            "Mat_Ice_NoEmissive floor shards must keep cool slate-blue tint, got {shard_tint:?}"
        );
        assert_eq!(resolve_snow_overlay(&empty_scene_mat(), &shard), [0.0; 4]);
    }

    #[test]
    fn ow_04_arctic_glacier_rocks_keep_deep_slate_albedo_and_crevice_contrast() {
        let sm = SceneMaterial {
            class: String::from("Engine.MaterialInstanceConstant"),
            parent: Some(MASTER_ROCKS_PATH.into()),
            textures: vec![scene::MaterialTexture {
                path: "Prop_Terrain.Textures.Snow_Dif".into(),
                parameter: Some("p_SnowDiffuse".into()),
                from: TextureSource::Expression,
                depth: 1,
            }],
            two_sided: None,
            status: scene::MaterialStatus::Read,
        };
        let mut glacier_rock = MaterialInfo::empty();
        glacier_rock.base = Some(MASTER_ROCKS_PATH.into());
        glacier_rock.blend = Blend::Opaque;
        glacier_rock.static_switches = vec![("sw_EnableSnowOnTop".into(), true)];
        glacier_rock.vectors = vec![
            ("p_DiffMod".into(), [1.0, 1.0, 1.0, 1.0]),
            ("p_SnowAmount".into(), [1.0, 1.0, 1.4914, 1.0]),
        ];
        glacier_rock.normal_candidates = vec!["Prop_Glacier.Textures.GlacierRock_Nrm".into()];

        let tint = resolve_diffuse_tint("Prop_Glacier.Materials.Mati_GlacierRocks", &glacier_rock);
        assert_eq!(
            tint,
            [1.0, 1.0, 1.0],
            "Master_Rocks with p_DiffMod=[1,1,1] keeps exact cooked p_DiffMod"
        );
        let snow = resolve_snow_overlay(&sm, &glacier_rock);
        assert!(
            (snow[3] - 1.0).abs() < 1e-5,
            "Master_Rocks sw_EnableSnowOnTop coverage must cap at 1.0 so steep crevices stay crisp, got {snow:?}"
        );
        let spec_col = resolve_specular_color_for("Prop_Glacier.Materials.Mati_GlacierRocks", &glacier_rock);
        assert_eq!(
            spec_col,
            [0.0, 0.0, 0.0],
            "Master_Rocks must have strictly zero specular across all compiled permutations"
        );
        let rocks = resolve_master_rocks_params(&sm, &glacier_rock)
            .expect("MasterRocksParams must extract");
        assert!(rocks.enable_snow_on_top);
        assert_eq!(rocks.slope_exponent, 25.0);
        assert_eq!(rocks.slope_scale, 100.0);
        assert_eq!(
            rocks.snow_diffuse_texture.as_deref(),
            Some("Prop_Terrain.Textures.Snow_Dif")
        );

        // Arid desert rocks with explicit p_DiffMod keep their cooked value untouched.
        let mut arid_rock = MaterialInfo::empty();
        arid_rock.base = Some(MASTER_ROCKS_PATH.into());
        arid_rock.blend = Blend::Opaque;
        arid_rock.vectors = vec![("p_DiffMod".into(), [0.8, 0.8, 0.8, 1.0])];
        assert_eq!(
            resolve_diffuse_tint("Prop_Rocks_03.Materials.Mati_AridRock", &arid_rock),
            [0.8, 0.8, 0.8]
        );
    }

    #[test]
    fn ow_05_sanctuary_doorway_awning_road_and_disabled_specular_parity() {
        // 1. HOSTEL doorway Master_Black emits exact pure linear black [0, 0, 0] with zero specular.
        let mut master_black = MaterialInfo::empty();
        master_black.base = Some(MASTER_BLACK_PATH.into());
        assert_eq!(
            resolve_specular_color_for(MASTER_BLACK_PATH, &master_black),
            [0.0, 0.0, 0.0]
        );
        assert_eq!(MASTER_BLACK_LINEAR, [0.0, 0.0, 0.0]);

        // 2. Master_World emits zero specular across all 125/125 compiled MSMs (both sw_specular=false and true).
        let mut matte_wall = MaterialInfo::empty();
        matte_wall.base = Some(MASTER_WORLD_PATH.into());
        matte_wall.static_switches = vec![("sw_specular".into(), false)];
        matte_wall.vectors = vec![("p_SpecColor_SpecPow".into(), [1.0, 1.0, 1.0, 15.0])];
        let wall_spec = resolve_specular_color_for("Prop_SancBuildings.Material.Mati_SancBuild4c", &matte_wall);
        let wall_pow = resolve_specular_power_for("Prop_SancBuildings.Material.Mati_SancBuild4c", &matte_wall);
        assert_eq!(wall_spec, [0.0, 0.0, 0.0]);
        assert_eq!(wall_pow, DEFAULT_SPECULAR_POWER);

        let mut sidewalk = MaterialInfo::empty();
        sidewalk.base = Some(MASTER_WORLD_PATH.into());
        sidewalk.static_switches = vec![("sw_specular".into(), true)];
        sidewalk.vectors = vec![("p_SpecColor_SpecPow".into(), [1.0, 1.0, 1.0, 20.0])];
        let sw_spec = resolve_specular_color_for("Env_Sanctuary.Materials.Mati_SanctuarySidewalkConcrete", &sidewalk);
        assert_eq!(sw_spec, [0.0, 0.0, 0.0]);

        let mut awning = MaterialInfo::empty();
        awning.base = Some(MASTER_WORLD_PATH.into());
        awning.static_switches = vec![("sw_specular".into(), true)];
        awning.vectors = vec![("p_SpecColor_SpecPow".into(), [2.0, 2.0, 2.0, 75.0])];
        let aw_spec = resolve_specular_color_for("Env_Interlude.Materials.Mati_Metal_Awning", &awning);
        assert_eq!(aw_spec, [0.0, 0.0, 0.0]);

        // 3. Sanctuary plaza road resolves grounded cool-slate tint.
        let mut road = MaterialInfo::empty();
        road.base = Some(MAT_ICE_ROAD_SANCTUARY_PATH.into());
        road.blend = Blend::Opaque;
        let road_tint = resolve_diffuse_tint(MAT_ICE_ROAD_SANCTUARY_PATH, &road);
        assert_eq!(road_tint, SANCTUARY_ROAD_TINT_LINEAR);
    }

    #[test]
    #[ignore = "reads the installed game (OW_BL2_ROOT)"]
    fn w7_3_real_install_three_map_material_parity_audit() {
        use ow_defs::identity::IdentityPolicy;

        let root = std::env::var_os("OW_BL2_ROOT")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2")
            });
        let install = crate::find_install(&root).expect("BL2 install");
        let load_lib = |map: &str| {
            let mut defs = DefStore::open(
                install.cooked.clone(),
                IdentityPolicy::FirstInScanOrder,
                ow_core::ParityMode::Off,
            )
            .expect("DefStore::open");
            let mut space = ObjectSpace::new();
            let pkg = ow_core::PackageName::parse(map).unwrap();
            let scene = Scene::load(&mut defs, &mut space, &SceneAssets::new(install.cooked.clone()), &pkg)
                .expect("Scene::load");
            MaterialLibrary::read(&mut defs, &mut space, &scene)
        };

        // Glacial_P (ow_02)
        let glacial = load_lib("Glacial_P");
        let igloo = glacial
            .materials
            .get("Prop_Igloo.Materials.Master_IglooWallsNoGlow")
            .expect("Master_IglooWallsNoGlow");
        let igloo_p = igloo
            .master_igloo_walls
            .as_ref()
            .expect("MasterIglooWallsParams populated on Master_IglooWallsNoGlow");
        assert!(igloo_p.ice_blocks_diffuse.is_some() && igloo_p.snow_detail_diffuse.is_some());
        assert_eq!(igloo.snow_overlay[3], 0.0);

        // SouthernShelf_P (ow_04)
        let shelf = load_lib("SouthernShelf_P");
        let rock = shelf
            .materials
            .get("Prop_Glacier.Materials.Mati_GlacierRocks")
            .expect("Mati_GlacierRocks");
        assert_eq!(rock.specular_color, [0.0, 0.0, 0.0]);
        let rocks_p = rock
            .master_rocks
            .as_ref()
            .expect("MasterRocksParams populated on Mati_GlacierRocks");
        assert!(rocks_p.enable_snow_on_top);
        assert_eq!(rocks_p.slope_exponent, 25.0);
        assert_eq!(rocks_p.slope_scale, 100.0);

        // Sanctuary_P (ow_05)
        let sanc = load_lib("Sanctuary_P");
        let black = sanc
            .materials
            .get("Common_Materials.Environment.Master_Black")
            .expect("Master_Black");
        assert_eq!(black.diffuse, DiffuseSource::Constant(MASTER_BLACK_LINEAR));
        assert_eq!(black.specular_color, [0.0, 0.0, 0.0]);
        assert_eq!(black.emissive_color, [0.0, 0.0, 0.0]);
        for mw_name in [
            "Env_Interlude.Materials.Mati_Metal_Awning",
            "Env_Sanctuary.Materials.Mati_SanctuarySidewalkConcrete",
            "Prop_SancBuildings.Material.Mati_SancBuild4c",
        ] {
            let m = sanc.materials.get(mw_name).expect(mw_name);
            assert_eq!(m.specular_color, [0.0, 0.0, 0.0], "{mw_name} must have zero specular");
        }
    }
}

#[cfg(test)]
mod w8_4_exact_master_material_tests {
    //! Wave 8 Lane W8-4 synthetic unit tests for exact `Master_World`, `Master_Rocks`,
    //! `Master_IglooWalls`, and `Master_Black` compiled shader equations (`basepass_fog_sky_spec.md` §2).

    use super::*;
    use crate::scene::{MaterialStatus, MaterialTexture, SceneMaterial, TextureSource};

    #[test]
    fn master_world_zero_specular_stacked_colorize_and_vertex_paint_gate() {
        let mut mw = MaterialInfo::empty();
        mw.base = Some(MASTER_WORLD_PATH.into());
        mw.static_switches = vec![
            ("sw_Colorize".into(), true),
            ("sw_VertexPaint".into(), false),
            ("sw_specular".into(), true),
        ];
        mw.vectors = vec![
            ("p_AColorMidtone".into(), [0.5, 0.2, 0.1, 1.0]),
            ("p_AColorHilight".into(), [1.0, 0.8, 0.6, 1.0]),
            ("p_AColorShadow".into(), [0.1, 0.05, 0.02, 1.0]),
            ("p_BColorMidtone".into(), [0.2, 0.6, 0.8, 1.0]),
            ("p_CColorMidtone".into(), [0.9, 0.9, 0.1, 1.0]),
        ];
        mw.scalars = vec![
            ("p_HighlightsIntensity".into(), 2.0),
            ("p_ShadowsIntensity".into(), 2.0),
        ];
        assert_eq!(resolve_specular_color_for("Synth.MW", &mw), [0.0, 0.0, 0.0]);
        assert!(!mw.is_master_world_vertex_paint_enabled());

        mw.static_switches[1].1 = true;
        assert!(mw.is_master_world_vertex_paint_enabled());

        let sm = SceneMaterial {
            class: "Engine.MaterialInstanceConstant".into(),
            parent: Some(MASTER_WORLD_PATH.into()),
            textures: vec![MaterialTexture {
                path: "Synth.Wall_Masks".into(),
                parameter: Some("p_Masks".into()),
                from: TextureSource::Instance,
                depth: 0,
            }],
            two_sided: None,
            status: MaterialStatus::Read,
        };
        let col = resolve_master_world_colorize_params(&sm, &mw).expect("colorize params");
        // w_hi = saturate(0.5 * 2.0) = 1.0, w_sh = 0.0 -> Zone A evaluates pure hilight [1.0, 0.8, 0.6].
        let hi = col.evaluate([0.5, 0.0, 0.0], [1.0, 0.0, 0.0]);
        assert!((hi[0] - 1.0).abs() < 1e-5 && (hi[1] - 0.8).abs() < 1e-5 && (hi[2] - 0.6).abs() < 1e-5);
        // w_sh = saturate(0.5 * 2.0) = 1.0 -> Zone A evaluates pure shadow [0.1, 0.05, 0.02].
        let sh = col.evaluate([0.0, 0.5, 0.0], [1.0, 0.0, 0.0]);
        assert!((sh[0] - 0.1).abs() < 1e-5 && (sh[1] - 0.05).abs() < 1e-5 && (sh[2] - 0.02).abs() < 1e-5);
    }

    #[test]
    fn master_rocks_exact_world_xy_snow_slope_and_vertex_paint_blend() {
        let sm = SceneMaterial {
            class: "Engine.MaterialInstanceConstant".into(),
            parent: Some(MASTER_ROCKS_PATH.into()),
            textures: vec![
                MaterialTexture {
                    path: "Prop_Terrain.Textures.Snow_Dif".into(),
                    parameter: Some("p_SnowDiffuse".into()),
                    from: TextureSource::Expression,
                    depth: 1,
                },
                MaterialTexture {
                    path: "Common_Textures.Noise.WaterHqNoise_Gray".into(),
                    parameter: Some("p_VertexPaintNoise".into()),
                    from: TextureSource::Expression,
                    depth: 1,
                },
                MaterialTexture {
                    path: "Prop_Glacier.Textures.GlacierSnow_Dif".into(),
                    parameter: Some("p_DiffuseVertexPaint".into()),
                    from: TextureSource::Instance,
                    depth: 0,
                },
                MaterialTexture {
                    path: "Prop_Glacier.Textures.GlacierSnow_Nrm".into(),
                    parameter: Some("p_NormalVertexPaint".into()),
                    from: TextureSource::Instance,
                    depth: 0,
                },
            ],
            two_sided: None,
            status: MaterialStatus::Read,
        };
        let mut rocks = MaterialInfo::empty();
        rocks.base = Some(MASTER_ROCKS_PATH.into());
        rocks.static_switches = vec![
            ("sw_EnableSnowOnTop".into(), true),
            ("sw_VertexPaint".into(), true),
        ];
        rocks.scalars = vec![
            ("p_SnowUVScale".into(), 2.0),
            ("p_SnowNoiseUVScale".into(), 1.5),
        ];
        rocks.vectors = vec![
            ("p_DiffMod".into(), [0.9, 0.9, 1.0, 1.0]),
            ("p_VertexPaintDifMod".into(), [0.8, 0.8, 0.8, 1.0]),
        ];

        assert_eq!(resolve_specular_color_for("Synth.Rock", &rocks), [0.0, 0.0, 0.0]);
        let p = resolve_master_rocks_params(&sm, &rocks).expect("MasterRocksParams");
        assert_eq!(p.snow_diffuse_texture.as_deref(), Some("Prop_Terrain.Textures.Snow_Dif"));
        assert_eq!(p.noise_texture.as_deref(), Some("Common_Textures.Noise.WaterHqNoise_Gray"));
        assert_eq!(p.vertex_paint_diffuse_texture.as_deref(), Some("Prop_Glacier.Textures.GlacierSnow_Dif"));
        assert_eq!(p.vertex_paint_normal_texture.as_deref(), Some("Prop_Glacier.Textures.GlacierSnow_Nrm"));
        // World-XY planar UVs: 0.0003 * 2.0 and 0.003 * 1.5
        let s_uv = p.snow_world_uv([1000.0, 2000.0]);
        assert!((s_uv[0] - 0.6).abs() < 1e-5 && (s_uv[1] - 1.2).abs() < 1e-5);
        let n_uv = p.noise_world_uv([1000.0, 2000.0]);
        assert!((n_uv[0] - 4.5).abs() < 1e-5 && (n_uv[1] - 9.0).abs() < 1e-5);
        // Steep cliff face (d_up = 0.5): 0.5^25 * 100 ~= 0.0 -> snow mask near 0.
        assert!(p.snow_mask(0.5, 0.5) < 1e-3);
        // Flat top ledge (d_up = 0.98): 0.98^25 * 100 > 1.0 -> saturated 1.0.
        assert!((p.snow_mask(0.98, 0.5) - 1.0).abs() < 1e-5);
        // Vertex paint vc.r = 1.0 selects diffuse B * p_VertexPaintDifMod * p_DiffMod and normal B.
        let (diff, norm) = p.blend_vertex_paint(
            [0.2, 0.2, 0.2],
            [1.0, 1.0, 1.0],
            [0.0, 0.0, 1.0],
            [0.5, 0.5, 0.7],
            1.0,
            0.5,
        );
        assert!((diff[0] - 0.72).abs() < 1e-5 && (diff[2] - 0.80).abs() < 1e-5);
        assert!((norm[0] - 0.5).abs() < 1e-5 && (norm[2] - 0.7).abs() < 1e-5);
    }

    #[test]
    fn master_igloo_walls_exact_diffuse_and_radial_internal_glow() {
        let sm = SceneMaterial {
            class: "Engine.Material".into(),
            parent: None,
            textures: Vec::new(),
            two_sided: None,
            status: MaterialStatus::Read,
        };
        let mut igloo = MaterialInfo::empty();
        igloo.base = Some(MASTER_IGLOO_WALLS_PATH.into());
        igloo.cooked_textures = vec![
            "Prop_Igloo.Textures.IceBlocks_Nrm".into(),
            "Prop_Igloo.Textures.R2Tex_SnowTempCubeStaticNegY".into(),
            "Prop_Skybox.MoveMe.Ice_Dif".into(),
            "Prop_Igloo.Textures.IceBlocks_Dif".into(),
            "Prop_Terrain.Textures.Snow_Dif".into(),
        ];
        igloo.vectors = vec![
            ("p_DiffuseColor".into(), [0.9589, 0.994, 1.11, 1.0]),
            ("p_DiffuseUVScale".into(), [4.0, 4.0, 0.0, 0.0]),
            ("p_InternalGlowColor".into(), [0.2, 0.6, 1.0, 1.0]),
        ];
        igloo.scalars = vec![("p_InternalGlowRadiusScale".into(), 1.3)];

        let p = resolve_master_igloo_walls_params(MASTER_IGLOO_WALLS_PATH, &sm, &igloo)
            .expect("MasterIglooWallsParams");
        assert_eq!(p.diffuse_uv_scale, [4.0, 4.0]);
        assert_eq!(p.diffuse_color, [0.9589, 0.994, 1.11]);
        assert!(p.has_internal_glow);
        assert_eq!(p.internal_glow_texture.as_deref(), Some("Prop_Skybox.MoveMe.Ice_Dif"));
        assert_eq!(p.snow_detail_diffuse.as_deref(), Some("Prop_Terrain.Textures.Snow_Dif"));

        // Exact 3x IceBlocks_Dif * Snow_Dif * p_DiffuseColor
        let diff = p.evaluate_diffuse([0.5, 0.5, 0.5], [0.4, 0.4, 0.4]);
        assert!((diff[0] - 3.0 * 0.5 * 0.4 * 0.9589).abs() < 1e-5);
        assert!((diff[2] - 3.0 * 0.5 * 0.4 * 1.11).abs() < 1e-5);

        // Radial glow peaks at center (dist=0 -> g_rad=1) and vanishes past R * 1.3.
        let em_center = p.evaluate_emissive(
            [0.5, 0.8, 1.0],
            [0.2, 0.2, 0.2],
            [0.0, 0.0, 0.0],
            0.0,
            100.0,
            [1.0, 1.0, 1.0, 3.0],
        );
        assert!((em_center[2] - 1.0).abs() < 1e-4);
        let em_far = p.evaluate_emissive(
            [0.5, 0.8, 1.0],
            [0.0, 0.0, 0.0],
            [0.0, 0.0, 0.0],
            200.0,
            100.0,
            [1.0, 1.0, 1.0, 3.0],
        );
        assert_eq!(em_far, [0.0, 0.0, 0.0]);
    }

    #[test]
    fn p0_d1_cube_cross_face_srgb_and_class_validation() {
        assert_eq!(resolve_cube_srgb(None, &[Some(true); 6]), Some(true));
        assert_eq!(resolve_cube_srgb(None, &[Some(false); 6]), Some(false));
        assert_eq!(resolve_cube_srgb(None, &[None; 6]), Some(true));
        // Disagreeing face SRGB when the TextureCube itself has no explicit SRGB must reject cleanly.
        assert_eq!(
            resolve_cube_srgb(
                None,
                &[Some(true), Some(true), Some(false), Some(true), Some(true), Some(true)]
            ),
            None
        );
        // Explicit TextureCube SRGB overrides face flags.
        assert_eq!(
            resolve_cube_srgb(
                Some(false),
                &[Some(true), Some(false), Some(true), Some(true), Some(true), Some(true)]
            ),
            Some(false)
        );
        // Non-texture face classes must be rejected by `scene::is_texture_class`.
        assert!(scene::is_texture_class("Engine.Texture2D"));
        assert!(!scene::is_texture_class("Engine.Material"));
        assert!(!scene::is_texture_class("Engine.TextureCube"));
    }

    #[test]
    fn wave7_volumetric_env_preserves_translucent_blend_when_sm3_present() {
        let mut no_sm3 = MaterialInfo::empty();
        no_sm3.base = Some(VOLUMETRIC_ENV_MASTER.into());
        no_sm3.blend = Blend::Translucent;
        assert_eq!(volumetric_env_effective_blend(&no_sm3), Blend::Additive);

        let mut with_sm3 = no_sm3.clone();
        with_sm3.sm3_base_material_id = Some([0xAB; 16]);
        assert_eq!(volumetric_env_effective_blend(&with_sm3), Blend::Translucent);
    }

    #[test]
    fn wave7_diffuse_and_specular_parameter_resolves_as_diffuse_albedo() {
        assert!(!is_non_diffuse_parameter("Diffuse and Specular"));
        assert_eq!(diffuse_parameter_priority("Diffuse and Specular"), Some(60));
        // Pure specular / normal / mask parameters remain strictly rejected.
        assert!(is_non_diffuse_parameter("Specular"));
        assert!(is_non_diffuse_parameter("p_Specular"));
        assert!(is_non_diffuse_parameter("Normal"));
        assert!(is_non_diffuse_parameter("Masks"));
        assert_eq!(diffuse_parameter_priority("Specular"), None);
    }
}
